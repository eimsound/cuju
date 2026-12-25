//! Dynamic `.so` hot reload, `renderMode` flags, and trap recovery end to end.

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cuju_abi::CleverApp;
use cuju_platform::{
    CursorShape, KeyModifiers, Platform, PointerButton, RenderMode, SurfaceSize, WindowConfig,
};
use cuju_testing::{HeadlessPlatform, HeadlessWaker, SoftwareRenderer};

use crate::host::{
    AppHost, AppHostOptions, RENDER_FLAG_DISABLE_MEMO, RENDER_FLAG_DISABLE_PATCH,
    RENDER_FLAG_FORCE_FULL_REBUILD, RENDER_MODE_MASK,
};
use crate::hot_reload::{HotReloadEvent, HotReloader, HotReloaderConfig};
use crate::services_bridge::ServicesBridge;
use crate::tests::flag_aware_app::write_flag_aware_test_app;
use crate::tests::support::make_temp_dir;

#[test]
fn dynamic_so_hot_reload_render_mode_flags_trap_recovery_and_platform_cmds() {
    let temporary = make_temp_dir("flags_and_reload");
    // The reloaders own the directories holding the `.so` files, so they outlive the host.
    let [
        (_version_one_reloader, version_one_library),
        (_version_two_reloader, version_two_library),
    ] = compile_two_app_versions(&temporary.0);

    let app =
        CleverApp::new_dynamic(&version_one_library, 320, 240, 1.0, false).expect("load v1 .so");
    let platform = HeadlessPlatform::new();
    let waker = platform.waker();
    let services = ServicesBridge::new_headless(Some(waker));
    let renderer = SoftwareRenderer::default();
    let window_config = WindowConfig {
        title: String::from("Test"),
        size: SurfaceSize {
            width: 320,
            height: 240,
        },
        ..WindowConfig::default()
    };
    let options = AppHostOptions {
        base_render_mode: RenderMode::GpuScene,
        disable_memo: true,
        disable_patch: true,
        strict_render_mode_flags: true,
        offscreen_render: true,
        initial_title: String::from("Test"),
        ..AppHostOptions::default()
    };

    let mut host = AppHost::new(platform, &window_config, app, renderer, services, options)
        .expect("AppHost::new");
    let window_id = host.window_id();

    let expected_boundary_bits =
        RENDER_FLAG_DISABLE_MEMO | RENDER_FLAG_DISABLE_PATCH | RENDER_FLAG_FORCE_FULL_REBUILD;
    let expected_steady_bits = RENDER_FLAG_DISABLE_MEMO | RENDER_FLAG_DISABLE_PATCH;
    assert_eq!(expected_boundary_bits, 0x700);
    assert_eq!(expected_steady_bits, 0x300);
    assert_eq!(RENDER_MODE_MASK, 3);

    // Frame 1 (init boundary): must send 0x700 (DISABLE_MEMO | DISABLE_PATCH | FORCE_FULL_REBUILD)
    host.request_frame();
    host.pump_headless_frame().expect("v1 frame 1");
    assert_eq!(
        host.last_render_mode_bits_sent(),
        Some(expected_boundary_bits)
    );
    assert_eq!(
        host.last_header().expect("hdr1").render_mode,
        expected_boundary_bits
    );
    assert_eq!(
        host.last_title(),
        format!("v1 mode={expected_boundary_bits} clicks=0 cb=0")
    );

    // Frame 2 (steady-state click): 0x400 cleared, still sends 0x300, clicks becomes 1
    host.platform_mut()
        .inject_click(
            window_id,
            50.0,
            50.0,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("click");
    host.pump_headless_frame().expect("v1 frame 2");
    assert_eq!(
        host.last_render_mode_bits_sent(),
        Some(expected_steady_bits)
    );
    assert_eq!(
        host.last_title(),
        format!("v1 mode={expected_steady_bits} clicks=1 cb=0")
    );

    // Frame 3 (resize boundary): 0x400 re-armed!
    host.platform_mut()
        .inject_resize(window_id, 400, 300, 1.0)
        .expect("resize");
    host.pump_headless_frame().expect("v1 frame 3");
    assert_eq!(
        host.last_render_mode_bits_sent(),
        Some(expected_boundary_bits)
    );
    assert_eq!(
        host.last_title(),
        format!("v1 mode={expected_boundary_bits} clicks=1 cb=0")
    );

    // Hot-reload to v2: state (clicks=1) preserved AND 0x400 armed for first post-reload frame!
    host.reload_dynamic(&version_two_library)
        .expect("reload_dynamic v2");
    host.pump_headless_frame().expect("v2 frame 4");
    assert_eq!(
        host.last_render_mode_bits_sent(),
        Some(expected_boundary_bits)
    );
    assert_eq!(
        host.last_title(),
        format!("v2 mode={expected_boundary_bits} clicks=1 cb=0")
    );

    // Frame 5 (steady-state after reload): 0x400 cleared again
    host.request_frame();
    host.pump_headless_frame().expect("v2 frame 5");
    assert_eq!(
        host.last_render_mode_bits_sent(),
        Some(expected_steady_bits)
    );
    let state_before_trap = host.last_good_state();

    // Trigger runtime trap (sentinel KeyDown 0xDEAD): host must survive, preserve last_good_state,
    // increment trap_recoveries, and arm 0x400 for the next frame!
    host.platform_mut()
        .inject_key_down(window_id, 0xDEAD, KeyModifiers::empty(), false)
        .expect("inject trap key");
    host.pump_headless_frame().expect("trap frame survives");
    assert_eq!(host.trap_recoveries(), 1);
    assert_eq!(host.last_good_state(), state_before_trap);
    assert!(!host.should_quit());

    // Frame after trap recovery: 0x400 armed AND clicks still 1 (now 2 after click)!
    host.platform_mut()
        .inject_click(
            window_id,
            60.0,
            60.0,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("post-trap click");
    host.pump_headless_frame()
        .expect("post-trap recovery frame");
    assert_eq!(
        host.last_render_mode_bits_sent(),
        Some(expected_boundary_bits)
    );
    assert_eq!(
        host.last_title(),
        format!("v2 mode={expected_boundary_bits} clicks=2 cb=0")
    );

    assert_platform_cmds_reach_headless_window(&mut host, window_id);

    host.shutdown();
}

fn compile_two_app_versions(root: &std::path::Path) -> [(HotReloader, std::path::PathBuf); 2] {
    let version_one_directory = root.join("v1");
    let version_two_directory = root.join("v2");
    fs::create_dir_all(&version_one_directory).expect("create v1 dir");
    fs::create_dir_all(&version_two_directory).expect("create v2 dir");

    let version_one_entry = write_flag_aware_test_app(&version_one_directory, "v1");
    let version_two_entry = write_flag_aware_test_app(&version_two_directory, "v2");

    let version_one_reloader = HotReloader::new(HotReloaderConfig::new(
        version_one_entry,
        vec![version_one_directory.clone()],
    ))
    .expect("v1 hr");
    let (_generation_zero, version_one_library) = version_one_reloader
        .compile_next_generation()
        .expect("compile v1 .so");

    let version_two_reloader = HotReloader::new(HotReloaderConfig::new(
        version_two_entry,
        vec![version_two_directory.clone()],
    ))
    .expect("v2 hr");
    let (_generation_one, version_two_library) = version_two_reloader
        .compile_next_generation()
        .expect("compile v2 .so");
    [
        (version_one_reloader, version_one_library),
        (version_two_reloader, version_two_library),
    ]
}

fn assert_platform_cmds_reach_headless_window(
    host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    window_id: u64,
) {
    // Exercise PlatformCmds: SetCursor, SetClipboard, RequestClipboard, SetImeEnabled,
    // OpenPopup, OpenFileDialog, SetWindowMaterial, and A11yDiff.
    host.platform_mut()
        .inject_key_down(window_id, 0x1111, KeyModifiers::empty(), false)
        .expect("exercise cmds");
    host.pump_headless_frame().expect("cmds frame");
    assert_eq!(host.headless_window_cursor(), Some(CursorShape::Pointer));
    assert_eq!(host.platform().memory_clipboard().text(), Some("cuju-clip"));
    assert_eq!(host.open_popup_count(), 1);

    // RequestClipboard queued InputEvent::ClipboardData -> next frame observes cb=1!
    host.pump_headless_frame()
        .expect("clipboard response frame");
    assert!(
        host.last_title().contains("cb=1"),
        "expected ClipboardData to be delivered, title was {}",
        host.last_title()
    );

    // ClosePopup removes popup cleanly without RefCell panic.
    host.platform_mut()
        .inject_key_down(window_id, 0x2222, KeyModifiers::empty(), false)
        .expect("close popup");
    host.pump_headless_frame().expect("close popup frame");
    assert_eq!(host.open_popup_count(), 0);
}

/// Delivers watcher events until `count` have arrived. The limit is generous because every event needs
/// a compile, which takes many times longer on a busy machine.
fn wait_for_events(waker: &HeadlessWaker, events: &Mutex<Vec<HotReloadEvent>>, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        waker.drain_posted();
        if events.lock().expect("events lock").len() >= count {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("no hot-reload event number {count}");
}

#[test]
fn hot_reloader_reports_an_edit_made_before_the_watcher_starts() {
    let temporary = make_temp_dir("early_edit");
    let app_directory = temporary.0.join("app");
    fs::create_dir_all(&app_directory).expect("create app dir");
    let entry = write_flag_aware_test_app(&app_directory, "early_v1");

    let mut reloader = HotReloader::new(HotReloaderConfig::new(entry, vec![app_directory.clone()]))
        .expect("HotReloader::new");
    // Stands for a save during the first compile or while the window is being created.
    let _ = write_flag_aware_test_app(&app_directory, "early_v2_edited");

    let waker = Arc::new(HeadlessWaker::new());
    let events: Arc<Mutex<Vec<HotReloadEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_callback = Arc::clone(&events);
    reloader
        .start_watching(waker.clone(), move |event| {
            events_callback.lock().expect("events lock").push(event);
        })
        .expect("start_watching");

    wait_for_events(&waker, &events, 1);
    let first = events.lock().expect("events lock")[0].clone();
    assert!(
        matches!(first, HotReloadEvent::Compiled { .. }),
        "unexpected {first:?}"
    );
}

/// Replaces a source in one step, so the watcher never compiles half of an edit.
fn save(path: &Path, source: &str) {
    let unwatched = path.with_extension("saving");
    fs::write(&unwatched, source).expect("write the new source");
    fs::rename(&unwatched, path).expect("replace the source");
}

#[test]
fn hot_reloader_background_watcher_detects_edit_and_survives_compile_error() {
    let temporary = make_temp_dir("watcher");
    let app_directory = temporary.0.join("app");
    fs::create_dir_all(&app_directory).expect("create app dir");
    let entry = write_flag_aware_test_app(&app_directory, "watch_v1");

    let mut config = HotReloaderConfig::new(entry.clone(), vec![app_directory.clone()]);
    config.poll_interval = Duration::from_millis(20);
    config.debounce = Duration::from_millis(30);

    let mut reloader = HotReloader::new(config).expect("HotReloader::new");
    let (_generation_zero, initial_library) =
        reloader.compile_next_generation().expect("initial compile");
    assert!(initial_library.exists());

    let waker = Arc::new(HeadlessWaker::new());
    let events: Arc<Mutex<Vec<HotReloadEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_callback = Arc::clone(&events);

    reloader
        .start_watching(waker.clone(), move |event| {
            events_callback.lock().expect("events lock").push(event);
        })
        .expect("start_watching");

    // The length differs too, so an equal modification time cannot hide the edit.
    let updated_source = fs::read_to_string(&entry)
        .expect("read v1")
        .replace("watch_v1", "watch_v2_reloaded");
    save(&entry, &updated_source);

    wait_for_events(&waker, &events, 1);

    let first_event = events
        .lock()
        .expect("events lock")
        .first()
        .cloned()
        .expect("expected HotReloadEvent::Compiled after file edit");
    match first_event {
        HotReloadEvent::Compiled {
            generation,
            shared_library_path,
        } => {
            assert!(generation >= 1);
            assert!(shared_library_path.exists());
        }
        HotReloadEvent::CompileFailed { error, .. } => {
            panic!("expected valid v2 edit to compile cleanly, got: {error}");
        }
    }

    // Now write syntactically broken Clever code and confirm CompileFailed is reported cleanly.
    save(&entry, "package broken\nexport fun bad( = !!");

    wait_for_events(&waker, &events, 2);

    let second_event = events
        .lock()
        .expect("events lock")
        .get(1)
        .cloned()
        .expect("expected HotReloadEvent::CompileFailed after broken edit");
    assert!(
        matches!(second_event, HotReloadEvent::CompileFailed { .. }),
        "expected CompileFailed, got {second_event:?}"
    );

    let temporary_directory_path = reloader.temp_dir().to_path_buf();
    let stop_start = Instant::now();
    reloader.stop();
    assert!(
        stop_start.elapsed() < Duration::from_secs(2),
        "HotReloader::stop() must exit promptly"
    );
    drop(reloader);
    assert!(
        !temporary_directory_path.exists(),
        "HotReloader::drop() must clean up its temporary .so directory"
    );
}

#[test]
fn flag_aware_app_trap_under_high_flags_does_not_trigger_legacy_fallback() {
    let temporary = make_temp_dir("high_flag_trap");
    let app_directory = temporary.0.join("app");
    fs::create_dir_all(&app_directory).expect("create app dir");
    let entry = write_flag_aware_test_app(&app_directory, "flag_app");

    let reloader = HotReloader::new(HotReloaderConfig::new(entry, vec![app_directory]))
        .expect("HotReloader::new");
    let (_generation_zero, shared_library_path) =
        reloader.compile_next_generation().expect("compile .so");

    let app = CleverApp::new_dynamic(&shared_library_path, 320, 240, 1.0, false).expect("load .so");
    let platform = HeadlessPlatform::new();
    let services = ServicesBridge::new_headless(Some(platform.waker()));
    let renderer = SoftwareRenderer::default();
    let window_config = WindowConfig {
        title: String::from("FlagTrap"),
        size: SurfaceSize {
            width: 320,
            height: 240,
        },
        ..WindowConfig::default()
    };
    let options = AppHostOptions {
        base_render_mode: RenderMode::GpuScene,
        disable_memo: true,
        disable_patch: false,
        strict_render_mode_flags: false, // CLI default!
        offscreen_render: true,
        initial_title: String::from("FlagTrap"),
        ..AppHostOptions::default()
    };

    let mut host = AppHost::new(platform, &window_config, app, renderer, services, options)
        .expect("AppHost::new");
    let window_id = host.window_id();

    let boundary_bits = RENDER_FLAG_DISABLE_MEMO | RENDER_FLAG_FORCE_FULL_REBUILD;
    assert_eq!(boundary_bits, 0x500);

    // Frame 1: flag-aware app accepts high flags (0x500).
    host.request_frame();
    host.pump_headless_frame().expect("frame 1");
    assert_eq!(host.last_render_mode_bits_sent(), Some(boundary_bits));
    assert!(!host.legacy_render_mode_only());
    assert_eq!(host.trap_recoveries(), 0);

    // Frame 2: inject KEY_TRAP_WHEN_HIGH_FLAGS (0xBEEF) which traps ONLY when high flags are set.
    // Because Frame 1 already accepted high flags, the host must NOT retry with stripped base bits
    // and must NOT flip `legacy_render_mode_only = true`.
    host.platform_mut()
        .inject_key_down(window_id, 0xBEEF, KeyModifiers::empty(), false)
        .expect("inject high-flag trap key");
    host.pump_headless_frame().expect("frame 2 trap recovered");
    assert_eq!(host.trap_recoveries(), 1);
    assert!(!host.legacy_render_mode_only());
    assert!(!host.should_quit());

    // Frame 3: high flags (including re-armed FORCE_FULL_REBUILD) must still be delivered verbatim!
    host.request_frame();
    host.pump_headless_frame().expect("frame 3");
    assert_eq!(host.last_render_mode_bits_sent(), Some(boundary_bits));
    assert!(!host.legacy_render_mode_only());
    assert_eq!(host.trap_recoveries(), 1);

    host.shutdown();
}

#[cfg(unix)]
#[test]
fn hot_reloader_staging_dir_is_mode_0700_and_rejects_permission_tampering() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let temporary = make_temp_dir("staging_0700");
    let app_directory = temporary.0.join("app");
    fs::create_dir_all(&app_directory).expect("create app dir");
    let entry = write_flag_aware_test_app(&app_directory, "sec_app");

    let reloader = HotReloader::new(HotReloaderConfig::new(entry, vec![app_directory]))
        .expect("HotReloader::new");
    let metadata = fs::symlink_metadata(reloader.temp_dir()).expect("stat staging dir");
    assert!(!metadata.file_type().is_symlink());
    assert_eq!(
        metadata.mode() & 0o077,
        0,
        "staging dir must be 0700 private, got {:04o}",
        metadata.mode() & 0o777
    );

    // Weakening permissions to 0777 must cause `compile_next_generation` to refuse the directory.
    fs::set_permissions(reloader.temp_dir(), fs::Permissions::from_mode(0o777))
        .expect("weaken staging dir permissions");
    let error = reloader
        .compile_next_generation()
        .expect_err("compile_next_generation must reject non-0700 staging directory");
    assert!(
        error.to_string().contains("unsafe hot-reload staging directory"),
        "unexpected error: {error}"
    );
}

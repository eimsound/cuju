//! Popup close, window actions, and image decode commands.

use std::fs;

use cuju_abi::CleverApp;
use cuju_platform::{KeyModifiers, Platform, SurfaceSize, WindowActionKind, WindowConfig};
use cuju_testing::{HeadlessPlatform, SoftwareRenderer};

use crate::host::{AppHost, AppHostOptions};
use crate::hot_reload::{HotReloader, HotReloaderConfig};
use crate::services_bridge::ServicesBridge;
use crate::tests::flag_aware_app::write_flag_aware_test_app;
use crate::tests::support::make_temp_dir;

#[test]
fn popup_close_requested_closes_and_drops_popup_without_borrow_panic() {
    let temporary = make_temp_dir("popup_close_req");
    let app_directory = temporary.0.join("app");
    fs::create_dir_all(&app_directory).expect("create app dir");
    let entry = write_flag_aware_test_app(&app_directory, "popup_app");

    let reloader = HotReloader::new(HotReloaderConfig::new(entry, vec![app_directory]))
        .expect("HotReloader::new");
    let (_generation_zero, shared_library_path) =
        reloader.compile_next_generation().expect("compile .so");

    let app = CleverApp::new_dynamic(&shared_library_path, 320, 240, 1.0, false).expect("load .so");
    let platform = HeadlessPlatform::new();
    let services = ServicesBridge::new_headless(Some(platform.waker()));
    let renderer = SoftwareRenderer::default();
    let window_config = WindowConfig {
        title: String::from("PopupTest"),
        size: SurfaceSize {
            width: 320,
            height: 240,
        },
        ..WindowConfig::default()
    };
    let options = AppHostOptions {
        offscreen_render: true,
        ..AppHostOptions::default()
    };

    let mut host = AppHost::new(platform, &window_config, app, renderer, services, options)
        .expect("AppHost::new");
    let window_id = host.window_id();

    // Open popup 7 via KEY_EXERCISE_CMDS.
    host.platform_mut()
        .inject_key_down(window_id, 0x1111, KeyModifiers::empty(), false)
        .expect("inject exercise cmds");
    host.pump_headless_frame().expect("open popup frame");
    assert_eq!(host.open_popup_count(), 1);

    let open_ids = host.platform().open_window_ids();
    let popup_window_id = open_ids
        .into_iter()
        .find(|&id| id != window_id)
        .expect("popup window id must be tracked by platform");

    // Simulate Wayland `xdg_popup.popup_done` delivering `WindowEvent::CloseRequested`.
    host.platform_mut()
        .inject_close_requested(popup_window_id)
        .expect("inject popup CloseRequested");
    host.drain_async_and_deferred()
        .expect("drain popup close without BorrowMutError");

    assert_eq!(host.open_popup_count(), 0);
    assert_eq!(
        host.platform().open_window_ids(),
        vec![window_id],
        "popup must be closed in platform as well as removed from host"
    );
    assert!(!host.should_quit());

    host.shutdown();
}

#[test]
fn e2e_window_action_and_image_decode_valid_and_corrupt() {
    let temporary = make_temp_dir("window_action_and_img");
    let app_directory = temporary.0.join("app");
    fs::create_dir_all(&app_directory).expect("create app dir");
    let entry = write_flag_aware_test_app(&app_directory, "cmds_app");

    let reloader = HotReloader::new(HotReloaderConfig::new(entry, vec![app_directory]))
        .expect("HotReloader::new");
    let (_generation_zero, shared_library_path) =
        reloader.compile_next_generation().expect("compile .so");

    let app = CleverApp::new_dynamic(&shared_library_path, 320, 240, 1.0, false).expect("load .so");
    let platform = HeadlessPlatform::new();
    let services = ServicesBridge::new_headless(Some(platform.waker()));
    let renderer = SoftwareRenderer::default();
    let window_config = WindowConfig {
        title: String::from("CmdsTest"),
        size: SurfaceSize {
            width: 320,
            height: 240,
        },
        ..WindowConfig::default()
    };
    let options = AppHostOptions {
        offscreen_render: true,
        ..AppHostOptions::default()
    };

    let mut host = AppHost::new(platform, &window_config, app, renderer, services, options)
        .expect("AppHost::new");
    let window_id = host.window_id();

    // 1. Non-Close PlatformCmd::WindowAction (Maximize + BeginResize with edge_flags=6).
    host.platform_mut()
        .inject_key_down(window_id, 0x3333, KeyModifiers::empty(), false)
        .expect("inject window actions key");
    host.pump_headless_frame().expect("window actions frame");
    assert_eq!(
        host.headless_window_actions(),
        vec![
            (WindowActionKind::Maximize, 0),
            (WindowActionKind::BeginResize, 6),
        ]
    );
    assert!(!host.should_quit());

    // 2. PlatformCmd::RequestImageDecode: valid 2x2 PNG uploads texture (ok=true, w=2, h=2, bmp>0)
    //    AND corrupt bytes deliver ok=false.
    host.platform_mut()
        .inject_key_down(window_id, 0x4444, KeyModifiers::empty(), false)
        .expect("inject image decode key");
    host.pump_headless_frame()
        .expect("request image decode frame");

    // Next frame receives both `InputEvent::ImageDecoded` responses and updates the title.
    host.pump_headless_frame()
        .expect("receive image decoded frame");
    let title = host.last_title();
    assert!(
        title.contains("img_ok=1") && title.contains("img_err=1"),
        "expected both valid and corrupt image decode outcomes, got title: {title}"
    );
    assert!(
        title.contains("w=2 h=2"),
        "expected decoded 2x2 dimensions, got title: {title}"
    );
    assert!(
        !title.contains("bmp=0 "),
        "expected non-zero uploaded texture bitmap_id, got title: {title}"
    );

    // 3. PlatformCmd::ReleaseBitmap frees that texture, so the next image takes its id.
    let bitmap = |title: &str| {
        title
            .split("bmp=")
            .nth(1)
            .and_then(|token| token.split(' ').next())
            .map(String::from)
    };
    for key in [0x5555, 0x4444] {
        host.platform_mut()
            .inject_key_down(window_id, key, KeyModifiers::empty(), false)
            .expect("inject key");
        host.pump_headless_frame().expect("command frame");
    }
    host.pump_headless_frame().expect("receive second image");
    let second = host.last_title();
    assert!(
        second.contains("img_ok=2"),
        "expected a second image, got title: {second}"
    );
    assert_eq!(bitmap(&second), bitmap(&title));

    host.shutdown();
}

#[test]
fn host_engine_submit_effect_wire_propagates_codec_error_on_malformed_batch() {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use cuju_platform::{RenderMode, SurfaceSize, SystemAppearance, TitleBarStyle, WindowState};
    use cuju_testing::HeadlessWindow;

    use crate::{HostEngine, HostEngineConfig};

    let platform = HeadlessPlatform::new();
    let waker = platform.waker();
    let services = ServicesBridge::new_headless(Some(Arc::clone(&waker)));
    let mut engine: HostEngine<HeadlessWindow, SoftwareRenderer> = HostEngine::new(
        HostEngineConfig {
            base_render_mode: RenderMode::GpuScene,
            disable_memo: false,
            disable_patch: false,
            offscreen_render: true,
            performance_hud: false,
            initial_title: String::from("Effect Error Test"),
            surface_size: SurfaceSize {
                width: 64,
                height: 64,
            },
            scale_factor: 1.0,
            title_bar: TitleBarStyle::System,
            resizable: true,
            window_state: WindowState::Normal,
            initial_appearance: SystemAppearance::default(),
            forced_dark: None,
            log_prefix: "cuju-runner",
        },
        Some(SoftwareRenderer::default()),
        None,
        services,
        waker,
        Arc::new(Mutex::new(VecDeque::new())),
        Arc::new(Mutex::new(VecDeque::new())),
    );

    assert_eq!(engine.submit_effect_wire(&[]), Ok(0));
    assert!(
        engine.submit_effect_wire(b"MALFORMED_CJEF").is_err(),
        "malformed effect command batch must return Err(CodecError)"
    );
    engine.begin_shutdown();
}

//! Headless `AppHost`: renderer parity, PaintSink mode, event routing, and service integration.

use std::fs;

use cuju_abi::CleverApp;
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_platform::InputEvent;
use cuju_platform::{
    KeyModifiers, PaintSink, Platform, PointerButton, RenderMode, SurfaceSize, SystemAppearance,
    WindowConfig,
};
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_testing::imaging::compare_images;
use cuju_testing::imaging::read_png;
use cuju_testing::{HeadlessPlatform, PaintSinkRecorder, SoftwareRenderer};
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_vulkan::VulkanRenderer;

use crate::cli::{RunnerConfig, RunnerMode};
use crate::host::run::startup_appearance;
use crate::host::{AppHost, AppHostOptions, run_headless};
use crate::hot_reload::HotReloadEvent;
use crate::services_bridge::ServicesBridge;
use crate::tests::support::make_temp_dir;

#[test]
fn headless_software_and_vulkan_parity_and_ppm_png_dump() {
    let temporary = make_temp_dir("dump");
    let ppm_path = temporary.0.join("out.ppm");
    let png_path = temporary.0.join("out.png");

    let software_config = RunnerConfig {
        mode: RunnerMode::HeadlessSoftware,
        width: 160,
        height: 120,
        scale: 1.0,
        dark_mode: Some(true),
        frames: 1,
        dump_ppm: Some(ppm_path.clone()),
        dump_png: Some(png_path.clone()),
        ..RunnerConfig::default()
    };
    let software_result = run_headless(&software_config).expect("software headless run");
    assert_eq!(software_result.frames_rendered, 1);
    assert_eq!(software_result.trap_recoveries, 0);
    assert_eq!(software_result.last_title, "Cuju Gallery");
    assert_eq!(
        software_result.size,
        SurfaceSize {
            width: 160,
            height: 120
        }
    );
    let software_pixels = software_result
        .pixels_rgba_premultiplied
        .as_ref()
        .expect("software pixels present");
    assert_eq!(software_pixels.len(), 160 * 120 * 4);

    // Corner pixel (background clear) must differ from center pixel (rendered gallery card).
    let corner = &software_pixels[0..4];
    let center_index = (60 * 160 + 80) * 4;
    let center = &software_pixels[center_index..center_index + 4];
    assert_ne!(
        corner, center,
        "rendered gallery card must be visible over clear color"
    );
    assert_eq!(corner[3], 255);
    assert_eq!(center[3], 255);

    // Verify PPM P6 file written to disk.
    let ppm_bytes = fs::read(&ppm_path).expect("read dumped PPM");
    let expected_header = b"P6\n160 120\n255\n";
    assert!(ppm_bytes.starts_with(expected_header));
    assert_eq!(ppm_bytes.len(), expected_header.len() + 160 * 120 * 3);

    // Verify PNG file written to disk roundtrips cleanly.
    let (png_width, png_height, png_pixels) = read_png(&png_path).expect("read dumped PNG");
    assert_eq!((png_width, png_height), (160, 120));
    assert_eq!(png_pixels, *software_pixels);

    // Run identical config on VulkanRenderer::new_headless() and verify parity <= 1 channel diff.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let vulkan_config = RunnerConfig {
            mode: RunnerMode::HeadlessVulkan,
            dump_ppm: None,
            dump_png: None,
            ..software_config
        };
        let vulkan_result = run_headless(&vulkan_config).expect("vulkan headless run");
        assert_eq!(vulkan_result.frames_rendered, 1);
        assert_eq!(vulkan_result.trap_recoveries, 0);
        let vulkan_pixels = vulkan_result
            .pixels_rgba_premultiplied
            .as_ref()
            .expect("vulkan pixels present");
        assert_eq!(vulkan_pixels.len(), software_pixels.len());

        let difference = compare_images(software_pixels, vulkan_pixels, 160, 120, 1);
        assert!(
            difference.is_match(),
            "SoftwareRenderer vs VulkanRenderer::new_headless parity failed: {difference}"
        );
    }
}

#[test]
fn headless_paint_sink_mode_validates_balanced_ops_and_nodes() {
    let config = RunnerConfig {
        mode: RunnerMode::HeadlessSoftware,
        width: 320,
        height: 240,
        frames: 2,
        test_paint_sink: true,
        ..RunnerConfig::default()
    };
    let result = run_headless(&config).expect("paint-sink headless run");
    assert_eq!(result.frames_rendered, 2);
    assert_eq!(result.trap_recoveries, 0);
    assert_eq!(result.paint_sink.frame_count(), 2);
    assert!(result.paint_sink.begin_node_count() >= 1);
    assert!(result.paint_sink.total_begin_node_count() >= 2);
    assert!(
        result.paint_sink.retain_node_count() >= 1,
        "steady-state frame 2 in PaintSink mode must retain unchanged nodes"
    );
    assert!(!result.paint_sink.live_node_ids().is_empty());
    let card = result
        .paint_sink
        .find_node_by_test_id("gallery.card")
        .expect("gallery.card node recorded");
    assert!(card.begin_count >= 1);
    assert!(!card.operations.is_empty());
    assert!(result.paint_sink.describe().contains("gallery.card"));
}

pub(super) fn gallery_find_node_center(
    width: u32,
    height: u32,
    scale: f32,
    dark_mode: bool,
    test_id: &str,
) -> (f32, f32) {
    let mut app = CleverApp::new_static(width, height, scale, dark_mode).expect("new_static");
    let output = app
        .step(&[], RenderMode::PaintSink)
        .expect("probe PaintSink frame");
    let operations = output.decode_paint_ops().expect("decode probe PaintOps");
    let mut recorder = PaintSinkRecorder::default();
    recorder
        .apply_ops(&operations)
        .expect("apply probe PaintOps");
    let node = recorder
        .find_node_by_test_id(test_id)
        .unwrap_or_else(|| panic!("expected test_id `{test_id}` in:\n{}", recorder.describe()));
    (node.x + node.width * 0.5, node.y + node.height * 0.5)
}

#[test]
fn headless_app_host_routes_click_resize_appearance_and_close() {
    let platform = HeadlessPlatform::new();
    let waker = platform.waker();
    let services = ServicesBridge::new_headless(Some(waker));
    let app = CleverApp::new_static(320, 240, 1.0, false).expect("new_static");
    let renderer = SoftwareRenderer::default();
    let window_config = WindowConfig {
        title: String::from("Cuju"),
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

    // Frame 1: initial render
    host.request_frame();
    host.pump_headless_frame().expect("frame 1");
    assert_eq!(host.frames_rendered(), 1);
    assert_eq!(host.last_title(), "Cuju Gallery");
    assert_eq!(
        host.headless_window_title().as_deref(),
        Some("Cuju Gallery")
    );
    let light_clear = host.last_header().expect("header 1").clear_color_rgba8;

    // Synthetic click on real "+" button (`gallery.btn.inc`) -> updates title to clicks=1
    let (increment_x, increment_y) =
        gallery_find_node_center(320, 240, 1.0, false, "gallery.btn.inc");
    host.platform_mut()
        .inject_click(
            window_id,
            increment_x,
            increment_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("inject click");
    host.pump_headless_frame().expect("frame 2");
    assert_eq!(host.frames_rendered(), 2);
    assert_eq!(host.last_title(), "Cuju Gallery (clicks=1)");
    assert_eq!(
        host.headless_window_title().as_deref(),
        Some("Cuju Gallery (clicks=1)")
    );

    // Resize -> updates surface size
    host.platform_mut()
        .inject_resize(window_id, 400, 300, 1.0)
        .expect("inject resize");
    host.pump_headless_frame().expect("frame 3");
    assert_eq!(host.frames_rendered(), 3);
    assert_eq!(
        host.surface_size(),
        SurfaceSize {
            width: 400,
            height: 300
        }
    );

    // Appearance change -> switches clear color from light to dark
    host.platform_mut()
        .inject_appearance_change(SystemAppearance {
            dark: true,
            ..SystemAppearance::default()
        });
    host.pump_headless_frame().expect("frame 4");
    assert_eq!(host.frames_rendered(), 4);
    let dark_clear = host.last_header().expect("header 4").clear_color_rgba8;
    assert_ne!(light_clear, dark_clear);

    // CloseRequested -> Clever sets FLAG_QUIT_REQUESTED -> host marks quit cleanly
    host.platform_mut()
        .inject_close_requested(window_id)
        .expect("inject close");
    host.pump_headless_frame().expect("frame 5");
    assert!(host.should_quit());

    host.shutdown();
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn headless_vulkan_direct_app_host_smoke() {
    let platform = HeadlessPlatform::new();
    let waker = platform.waker();
    let services = ServicesBridge::new_headless(Some(waker));
    let app = CleverApp::new_static(128, 96, 1.0, false).expect("new_static");
    let renderer = VulkanRenderer::new_headless().expect("VulkanRenderer::new_headless");
    let window_config = WindowConfig {
        title: String::from("Vulkan Headless"),
        size: SurfaceSize {
            width: 128,
            height: 96,
        },
        ..WindowConfig::default()
    };
    let options = AppHostOptions {
        offscreen_render: true,
        ..AppHostOptions::default()
    };
    let mut host = AppHost::new(platform, &window_config, app, renderer, services, options)
        .expect("AppHost::new");

    host.enqueue_input(InputEvent::Tick {
        timestamp_milliseconds: 1,
    });
    host.pump_headless_frame().expect("vk frame 1");
    assert_eq!(host.frames_rendered(), 1);
    let (size, pixels) = host.last_pixels().expect("vulkan offscreen pixels");
    assert_eq!(
        size,
        SurfaceSize {
            width: 128,
            height: 96
        }
    );
    assert_eq!(pixels.len(), 128 * 96 * 4);
    host.shutdown();
}

#[test]
fn app_host_error_overlay_perf_hud_effects_and_services_integration() {
    let (width, height) = (360u32, 240u32);
    let platform = HeadlessPlatform::new();
    let waker = platform.waker();
    let services = ServicesBridge::new_headless(Some(waker));
    let app = CleverApp::new_static(width, height, 1.0, false).expect("new_static");
    let renderer = SoftwareRenderer::default();
    let window_config = WindowConfig {
        title: String::from("Cuju Gallery"),
        size: SurfaceSize { width, height },
        ..WindowConfig::default()
    };
    let options = AppHostOptions {
        offscreen_render: true,
        ..AppHostOptions::default()
    };

    let mut host = AppHost::new(platform, &window_config, app, renderer, services, options)
        .expect("AppHost::new");
    let window_id = host.window_id();

    // Frame 1: clean baseline render
    host.request_frame();
    host.pump_headless_frame().expect("baseline frame");
    assert_eq!(host.frames_rendered(), 1);
    assert!(!host.error_overlay().is_active());
    assert!(!host.perf_hud().is_enabled());
    assert_eq!(host.perf_hud().frame_count, 1);
    let (_, baseline_pixels) = host.last_pixels().expect("baseline pixels");

    assert_perf_hud_toggles_on_and_off(&mut host, window_id, &baseline_pixels);
    assert_error_overlay_draws_and_clears(&mut host, &baseline_pixels);
    assert_effect_batch_roundtrip(&mut host, window_id);
    assert_embedded_assets_load_through_services(&mut host);

    host.shutdown();
}

fn assert_perf_hud_toggles_on_and_off(
    host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    window_id: u64,
    baseline_pixels: &[u8],
) {
    use cuju_platform::{SHORTCUT_PRIMARY, SHORTCUT_SHIFT, ShortcutPlatformKind};

    // 1. Toggle Perf HUD via F12 KeyDown -> visibly changes framebuffer, then toggle back off.
    host.platform_mut()
        .inject_key_down(
            window_id,
            crate::overlay::KEY_CODE_F12,
            KeyModifiers::empty(),
            false,
        )
        .expect("inject F12");
    host.pump_headless_frame().expect("perf hud frame");
    assert!(host.perf_hud().is_enabled());
    assert_eq!(host.perf_hud().frame_count, 2);
    let (_, hud_pixels) = host.last_pixels().expect("hud pixels");
    assert_ne!(
        baseline_pixels, &*hud_pixels,
        "F12 Perf HUD toggle must compose HUD onto rendered pixels"
    );

    // Toggle off via Primary+Shift+P on macOS platform setting.
    host.with_services_mut(|services| {
        services.set_shortcut_platform(ShortcutPlatformKind::MacOS);
        assert_eq!(
            services.normalize_shortcut(SHORTCUT_PRIMARY | SHORTCUT_SHIFT),
            KeyModifiers::META | KeyModifiers::SHIFT
        );
        assert!(services.matches_shortcut(
            crate::overlay::KEY_CODE_P,
            SHORTCUT_PRIMARY | SHORTCUT_SHIFT,
            crate::overlay::KEY_CODE_P,
            KeyModifiers::META | KeyModifiers::SHIFT
        ));
    });
    host.platform_mut()
        .inject_key_down(
            window_id,
            crate::overlay::KEY_CODE_P,
            KeyModifiers::META | KeyModifiers::SHIFT,
            false,
        )
        .expect("inject Cmd+Shift+P");
    host.pump_headless_frame().expect("hud off frame");
    assert!(!host.perf_hud().is_enabled());
    let (_, restored_pixels) = host.last_pixels().expect("restored pixels");
    assert_eq!(
        baseline_pixels, &*restored_pixels,
        "disabling Perf HUD must restore exact baseline pixels"
    );
}

fn assert_error_overlay_draws_and_clears(
    host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    baseline_pixels: &[u8],
) {
    // 2. CompileFailed activates Error Overlay and visibly renders it over last good scene;
    //    clearing restores exact baseline pixels.
    host.on_hot_reload_event(HotReloadEvent::CompileFailed {
        generation: 1,
        error: String::from("syntax error near `fun main`"),
    });
    assert!(host.error_overlay().is_active());
    let (_, overlay_pixels) = host.last_pixels().expect("overlay pixels");
    assert_ne!(
        baseline_pixels, &*overlay_pixels,
        "CompileFailed must immediately redraw with visible Error Overlay"
    );

    host.clear_error_overlay();
    host.pump_headless_frame().expect("after clear overlay");
    assert!(!host.error_overlay().is_active());
    let (_, cleared_pixels) = host.last_pixels().expect("cleared pixels");
    assert_eq!(baseline_pixels, &*cleared_pixels);
}

fn assert_effect_batch_roundtrip(
    host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    window_id: u64,
) {
    use cuju_platform::{
        EffectCmd, EffectEvent, decode_effect_event_batch, encode_effect_batch, split_dropped_paths,
    };

    // 3. Effect batch wire roundtrip: Delay, CancelTask, StorageSet/Get, OpenWindow/CloseWindow, FilesDropped.
    let command_wire = encode_effect_batch(&[
        EffectCmd::Delay {
            task_id: 10,
            delay_milliseconds: 50,
        },
        EffectCmd::Delay {
            task_id: 11,
            delay_milliseconds: 50,
        },
        EffectCmd::CancelTask {
            task_id: 0,
            target_task_id: 11,
        },
        EffectCmd::StorageSet {
            task_id: 12,
            key: String::from("theme"),
            value: b"dark".to_vec(),
        },
        EffectCmd::StorageGet {
            task_id: 13,
            key: String::from("theme"),
        },
        EffectCmd::OpenWindow {
            task_id: 14,
            window_id: 200,
            parent_window_id: window_id,
            width_pixels: 420,
            height_pixels: 280,
            modal: true,
            title: String::from("Preferences"),
        },
    ]);
    let submitted = host
        .submit_effect_batch_wire(&command_wire)
        .expect("submit effect wire");
    assert_eq!(submitted, 6);
    assert_eq!(host.open_child_windows().len(), 1);
    assert!(host.has_modal_child(window_id));

    // Advance mock timer by 60ms so task 10 fires while cancelled task 11 does not.
    host.with_services_mut(|services| {
        assert_eq!(
            services.kv_get("theme").expect("kv_get"),
            Some(b"dark".to_vec())
        );
        let mock = services.mock_effects_mut().expect("headless mock effects");
        mock.advance_time_ms(60);
    });
    host.inject_files_dropped(&["/tmp/a.txt", "/tmp/b.png"]);
    host.submit_effect_cmd(EffectCmd::CloseWindow {
        task_id: 15,
        window_id: 200,
    });
    assert!(host.open_child_windows().is_empty());
    assert!(!host.has_modal_child(window_id));

    let event_wire = host.drain_effect_events_wire();
    let events = decode_effect_event_batch(&event_wire).expect("decode effect events wire");
    assert!(events.contains(&EffectEvent::TimerFired { task_id: 10 }));
    assert!(
        !events.contains(&EffectEvent::TimerFired { task_id: 11 }),
        "cancelled task 11 must never emit TimerFired"
    );
    assert!(events.contains(&EffectEvent::StorageValue {
        task_id: 13,
        found: true,
        key: String::from("theme"),
        value: b"dark".to_vec(),
    }));
    let dropped = events
        .iter()
        .find_map(|event| match event {
            EffectEvent::FilesDropped { paths, .. } => Some(split_dropped_paths(paths)),
            _ => None,
        })
        .expect("FilesDropped event present");
    assert_eq!(dropped, vec!["/tmp/a.txt", "/tmp/b.png"]);
}

fn assert_embedded_assets_load_through_services(
    host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
) {
    use cuju_platform::AssetSource;
    use cuju_services::{AssetManager, EmbeddedAssetSource};

    // 4. AssetManager with EmbeddedAssetSource wired through ServicesBridge.
    host.with_services_mut(|services| {
        let mut pack = EmbeddedAssetSource::new();
        pack.insert("icons/logo.svg", b"<svg/>".to_vec())
            .expect("insert embedded asset");
        let boxed: Box<dyn AssetSource + Send + Sync> = Box::new(pack);
        services.set_asset_manager(AssetManager::new(boxed, 1024));

        let first = services.load_asset("icons/logo.svg").expect("load asset 1");
        let second = services.load_asset("icons/logo.svg").expect("load asset 2");
        assert_eq!(&*first, b"<svg/>");
        assert_eq!(&*second, b"<svg/>");
        assert_eq!(services.assets().stats().misses, 1);
        assert_eq!(services.assets().stats().hits, 1);
        assert!(services.load_asset("../etc/passwd").is_err());
    });
}

#[test]
fn a_forced_theme_wins_and_is_told_even_if_no_desktop_answers() {
    let desktop = SystemAppearance {
        reduced_motion: true,
        ..SystemAppearance::default()
    };
    let dark = |appearance| SystemAppearance {
        dark: true,
        ..appearance
    };
    assert_eq!(startup_appearance(None, Some(desktop)), desktop);
    assert_eq!(startup_appearance(Some(true), Some(desktop)), dark(desktop));
    assert_eq!(
        startup_appearance(Some(true), None),
        dark(SystemAppearance::default())
    );
}

#[test]
fn services_bridge_with_storage_directory_persists_kv_entries_to_disk() {
    use std::time::{Duration, Instant};

    use cuju_platform::{EffectCmd, EffectEvent};

    assert!(RunnerConfig::default().storage_directory.is_none());

    let temporary_directory = make_temp_dir("kv_storage");
    let storage_root = temporary_directory.0.clone();
    let application_id = "org.cuju.StoragePersistenceTest";

    let platform = HeadlessPlatform::new();
    let mut first_bridge = ServicesBridge::new_native_with_storage(
        application_id,
        "Storage Test",
        Some(storage_root.as_path()),
        platform.waker(),
    );
    first_bridge.submit_effect(EffectCmd::StorageSet {
        task_id: 42,
        key: String::from("theme"),
        value: b"dark-persisted".to_vec(),
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut write_completed = false;
    while Instant::now() < deadline {
        let events = first_bridge.poll_effect_events();
        if events
            .iter()
            .any(|event| matches!(event, EffectEvent::TaskOk { task_id: 42 }))
        {
            write_completed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        write_completed,
        "StorageSet effect must complete with TaskOk"
    );
    assert_eq!(
        first_bridge.kv_get("theme").expect("kv_get after write"),
        Some(b"dark-persisted".to_vec())
    );
    first_bridge.shutdown();
    drop(first_bridge);

    let expected_kv_file = storage_root.join(application_id).join("kv.bin");
    assert!(
        expected_kv_file.is_file(),
        "expected persistent KV store at {}",
        expected_kv_file.display()
    );

    let second_platform = HeadlessPlatform::new();
    let mut second_bridge = ServicesBridge::new_native_with_storage(
        application_id,
        "Storage Test",
        Some(storage_root.as_path()),
        second_platform.waker(),
    );
    assert_eq!(
        second_bridge
            .kv_get("theme")
            .expect("kv_get from reopened store"),
        Some(b"dark-persisted".to_vec())
    );
    second_bridge.shutdown();
}

//! Slow E2E: hot reload of the compiled gallery preserves state.

use std::fs;
use std::path::PathBuf;

use cuju_abi::CleverApp;
use cuju_platform::{KeyModifiers, Platform, PointerButton, RenderMode, SurfaceSize, WindowConfig};
use cuju_testing::{HeadlessPlatform, SoftwareRenderer};

use crate::host::{AppHost, AppHostOptions};
use crate::hot_reload::{HotReloader, HotReloaderConfig};
use crate::services_bridge::ServicesBridge;
use crate::tests::support::make_temp_dir;

#[test]
#[ignore = "slow E2E: compiles full gallery .so twice; run with -- --ignored for milestone gate"]
fn full_gallery_hot_reload_e2e_preserves_state() {
    let temporary = make_temp_dir("full_gallery_hot_reload");
    let manifest_directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let gallery_source_directory = manifest_directory.join("../../examples/gallery/src");
    let repository_root = manifest_directory
        .join("../..")
        .canonicalize()
        .expect("canonicalize cuju repo root");

    let work_directory = temporary.0.join("gallery_copy");
    let work_source_directory = work_directory.join("src");
    fs::create_dir_all(&work_source_directory).expect("create gallery_copy/src");
    let toml = format!(
        "[package]\nname = \"cuju.gallery\"\n\n[deps]\ncuju = {{ path = \"{}\" }}\n",
        repository_root.display()
    );
    fs::write(work_directory.join("clever.toml"), toml).expect("write clever.toml");
    for entry in fs::read_dir(&gallery_source_directory).expect("read gallery src dir") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|extension| extension.to_str()) == Some("clvr") {
            let destination = work_source_directory.join(path.file_name().expect("file name"));
            fs::copy(&path, &destination).expect("copy gallery clvr");
        }
    }

    let entry_clever_path = work_source_directory.join("main.clvr");
    let reloader = HotReloader::new(HotReloaderConfig::new(
        entry_clever_path.clone(),
        vec![work_directory.clone()],
    ))
    .expect("HotReloader::new");
    let (_generation_zero, version_one_library) =
        reloader.compile_next_generation().expect("compile v1 .so");

    let (width, height) = (640u32, 480u32);
    let app = CleverApp::new_dynamic(&version_one_library, width, height, 1.0, false)
        .expect("load v1 .so");
    let platform = HeadlessPlatform::new();
    let services = ServicesBridge::new_headless(Some(platform.waker()));
    let renderer = SoftwareRenderer::default();
    let window_config = WindowConfig {
        title: String::from("Cuju Gallery"),
        size: SurfaceSize { width, height },
        ..WindowConfig::default()
    };
    let options = AppHostOptions {
        base_render_mode: RenderMode::PaintSink,
        strict_render_mode_flags: true,
        offscreen_render: false,
        initial_title: String::from("Cuju Gallery"),
        ..AppHostOptions::default()
    };
    let mut host = AppHost::new(platform, &window_config, app, renderer, services, options)
        .expect("AppHost::new");
    let window_id = host.window_id();

    let node_center =
        |host: &AppHost<HeadlessPlatform, SoftwareRenderer>, test_id: &str| -> (f32, f32) {
            let snapshot = host.paint_sink_snapshot();
            let node = snapshot
                .find_node_by_test_id(test_id)
                .unwrap_or_else(|| panic!("missing `{test_id}` in:\n{}", snapshot.describe()));
            (node.x + node.width * 0.5, node.y + node.height * 0.5)
        };

    // Frame 1 (Overview) + click "+" twice -> clicks=2
    host.request_frame();
    host.pump_headless_frame().expect("v1 frame 1");
    let (increment_x, increment_y) = node_center(&host, "gallery.btn.inc");
    let (controls_x, controls_y) = node_center(&host, "gallery.nav.controls");
    let (overview_x, overview_y) = node_center(&host, "gallery.nav.overview");

    host.platform_mut()
        .inject_click(
            window_id,
            increment_x,
            increment_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("click + #1");
    host.pump_headless_frame().expect("v1 click 1");
    host.platform_mut()
        .inject_click(
            window_id,
            increment_x,
            increment_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("click + #2");
    host.pump_headless_frame().expect("v1 click 2");
    assert_eq!(host.last_title(), "Cuju Gallery (clicks=2)");

    // Switch to Page 1 (Controls) so we verify activePage also survives hot-reload
    host.platform_mut()
        .inject_click(
            window_id,
            controls_x,
            controls_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("switch to controls");
    host.pump_headless_frame().expect("v1 controls page");
    assert!(
        host.paint_sink_snapshot()
            .find_node_by_test_id("gallery.ctrl.toggle")
            .is_some()
    );

    // Patch source to v2, recompile .so, and hot-reload via AppHost
    let version_one_source = fs::read_to_string(&entry_clever_path).expect("read v1 main.clvr");
    let version_two_source = version_one_source
        .replace("\"Cuju Gallery\"", "\"Cuju Gallery v2\"")
        .replace(
            "\"Cuju Gallery (clicks=$clickCount)\"",
            "\"Cuju Gallery v2 (clicks=$clickCount)\"",
        );
    assert_ne!(version_one_source, version_two_source);
    fs::write(&entry_clever_path, version_two_source).expect("write v2 main.clvr");
    let (_generation_one, version_two_library) =
        reloader.compile_next_generation().expect("compile v2 .so");

    host.reload_dynamic(&version_two_library)
        .expect("reload_dynamic v2");
    host.pump_headless_frame().expect("v2 boundary frame");
    assert_eq!(host.trap_recoveries(), 0);
    // Active page (Controls) survived hot-reload!
    assert!(
        host.paint_sink_snapshot()
            .find_node_by_test_id("gallery.ctrl.toggle")
            .is_some(),
        "activePage=Controls must survive hot-reload"
    );

    // Switch back to Overview and click "+" -> preserved clickCount increments 2 -> 3 with v2 title!
    host.platform_mut()
        .inject_click(
            window_id,
            overview_x,
            overview_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("switch back to overview");
    host.pump_headless_frame().expect("v2 overview frame");
    let (second_increment_x, second_increment_y) = node_center(&host, "gallery.btn.inc");
    host.platform_mut()
        .inject_click(
            window_id,
            second_increment_x,
            second_increment_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("v2 click +");
    host.pump_headless_frame().expect("v2 click 3 frame");
    assert_eq!(host.last_title(), "Cuju Gallery v2 (clicks=3)");

    host.shutdown();
}

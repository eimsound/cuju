//! Full gallery rendering: software/Vulkan parity and glyph crispness.

use cuju_abi::CleverApp;
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_platform::{InputEvent, KeyModifiers, PaintSink, PointerButton, RenderMode};
use cuju_platform::{Platform, Renderer, SurfaceSize, WindowConfig};
use cuju_testing::HeadlessPlatform;
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_testing::imaging::compare_images;
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_testing::{PaintSinkRecorder, SoftwareRenderer};
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_vulkan::VulkanRenderer;

use crate::host::{AppHost, AppHostOptions};
use crate::services_bridge::ServicesBridge;
#[cfg(any(target_os = "linux", target_os = "android"))]
use crate::tests::headless_host::gallery_find_node_center;

pub(super) fn make_gallery_host<R: Renderer + 'static>(
    width: u32,
    height: u32,
    dark_mode: bool,
    renderer: R,
    options: AppHostOptions,
) -> AppHost<HeadlessPlatform, R> {
    let platform = HeadlessPlatform::new();
    let waker = platform.waker();
    let services = ServicesBridge::new_headless(Some(waker));
    let app = CleverApp::new_static(width, height, 1.0, dark_mode).expect("new_static");
    let window_config = WindowConfig {
        title: String::from("Cuju Gallery"),
        size: SurfaceSize { width, height },
        ..WindowConfig::default()
    };
    AppHost::new(platform, &window_config, app, renderer, services, options).expect("AppHost::new")
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn full_gallery_software_vs_vulkan_parity() {
    let (width, height) = (640u32, 480u32);
    let options = AppHostOptions {
        offscreen_render: true,
        strict_render_mode_flags: true,
        ..AppHostOptions::default()
    };

    let mut software_host = make_gallery_host(
        width,
        height,
        false,
        SoftwareRenderer::default(),
        options.clone(),
    );
    let mut vulkan_host = make_gallery_host(
        width,
        height,
        false,
        VulkanRenderer::new_headless().expect("VulkanRenderer::new_headless"),
        options,
    );
    let software_window_id = software_host.window_id();
    let vulkan_window_id = vulkan_host.window_id();

    // 1. Page 0 (Overview): compare SoftwareRenderer vs VulkanRenderer (llvmpipe)
    software_host.request_frame();
    vulkan_host.request_frame();
    software_host.pump_headless_frame().expect("sw page 0");
    vulkan_host.pump_headless_frame().expect("vk page 0");
    assert_eq!(software_host.trap_recoveries(), 0);
    assert_eq!(vulkan_host.trap_recoveries(), 0);

    let (_, software_page_zero) = software_host.last_pixels().expect("sw page 0 pixels");
    let (_, vulkan_page_zero) = vulkan_host.last_pixels().expect("vk page 0 pixels");
    let page_zero_difference =
        compare_images(&software_page_zero, &vulkan_page_zero, width, height, 1);
    assert!(
        page_zero_difference.is_match(),
        "Full Gallery Page 0 Software vs Vulkan parity failed: {page_zero_difference}"
    );
    // Corner (0,0) clear color must differ from center (width/2, height/2) gallery.card surface.
    let corner = &software_page_zero[0..4];
    let center_index = (((height / 2) * width + (width / 2)) * 4) as usize;
    let center = &software_page_zero[center_index..center_index + 4];
    assert_ne!(
        corner, center,
        "Page 0 card must differ from window clear color"
    );

    // 2. Page 3 (Vector & SVG with real triangulated/stroked PathFill primitives)
    let (vector_x, vector_y) =
        gallery_find_node_center(width, height, 1.0, false, "gallery.nav.vector");
    software_host
        .platform_mut()
        .inject_click(
            software_window_id,
            vector_x,
            vector_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("sw click vector nav");
    vulkan_host
        .platform_mut()
        .inject_click(
            vulkan_window_id,
            vector_x,
            vector_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("vk click vector nav");
    software_host.pump_headless_frame().expect("sw page 3");
    vulkan_host.pump_headless_frame().expect("vk page 3");

    let software_header_three = software_host.last_header().expect("sw page 3 header");
    let vulkan_header_three = vulkan_host.last_header().expect("vk page 3 header");
    assert!(
        software_header_three.path_fill_count >= 3 && vulkan_header_three.path_fill_count >= 3,
        "Page 3 must emit >= 3 SVG PathFill primitives (sw={}, vk={})",
        software_header_three.path_fill_count,
        vulkan_header_three.path_fill_count
    );

    let (_, software_page_three) = software_host.last_pixels().expect("sw page 3 pixels");
    let (_, vulkan_page_three) = vulkan_host.last_pixels().expect("vk page 3 pixels");
    let page_three_difference =
        compare_images(&software_page_three, &vulkan_page_three, width, height, 1);
    assert!(
        page_three_difference.is_match(),
        "Full Gallery Page 3 (SVG PathFill) Software vs Vulkan parity failed: {page_three_difference}"
    );

    software_host.shutdown();
    vulkan_host.shutdown();
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn gallery_text_renders_crisp_glyph_pixels_on_software_and_vulkan_with_parity() {
    let (width, height) = (640u32, 480u32);
    let options = AppHostOptions {
        offscreen_render: true,
        strict_render_mode_flags: true,
        initial_title: String::from("Cuju Gallery"),
        ..AppHostOptions::default()
    };

    // Confirm headless ServicesBridge prefers pure-CPU LinuxTextSystem (Fontconfig + HarfRust + Skrifa + Zeno).
    let probe_platform = HeadlessPlatform::new();
    let probe_services = ServicesBridge::new_headless(Some(probe_platform.waker()));
    assert!(
        probe_services.uses_linux_text_system(),
        "ServicesBridge::new_headless must prefer LinuxTextSystem on Linux"
    );

    // 1. Render Gallery on SoftwareRenderer and VulkanRenderer::new_headless()
    let mut software_host = make_gallery_host(
        width,
        height,
        false,
        SoftwareRenderer::default(),
        options.clone(),
    );
    let mut vulkan_host = make_gallery_host(
        width,
        height,
        false,
        VulkanRenderer::new_headless().expect("VulkanRenderer::new_headless"),
        options,
    );

    software_host
        .step_direct(16, RenderMode::GpuScene)
        .expect("sw step 1");
    vulkan_host
        .step_direct(16, RenderMode::GpuScene)
        .expect("vk step 1");

    let (_, software_pixels) = software_host.last_pixels().expect("sw pixels");
    let (_, vulkan_pixels) = vulkan_host.last_pixels().expect("vk pixels");

    // Verify SoftwareRenderer vs VulkanRenderer::new_headless parity <= 1 channel diff with real glyphs!
    let difference = compare_images(&software_pixels, &vulkan_pixels, width, height, 1);
    assert!(
        difference.is_match(),
        "Gallery text Software vs Vulkan parity failed: {difference}"
    );

    // Inspect PaintSink bounds for a real text-bearing button (`gallery.btn.inc`) and verify
    // non-uniform glyph ink pixels are rendered inside its interior on BOTH backends!
    let mut paint_sink_probe =
        CleverApp::new_static(width, height, 1.0, false).expect("probe static");
    let probe_output = paint_sink_probe
        .step(&[], RenderMode::PaintSink)
        .expect("probe PaintSink");
    let probe_operations = probe_output.decode_paint_ops().expect("decode probe ops");
    let mut recorder = PaintSinkRecorder::default();
    recorder
        .apply_ops(&probe_operations)
        .expect("apply probe ops");

    // Check several text-bearing nodes: buttons and card region containing title/labels.
    for test_id in ["gallery.btn.inc", "gallery.nav.overview", "gallery.card"] {
        let node = recorder
            .find_node_by_test_id(test_id)
            .unwrap_or_else(|| panic!("expected node `{test_id}`"));
        let left = (node.x.max(0.0) as u32 + 2).min(width.saturating_sub(1));
        let top = (node.y.max(0.0) as u32 + 2).min(height.saturating_sub(1));
        let right = ((node.x + node.width).ceil() as u32)
            .saturating_sub(2)
            .min(width);
        let bottom = ((node.y + node.height).ceil() as u32)
            .saturating_sub(2)
            .min(height);
        assert!(
            right > left && bottom > top,
            "valid interior box for {test_id}"
        );

        let count_distinct = |buffer: &[u8]| -> usize {
            let mut colors = std::collections::HashSet::new();
            for y in top..bottom {
                for x in left..right {
                    let offset = ((y * width + x) * 4) as usize;
                    colors.insert([
                        buffer[offset],
                        buffer[offset + 1],
                        buffer[offset + 2],
                        buffer[offset + 3],
                    ]);
                }
            }
            colors.len()
        };

        let software_colors = count_distinct(&software_pixels);
        let vulkan_colors = count_distinct(&vulkan_pixels);
        assert!(
            software_colors >= 3,
            "SoftwareRenderer interior of `{test_id}` must contain anti-aliased glyph pixels (>= 3 colors), got {software_colors}"
        );
        assert!(
            vulkan_colors >= 3,
            "VulkanRenderer interior of `{test_id}` must contain anti-aliased glyph pixels (>= 3 colors), got {vulkan_colors}"
        );
    }

    // 2. Verify stepFast == stepNaive exact 0-tolerance pixel parity with live glyph rendering!
    let fast_options = AppHostOptions {
        offscreen_render: true,
        strict_render_mode_flags: true,
        disable_memo: false,
        disable_patch: false,
        initial_title: String::from("Cuju Gallery"),
        ..AppHostOptions::default()
    };
    let naive_options = AppHostOptions {
        offscreen_render: true,
        strict_render_mode_flags: true,
        disable_memo: true,
        disable_patch: true,
        initial_title: String::from("Cuju Gallery"),
        ..AppHostOptions::default()
    };
    let mut fast = make_gallery_host(
        width,
        height,
        false,
        SoftwareRenderer::default(),
        fast_options,
    );
    let mut naive = make_gallery_host(
        width,
        height,
        false,
        SoftwareRenderer::default(),
        naive_options,
    );

    let (increment_x, increment_y) =
        gallery_find_node_center(width, height, 1.0, false, "gallery.btn.inc");
    fast.step_direct(16, RenderMode::GpuScene).expect("fast f1");
    naive
        .step_direct(16, RenderMode::GpuScene)
        .expect("naive f1");
    let (_, fast_frame_one) = fast.last_pixels().expect("fast f1 px");
    let (_, naive_frame_one) = naive.last_pixels().expect("naive f1 px");
    let frame_one_difference = compare_images(&fast_frame_one, &naive_frame_one, width, height, 0);
    assert!(
        frame_one_difference.is_match(),
        "text stepFast == stepNaive f1 failed: {frame_one_difference}"
    );

    // Hover triggers PatchAppearance (`scenePatchMonoSpriteColor`) on button text!
    let hover = InputEvent::PointerMove {
        x: increment_x,
        y: increment_y,
        modifiers: 0,
    };
    fast.enqueue_input(hover.clone());
    naive.enqueue_input(hover);
    fast.step_direct(32, RenderMode::GpuScene).expect("fast f2");
    naive
        .step_direct(32, RenderMode::GpuScene)
        .expect("naive f2");
    let (_, fast_frame_two) = fast.last_pixels().expect("fast f2 px");
    let (_, naive_frame_two) = naive.last_pixels().expect("naive f2 px");
    let frame_two_difference = compare_images(&fast_frame_two, &naive_frame_two, width, height, 0);
    assert!(
        frame_two_difference.is_match(),
        "text stepFast == stepNaive hover patch failed: {frame_two_difference}"
    );

    software_host.shutdown();
    vulkan_host.shutdown();
    fast.shutdown();
    naive.shutdown();
}

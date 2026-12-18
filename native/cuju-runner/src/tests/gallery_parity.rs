//! Full gallery: retained fast path versus naive rebuild parity.

use cuju_abi::CleverApp;
use cuju_platform::{
    A11yDiffOp, InputEvent, KeyModifiers, PaintOp, PointerButton, RenderMode, SystemAppearance,
};
use cuju_testing::imaging::compare_images;
use cuju_testing::{HeadlessPlatform, SoftwareRenderer};

use crate::host::{AppHost, AppHostOptions, RENDER_FLAG_DISABLE_MEMO, RENDER_FLAG_DISABLE_PATCH};
use crate::tests::gallery_render::make_gallery_host;
use crate::tests::headless_host::gallery_find_node_center;

const PARITY_SIZE: (u32, u32) = (640, 480);

#[test]
fn full_gallery_step_fast_equals_step_naive_pixel_parity() {
    let (width, height) = PARITY_SIZE;
    let fast_options = AppHostOptions {
        base_render_mode: RenderMode::GpuScene,
        disable_memo: false,
        disable_patch: false,
        strict_render_mode_flags: true,
        offscreen_render: true,
        initial_title: String::from("Cuju Gallery"),
        ..AppHostOptions::default()
    };
    let naive_options = AppHostOptions {
        base_render_mode: RenderMode::GpuScene,
        disable_memo: true,
        disable_patch: true,
        strict_render_mode_flags: true,
        offscreen_render: true,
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
    let (vector_x, vector_y) =
        gallery_find_node_center(width, height, 1.0, false, "gallery.nav.vector");

    assert_lockstep_frames_stay_pixel_identical(
        &mut fast,
        &mut naive,
        (increment_x, increment_y),
        (vector_x, vector_y),
    );

    fast.shutdown();
    naive.shutdown();

    let hover_events = [InputEvent::PointerMove {
        x: increment_x,
        y: increment_y,
        modifiers: 0,
    }];
    let click_events = [
        InputEvent::PointerMove {
            x: increment_x,
            y: increment_y,
            modifiers: 0,
        },
        InputEvent::PointerDown {
            x: increment_x,
            y: increment_y,
            button: 1,
            click_count: 1,
            modifiers: 0,
        },
        InputEvent::PointerUp {
            x: increment_x,
            y: increment_y,
            button: 1,
            modifiers: 0,
        },
    ];
    assert_memo_and_patch_stats_differ(width, height, &hover_events, &click_events);
    assert_paint_sink_retains_only_on_fast_path(width, height, increment_x, increment_y);
    assert_memo_info_node_is_always_retained(width, height, &hover_events, &click_events);
}

fn assert_lockstep_frames_stay_pixel_identical(
    fast: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    naive: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    (increment_x, increment_y): (f32, f32),
    (vector_x, vector_y): (f32, f32),
) {
    let fast_window_id = fast.window_id();
    let naive_window_id = naive.window_id();

    // Frame 1: Initial build
    fast.request_frame();
    naive.request_frame();
    fast.pump_headless_frame().expect("fast frame 1");
    naive.pump_headless_frame().expect("naive frame 1");
    assert_exact_parity("frame1_init", fast, naive);

    // Frame 2: Hover over "+" button (exercises PatchAppearance on fast vs rebuild on naive)
    fast.platform_mut()
        .inject_pointer_move(
            fast_window_id,
            increment_x,
            increment_y,
            KeyModifiers::empty(),
        )
        .expect("fast hover");
    naive
        .platform_mut()
        .inject_pointer_move(
            naive_window_id,
            increment_x,
            increment_y,
            KeyModifiers::empty(),
        )
        .expect("naive hover");
    fast.pump_headless_frame().expect("fast frame 2 hover");
    naive.pump_headless_frame().expect("naive frame 2 hover");
    assert_exact_parity("frame2_hover", fast, naive);

    // Frame 3: Click "+" button
    fast.platform_mut()
        .inject_click(
            fast_window_id,
            increment_x,
            increment_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("fast click +");
    naive
        .platform_mut()
        .inject_click(
            naive_window_id,
            increment_x,
            increment_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("naive click +");
    fast.pump_headless_frame().expect("fast frame 3 click");
    naive.pump_headless_frame().expect("naive frame 3 click");
    assert_eq!(fast.last_title(), "Cuju Gallery (clicks=1)");
    assert_eq!(naive.last_title(), "Cuju Gallery (clicks=1)");
    assert_exact_parity("frame3_click", fast, naive);

    // Frame 4: Idle frame (exercises ReuseMemo on fast vs full rebuild on naive)
    fast.request_frame();
    naive.request_frame();
    fast.pump_headless_frame().expect("fast frame 4 idle");
    naive.pump_headless_frame().expect("naive frame 4 idle");
    assert_exact_parity("frame4_idle", fast, naive);

    // Frame 5: Theme switch (Appearance -> dark mode)
    let dark_appearance = SystemAppearance {
        dark: true,
        ..SystemAppearance::default()
    };
    fast.platform_mut()
        .inject_appearance_change(dark_appearance);
    naive
        .platform_mut()
        .inject_appearance_change(dark_appearance);
    fast.pump_headless_frame().expect("fast frame 5 dark");
    naive.pump_headless_frame().expect("naive frame 5 dark");
    assert_exact_parity("frame5_theme_dark", fast, naive);

    // Frame 6: Page switch to Vector/SVG page
    fast.platform_mut()
        .inject_click(
            fast_window_id,
            vector_x,
            vector_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("fast click vector");
    naive
        .platform_mut()
        .inject_click(
            naive_window_id,
            vector_x,
            vector_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("naive click vector");
    fast.pump_headless_frame().expect("fast frame 6 vector");
    naive.pump_headless_frame().expect("naive frame 6 vector");
    assert_exact_parity("frame6_page_vector", fast, naive);
}

fn assert_memo_and_patch_stats_differ(
    width: u32,
    height: u32,
    hover_events: &[InputEvent],
    click_events: &[InputEvent],
) {
    // Companion check A (GPU mode A11y stats): verify `fast` genuinely triggers BOTH
    // `PatchAppearance` (P > 0) and `ReuseMemo` (M > 0) on hover, and M > 0 on click & idle,
    // while `naive` (0x100|0x200) strictly reports M:0 P:0 on every frame.
    let fast_gpu_bits = RenderMode::GpuScene as u32;
    let naive_gpu_bits =
        (RenderMode::GpuScene as u32) | RENDER_FLAG_DISABLE_MEMO | RENDER_FLAG_DISABLE_PATCH;
    let mut fast_gpu = CleverApp::new_static(width, height, 1.0, false).expect("fast gpu app");
    let mut naive_gpu = CleverApp::new_static(width, height, 1.0, false).expect("naive gpu app");
    let mut fast_statistics = (0u32, 0u32, 0u32);
    let mut naive_statistics = (0u32, 0u32, 0u32);

    let hover_bytes = cuju_platform::encode_input_events(hover_events);
    let click_bytes = cuju_platform::encode_input_events(click_events);

    // Frame 1: initial boundary build
    update_stats(
        &mut fast_statistics,
        &fast_gpu.step_raw(&[], fast_gpu_bits).expect("fast gpu f1"),
    );
    update_stats(
        &mut naive_statistics,
        &naive_gpu
            .step_raw(&[], naive_gpu_bits)
            .expect("naive gpu f1"),
    );

    // Frame 2: hover over `gallery.btn.inc` (computes M > 0, P > 0 on fast; M:0 P:0 on naive)
    update_stats(
        &mut fast_statistics,
        &fast_gpu
            .step_raw(&hover_bytes, fast_gpu_bits)
            .expect("fast gpu f2 hover"),
    );
    update_stats(
        &mut naive_statistics,
        &naive_gpu
            .step_raw(&hover_bytes, naive_gpu_bits)
            .expect("naive gpu f2 hover"),
    );

    // Frame 3: click "+" (badge reports Frame 2 hover stats!)
    update_stats(
        &mut fast_statistics,
        &fast_gpu
            .step_raw(&click_bytes, fast_gpu_bits)
            .expect("fast gpu f3 click"),
    );
    update_stats(
        &mut naive_statistics,
        &naive_gpu
            .step_raw(&click_bytes, naive_gpu_bits)
            .expect("naive gpu f3 click"),
    );
    assert!(
        fast_statistics.0 > 0 && fast_statistics.1 > 0,
        "hover frame on fast must trigger BOTH ReuseMemo (M>0) and PatchAppearance (P>0), got M:{} P:{} R:{}",
        fast_statistics.0,
        fast_statistics.1,
        fast_statistics.2
    );
    assert_eq!(
        (naive_statistics.0, naive_statistics.1),
        (0, 0),
        "naive (0x100|0x200) hover frame must report M:0 P:0, got {:?}",
        naive_statistics
    );

    // Frame 4: idle (badge reports Frame 3 click stats)
    update_stats(
        &mut fast_statistics,
        &fast_gpu
            .step_raw(&[], fast_gpu_bits)
            .expect("fast gpu f4 idle"),
    );
    update_stats(
        &mut naive_statistics,
        &naive_gpu
            .step_raw(&[], naive_gpu_bits)
            .expect("naive gpu f4 idle"),
    );
    assert!(
        fast_statistics.0 > 0,
        "click frame on fast must still hit ReuseMemo (M>0), got {:?}",
        fast_statistics
    );
    assert_eq!((naive_statistics.0, naive_statistics.1), (0, 0));

    // Frame 5: second idle (badge reports Frame 4 idle stats)
    update_stats(
        &mut fast_statistics,
        &fast_gpu
            .step_raw(&[], fast_gpu_bits)
            .expect("fast gpu f5 idle"),
    );
    update_stats(
        &mut naive_statistics,
        &naive_gpu
            .step_raw(&[], naive_gpu_bits)
            .expect("naive gpu f5 idle"),
    );
    assert!(
        fast_statistics.0 > 0,
        "idle frame on fast must hit ReuseMemo (M>0), got {:?}",
        fast_statistics
    );
    assert_eq!((naive_statistics.0, naive_statistics.1), (0, 0));
}

fn assert_paint_sink_retains_only_on_fast_path(
    width: u32,
    height: u32,
    increment_x: f32,
    increment_y: f32,
) {
    // Companion check B (PaintSink mode): verify `fast` retains nodes (including `gallery.memo.info`
    // specifically!) across hover, click, and idle, while `naive` has retain_node_count() == 0.
    let fast_paint_sink_options = AppHostOptions {
        base_render_mode: RenderMode::PaintSink,
        disable_memo: false,
        disable_patch: false,
        strict_render_mode_flags: true,
        offscreen_render: false,
        initial_title: String::from("Cuju Gallery"),
        ..AppHostOptions::default()
    };
    let naive_paint_sink_options = AppHostOptions {
        base_render_mode: RenderMode::PaintSink,
        disable_memo: true,
        disable_patch: true,
        strict_render_mode_flags: true,
        offscreen_render: false,
        initial_title: String::from("Cuju Gallery"),
        ..AppHostOptions::default()
    };
    let mut fast_paint_sink = make_gallery_host(
        width,
        height,
        false,
        SoftwareRenderer::default(),
        fast_paint_sink_options,
    );
    let mut naive_paint_sink = make_gallery_host(
        width,
        height,
        false,
        SoftwareRenderer::default(),
        naive_paint_sink_options,
    );
    let fast_window_id = fast_paint_sink.window_id();
    let naive_window_id = naive_paint_sink.window_id();

    // Frame 1: init
    fast_paint_sink.request_frame();
    naive_paint_sink.request_frame();
    fast_paint_sink.pump_headless_frame().expect("fast_ps f1");
    naive_paint_sink.pump_headless_frame().expect("naive_ps f1");
    assert_eq!(
        naive_paint_sink.paint_sink_snapshot().retain_node_count(),
        0
    );

    // Frame 2: hover -> fast retains > 0, naive retains 0
    fast_paint_sink
        .platform_mut()
        .inject_pointer_move(
            fast_window_id,
            increment_x,
            increment_y,
            KeyModifiers::empty(),
        )
        .expect("fast_ps hover");
    naive_paint_sink
        .platform_mut()
        .inject_pointer_move(
            naive_window_id,
            increment_x,
            increment_y,
            KeyModifiers::empty(),
        )
        .expect("naive_ps hover");
    fast_paint_sink
        .pump_headless_frame()
        .expect("fast_ps f2 hover");
    naive_paint_sink
        .pump_headless_frame()
        .expect("naive_ps f2 hover");
    assert!(
        fast_paint_sink.paint_sink_snapshot().retain_node_count() > 0,
        "PaintSink fast hover must emit RetainNode"
    );
    assert_eq!(
        naive_paint_sink.paint_sink_snapshot().retain_node_count(),
        0
    );

    // Frame 3: click "+" -> fast retains > 0, naive retains 0
    fast_paint_sink
        .platform_mut()
        .inject_click(
            fast_window_id,
            increment_x,
            increment_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("fast_ps click");
    naive_paint_sink
        .platform_mut()
        .inject_click(
            naive_window_id,
            increment_x,
            increment_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("naive_ps click");
    fast_paint_sink
        .pump_headless_frame()
        .expect("fast_ps f3 click");
    naive_paint_sink
        .pump_headless_frame()
        .expect("naive_ps f3 click");
    assert!(
        fast_paint_sink.paint_sink_snapshot().retain_node_count() > 0,
        "PaintSink fast click must still emit RetainNode"
    );
    assert_eq!(
        naive_paint_sink.paint_sink_snapshot().retain_node_count(),
        0
    );

    // Frame 4: idle -> fast retains > 0, naive retains 0
    fast_paint_sink.request_frame();
    naive_paint_sink.request_frame();
    fast_paint_sink
        .pump_headless_frame()
        .expect("fast_ps f4 idle");
    naive_paint_sink
        .pump_headless_frame()
        .expect("naive_ps f4 idle");
    assert!(
        fast_paint_sink.paint_sink_snapshot().retain_node_count() > 0,
        "PaintSink fast idle must emit RetainNode"
    );
    assert_eq!(
        naive_paint_sink.paint_sink_snapshot().retain_node_count(),
        0
    );
    fast_paint_sink.shutdown();
    naive_paint_sink.shutdown();
}

fn assert_memo_info_node_is_always_retained(
    width: u32,
    height: u32,
    hover_events: &[InputEvent],
    click_events: &[InputEvent],
) {
    // Direct PaintSink op inspection: confirm `gallery.memo.info` ITSELF hits `RetainNode`
    // on hover, "+" click, AND idle (never invalidated by per-frame M/P/R counters).
    let mut paint_sink_app =
        CleverApp::new_static(width, height, 1.0, false).expect("ps direct app");
    let first_frame = paint_sink_app
        .step(&[], RenderMode::PaintSink)
        .expect("ps direct f1");
    let memo_node_id = first_frame
        .decode_paint_ops()
        .expect("decode ps f1 ops")
        .into_iter()
        .find_map(|operation| match operation {
            PaintOp::BeginNode {
                node_id, test_id, ..
            } if test_id == "gallery.memo.info" => Some(node_id),
            _ => None,
        })
        .expect("gallery.memo.info BeginNode must exist on Frame 1");
    for (step_label, events) in [
        ("hover", hover_events),
        ("click_inc", click_events),
        ("idle", &[][..]),
    ] {
        let output = paint_sink_app
            .step(events, RenderMode::PaintSink)
            .unwrap_or_else(|error| panic!("ps direct {step_label} failed: {error}"));
        let operations = output.decode_paint_ops().expect("decode ps ops");
        assert!(
            operations.iter().any(|operation| matches!(
                operation,
                PaintOp::RetainNode { node_id, .. } if *node_id == memo_node_id
            )),
            "gallery.memo.info (id={memo_node_id}) must hit RetainNode on `{step_label}` frame"
        );
    }
}

/// Parses the gallery's `M:<memo> P:<patch> R:<rebuild>` badge label.
fn parse_stats(label: &str) -> Option<(u32, u32, u32)> {
    let mut parts = label.split_whitespace();
    let memo_count = parts.next()?.strip_prefix("M:")?.parse::<u32>().ok()?;
    let patch_count = parts.next()?.strip_prefix("P:")?.parse::<u32>().ok()?;
    let rebuild_count = parts.next()?.strip_prefix("R:")?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((memo_count, patch_count, rebuild_count))
}

/// Keeps the latest badge statistics seen in `output`'s accessibility diff.
fn update_stats(current: &mut (u32, u32, u32), output: &cuju_abi::StepOutput<'_>) {
    let operations = output.decode_a11y_diff().expect("decode a11y diff");
    for operation in operations {
        if let A11yDiffOp::UpsertNode { label, .. } = operation
            && let Some(parsed) = parse_stats(&label)
        {
            *current = parsed;
        }
    }
}

/// Neither host trapped or fell back, naive sent both disable flags, and pixels are identical.
fn assert_exact_parity(
    step_name: &str,
    fast_host: &AppHost<HeadlessPlatform, SoftwareRenderer>,
    naive_host: &AppHost<HeadlessPlatform, SoftwareRenderer>,
) {
    let (width, height) = PARITY_SIZE;
    assert_eq!(fast_host.trap_recoveries(), 0, "{step_name}: fast trapped");
    assert_eq!(
        naive_host.trap_recoveries(),
        0,
        "{step_name}: naive trapped"
    );
    assert!(
        !fast_host.legacy_render_mode_only(),
        "{step_name}: fast fell back to legacy"
    );
    assert!(
        !naive_host.legacy_render_mode_only(),
        "{step_name}: naive fell back to legacy"
    );
    let naive_bits = naive_host
        .last_render_mode_bits_sent()
        .expect("naive bits sent");
    assert_eq!(
        naive_bits & (RENDER_FLAG_DISABLE_MEMO | RENDER_FLAG_DISABLE_PATCH),
        RENDER_FLAG_DISABLE_MEMO | RENDER_FLAG_DISABLE_PATCH,
        "{step_name}: naive must send 0x100|0x200 flags"
    );
    let (_, fast_pixels) = fast_host.last_pixels().expect("fast pixels");
    let (_, naive_pixels) = naive_host.last_pixels().expect("naive pixels");
    let difference = compare_images(&fast_pixels, &naive_pixels, width, height, 0);
    assert!(
        difference.is_match(),
        "{step_name}: stepFast vs stepNaive pixel mismatch (tolerance=0): {difference}"
    );
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn gallery_partial_damage_triggers_vulkan_partial_plan_with_zero_pixel_diff() {
    use crate::services_bridge::ServicesBridge;
    use cuju_platform::{FrameFlags, GlyphAtlas, Renderer, SurfaceSize, encode_input_events};
    use cuju_vulkan::VulkanRenderer;

    let (width, height) = PARITY_SIZE;
    let size = SurfaceSize { width, height };
    let (increment_x, increment_y) =
        gallery_find_node_center(width, height, 1.0, false, "gallery.btn.inc");

    let mut fast_app = CleverApp::new_static(width, height, 1.0, false).expect("fast static app");
    let mut naive_app = CleverApp::new_static(width, height, 1.0, false).expect("naive static app");
    let mut vulkan_fast = VulkanRenderer::new_headless().expect("vk_fast");
    let mut vulkan_naive = VulkanRenderer::new_headless().expect("vk_naive");
    let mut atlas_fast = GlyphAtlas::new();
    let mut atlas_naive = GlyphAtlas::new();
    let mut services_fast = ServicesBridge::new_headless(None);
    let mut services_naive = ServicesBridge::new_headless(None);

    let fast_bits = RenderMode::GpuScene.as_u32();
    let naive_bits =
        RenderMode::GpuScene.as_u32() | RENDER_FLAG_DISABLE_MEMO | RENDER_FLAG_DISABLE_PATCH;
    let pixel_byte_length = (width as usize) * (height as usize) * 4;
    let mut fast_pixels = vec![0u8; pixel_byte_length];
    let mut naive_pixels = vec![0u8; pixel_byte_length];

    let step_render = |app: &mut CleverApp,
                       vulkan: &mut VulkanRenderer,
                       atlas: &mut GlyphAtlas,
                       services: &mut ServicesBridge,
                       inputs: &[InputEvent],
                       bits: u32,
                       output_pixels: &mut [u8],
                       incremental: bool| {
        let encoded = encode_input_events(inputs);
        let output = app.step_raw(&encoded, bits).expect("step_raw");
        let flags = output.header.frame_flags();
        let clear = output.header.clear_color_f32();
        let mut scene = output.decode_scene().expect("decode_scene");
        let damage_count = scene.damage_rectangles.len();
        let damage_area: u64 = scene
            .damage_rectangles
            .iter()
            .map(|rectangle| u64::from(rectangle.width) * u64::from(rectangle.height))
            .sum();
        atlas
            .resolve_scene_glyphs(&mut scene, services, vulkan)
            .expect("resolve_scene_glyphs");
        let is_partial = if incremental {
            vulkan
                .render_incremental_offscreen(&scene, size, clear, output_pixels)
                .expect("render_incremental_offscreen")
        } else {
            vulkan
                .render_to_pixels(&scene, size, clear, output_pixels)
                .expect("render_to_pixels");
            false
        };
        (flags, damage_count, damage_area, is_partial)
    };

    // Frame 1: mount
    let (_, _, _, first_partial) = step_render(
        &mut fast_app,
        &mut vulkan_fast,
        &mut atlas_fast,
        &mut services_fast,
        &[InputEvent::Tick {
            timestamp_milliseconds: 1000,
        }],
        fast_bits,
        &mut fast_pixels,
        true,
    );
    let _ = step_render(
        &mut naive_app,
        &mut vulkan_naive,
        &mut atlas_naive,
        &mut services_naive,
        &[InputEvent::Tick {
            timestamp_milliseconds: 1000,
        }],
        naive_bits,
        &mut naive_pixels,
        false,
    );
    assert!(!first_partial, "frame 1 boundary must be full redraw");
    assert!(compare_images(&fast_pixels, &naive_pixels, width, height, 0).is_match());

    // Frame 2: hover over "+" button -> MUST emit small partial damage (<< 10% viewport),
    // trigger DamagePlan::Partial in VulkanRenderer, and match full-redraw pixels with 0 diff!
    let hover = [
        InputEvent::PointerMove {
            x: increment_x,
            y: increment_y,
            modifiers: 0,
        },
        InputEvent::Tick {
            timestamp_milliseconds: 1016,
        },
    ];
    let (hover_flags, hover_damage_count, hover_damage_area, hover_partial) = step_render(
        &mut fast_app,
        &mut vulkan_fast,
        &mut atlas_fast,
        &mut services_fast,
        &hover,
        fast_bits,
        &mut fast_pixels,
        true,
    );
    let _ = step_render(
        &mut naive_app,
        &mut vulkan_naive,
        &mut atlas_naive,
        &mut services_naive,
        &hover,
        naive_bits,
        &mut naive_pixels,
        false,
    );
    let viewport_area = u64::from(width) * u64::from(height);
    assert!(
        !hover_flags.contains(FrameFlags::FULL_REDRAW),
        "hover frame must not request FULL_REDRAW"
    );
    assert!(
        hover_damage_count > 0,
        "hover frame must emit non-empty damage_rects"
    );
    assert!(
        hover_damage_area * 10 < viewport_area,
        "hover damage must be < 10% viewport (got {hover_damage_area}/{viewport_area})"
    );
    assert!(
        hover_partial,
        "VulkanRenderer must take DamagePlan::Partial on hover"
    );
    let hover_difference = compare_images(&fast_pixels, &naive_pixels, width, height, 0);
    assert!(
        hover_difference.is_match(),
        "Vulkan partial-damage hover frame must match full redraw (0 diff): {hover_difference}"
    );

    // Frame 3: press "+" button -> partial damage in Vulkan AND 0-diff vs full redraw!
    let press = [
        InputEvent::PointerDown {
            x: increment_x,
            y: increment_y,
            button: 1,
            click_count: 1,
            modifiers: 0,
        },
        InputEvent::Tick {
            timestamp_milliseconds: 1032,
        },
    ];
    let (press_flags, press_damage_count, press_damage_area, press_partial) = step_render(
        &mut fast_app,
        &mut vulkan_fast,
        &mut atlas_fast,
        &mut services_fast,
        &press,
        fast_bits,
        &mut fast_pixels,
        true,
    );
    let _ = step_render(
        &mut naive_app,
        &mut vulkan_naive,
        &mut atlas_naive,
        &mut services_naive,
        &press,
        naive_bits,
        &mut naive_pixels,
        false,
    );
    assert!(!press_flags.contains(FrameFlags::FULL_REDRAW));
    assert!(press_damage_count > 0);
    assert!(
        press_damage_area * 10 < viewport_area,
        "press damage must be < 10% viewport (got {press_damage_area}/{viewport_area})"
    );
    assert!(
        press_partial,
        "VulkanRenderer must take DamagePlan::Partial on press"
    );
    let press_difference = compare_images(&fast_pixels, &naive_pixels, width, height, 0);
    assert!(
        press_difference.is_match(),
        "Vulkan partial-damage press frame must match full redraw (0 diff): {press_difference}"
    );

    // Frame 4: release "+" button -> transitions pressed->hovered AND increments counter;
    // partial damage on button AND 0-diff vs full redraw!
    let release = [
        InputEvent::PointerUp {
            x: increment_x,
            y: increment_y,
            button: 1,
            modifiers: 0,
        },
        InputEvent::Tick {
            timestamp_milliseconds: 1048,
        },
    ];
    let (release_flags, release_damage_count, release_damage_area, release_partial) = step_render(
        &mut fast_app,
        &mut vulkan_fast,
        &mut atlas_fast,
        &mut services_fast,
        &release,
        fast_bits,
        &mut fast_pixels,
        true,
    );
    let _ = step_render(
        &mut naive_app,
        &mut vulkan_naive,
        &mut atlas_naive,
        &mut services_naive,
        &release,
        naive_bits,
        &mut naive_pixels,
        false,
    );
    assert!(!release_flags.contains(FrameFlags::FULL_REDRAW));
    assert!(release_damage_count > 0);
    assert!(
        release_damage_area * 10 < viewport_area,
        "release damage must be < 10% viewport (got {release_damage_area}/{viewport_area})"
    );
    assert!(
        release_partial,
        "VulkanRenderer must take DamagePlan::Partial on release"
    );
    let release_difference = compare_images(&fast_pixels, &naive_pixels, width, height, 0);
    assert!(
        release_difference.is_match(),
        "Vulkan partial-damage release frame must match full redraw (0 diff): {release_difference}"
    );

    // Frame 5: next tick paints updated "Count: 1" label -> partial damage AND 0-diff!
    let after_click = [InputEvent::Tick {
        timestamp_milliseconds: 1064,
    }];
    let (counter_flags, counter_damage_count, counter_damage_area, counter_partial) = step_render(
        &mut fast_app,
        &mut vulkan_fast,
        &mut atlas_fast,
        &mut services_fast,
        &after_click,
        fast_bits,
        &mut fast_pixels,
        true,
    );
    let _ = step_render(
        &mut naive_app,
        &mut vulkan_naive,
        &mut atlas_naive,
        &mut services_naive,
        &after_click,
        naive_bits,
        &mut naive_pixels,
        false,
    );
    assert!(!counter_flags.contains(FrameFlags::FULL_REDRAW));
    assert!(counter_damage_count > 0);
    assert!(
        counter_damage_area * 10 < viewport_area,
        "counter text update damage must be < 10% viewport (got {counter_damage_area}/{viewport_area})"
    );
    assert!(
        counter_partial,
        "VulkanRenderer must take DamagePlan::Partial on counter text update"
    );
    let counter_difference = compare_images(&fast_pixels, &naive_pixels, width, height, 0);
    assert!(
        counter_difference.is_match(),
        "Vulkan partial-damage counter text frame must match full redraw (0 diff): {counter_difference}"
    );

    // Frame 6: idle tick (no visual change) -> 0 damage rects & no FULL_REDRAW
    let idle = [InputEvent::Tick {
        timestamp_milliseconds: 1080,
    }];
    let encoded_idle = encode_input_events(&idle);
    let idle_output = fast_app
        .step_raw(&encoded_idle, fast_bits)
        .expect("idle step");
    let idle_scene = idle_output.decode_scene().expect("idle decode");
    assert!(
        !idle_output
            .header
            .frame_flags()
            .contains(FrameFlags::FULL_REDRAW),
        "unchanged idle frame must not set FULL_REDRAW"
    );
    assert!(
        idle_scene.damage_rectangles.is_empty(),
        "unchanged idle frame must emit 0 damage rects"
    );
}

//! Full gallery: every page through PaintSink and accessibility.

use cuju_abi::CleverApp;
use cuju_platform::{
    A11yDiffOp, FrameFlags, InputEvent, KeyModifiers, PlatformCmd, PointerButton, RenderMode,
    WindowActionKind,
};
use cuju_testing::{HeadlessPlatform, SoftwareRenderer};

use crate::host::{AppHost, AppHostOptions};
use crate::tests::gallery_render::make_gallery_host;

#[test]
fn full_gallery_all_pages_paint_sink_and_a11y() {
    let (width, height) = (640u32, 480u32);
    let options = AppHostOptions {
        base_render_mode: RenderMode::PaintSink,
        strict_render_mode_flags: true,
        offscreen_render: false,
        ..AppHostOptions::default()
    };
    let mut host = make_gallery_host(width, height, false, SoftwareRenderer::default(), options);
    let window_id = host.window_id();

    assert_overview_page_popup_and_title_drag(&mut host, window_id);

    assert_click_outside_closes_popup_then_controls_page(&mut host, window_id);

    let (text_center, field_center) = assert_text_page_accepts_typing(&mut host, window_id);

    assert_text_page_emits_a11y_and_ime((width, height), text_center, field_center);

    assert_vector_page_defines_paths(&mut host, window_id);
    assert_virtual_list_page_scrolls(&mut host, window_id);

    host.shutdown();
}

fn assert_overview_page_popup_and_title_drag(
    host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    window_id: u64,
) {
    // Page 0: Overview
    host.request_frame();
    host.pump_headless_frame().expect("page 0 frame");
    assert!(
        host.last_header()
            .expect("hdr p0")
            .frame_flags()
            .contains(FrameFlags::HAS_A11Y_DIFF)
    );
    let snapshot_zero = host.paint_sink_snapshot();
    assert!(snapshot_zero.find_node_by_test_id("gallery.card").is_some());
    assert!(
        snapshot_zero
            .find_node_by_test_id("gallery.btn.inc")
            .is_some()
    );
    assert!(
        snapshot_zero
            .find_node_by_test_id("gallery.btn.menu")
            .is_some()
    );

    // Open popup menu (`PlatformCmd::OpenPopup` -> xdg_popup)
    let (menu_x, menu_y) = node_center(host, "gallery.btn.menu");
    host.platform_mut()
        .inject_click(
            window_id,
            menu_x,
            menu_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("click menu");
    host.pump_headless_frame().expect("open menu frame");
    assert_eq!(
        host.open_popup_count(),
        1,
        "Menu button must emit OpenPopup"
    );

    // Dismiss popup with Escape (`KEY_ESCAPE = 27`)
    host.platform_mut()
        .inject_key_down(window_id, 27, KeyModifiers::empty(), false)
        .expect("press Escape");
    host.pump_headless_frame().expect("dismiss menu frame");
    assert_eq!(host.open_popup_count(), 0, "Escape must dismiss open popup");

    // TitleBar drag-move must trigger on PointerDown (matching Wayland xdg_toplevel_move)
    let (drag_x, drag_y) = node_center(host, "gallery.title.drag");
    host.platform_mut()
        .inject_pointer_down(
            window_id,
            drag_x,
            drag_y,
            PointerButton::Primary,
            1,
            KeyModifiers::empty(),
        )
        .expect("pointer down on title drag");
    host.pump_headless_frame()
        .expect("title drag pointer down frame");
    assert!(
        host.headless_window_actions()
            .iter()
            .any(|(action, _)| *action == WindowActionKind::BeginDrag),
        "PointerDown on gallery.title.drag must emit WindowActionKind::BeginDrag"
    );
    host.platform_mut()
        .inject_pointer_up(
            window_id,
            drag_x,
            drag_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("pointer up after title drag");
    host.pump_headless_frame()
        .expect("title drag pointer up frame");

    // Re-open menu: the next click outside it closes it and reaches nothing else
    host.platform_mut()
        .inject_click(
            window_id,
            menu_x,
            menu_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("reopen menu");
    host.pump_headless_frame().expect("reopen menu frame");
    assert_eq!(
        host.open_popup_count(),
        1,
        "Menu must be open before the click outside it"
    );
}

fn assert_click_outside_closes_popup_then_controls_page(
    host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    window_id: u64,
) {
    let (controls_x, controls_y) = node_center(host, "gallery.nav.controls");
    host.platform_mut()
        .inject_click(
            window_id,
            controls_x,
            controls_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("click outside the menu");
    host.pump_headless_frame().expect("close menu frame");
    assert_eq!(
        host.open_popup_count(),
        0,
        "A click outside must close the menu"
    );
    let closed_snapshot = host.paint_sink_snapshot();
    assert!(
        closed_snapshot
            .find_node_by_test_id("gallery.ctrl.toggle")
            .is_none(),
        "The click that closes the menu must not press the page below"
    );

    // Page 1: Controls
    host.platform_mut()
        .inject_click(
            window_id,
            controls_x,
            controls_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("click controls nav");
    host.pump_headless_frame().expect("page 1 controls");
    assert!(
        host.last_header()
            .expect("hdr p1")
            .frame_flags()
            .contains(FrameFlags::HAS_A11Y_DIFF)
    );
    let snapshot_one = host.paint_sink_snapshot();
    assert!(
        snapshot_one
            .find_node_by_test_id("gallery.ctrl.toggle")
            .is_some()
    );
    assert!(
        snapshot_one
            .find_node_by_test_id("gallery.ctrl.slider")
            .is_some()
    );
    assert!(
        snapshot_one
            .find_node_by_test_id("gallery.ctrl.progress")
            .is_some()
    );
}

fn assert_text_page_accepts_typing(
    host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    window_id: u64,
) -> ((f32, f32), (f32, f32)) {
    // Page 2: Text Editing, IME & Unicode/Bidi
    let (text_x, text_y) = node_center(host, "gallery.nav.text");
    host.platform_mut()
        .inject_click(
            window_id,
            text_x,
            text_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("click text nav");
    host.pump_headless_frame().expect("page 2 text");
    let snapshot_two = host.paint_sink_snapshot();
    assert!(
        snapshot_two
            .find_node_by_test_id("gallery.text.input")
            .is_some()
    );
    assert!(
        !snapshot_two.text_fields().is_empty(),
        "Page 2 in PaintSink mode must place native text field"
    );

    // Focus TextField & type "!" -> verify text updates in PaintSinkRecorder
    let (text_field_x, text_field_y) = node_center(host, "gallery.text.input");
    host.platform_mut()
        .inject_click(
            window_id,
            text_field_x,
            text_field_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("click text field");
    host.platform_mut()
        .inject_text_input(window_id, "!")
        .expect("inject text input");
    host.pump_headless_frame().expect("type in text field");
    let snapshot_two_after = host.paint_sink_snapshot();
    let text_field_state = snapshot_two_after
        .text_fields()
        .values()
        .next()
        .expect("text field state present");
    assert!(
        text_field_state.text.ends_with('!'),
        "expected typed '!' in TextField, got {:?}",
        text_field_state.text
    );
    ((text_x, text_y), (text_field_x, text_field_y))
}

fn assert_text_page_emits_a11y_and_ime(
    (width, height): (u32, u32),
    (text_x, text_y): (f32, f32),
    (text_field_x, text_field_y): (f32, f32),
) {
    // Also verify SetImeEnabled + A11yDiffOp stream directly via CleverApp on Page 2
    let mut app = CleverApp::new_static(width, height, 1.0, false).expect("direct app");
    let _ = app.step(&[], RenderMode::GpuScene).expect("direct f1");
    let navigation_click = [
        InputEvent::PointerMove {
            x: text_x,
            y: text_y,
            modifiers: 0,
        },
        InputEvent::PointerDown {
            x: text_x,
            y: text_y,
            button: 1,
            click_count: 1,
            modifiers: 0,
        },
        InputEvent::PointerUp {
            x: text_x,
            y: text_y,
            button: 1,
            modifiers: 0,
        },
    ];
    let page_two_output = app
        .step(&navigation_click, RenderMode::GpuScene)
        .expect("direct p2");
    let a11y_operations = page_two_output
        .decode_a11y_diff()
        .expect("decode page 2 a11y");
    assert!(
        a11y_operations.iter().any(|operation| matches!(
            operation,
            A11yDiffOp::UpsertNode { label, .. } if label == "Type ASCII / 中文 / Emoji..."
        )),
        "Page 2 A11y diff must upsert the text input, named after its placeholder"
    );
    let focus_and_type = [
        InputEvent::PointerMove {
            x: text_field_x,
            y: text_field_y,
            modifiers: 0,
        },
        InputEvent::PointerDown {
            x: text_field_x,
            y: text_field_y,
            button: 1,
            click_count: 1,
            modifiers: 0,
        },
        InputEvent::PointerUp {
            x: text_field_x,
            y: text_field_y,
            button: 1,
            modifiers: 0,
        },
        InputEvent::TextInput {
            text: String::from("OK"),
        },
    ];
    let ime_output = app
        .step(&focus_and_type, RenderMode::GpuScene)
        .expect("direct ime");
    let commands = ime_output
        .decode_platform_cmds()
        .expect("decode page 2 cmds");
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, PlatformCmd::SetImeEnabled { enabled: true, .. })),
        "focusing TextField must emit PlatformCmd::SetImeEnabled(enabled=true), got {commands:?}"
    );
}

fn assert_vector_page_defines_paths(
    host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    window_id: u64,
) {
    // Page 3: Vector & SVG
    let (vector_x, vector_y) = node_center(host, "gallery.nav.vector");
    host.platform_mut()
        .inject_click(
            window_id,
            vector_x,
            vector_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("click vector nav");
    host.pump_headless_frame().expect("page 3 vector");
    let snapshot_three = host.paint_sink_snapshot();
    assert!(
        snapshot_three
            .find_node_by_test_id("gallery.svg.star")
            .is_some()
    );
    assert!(
        snapshot_three
            .find_node_by_test_id("gallery.svg.shield")
            .is_some()
    );
    assert!(
        snapshot_three
            .find_node_by_test_id("gallery.svg.wave")
            .is_some()
    );
    assert!(
        snapshot_three.path(101).is_some(),
        "SVG star path 101 must be defined"
    );
    assert!(
        snapshot_three.path(102).is_some(),
        "SVG shield path 102 must be defined"
    );
    assert!(
        snapshot_three.path(103).is_some(),
        "SVG wave path 103 must be defined"
    );
}

fn assert_virtual_list_page_scrolls(
    host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>,
    window_id: u64,
) {
    // Page 4: Virtual List + wheel scroll
    let (list_x, list_y) = node_center(host, "gallery.nav.list");
    host.platform_mut()
        .inject_click(
            window_id,
            list_x,
            list_y,
            PointerButton::Primary,
            KeyModifiers::empty(),
        )
        .expect("click list nav");
    host.pump_headless_frame().expect("page 4 list");
    let snapshot_four_before = host.paint_sink_snapshot();
    let virtual_list = snapshot_four_before
        .find_node_by_test_id("gallery.vlist")
        .expect("gallery.vlist must exist");
    let virtual_list_center_x = virtual_list.x + virtual_list.width * 0.5;
    let virtual_list_center_y = virtual_list.y + virtual_list.height * 0.5;
    let before_range_operations = snapshot_four_before
        .find_node_by_test_id("gallery.vlist.range")
        .expect("range node")
        .operations
        .clone();

    host.platform_mut()
        .inject_scroll(
            window_id,
            virtual_list_center_x,
            virtual_list_center_y,
            0.0,
            260.0,
            KeyModifiers::empty(),
        )
        .expect("inject wheel scroll");
    host.pump_headless_frame().expect("page 4 scrolled");
    assert!(
        host.last_header()
            .expect("hdr p4 scroll")
            .frame_flags()
            .contains(FrameFlags::HAS_A11Y_DIFF)
    );
    let snapshot_four_after = host.paint_sink_snapshot();
    let after_range_operations = snapshot_four_after
        .find_node_by_test_id("gallery.vlist.range")
        .expect("range node after scroll")
        .operations
        .clone();
    assert_ne!(
        before_range_operations, after_range_operations,
        "wheel scroll must advance VirtualList visible window"
    );
}

fn node_center(host: &AppHost<HeadlessPlatform, SoftwareRenderer>, test_id: &str) -> (f32, f32) {
    let snapshot = host.paint_sink_snapshot();
    let node = snapshot
        .find_node_by_test_id(test_id)
        .unwrap_or_else(|| panic!("missing `{test_id}` in:\n{}", snapshot.describe()));
    (node.x + node.width * 0.5, node.y + node.height * 0.5)
}

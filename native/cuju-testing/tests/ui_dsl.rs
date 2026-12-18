//! Integration tests for the declarative UI test DSL (`UiTestHarness`).

use cuju_platform::{
    A11Y_ROLE_BUTTON, A11Y_ROLE_TEXT_INPUT, DamageRect, EffectCmd, EffectEvent, EffectExecutor,
    InputEvent, PaintOp, PaintSink, SceneData, SurfaceSize,
};
use cuju_testing::{
    compose_inspector_overlay, FrameSummary, NodeHandle, PaintSinkRecorder, TestDslError,
    UiInspector, UiQuery, UiTestHarness,
};

const KEY_BACKSPACE: u32 = 8;
const KEY_TAB: u32 = 9;

struct StubEffectExecutor {
    submitted: Vec<EffectCmd>,
    events: Vec<EffectEvent>,
}

impl StubEffectExecutor {
    fn new() -> Self {
        Self {
            submitted: Vec::new(),
            events: Vec::new(),
        }
    }
}

impl EffectExecutor for StubEffectExecutor {
    fn submit(&mut self, command: EffectCmd) {
        let task_id = command.task_id();
        self.submitted.push(command);
        self.events.push(EffectEvent::TaskOk { task_id });
    }

    fn cancel(&mut self, _task_id: u64) -> bool {
        false
    }

    fn poll_events(&mut self) -> Vec<EffectEvent> {
        std::mem::take(&mut self.events)
    }

    fn pending_count(&self) -> usize {
        self.events.len()
    }
}

#[test]
fn ui_dsl_gallery_selectors_clicks_retain_and_parity_mode() {
    let mut ui = UiTestHarness::new_static(640, 480, 1.0, false)
        .expect("new_static")
        .with_parity_check(true);
    assert!(ui.parity_check_enabled());

    // Frame 1: Initial render
    let frame1 = ui.pump_frame().expect("frame 1");
    assert!(frame1.parity_checked);
    assert_eq!(ui.frame_count(), 1);
    ui.assert_window_title("Cuju Gallery").expect("initial title");
    ui.assert_text_visible("Count: 0").expect("initial count");

    // Query selectors: text, contains, test_id, prefix, role, UiQuery
    let plus = ui.find_by_text("+").expect("find '+' button");
    assert_eq!(plus.test_id.as_deref(), Some("gallery.btn.inc"));
    assert_eq!(plus.role, A11Y_ROLE_BUTTON);
    assert!(plus.bounds[2] > 0.0 && plus.bounds[3] > 0.0);

    let memo_title = ui
        .find_by_text_contains("Retained Subtree")
        .expect("find memo title by substring");
    assert_eq!(memo_title.test_id.as_deref(), Some("gallery.memo.title"));

    let navigation_buttons = ui.find_all_by_test_id("gallery.nav.");
    assert_eq!(
        navigation_buttons.len(),
        5,
        "all 5 gallery nav tabs must match prefix"
    );

    let all_buttons = ui.find_by_role(A11Y_ROLE_BUTTON);
    assert!(all_buttons.len() >= 10, "expected buttons on Overview page");

    let card = ui
        .find(&UiQuery::TestId(String::from("gallery.card")))
        .expect("UiQuery::TestId");
    assert_eq!(card.test_id.as_deref(), Some("gallery.card"));

    let memo_before = ui
        .assert_test_id_exists("gallery.memo.info")
        .expect("gallery.memo.info exists on frame 1");

    // Frame 2: Hover "+" button (triggers PatchAppearance + RetainNode on gallery.memo.info!)
    let frame2 = ui.hover(&plus).expect("hover '+'");
    assert!(frame2.parity_checked);
    assert!(
        frame2.paint_retained_count > 0,
        "hover frame must retain unchanged nodes"
    );

    // Frame 3: Click "+" by text -> updates title immediately, and next frame renders "Count: 1"!
    let frame3 = ui.click_by_text("+").expect("click '+'");
    assert!(frame3.parity_checked);
    ui.assert_window_title("Cuju Gallery (clicks=1)")
        .expect("clicks=1 title");
    let frame4 = ui.pump_frame().expect("frame 4 renders updated counter");
    assert!(frame4.parity_checked);
    ui.assert_text_visible("Count: 1").expect("counter incremented");

    // Verify `gallery.memo.info` specifically hit `RetainNode` and preserved valid coordinates
    let memo_after = ui
        .find_by_test_id("gallery.memo.info")
        .expect("gallery.memo.info still alive");
    assert_eq!(memo_after.node_id, memo_before.node_id);
    assert_eq!(memo_after.bounds, memo_before.bounds);
    let recorded_memo = ui
        .paint_sink()
        .find_node_by_test_id("gallery.memo.info")
        .expect("recorded memo node");
    assert!(
        recorded_memo.retain_count >= 2,
        "gallery.memo.info must hit RetainNode across hover and '+' click, got {}",
        recorded_memo.retain_count
    );

    // Snapshot capture & comparison (exact match + mismatch diagnostic)
    let baseline = ui.capture_rgba().to_vec();
    ui.assert_snapshot_matches(&baseline, 0)
        .expect("identical snapshot must match at tolerance 0");
    let mut mutated = baseline.clone();
    mutated[0] = mutated[0].wrapping_add(10);
    let snapshot_error = ui
        .assert_snapshot_matches(&mutated, 1)
        .expect_err("mutated snapshot must fail");
    assert!(matches!(
        snapshot_error,
        TestDslError::SnapshotMismatch { .. }
    ));

    // Dark mode switch & Resize (both verified under stepFast == stepNaive parity!)
    let dark_frame = ui.set_dark_mode(true).expect("set_dark_mode(true)");
    assert!(dark_frame.parity_checked);
    assert!(ui.dark_mode());
    assert_ne!(
        ui.capture_rgba(),
        baseline.as_slice(),
        "switching to dark mode must visibly change rendered pixels"
    );

    let resize_frame = ui.resize(720, 520, 1.0).expect("resize 720x520");
    assert!(resize_frame.parity_checked);
    assert_eq!(
        ui.surface_size(),
        SurfaceSize {
            width: 720,
            height: 520
        }
    );
    assert_eq!(ui.capture_rgba().len(), 720 * 520 * 4);

    // State serialization roundtrip (`save_state` -> `load_state` -> `pump_frame`) with parity enabled!
    ui.assert_state_roundtrip()
        .expect("state roundtrip must succeed cleanly");
    ui.assert_window_title("Cuju Gallery (clicks=1)")
        .expect("title preserved across roundtrip");
    ui.assert_text_visible("Count: 1")
        .expect("counter preserved across roundtrip");
}

#[test]
fn ui_dsl_text_input_keys_scroll_focus_and_error_cases() {
    let mut ui = UiTestHarness::new_static(640, 480, 1.0, false)
        .expect("new_static")
        .with_effect_executor(Box::new(StubEffectExecutor::new()));

    ui.pump_frame().expect("frame 1");

    // Verify optional EffectExecutor wiring
    {
        let executor = ui
            .effect_executor_mut()
            .expect("effect executor should be wired");
        executor.submit(EffectCmd::Delay {
            task_id: 7,
            delay_milliseconds: 10,
        });
        assert_eq!(executor.pending_count(), 1);
        assert_eq!(
            executor.poll_events(),
            vec![EffectEvent::TaskOk { task_id: 7 }]
        );
    }

    // Navigate to Page 2 (Text & RTL)
    ui.click_by_test_id("gallery.nav.text")
        .expect("navigate to text page");
    ui.assert_text_visible("Text Editing, IME & Unicode/Bidi")
        .expect("text page heading visible");

    let text_inputs = ui.find_by_role(A11Y_ROLE_TEXT_INPUT);
    assert_eq!(text_inputs.len(), 1);
    let text_field = ui
        .find_by_test_id("gallery.text.input")
        .expect("text input exists");
    assert_eq!(text_field.node_id, text_inputs[0].node_id);

    // Click text input to focus, then type text and press Backspace
    ui.click(&text_field).expect("click text input");
    let focused = ui.focused_node().expect("text input must be focused");
    assert_eq!(focused.node_id, text_field.node_id);

    ui.type_text("XYZ").expect("type_text");
    ui.assert_text_visible("XYZ")
        .expect("typed text must appear in TextField");

    // Backspace deletes the trailing 'Z'
    ui.press_key(KEY_BACKSPACE, 0).expect("press Backspace");
    ui.assert_text_visible("XY")
        .expect("remaining typed text visible after Backspace");
    assert!(
        ui.assert_text_visible("XYZ").is_err(),
        "deleted character 'Z' must no longer be visible"
    );

    // Enable parity mid-session and test Tab key focus traversal
    ui.enable_parity_check();
    let tab_frame = ui.press_key(KEY_TAB, 0).expect("press Tab with parity");
    assert!(tab_frame.parity_checked);

    // Navigate to Page 4 (Virtual List) and scroll
    ui.click_by_test_id("gallery.nav.list")
        .expect("navigate to virtual list page");
    ui.assert_text_visible("Visible window: 0..")
        .expect("initial virtual list starts at 0");
    let virtual_list = ui
        .find_by_test_id("gallery.vlist")
        .expect("virtual list exists");
    let scroll_frame = ui
        .scroll(&virtual_list, 0.0, 260.0)
        .expect("scroll virtual list");
    assert!(scroll_frame.parity_checked);
    let range_node = ui
        .find_by_test_id("gallery.vlist.range")
        .expect("range label exists");
    assert!(
        !range_node.label.starts_with("Visible window: 0.."),
        "scrolling virtual list must advance visible window, got {:?}",
        range_node.label
    );

    // Error ergonomics
    assert!(matches!(
        UiTestHarness::new_static(0, 480, 1.0, false),
        Err(TestDslError::InvalidDimensions {
            width: 0,
            height: 480
        })
    ));
    assert!(matches!(
        ui.find_by_test_id("no.such.widget"),
        Err(TestDslError::NodeNotFound { .. })
    ));
    assert!(matches!(
        ui.assert_window_title("Wrong Title"),
        Err(TestDslError::WindowTitleMismatch { .. })
    ));
    assert!(matches!(
        ui.assert_text_visible("Nonexistent Text 12345"),
        Err(TestDslError::AssertionFailed { .. })
    ));
}

#[test]
fn hidpi_dsl_selector_click_roundtrip_and_overlay_scaling() {
    // Frame-0 state roundtrip with parity enabled must replay cleanly onto naive_app
    let mut roundtrip_ui = UiTestHarness::new_static(640, 480, 1.0, false)
        .expect("new_static")
        .with_parity_check(true);
    roundtrip_ui
        .assert_state_roundtrip()
        .expect("frame-0 state roundtrip with parity enabled must succeed");
    assert_eq!(roundtrip_ui.frame_count(), 1);

    // HiDPI (scale = 2.0): physical 1280x960 -> logical 640x480
    let (physical_width, physical_height) = (1280u32, 960u32);
    let mut ui = UiTestHarness::new_static(physical_width, physical_height, 2.0, false)
        .expect("new_static hidpi")
        .with_parity_check(true);
    let frame1 = ui.pump_frame().expect("hidpi frame 1");
    assert!(frame1.parity_checked);
    assert_eq!(frame1.scale, 2.0);
    assert_eq!(
        frame1.surface_size,
        SurfaceSize {
            width: physical_width,
            height: physical_height
        }
    );

    let mut inspector = UiInspector::new();
    inspector
        .ingest_frame(
            frame1.frame_id,
            1.0,
            physical_width,
            physical_height,
            ui.last_paint_ops(),
            ui.last_a11y_ops(),
            &ui.last_scene().expect("hidpi scene 1").damage_rectangles,
        )
        .expect("ingest HiDPI frame 1");

    let plus = ui.find_by_text("+").expect("find '+' at HiDPI");
    assert!(
        plus.bounds[0] + plus.bounds[2] <= 640.0 && plus.bounds[1] + plus.bounds[3] <= 480.0,
        "logical node bounds must stay in logical 640x480 coordinates, got {:?}",
        plus.bounds
    );

    // Click '+' using logical coordinates under scale=2.0 with parity check
    let frame2 = ui.click_by_text("+").expect("click '+' at HiDPI");
    assert!(frame2.parity_checked);
    ui.assert_window_title("Cuju Gallery (clicks=1)")
        .expect("HiDPI click must increment counter");

    assert_overlay_scales_logical_bounds_only(&mut ui, &mut inspector, &frame2, &plus);
    assert_raw_resize_and_appearance_sync_harness(&mut ui);
}

fn assert_overlay_scales_logical_bounds_only(
    ui: &mut UiTestHarness,
    inspector: &mut UiInspector,
    frame2: &FrameSummary,
    plus: &NodeHandle,
) {
    // Verify compose_inspector_overlay scales logical node bounds by 2.0 while physical
    // DamageRect heatmap entries are NOT double-scaled!
    let (physical_width, physical_height) =
        (frame2.surface_size.width, frame2.surface_size.height);
    let physical_damage = [DamageRect {
        x: 40,
        y: 60,
        width: 100,
        height: 80,
    }];
    let snapshot = inspector
        .ingest_frame(
            frame2.frame_id,
            1.0,
            physical_width,
            physical_height,
            ui.last_paint_ops(),
            ui.last_a11y_ops(),
            &physical_damage,
        )
        .expect("ingest HiDPI frame 2");

    ui.pump_frame().expect("frame 3 renders updated counter");
    ui.assert_text_visible("Count: 1")
        .expect("Count: 1 visible after HiDPI click");

    let mut overlay_scene = SceneData::default();
    compose_inspector_overlay(
        &mut overlay_scene,
        &snapshot,
        Some(plus.node_id),
        false,
        true,
        2.0,
    );
    // Expect 2 quads: [0] physical damage heatmap rect, [1] selected '+' node logical->physical
    assert_eq!(overlay_scene.quads.len(), 2);
    assert_eq!(
        overlay_scene.quads[0].bounds,
        [40.0, 60.0, 100.0, 80.0],
        "physical DamageRect heatmap entry must NOT be double-scaled at scale=2.0"
    );
    let expected_selection = [
        plus.bounds[0] * 2.0,
        plus.bounds[1] * 2.0,
        plus.bounds[2] * 2.0,
        plus.bounds[3] * 2.0,
    ];
    for (i, (&actual, &expected)) in overlay_scene.quads[1]
        .bounds
        .iter()
        .zip(expected_selection.iter())
        .enumerate()
    {
        assert!(
            (actual - expected).abs() < 1e-3,
            "selected node bound[{i}] expected {expected}, got {actual}"
        );
    }

    // Raw finite scale > 4.0 (e.g. 5.0) must scale bounds without clamping coordinates to 4.0,
    // and emitting nothing must leave `scene.clips` untouched.
    let mut empty_overlay = SceneData::default();
    compose_inspector_overlay(
        &mut empty_overlay,
        &snapshot,
        Some(999_999),
        false,
        false,
        2.0,
    );
    assert!(empty_overlay.quads.is_empty());
    assert!(
        empty_overlay.clips.is_empty(),
        "compose_inspector_overlay must not leak a ClipRect when nothing is emitted"
    );

    let mut scale5_snapshot = snapshot.clone();
    scale5_snapshot.metrics.viewport_width = 4000;
    scale5_snapshot.metrics.viewport_height = 3000;
    scale5_snapshot.heatmap.clear();
    let mut scale5_scene = SceneData::default();
    compose_inspector_overlay(
        &mut scale5_scene,
        &scale5_snapshot,
        Some(plus.node_id),
        false,
        false,
        5.0,
    );
    assert_eq!(scale5_scene.quads.len(), 1);
    assert!(
        (scale5_scene.quads[0].bounds[2] - plus.bounds[2] * 5.0).abs() < 1e-3,
        "logical->physical conversion must use raw scale 5.0, got {:?}",
        scale5_scene.quads[0].bounds
    );
}

fn assert_raw_resize_and_appearance_sync_harness(ui: &mut UiTestHarness) {
    // Raw send_events with Resize & Appearance must synchronize harness state (and reject 0 dims)
    assert!(matches!(
        ui.send_events(&[InputEvent::Resize {
            width_pixels: 0,
            height_pixels: 960,
            scale: 2.0,
        }]),
        Err(TestDslError::InvalidDimensions {
            width: 0,
            height: 960
        })
    ));
    let raw_frame = ui
        .send_events(&[
            InputEvent::Resize {
                width_pixels: 1440,
                height_pixels: 960,
                scale: 2.0,
            },
            InputEvent::Appearance {
                dark: true,
                high_contrast: false,
                reduced_motion: false,
                accent_rgba8: 0,
            },
        ])
        .expect("send_events Resize + Appearance");
    assert!(raw_frame.parity_checked);
    assert_eq!(
        ui.surface_size(),
        SurfaceSize {
            width: 1440,
            height: 960
        }
    );
    assert_eq!(ui.scale(), 2.0);
    assert!(ui.dark_mode());
    assert_eq!(ui.capture_rgba().len(), 1440 * 960 * 4);
}

#[test]
fn ui_dsl_auto_height_card_rtl_clicks_and_paint_sink_descendant_shift() {
    let (width, height) = (640u32, 480u32);
    let mut ui = UiTestHarness::new_static(width, height, 1.0, false)
        .expect("new_static")
        .with_parity_check(true);
    let frame1 = ui.pump_frame().expect("frame 1");

    // `gallery.card` must report positive post-layout width AND height (not degenerate 0 height)
    let card = ui
        .find_by_test_id("gallery.card")
        .expect("find gallery.card");
    assert!(
        card.bounds[2] > 100.0 && card.bounds[3] > 60.0,
        "gallery.card must have non-zero post-layout height, got {:?}",
        card.bounds
    );

    // UiInspector must also adopt post-layout A11y bounds for `gallery.card`
    let mut inspector = UiInspector::new();
    inspector
        .ingest_frame(
            frame1.frame_id,
            1.0,
            width,
            height,
            ui.last_paint_ops(),
            ui.last_a11y_ops(),
            &ui.last_scene().expect("scene 1").damage_rectangles,
        )
        .expect("ingest frame 1");
    let inspector_card = inspector
        .node(card.node_id)
        .expect("gallery.card in inspector");
    assert!(
        inspector_card.bounds[2] > 100.0 && inspector_card.bounds[3] > 60.0,
        "inspector gallery.card must adopt A11y post-layout bounds, got {:?}",
        inspector_card.bounds
    );

    // Verify `find_all` returns multiple matches for `UiQuery::Text` / `UiQuery::TestId`
    let gallery_matches = ui.find_all(&UiQuery::TestIdPrefix(String::from("gallery.nav.")));
    assert_eq!(gallery_matches.len(), 5);
    let exact_card_matches = ui.find_all(&UiQuery::TestId(String::from("gallery.card")));
    assert_eq!(exact_card_matches.len(), 1);
    let dash_or_navigation_text = ui.find_all(&UiQuery::Text(String::from("gallery")));
    assert!(
        dash_or_navigation_text.len()
            <= ui.find_all(&UiQuery::TextContains(String::from("a"))).len()
    );

    // Navigate to Text & RTL page and compare LTR vs RTL bounds & click widgets under RTL mode
    ui.click_by_test_id("gallery.nav.text")
        .expect("navigate to text/rtl page");
    ui.assert_text_visible("RTL Preview: OFF")
        .expect("RTL starts OFF");
    let switch_ltr = ui
        .find_by_test_id("gallery.text.preview_sw")
        .expect("find preview switch in LTR");

    // Toggle RTL Preview ON
    ui.click_by_text("RTL Preview: OFF")
        .expect("click RTL toggle button");
    ui.pump_frame().expect("render RTL Preview: ON");
    ui.assert_text_visible("RTL Preview: ON")
        .expect("RTL Preview must now be ON");

    let switch_rtl = ui
        .find_by_test_id("gallery.text.preview_sw")
        .expect("find preview switch in RTL");
    assert!(
        switch_rtl.bounds[0] > switch_ltr.bounds[0],
        "RTL mode must shift mirrored child right via post-layout A11y bounds: ltr={:?}, rtl={:?}",
        switch_ltr.bounds,
        switch_rtl.bounds
    );

    // Click a widget while RTL Preview: ON is active (locale button increments Locale v1 -> v2)
    ui.assert_text_visible("Locale v1")
        .expect("locale initially starts at v1");
    let locale_frame = ui
        .click_by_test_id("gallery.text.locale")
        .expect("click locale button under RTL mode");
    assert!(locale_frame.parity_checked);
    ui.pump_frame().expect("render updated locale");
    ui.assert_text_visible("Locale v2")
        .expect("clicking locale widget under RTL mode must increment locale version to v2");

    // Click "RTL Preview: ON" by text to toggle back OFF
    ui.click_by_text("RTL Preview: ON")
        .expect("click RTL Preview: ON by text");
    ui.pump_frame().expect("render RTL Preview: OFF");
    ui.assert_text_visible("RTL Preview: OFF")
        .expect("RTL Preview must toggle back OFF");

    assert_recorder_shifts_retained_descendants();
}

fn assert_recorder_shifts_retained_descendants() {
    // Verify PaintSinkRecorder propagates (dx, dy) and refreshes last_visited_frame across retained descendants
    let mut recorder = PaintSinkRecorder::default();
    recorder
        .apply_ops(&[
            PaintOp::BeginNode {
                node_id: 1,
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: 300.0,
                test_id: String::from("root"),
            },
            PaintOp::BeginNode {
                node_id: 2,
                x: 10.0,
                y: 20.0,
                width: 200.0,
                height: 100.0,
                test_id: String::from("parent"),
            },
            PaintOp::BeginNode {
                node_id: 3,
                x: 25.0,
                y: 45.0,
                width: 80.0,
                height: 30.0,
                test_id: String::from("child"),
            },
            PaintOp::EndNode,
            PaintOp::EndNode,
            PaintOp::EndNode,
        ])
        .expect("recorder frame 1");

    recorder
        .apply_ops(&[
            PaintOp::BeginNode {
                node_id: 1,
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: 300.0,
                test_id: String::from("root"),
            },
            PaintOp::RetainNode {
                node_id: 2,
                x: 60.0,
                y: 90.0,
            },
            PaintOp::EndNode,
        ])
        .expect("recorder frame 2");
    let child = recorder.node(3).expect("retained descendant 3");
    assert!(child.alive);
    assert_eq!(child.x, 75.0, "descendant x must shift by dx=+50");
    assert_eq!(child.y, 115.0, "descendant y must shift by dy=+70");
    assert_eq!(
        child.last_visited_frame, 2,
        "descendant last_visited_frame must refresh on RetainNode"
    );
}

//! Statically linked `CleverApp` stepping, state restore, and trap recovery tests.

use cuju_platform::{
    FRAME_DELAY_NONE, FrameFlags, InputEvent, PROTOCOL_VERSION, PaintOp, RenderMode,
};

use super::support::{assert_has_title, click_events, find_a11y_button_center};
use crate::*;

#[test]
fn static_app_gpu_scene_and_paint_sink_progression() {
    let mut app = CleverApp::new_static(800, 600, 1.5, true).expect("new_static must succeed");

    // Frame 1: GPU Scene mode
    let output1 = app
        .step(&[], RenderMode::GpuScene)
        .expect("frame 1 GpuScene must succeed");
    assert_eq!(output1.header.frame_id, 1);
    assert_eq!(output1.header.next_frame_delay_ms, FRAME_DELAY_NONE);
    assert_eq!(output1.header.protocol_version, PROTOCOL_VERSION);
    assert_eq!(output1.header.mode(), Some(RenderMode::GpuScene));
    assert!(
        output1
            .header
            .frame_flags()
            .contains(FrameFlags::HAS_FRAME_CHANGES | FrameFlags::FULL_REDRAW)
    );
    assert!(output1.header.clip_count >= 1);
    assert!(output1.header.quad_count >= 1);
    assert!(output1.paint_sink_bytes.is_empty());

    let scene1 = output1.decode_scene().expect("decode frame 1 scene");
    assert!(!scene1.clips.is_empty());
    assert_eq!(scene1.clips[0].bounds, [0.0, 0.0, 800.0, 600.0]);
    assert!(!scene1.quads.is_empty());

    let commands1 = output1
        .decode_platform_cmds()
        .expect("decode frame 1 platform cmds");
    assert_has_title(&commands1, "Cuju Gallery");

    let (increment_x, increment_y) = find_a11y_button_center(&output1, "+")
        .expect("gallery '+' button must be present in A11y tree");

    // Frame 2: Resize + click real '+' button in GPU Scene mode
    let mut events2 = Vec::from(click_events(increment_x, increment_y));
    events2.push(InputEvent::Resize {
        width_pixels: 1024,
        height_pixels: 768,
        scale: 2.0,
    });
    let output2 = app
        .step(&events2, RenderMode::GpuScene)
        .expect("frame 2 GpuScene must succeed");
    assert_eq!(output2.header.frame_id, 2);
    let scene2 = output2.decode_scene().expect("decode frame 2 scene");
    assert_eq!(scene2.clips[0].bounds, [0.0, 0.0, 1024.0, 768.0]);

    let commands2 = output2
        .decode_platform_cmds()
        .expect("decode frame 2 platform cmds");
    assert_has_title(&commands2, "Cuju Gallery (clicks=1)");

    // Frame 3: Click '+' button again in Semantic PaintSink mode
    let (increment2_x, increment2_y) =
        find_a11y_button_center(&output2, "+").unwrap_or((increment_x, increment_y));
    let click3 = click_events(increment2_x, increment2_y);
    let output3 = app
        .step(&click3, RenderMode::PaintSink)
        .expect("frame 3 PaintSink must succeed");
    assert_eq!(output3.header.frame_id, 3);
    assert_eq!(output3.header.mode(), Some(RenderMode::PaintSink));
    assert_eq!(output3.header.clip_count, 0);
    assert_eq!(output3.header.quad_count, 0);
    assert!(output3.scene_bytes.is_empty());

    let paint_operations = output3
        .decode_paint_ops()
        .expect("decode frame 3 paint ops");
    assert!(
        paint_operations
            .iter()
            .any(|operation| matches!(operation, PaintOp::FrameClear { .. })),
        "PaintSink stream must include FrameClear"
    );
    assert!(
        paint_operations.iter().any(|operation| matches!(
            operation,
            PaintOp::BeginNode { test_id, .. } if test_id == "gallery.card"
        )),
        "PaintSink stream must include gallery.card BeginNode"
    );
    assert!(
        paint_operations
            .iter()
            .any(|operation| matches!(operation, PaintOp::FillQuad { .. })),
        "PaintSink stream must include FillQuad"
    );
    let begin_count = paint_operations
        .iter()
        .filter(|operation| matches!(operation, PaintOp::BeginNode { .. }))
        .count();
    let end_count = paint_operations
        .iter()
        .filter(|operation| matches!(operation, PaintOp::EndNode))
        .count();
    assert!(begin_count >= 1);
    assert_eq!(begin_count, end_count, "BeginNode/EndNode must be balanced");

    let commands3 = output3
        .decode_platform_cmds()
        .expect("decode frame 3 platform cmds");
    assert_has_title(&commands3, "Cuju Gallery (clicks=2)");
}

#[test]
fn static_app_trap_recovery_preserves_last_good_state() {
    let mut app = CleverApp::new_static(800, 600, 1.0, false).expect("new_static must succeed");

    let output1 = app
        .step(&[], RenderMode::GpuScene)
        .expect("frame 1 must succeed");
    let (increment_x, increment_y) =
        find_a11y_button_center(&output1, "+").expect("gallery '+' button must exist on frame 1");

    let click = click_events(increment_x, increment_y);
    let output2 = app
        .step(&click, RenderMode::GpuScene)
        .expect("frame 2 click must succeed");
    assert_eq!(output2.header.frame_id, 2);
    assert_has_title(
        &output2.decode_platform_cmds().expect("frame 2 cmds"),
        "Cuju Gallery (clicks=1)",
    );

    let snapshot = app.last_good_state().to_vec();
    assert!(snapshot.len() >= 64);

    // Invalid render mode triggers a real Clever trap inside `cuju_step`.
    let error = app
        .step_raw(&[], 99)
        .expect_err("invalid renderMode must trap");
    assert!(matches!(error, AbiError::Trap(code) if code != 0));
    assert_eq!(trap_status(), 0);
    assert_eq!(app.last_good_state(), snapshot.as_slice());

    // Invalid snapshot rejected gracefully by `cuju_load_state` without corrupting state.
    let load_error = app
        .load_state(b"bad-magic")
        .expect_err("invalid state magic must fail");
    assert_eq!(
        load_error,
        AbiError::AppError {
            function: "cuju_load_state",
            code: 1
        }
    );
    assert_eq!(app.last_good_state(), snapshot.as_slice());

    // Next valid step resumes seamlessly from `last_good_state` (`frame_id` 2 -> 3, clicks 1 -> 2).
    let output3 = app
        .step(&click, RenderMode::GpuScene)
        .expect("step after trap recovery must succeed");
    assert_eq!(output3.header.frame_id, 3);
    let commands3 = output3
        .decode_platform_cmds()
        .expect("decode recovered platform cmds");
    assert_has_title(&commands3, "Cuju Gallery (clicks=2)");
}

#[test]
fn load_state_rejects_corrupted_full_scene_quad_count_without_trap() {
    let mut app = CleverApp::new_static(800, 600, 1.0, false).expect("new_static must succeed");

    let output1 = app
        .step(&[], RenderMode::GpuScene)
        .expect("frame 1 must succeed");
    let clip_count = output1.header.clip_count;
    let quad_count = output1.header.quad_count;
    let full_state = app.last_good_state().to_vec();
    // Verify STATE_KIND_FULL (2u32 LE) at bytes 8..12.
    assert_eq!(&full_state[8..12], &2u32.to_le_bytes());

    // Locate embedded SceneHeader (CUJU_SCENE_MAGIC + CUJU_SCENE_VERSION + clipCount + quadCount).
    let mut needle = [0u8; 16];
    needle[0..4].copy_from_slice(&0x554a_5543u32.to_le_bytes());
    needle[4..8].copy_from_slice(&1u32.to_le_bytes());
    needle[8..12].copy_from_slice(&clip_count.to_le_bytes());
    needle[12..16].copy_from_slice(&quad_count.to_le_bytes());

    let header_offset = full_state
        .windows(needle.len())
        .position(|window| window == needle)
        .expect("embedded SceneHeader must exist in STATE_KIND_FULL bytes");

    // Tamper embedded prevScene.quadCount to 0xFFFF_FFFF -> must return AppError(code=1), zero trap.
    let mut tampered = full_state.clone();
    tampered[header_offset + 12..header_offset + 16].copy_from_slice(&u32::MAX.to_le_bytes());

    let error = app
        .load_state(&tampered)
        .expect_err("corrupted quadCount in STATE_KIND_FULL must be rejected");
    assert_eq!(
        error,
        AbiError::AppError {
            function: "cuju_load_state",
            code: 1
        }
    );
    assert_eq!(trap_status(), 0);
    assert_eq!(app.last_good_state(), full_state.as_slice());

    // Subsequent step continues cleanly from preserved last_good_state.
    let output2 = app
        .step(&[], RenderMode::GpuScene)
        .expect("step after rejected corrupted load_state must succeed");
    assert_eq!(output2.header.frame_id, 2);
    assert_eq!(trap_status(), 0);
}

#[test]
fn multiple_static_apps_trap_in_sibling_preserves_state_and_safe_drop() {
    let mut app1 = CleverApp::new_static(800, 600, 1.0, false).expect("first static app");
    let mut app2 = CleverApp::new_static(640, 480, 1.0, true).expect("second static app");
    let mut app3 = CleverApp::new_static(320, 240, 1.0, false).expect("third static app");

    let output1 = app1
        .step(&[], RenderMode::GpuScene)
        .expect("static app1 frame 1");
    assert_eq!(output1.header.frame_id, 1);
    let (increment1_x, increment1_y) =
        find_a11y_button_center(&output1, "+").expect("static app1 '+' button");
    let click1 = click_events(increment1_x, increment1_y);

    let output2 = app1
        .step(&click1, RenderMode::GpuScene)
        .expect("static app1 frame 2");
    assert_eq!(output2.header.frame_id, 2);
    let app1_saved = app1.last_good_state().to_vec();

    let app2_output1 = app2
        .step(&[], RenderMode::GpuScene)
        .expect("static app2 frame 1");
    assert_eq!(app2_output1.header.frame_id, 1);
    let (increment2_x, increment2_y) =
        find_a11y_button_center(&app2_output1, "+").expect("static app2 '+' button");
    let click2 = click_events(increment2_x, increment2_y);

    let app3_output1 = app3
        .step(&[], RenderMode::GpuScene)
        .expect("static app3 frame 1");
    assert_eq!(app3_output1.header.frame_id, 1);

    // Trap in `app2` reclaims all static unit ClvBlocks.
    let trap_error = app2
        .step_raw(&[], 99)
        .expect_err("invalid render mode in static app2 must trap");
    assert!(matches!(trap_error, AbiError::Trap(code) if code != 0));
    assert_eq!(trap_status(), 0);
    assert_eq!(app1.last_good_state(), app1_saved.as_slice());

    // Drop `app3` while its buffers are stale to verify no double-free.
    drop(app3);

    // `app1` continues cleanly with preserved state.
    let output3 = app1
        .step(&click1, RenderMode::GpuScene)
        .expect("static app1 step after sibling trap");
    assert_eq!(output3.header.frame_id, 3);
    assert_has_title(
        &output3.decode_platform_cmds().unwrap(),
        "Cuju Gallery (clicks=2)",
    );

    let app2_output2 = app2
        .step(&click2, RenderMode::GpuScene)
        .expect("static app2 step after trap recovery");
    assert_eq!(app2_output2.header.frame_id, 2);
    assert_has_title(
        &app2_output2.decode_platform_cmds().unwrap(),
        "Cuju Gallery (clicks=1)",
    );

    drop(app1);
    drop(app2);
}

//! `PaintSinkRecorder` retained lifecycle and atomic validation.

use cuju_abi::CleverApp;
use cuju_platform::{InputEvent, PaintOp, PaintSink, PlatformError, RenderMode};
use cuju_vulkan::VulkanRenderer;

use crate::{PaintSinkRecorder, SoftwareRenderer};
use crate::tests::support::assert_backend_parity;

#[test]
fn paint_sink_recorder_clever_app_dual_mode_and_retained_lifecycle() {
    assert_static_app_dual_mode_parity_and_recording();

    // Part B: Multi-frame retained tree lifecycle with all 21 PaintOp variants + PlaceTextField
    let mut recorder = PaintSinkRecorder::new(4096);
    assert_eq!(recorder.max_image_size(), 4096);

    let frame1_operations = all_variant_frame_ops();
    assert_first_retained_frame(&mut recorder, &frame1_operations);

    assert_retain_drop_and_field_update(&mut recorder);

    assert_rejected_batches_keep_state(&mut recorder);

    // Reset clears everything cleanly
    recorder.apply_ops(&[PaintOp::Reset]).expect("PaintOp::Reset");
    assert!(recorder.live_node_ids().is_empty());
    recorder.reset().expect("PaintSink::reset");
    assert_eq!(recorder.total_begin_node_count(), 0);
}

/// Three nodes that between them use every drawing, scope, and field op.
fn all_variant_frame_ops() -> Vec<PaintOp> {
    vec![
        PaintOp::FrameClear {
            rgba8: 0x1018_20FF,
            scale: 2.0,
            width_pixels: 800,
            height_pixels: 600,
        },
        PaintOp::BeginNode {
            node_id: 10,
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
            test_id: String::from("root"),
        },
        PaintOp::BeginNode {
            node_id: 20,
            x: 16.0,
            y: 16.0,
            width: 300.0,
            height: 120.0,
            test_id: String::from("memo.card"),
        },
        PaintOp::PushClip {
            bounds: [16.0, 16.0, 300.0, 120.0],
            radii: [8.0; 4],
        },
        PaintOp::PushLayer {
            opacity: 0.9,
            bounds: [16.0, 16.0, 300.0, 120.0],
            radii: [8.0; 4],
            blur_sigma: 4.0,
        },
        PaintOp::PushTransform {
            scale: 1.0,
            translate_x: 0.0,
            translate_y: 0.0,
            pivot_x: 0.0,
            pivot_y: 0.0,
        },
        PaintOp::DrawShadow {
            bounds: [16.0, 16.0, 300.0, 120.0],
            radii: [8.0; 4],
            offset: [0.0, 4.0],
            sigma: 6.0,
            spread: 0.0,
            color: [0.0, 0.0, 0.0, 0.3],
            inset: false,
        },
        PaintOp::FillQuad {
            bounds: [16.0, 16.0, 300.0, 120.0],
            background: [0.2, 0.25, 0.35, 1.0],
            border_color: [0.5, 0.6, 0.7, 1.0],
            border_widths: [1.0; 4],
            radii: [8.0; 4],
        },
        PaintOp::DrawUnderline {
            bounds: [24.0, 50.0, 120.0, 4.0],
            color: [1.0, 0.3, 0.3, 1.0],
            thickness: 1.5,
            wavy: true,
        },
        PaintOp::DrawGlyphSpan {
            x: 24.0,
            y: 44.0,
            font_id: 1,
            size: 16.0,
            color_rgba8: 0xFFFF_FFFF,
            span_flags: 0,
            text: String::from("Memo"),
            advances: vec![8.0, 8.0, 8.0, 8.0],
        },
        PaintOp::DefinePath {
            path_id: 7,
            fill_rule: 0,
            viewbox: [0.0, 0.0, 24.0, 24.0],
            svg: String::from("M0 0 L24 0 L12 24 Z"),
        },
        PaintOp::DrawPath {
            path_id: 7,
            bounds: [250.0, 24.0, 24.0, 24.0],
            is_stroke: false,
            stroke_width: 0.0,
            color_rgba8: 0x00FF_AAFF,
        },
        PaintOp::DrawImage {
            bitmap_id: 42,
            source: [0.0, 0.0, 32.0, 32.0],
            destination: [200.0, 24.0, 32.0, 32.0],
            radii: [4.0; 4],
            tint_rgba8: 0xFFFF_FFFF,
            nearest: false,
        },
        PaintOp::PlaceTextField {
            field_id: 900,
            bounds: [24.0, 72.0, 240.0, 32.0],
            field_flags: 0x03,
            selection_start: 2,
            selection_end: 4,
            font_size: 14.0,
            text_color_rgba8: 0xEEEE_EEFF,
            text: String::from("editable"),
        },
        PaintOp::PopTransform,
        PaintOp::PopLayer,
        PaintOp::PopClip,
        PaintOp::EndNode,
        PaintOp::BeginNode {
            node_id: 30,
            x: 16.0,
            y: 150.0,
            width: 300.0,
            height: 40.0,
            test_id: String::from("ephemeral.banner"),
        },
        PaintOp::EndNode,
        PaintOp::EndNode,
    ]
}

fn assert_static_app_dual_mode_parity_and_recording() {
    // Part A: Exercise CleverApp::new_static in BOTH GpuScene and PaintSink modes!
    let mut application =
        CleverApp::new_static(320, 240, 1.0, true).expect("CleverApp::new_static");

    // Frame 1: GpuScene -> render on BOTH SoftwareRenderer & VulkanRenderer and verify parity!
    let output1 = application
        .step(&[], RenderMode::GpuScene)
        .expect("frame 1 GpuScene");
    let scene1 = output1.decode_scene().expect("decode frame 1 scene");
    let clear1 = output1.header.clear_color_f32();
    let mut software = SoftwareRenderer::default();
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan");
    assert_backend_parity(
        "CleverApp frame 1 GpuScene",
        &mut software,
        &mut vulkan,
        &scene1,
        320,
        240,
        clear1,
        1,
    );

    // Frame 2: PaintSink mode -> feed ops into PaintSinkRecorder!
    let output2 = application
        .step(
            &[InputEvent::PointerDown {
                x: 160.0,
                y: 120.0,
                button: 1,
                click_count: 1,
                modifiers: 0,
            }],
            RenderMode::PaintSink,
        )
        .expect("frame 2 PaintSink");
    let operations2 = output2
        .decode_paint_ops()
        .expect("decode frame 2 paint ops");
    let mut recorder = PaintSinkRecorder::default();
    recorder
        .apply_ops(&operations2)
        .expect("apply CleverApp paint ops");
    assert_eq!(recorder.frame_count(), 1);
    assert!(recorder.begin_node_count() >= 1);
    assert_eq!(recorder.retain_node_count(), 0);
    let card_node = recorder
        .find_node_by_test_id("gallery.card")
        .expect("gallery.card node must be recorded");
    assert!(recorder.holds_node(card_node.node_id));
}

fn assert_first_retained_frame(recorder: &mut PaintSinkRecorder, frame1_operations: &[PaintOp]) {
    recorder
        .apply_ops(frame1_operations)
        .expect("frame 1 paint ops");
    assert_eq!(recorder.begin_node_count(), 3);
    assert_eq!(recorder.retain_node_count(), 0);
    assert_eq!(recorder.drop_node_count(), 0);
    assert!(recorder.holds_node(10) && recorder.holds_node(20) && recorder.holds_node(30));
    assert_eq!(
        recorder.path(7).map(|path| path.svg.as_str()),
        Some("M0 0 L24 0 L12 24 Z")
    );
    assert_eq!(
        recorder
            .text_field(900)
            .map(|field| (field.text.as_str(), field.selection_start, field.selection_end)),
        Some(("editable", 2, 4))
    );
}

fn assert_retain_drop_and_field_update(recorder: &mut PaintSinkRecorder) {
    // Frame 2: Retain node 20 at new Y position, explicitly Drop node 30, release bitmap 42, update text field
    let frame2_operations = vec![
        PaintOp::BeginNode {
            node_id: 10,
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
            test_id: String::from("root"),
        },
        PaintOp::RetainNode {
            node_id: 20,
            x: 16.0,
            y: 28.0,
        },
        PaintOp::PlaceTextField {
            field_id: 900,
            bounds: [24.0, 84.0, 240.0, 32.0],
            field_flags: 0x03,
            selection_start: 8,
            selection_end: 8,
            font_size: 14.0,
            text_color_rgba8: 0xEEEE_EEFF,
            text: String::from("edited!!"),
        },
        PaintOp::ReleaseBitmap { bitmap_id: 42 },
        PaintOp::EndNode,
        PaintOp::DropNode { node_id: 30 },
    ];
    recorder
        .apply_ops(&frame2_operations)
        .expect("frame 2 retained ops");
    assert_eq!(recorder.begin_node_count(), 1);
    assert_eq!(recorder.retain_node_count(), 1);
    assert_eq!(recorder.drop_node_count(), 1);
    assert_eq!(recorder.total_begin_node_count(), 4);
    assert_eq!(recorder.total_retain_node_count(), 1);
    assert_eq!(recorder.total_drop_node_count(), 1);
    assert!(recorder.holds_node(20));
    assert!(!recorder.holds_node(30));
    assert_eq!(recorder.node(20).unwrap().y, 28.0);
    assert_eq!(recorder.node(20).unwrap().retain_count, 1);
    assert_eq!(recorder.released_bitmaps(), &[42]);
    assert_eq!(recorder.text_field(900).unwrap().text, "edited!!");
    assert!(recorder.describe().contains("Node#20 (memo.card)"));
}

fn assert_rejected_batches_keep_state(recorder: &mut PaintSinkRecorder) {
    // Stack balance & invalid RetainNode error checks (must not corrupt state!)
    assert!(matches!(
        recorder.apply_ops(&[PaintOp::EndNode]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert!(matches!(
        recorder.apply_ops(&[PaintOp::BeginNode {
            node_id: 99,
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            test_id: String::new(),
        }]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert!(matches!(
        recorder.apply_ops(&[PaintOp::PopClip]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert!(matches!(
        recorder.apply_ops(&[PaintOp::PushLayer {
            opacity: 1.0,
            bounds: [0.0; 4],
            radii: [0.0; 4],
            blur_sigma: 0.0,
        }]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert!(matches!(
        recorder.apply_ops(&[PaintOp::PopTransform]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert!(matches!(
        recorder.apply_ops(&[PaintOp::RetainNode {
            node_id: 30, // already dropped
            x: 0.0,
            y: 0.0,
        }]),
        Err(PlatformError::InvalidArgument(_))
    ));
    // State remains intact after rejected batches
    assert!(recorder.holds_node(20));
}

#[test]
fn paint_sink_recorder_atomic_validation_lifo_cycles_and_drop_cleanup() {
    let mut recorder = PaintSinkRecorder::default();

    seed_parent_with_two_children(&mut recorder);

    let baseline_frame_count = recorder.frame_count();
    let baseline_all_operations_length = recorder.all_ops().len();
    let baseline_describe = recorder.describe();

    assert_removed_parent_cannot_retain_child(
        &mut recorder,
        baseline_frame_count,
        baseline_all_operations_length,
    );
    assert_lifo_and_cycle_violations_roll_back(
        &mut recorder,
        baseline_frame_count,
        &baseline_describe,
    );
    assert_independent_drop_detaches_child(&mut recorder);
}

fn seed_parent_with_two_children(recorder: &mut PaintSinkRecorder) {
    // Seed parent #10 with children #20 and #30
    recorder
        .apply_ops(&[
            PaintOp::BeginNode {
                node_id: 10,
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: 300.0,
                test_id: String::from("parent"),
            },
            PaintOp::BeginNode {
                node_id: 20,
                x: 10.0,
                y: 10.0,
                width: 100.0,
                height: 50.0,
                test_id: String::from("child.a"),
            },
            PaintOp::EndNode,
            PaintOp::BeginNode {
                node_id: 30,
                x: 10.0,
                y: 70.0,
                width: 100.0,
                height: 50.0,
                test_id: String::from("child.b"),
            },
            PaintOp::EndNode,
            PaintOp::EndNode,
        ])
        .unwrap();
}

fn assert_removed_parent_cannot_retain_child(
    recorder: &mut PaintSinkRecorder,
    baseline_frame_count: u64,
    baseline_all_operations_length: usize,
) {
    // 1. [DropNode(parent), RetainNode(child)] must fail and roll back atomically
    assert!(matches!(
        recorder.apply_ops(&[
            PaintOp::DropNode { node_id: 10 },
            PaintOp::RetainNode {
                node_id: 20,
                x: 10.0,
                y: 10.0,
            },
        ]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert_eq!(recorder.frame_count(), baseline_frame_count);
    assert_eq!(recorder.all_ops().len(), baseline_all_operations_length);
    assert!(recorder.holds_node(10) && recorder.holds_node(20) && recorder.holds_node(30));

    // 2. [BeginNode(parent), EndNode, RetainNode(child)] must fail (EndNode pruned child) and roll back
    assert!(matches!(
        recorder.apply_ops(&[
            PaintOp::BeginNode {
                node_id: 10,
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: 300.0,
                test_id: String::from("parent"),
            },
            PaintOp::EndNode,
            PaintOp::RetainNode {
                node_id: 20,
                x: 10.0,
                y: 10.0,
            },
        ]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert_eq!(recorder.frame_count(), baseline_frame_count);
    assert!(recorder.holds_node(10) && recorder.holds_node(20) && recorder.holds_node(30));
}

fn assert_lifo_and_cycle_violations_roll_back(
    recorder: &mut PaintSinkRecorder,
    baseline_frame_count: u64,
    baseline_describe: &str,
) {
    // 3. Cross-scope interleaving [BeginNode(1), PushClip, EndNode, PopClip] must fail (LIFO)
    assert!(matches!(
        recorder.apply_ops(&[
            PaintOp::BeginNode {
                node_id: 1,
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
                test_id: String::from("bad.lifo"),
            },
            PaintOp::PushClip {
                bounds: [0.0, 0.0, 10.0, 10.0],
                radii: [0.0; 4],
            },
            PaintOp::EndNode,
            PaintOp::PopClip,
        ]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert_eq!(recorder.frame_count(), baseline_frame_count);
    assert!(!recorder.holds_node(1));

    // 4. Self-nested [BeginNode(10), BeginNode(10), EndNode, EndNode] must fail
    assert!(matches!(
        recorder.apply_ops(&[
            PaintOp::BeginNode {
                node_id: 10,
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
                test_id: String::from("self"),
            },
            PaintOp::BeginNode {
                node_id: 10,
                x: 0.0,
                y: 0.0,
                width: 50.0,
                height: 50.0,
                test_id: String::from("self"),
            },
            PaintOp::EndNode,
            PaintOp::EndNode,
        ]),
        Err(PlatformError::InvalidArgument(_))
    ));
    // Re-parenting ancestor cycle [BeginNode(20), RetainNode(10), EndNode] must also fail
    assert!(matches!(
        recorder.apply_ops(&[
            PaintOp::BeginNode {
                node_id: 20,
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 50.0,
                test_id: String::from("child.a"),
            },
            PaintOp::RetainNode {
                node_id: 10,
                x: 0.0,
                y: 0.0,
            },
            PaintOp::EndNode,
        ]),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert_eq!(recorder.frame_count(), baseline_frame_count);
    assert_eq!(recorder.describe(), baseline_describe);
}

fn assert_independent_drop_detaches_child(recorder: &mut PaintSinkRecorder) {
    // 5. Independent DropNode(30) detaches child #30 from parent #10 and omits it from describe()
    recorder
        .apply_ops(&[PaintOp::DropNode { node_id: 30 }])
        .unwrap();
    assert!(recorder.holds_node(10));
    assert!(recorder.holds_node(20));
    assert!(!recorder.holds_node(30));
    assert_eq!(recorder.node(10).unwrap().children, vec![20]);
    let dump = recorder.describe();
    assert!(dump.contains("Node#10 (parent)"));
    assert!(dump.contains("Node#20 (child.a)"));
    assert!(
        !dump.contains("Node#30"),
        "describe() must omit dropped child node: {dump}"
    );
}

#[test]
fn paint_sink_recorder_mid_batch_reset_and_describe_formatting() {
    let mut recorder = PaintSinkRecorder::default();
    assert_eq!(recorder.describe(), "Frame <no clear>\n");

    recorder
        .apply_ops(&[
            PaintOp::FrameClear {
                rgba8: 0x0A1B_2C3D,
                scale: 1.5,
                width_pixels: 320,
                height_pixels: 240,
            },
            PaintOp::DefinePath {
                path_id: 1,
                fill_rule: 0,
                viewbox: [0.0, 0.0, 10.0, 10.0],
                svg: String::from("M0 0"),
            },
            PaintOp::BeginNode {
                node_id: 1,
                x: 1.25,
                y: 2.75,
                width: 100.0,
                height: 50.0,
                test_id: String::from("old"),
            },
            PaintOp::EndNode,
            PaintOp::Reset,
            PaintOp::DefinePath {
                path_id: 2,
                fill_rule: 1,
                viewbox: [0.0, 0.0, 20.0, 20.0],
                svg: String::from("M1 1"),
            },
            PaintOp::BeginNode {
                node_id: 2,
                x: 3.5,
                y: 4.5,
                width: 80.0,
                height: 40.0,
                test_id: String::from("fresh"),
            },
            PaintOp::EndNode,
        ])
        .expect("mid-batch reset");

    assert_eq!(recorder.reset_count(), 1);
    assert!(!recorder.holds_node(1));
    assert!(recorder.holds_node(2));
    assert!(recorder.path(1).is_none());
    assert_eq!(recorder.path(2).map(|path| path.svg.as_str()), Some("M1 1"));
    assert_eq!(
        recorder.describe(),
        "Frame 320x240 scale=1.50 clear=0x0a1b2c3d\n  Node#2 (fresh) @ (3.5,4.5) size=(80.0x40.0) ops=0\n"
    );
}

#[test]
fn paint_sink_recorder_duplicate_children_no_step_budget_truncation() {
    let mut recorder = PaintSinkRecorder::default();

    // Frame 1: Begin 1 { Begin 2 {} Begin 3 {} }
    recorder
        .apply_ops(&[
            PaintOp::BeginNode {
                node_id: 1,
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: 300.0,
                test_id: String::from("n1"),
            },
            PaintOp::BeginNode {
                node_id: 2,
                x: 10.0,
                y: 10.0,
                width: 50.0,
                height: 50.0,
                test_id: String::from("n2"),
            },
            PaintOp::EndNode,
            PaintOp::BeginNode {
                node_id: 3,
                x: 0.0,
                y: 20.0,
                width: 50.0,
                height: 50.0,
                test_id: String::from("n3"),
            },
            PaintOp::EndNode,
            PaintOp::EndNode,
        ])
        .expect("frame 1");

    // Frame 2: Begin 1 { Retain 3, Retain 2 x40 } -> describe() must have 43 lines
    let mut frame2 = vec![
        PaintOp::BeginNode {
            node_id: 1,
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 300.0,
            test_id: String::from("n1"),
        },
        PaintOp::RetainNode {
            node_id: 3,
            x: 0.0,
            y: 20.0,
        },
    ];
    for _ in 0..40 {
        frame2.push(PaintOp::RetainNode {
            node_id: 2,
            x: 10.0,
            y: 10.0,
        });
    }
    frame2.push(PaintOp::EndNode);
    recorder.apply_ops(&frame2).expect("frame 2");

    let dump = recorder.describe();
    assert_eq!(
        dump.lines().count(),
        43,
        "describe() must emit Frame header + Node#1 + Node#3 + 40x Node#2 = 43 lines:\n{dump}"
    );

    // Frame 3: Retain(1, x=50) -> node 3 must shift to x=50 and last_visited_frame=3
    recorder
        .apply_ops(&[PaintOp::RetainNode {
            node_id: 1,
            x: 50.0,
            y: 0.0,
        }])
        .expect("frame 3");
    let node3 = recorder.node(3).expect("node 3 present");
    assert_eq!(node3.x, 50.0);
    assert_eq!(node3.last_visited_frame, 3);

    // Batch 4: Begin 3 { Retain 1 } -> must fail mentioning ancestor cycle
    let error = recorder
        .apply_ops(&[
            PaintOp::BeginNode {
                node_id: 3,
                x: 50.0,
                y: 20.0,
                width: 50.0,
                height: 50.0,
                test_id: String::from("n3"),
            },
            PaintOp::RetainNode {
                node_id: 1,
                x: 50.0,
                y: 0.0,
            },
            PaintOp::EndNode,
        ])
        .expect_err("ancestor cycle must be rejected");
    let error_text = error.to_string();
    assert!(
        error_text.contains("ancestor cycle"),
        "expected error mentioning ancestor cycle, got: {error_text}"
    );

    // Batch 5: DropNode 1 -> all nodes must be dead (no leaked nodes!)
    recorder
        .apply_ops(&[PaintOp::DropNode { node_id: 1 }])
        .expect("drop node 1");
    assert!(
        recorder.live_node_ids().is_empty(),
        "live_node_ids must be empty after DropNode(1), got {:?}",
        recorder.live_node_ids()
    );
}

#[test]
fn paint_sink_recorder_describe_large_finite_floats_exact_parity() {
    let mut recorder = PaintSinkRecorder::default();
    let big_scale: f32 = 1.0e20;
    let x: f32 = 1.0e20;
    let y: f32 = -3.4e38;
    let width: f32 = 3.4e38;
    let height: f32 = f32::MAX;
    recorder
        .apply_ops(&[
            PaintOp::FrameClear {
                rgba8: 0x0000_00FF,
                scale: big_scale,
                width_pixels: 100,
                height_pixels: 100,
            },
            PaintOp::BeginNode {
                node_id: 1,
                x,
                y,
                width,
                height,
                test_id: String::from("giant"),
            },
            PaintOp::EndNode,
        ])
        .expect("apply large floats");

    let expected = format!(
        "Frame 100x100 scale={big_scale:.2} clear=0x000000ff\n  Node#1 (giant) @ ({x:.1},{y:.1}) size=({width:.1}x{height:.1}) ops=0\n"
    );
    assert_eq!(recorder.describe(), expected);
}

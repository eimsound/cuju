//! Integration tests for the live UI inspector (`UiInspector` + `compose_inspector_overlay`).

mod json;
mod retention;

use cuju_platform::{
    A11Y_ROLE_BUTTON, A11yDiffOp, DamageRect, PaintOp, Renderer, SceneData, SurfaceSize,
};
use cuju_testing::{
    compare_images, compose_inspector_overlay, DamageHeatmap, FrameSummary, InspectorError,
    InspectorNodeStatus, InspectorSnapshot, SoftwareRenderer, UiInspector, UiTestHarness,
};

use crate::json::JsonParser;

#[test]
fn inspector_real_gallery_frames_retention_hit_test_export_and_overlay_render() {
    let (width, height) = (640u32, 480u32);
    let mut ui = UiTestHarness::new_static(width, height, 1.0, false).expect("new_static");
    let mut inspector = UiInspector::new();

    // Frame 1: Initial build
    let frame1 = ui.pump_frame().expect("frame 1");
    let snapshot1 = inspector
        .ingest_frame(
            frame1.frame_id,
            1.4,
            width,
            height,
            ui.last_paint_ops(),
            ui.last_a11y_ops(),
            &ui.last_scene().expect("scene 1").damage_rectangles,
        )
        .expect("ingest frame 1");

    assert!(snapshot1.metrics.total_nodes > 5);
    assert_eq!(snapshot1.metrics.rebuilt_nodes, snapshot1.metrics.total_nodes);
    assert_eq!(snapshot1.metrics.retained_nodes, 0);
    assert_eq!(snapshot1.metrics.retain_ratio, 0.0);
    assert!(snapshot1.metrics.is_full_damage);

    let plus = ui.find_by_text("+").expect("find '+' button");
    let memo = ui
        .find_by_test_id("gallery.memo.info")
        .expect("find gallery.memo.info");

    // Verify A11y merge on "+" button
    let plus_inspector_node = inspector.node(plus.node_id).expect("'+' in inspector");
    assert_eq!(plus_inspector_node.test_id, "gallery.btn.inc");
    assert_eq!(plus_inspector_node.role, Some(A11Y_ROLE_BUTTON));
    assert_eq!(plus_inspector_node.label, "+");
    assert!(plus_inspector_node.primitives.total() >= 1);

    // Frame 2: Hover "+" -> gallery.memo.info is retained via RetainNode!
    let frame2 = ui.hover(&plus).expect("frame 2 hover");
    let scene2 = ui.last_scene().expect("scene 2").clone();
    let snapshot2 = inspector
        .ingest_frame(
            frame2.frame_id,
            0.9,
            width,
            height,
            ui.last_paint_ops(),
            ui.last_a11y_ops(),
            &scene2.damage_rectangles,
        )
        .expect("ingest frame 2");

    assert!(
        snapshot2.metrics.retained_nodes > 0,
        "frame 2 must report retained_nodes > 0"
    );
    assert!(snapshot2.metrics.retain_ratio > 0.0 && snapshot2.metrics.retain_ratio <= 1.0);
    let memo_inspector_node = inspector
        .node(memo.node_id)
        .expect("memo node in inspector");
    assert_eq!(memo_inspector_node.status, InspectorNodeStatus::Retained);
    assert!(memo_inspector_node.is_retained());
    assert!(memo_inspector_node.retain_count >= 1);

    // Hit test at "+" button center: deepest-first path starts at "+" and includes ancestors
    let (plus_x, plus_y) = plus.center();
    let hit_path = inspector.hit_test(plus_x, plus_y);
    assert!(!hit_path.is_empty(), "hit_test at '+' center must hit nodes");
    assert_eq!(
        hit_path[0], plus.node_id,
        "deepest hit node at '+' center must be gallery.btn.inc"
    );
    assert!(
        hit_path.len() >= 2,
        "hit path must include enclosing ancestors"
    );

    // Human-readable tree dump
    let tree_text = inspector.format_tree_text();
    assert!(tree_text.contains("[RETAINED]"));
    assert!(tree_text.contains("[REBUILT]"));
    assert!(tree_text.contains("gallery.memo.info"));
    assert!(tree_text.contains("gallery.btn.inc"));
    assert!(tree_text.contains("role=Button"));

    // Valid JSON export
    let json = inspector.to_json_summary();
    JsonParser::validate(&json).unwrap_or_else(|error| panic!("invalid JSON ({error}): {json}"));
    assert!(json.contains("\"gallery.memo.info\""));
    assert!(json.contains("\"RETAINED\""));

    assert_overlay_alters_rendered_pixels(
        scene2,
        &snapshot2,
        &frame2,
        plus.node_id,
        width,
        height,
    );
}

fn assert_overlay_alters_rendered_pixels(
    scene2: SceneData,
    snapshot2: &InspectorSnapshot,
    frame2: &FrameSummary,
    plus_id: u64,
    width: u32,
    height: u32,
) {
    // Visual overlay composition rendered through SoftwareRenderer
    let size = SurfaceSize { width, height };
    let clear = frame2.header.clear_color_f32();
    let byte_length = (width as usize) * (height as usize) * 4;
    let mut base_pixels = vec![0u8; byte_length];
    let mut overlay_pixels = vec![0u8; byte_length];

    let mut software_base = SoftwareRenderer::default();
    software_base
        .render_to_pixels(&scene2, size, clear, &mut base_pixels)
        .expect("render base scene");

    // Inject an active heatmap entry on snapshot2 to test both bounds + heatmap rendering together
    let mut snapshot_with_heat = snapshot2.clone();
    if snapshot_with_heat.heatmap.is_empty() {
        snapshot_with_heat
            .heatmap
            .push(cuju_testing::DamageHeatEntry {
                rectangle: DamageRect {
                    x: 20,
                    y: 20,
                    width: 120,
                    height: 60,
                },
                heat: 0.75,
                hits: 2,
                last_frame_id: frame2.frame_id,
            });
    }

    let mut scene_overlay = scene2.clone();
    compose_inspector_overlay(
        &mut scene_overlay,
        &snapshot_with_heat,
        Some(plus_id),
        true,
        true,
        1.0,
    );
    assert!(
        scene_overlay.quads.len() > scene2.quads.len(),
        "compose_inspector_overlay must append highlight/heatmap quads"
    );
    for quad in &scene_overlay.quads {
        assert!(
            (quad.clip as usize) < scene_overlay.clips.len(),
            "overlay quad clip index must be in bounds"
        );
    }

    let mut software_overlay = SoftwareRenderer::default();
    software_overlay
        .render_to_pixels(&scene_overlay, size, clear, &mut overlay_pixels)
        .expect("render overlay scene");

    let difference = compare_images(&base_pixels, &overlay_pixels, width, height, 0);
    assert!(
        !difference.is_match() && difference.mismatched_pixels > 100,
        "inspector overlay must visibly alter pixels in SoftwareRenderer, got {difference}"
    );

    // Also verify compose_inspector_overlay at scale=2.0 with partial damage rects
    let mut partial_scene = scene2;
    partial_scene.damage_rectangles = vec![DamageRect {
        x: 0,
        y: 0,
        width: 16,
        height: 16,
    }];
    compose_inspector_overlay(
        &mut partial_scene,
        &snapshot_with_heat,
        Some(plus_id),
        true,
        true,
        2.0,
    );
    assert!(
        partial_scene.damage_rectangles.len() >= 2,
        "partial damage scene must append overlay damage rect"
    );
    let mut software_hidpi = SoftwareRenderer::default();
    let mut hidpi_pixels = vec![0u8; byte_length];
    software_hidpi
        .render_to_pixels(&partial_scene, size, clear, &mut hidpi_pixels)
        .expect("render scale=2.0 overlay scene without panics");
}

#[test]
fn inspector_drop_node_clip_hit_test_heatmap_decay_and_json_escaping() {
    let mut inspector = UiInspector::with_heatmap(DamageHeatmap::new(0.5, 0.4));

    ingest_clipped_tree_and_check_hit_test_and_json(&mut inspector);
    retain_drop_and_decay_heatmap(&mut inspector);
    malformed_streams_leave_state_intact(&mut inspector);
}

fn ingest_clipped_tree_and_check_hit_test_and_json(inspector: &mut UiInspector) {
    // Frame 1: parent(1) -> clipped container(2) -> child_a(3, retained next) & child_b(4, dropped next)
    let frame1_paint = vec![
        PaintOp::BeginNode {
            node_id: 1,
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 300.0,
            test_id: String::from("root"),
        },
        PaintOp::PushClip {
            bounds: [10.0, 10.0, 100.0, 100.0],
            radii: [0.0; 4],
        },
        PaintOp::PushTransform {
            scale: 1.0,
            translate_x: 0.0,
            translate_y: 0.0,
            pivot_x: 0.0,
            pivot_y: 0.0,
        },
        PaintOp::BeginNode {
            node_id: 3,
            x: 20.0,
            y: 20.0,
            width: 150.0, // extends past clip right edge x=110
            height: 40.0,
            test_id: String::from("child\"a\\quote\nline"),
        },
        PaintOp::FillQuad {
            bounds: [20.0, 20.0, 150.0, 40.0],
            background: [1.0; 4],
            border_color: [0.0; 4],
            border_widths: [0.0; 4],
            radii: [0.0; 4],
        },
        PaintOp::DrawGlyphSpan {
            x: 24.0,
            y: 36.0,
            font_id: 0,
            size: 14.0,
            color_rgba8: 0xFFFF_FFFF,
            span_flags: 0,
            text: String::from("Hello"),
            advances: vec![8.0; 5],
        },
        PaintOp::EndNode,
        PaintOp::PopTransform,
        PaintOp::PopClip,
        PaintOp::BeginNode {
            node_id: 4,
            x: 200.0,
            y: 200.0,
            width: 80.0,
            height: 40.0,
            test_id: String::from("ephemeral"),
        },
        PaintOp::EndNode,
        PaintOp::EndNode,
    ];
    let frame1_a11y = vec![
        A11yDiffOp::SetRoot {
            root_id: 1,
            focus_id: 3,
        },
        A11yDiffOp::UpsertNode {
            node_id: 3,
            parent_id: 1,
            role: A11Y_ROLE_BUTTON,
            flags: 3,
            bounds: [20.0, 20.0, 150.0, 40.0],
            children: Vec::new(),
            label: String::from("Quote \"test\"\t\\ok\x01"),
            value: String::new(),
        },
    ];
    // Two overlapping damage rects of 100x100 overlapping by 50x100 -> union area = 15000 / 120000 = 0.125
    let damage_overlap = [
        DamageRect {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
        },
        DamageRect {
            x: 50,
            y: 0,
            width: 100,
            height: 100,
        },
    ];

    let snapshot1 = inspector
        .ingest_frame(
            1,
            2.0,
            400,
            300,
            &frame1_paint,
            &frame1_a11y,
            &damage_overlap,
        )
        .expect("f1");
    assert_eq!(snapshot1.metrics.total_nodes, 3);
    assert!(
        (snapshot1.metrics.damage_area_ratio - 0.125).abs() < 1e-4,
        "overlapping damage union must be 0.125, got {}",
        snapshot1.metrics.damage_area_ratio
    );
    assert!(!snapshot1.metrics.is_full_damage);

    let node3 = inspector.node(3).expect("node 3");
    assert_eq!(node3.clip_bounds, Some([10.0, 10.0, 100.0, 100.0]));
    assert_eq!(node3.transform_depth, 1);
    assert_eq!(node3.primitives.quads, 1);
    assert_eq!(node3.primitives.text_runs, 1);
    assert!(node3.focused);

    // Hit test inside clip hits [3, 1]; hit test outside clip (x=130, inside raw bounds 20..170) only hits [1]!
    assert_eq!(inspector.hit_test(50.0, 30.0), vec![3, 1]);
    assert_eq!(inspector.hit_test(130.0, 30.0), vec![1]);
    assert_eq!(inspector.hit_test(220.0, 220.0), vec![4, 1]);

    // JSON escaping for quotes, backslashes, newlines, tabs, control chars
    let json = inspector.to_json_summary();
    JsonParser::validate(&json)
        .unwrap_or_else(|error| panic!("JSON escape failure ({error}): {json}"));
    assert!(json.contains("\\\"test\\\"\\t\\\\ok\\u0001"));
}

fn retain_drop_and_decay_heatmap(inspector: &mut UiInspector) {
    // Frame 2: Retain node 3 at shifted origin (30, 40), DropNode(4), accumulate heat on rect (0,0,100,100)
    let frame2_paint = vec![
        PaintOp::BeginNode {
            node_id: 1,
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 300.0,
            test_id: String::from("root"),
        },
        PaintOp::RetainNode {
            node_id: 3,
            x: 30.0,
            y: 40.0,
        },
        PaintOp::EndNode,
        PaintOp::DropNode { node_id: 4 },
    ];
    let damage_repeat = [DamageRect {
        x: 0,
        y: 0,
        width: 100,
        height: 100,
    }];
    let snapshot2 = inspector
        .ingest_frame(2, 1.0, 400, 300, &frame2_paint, &[], &damage_repeat)
        .expect("f2");
    assert_eq!(snapshot2.metrics.total_nodes, 2);
    assert_eq!(snapshot2.metrics.retained_nodes, 1);
    assert_eq!(snapshot2.metrics.rebuilt_nodes, 1);
    assert!(snapshot2.metrics.dropped_nodes >= 1);
    assert!(inspector.node(4).is_none(), "dropped node 4 must be removed");
    assert_eq!(inspector.hit_test(220.0, 220.0), vec![1]);
    assert_eq!(inspector.node(3).unwrap().bounds, [30.0, 40.0, 150.0, 40.0]);

    // Heatmap accumulation: (0,0,100,100) decayed 0.4*0.5=0.2 + 0.4 = 0.6 (hits=2), while (50,0,100,100) decayed to 0.2
    let repeated_heat = inspector
        .heatmap()
        .entries()
        .iter()
        .find(|entry| entry.rectangle == damage_repeat[0])
        .expect("repeated damage rect in heatmap");
    assert_eq!(repeated_heat.hits, 2);
    assert!((repeated_heat.heat - 0.6).abs() < 1e-5);

    // Frame 3: Idle (no damage rects) -> heatmap decays strictly downward
    let peak_before = inspector.heatmap().max_heat();
    inspector
        .ingest_frame(3, 0.5, 400, 300, &frame2_paint[..3], &[], &[])
        .expect("f3");
    let peak_after = inspector.heatmap().max_heat();
    assert!(
        peak_after < peak_before,
        "heatmap peak must decay on idle frame: before={peak_before}, after={peak_after}"
    );
}

fn malformed_streams_leave_state_intact(inspector: &mut UiInspector) {
    // Malformed streams must return InspectorError and leave inspector state intact
    let bad_error = inspector
        .ingest_frame(4, 1.0, 400, 300, &[PaintOp::EndNode], &[], &[])
        .expect_err("unbalanced EndNode must fail");
    assert!(matches!(bad_error, InspectorError::UnbalancedOp { .. }));
    let bad_retain = inspector
        .ingest_frame(
            4,
            1.0,
            400,
            300,
            &[PaintOp::RetainNode {
                node_id: 999,
                x: 0.0,
                y: 0.0,
            }],
            &[],
            &[],
        )
        .expect_err("unknown RetainNode must fail");
    assert!(matches!(bad_retain, InspectorError::InvalidRetain { .. }));
    // Previous state preserved transactionally
    assert_eq!(inspector.last_metrics().frame_id, 3);
    assert!(inspector.node(3).is_some());
}

#[test]
fn inspector_heatmap_eviction_and_json_extreme_floats_and_contains_point() {
    // 1. Standalone DamageHeatmap sanitization & >256 eviction ordering
    let mut heatmap = DamageHeatmap::new(f32::NAN, f32::INFINITY);
    let mut many_rectangles = Vec::with_capacity(300);
    for i in 0..300i32 {
        many_rectangles.push(DamageRect {
            x: i * 4,
            y: 0,
            width: 4,
            height: 4,
        });
    }
    heatmap.record_frame(1, &many_rectangles);
    assert_eq!(heatmap.entries().len(), 256);
    assert!(heatmap.max_heat() > 0.34 && heatmap.max_heat() <= 0.36);

    // Hit rect #0 again on frame 2 -> must rise to top heat (>0.6) and stay retained after eviction
    heatmap.record_frame(2, &[many_rectangles[0]]);
    assert!(heatmap.max_heat() > 0.60);
    let hottest = heatmap
        .entries()
        .iter()
        .find(|entry| entry.rectangle == many_rectangles[0])
        .expect("hot rect preserved");
    assert_eq!(hottest.hits, 2);
    assert_eq!(hottest.last_frame_id, 2);

    // 2. Extreme / non-finite floats in JSON & text export + InspectorNode::contains_point
    let mut inspector = UiInspector::new();
    let operations = vec![
        PaintOp::PushClip {
            bounds: [0.0, 0.0, 100.0, 100.0],
            radii: [0.0; 4],
        },
        PaintOp::BeginNode {
            node_id: 1,
            x: 10.0,
            y: 10.0,
            width: 200.0,
            height: 50.0,
            test_id: String::new(),
        },
        PaintOp::EndNode,
        PaintOp::PopClip,
        PaintOp::BeginNode {
            node_id: 2,
            x: -0.0,
            y: 1.0e-40,
            width: 1.0e20,
            height: f32::INFINITY,
            test_id: String::from("extreme"),
        },
        PaintOp::EndNode,
    ];
    let snapshot = inspector
        .ingest_frame(1, f32::NAN, 300, 200, &operations, &[], &[])
        .expect("ingest extreme floats");
    assert_eq!(snapshot.metrics.frame_time_milliseconds, 0.0);

    let node1 = snapshot.node(1).unwrap();
    assert!(node1.contains_point(50.0, 30.0));
    assert!(!node1.contains_point(150.0, 30.0)); // clipped out
    assert!(!node1.contains_point(f32::NAN, 30.0));

    let json = inspector.to_json_summary();
    JsonParser::validate(&json)
        .unwrap_or_else(|error| panic!("invalid JSON on extreme floats ({error}): {json}"));

    let text = inspector.format_tree_text();
    assert!(text.contains("testId=\"-\""));
    assert!(text.contains("testId=\"extreme\""));
}

#[test]
fn inspector_wide_and_duplicate_edge_traversals_no_truncation() {
    let mut inspector = UiInspector::new();

    // Frame 1: Root #1 with 60 distinct children #2..=#61
    let mut frame1 = vec![PaintOp::BeginNode {
        node_id: 1,
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
        test_id: String::from("root"),
    }];
    for id in 2u64..=61u64 {
        frame1.push(PaintOp::BeginNode {
            node_id: id,
            x: (id as f32) * 10.0,
            y: 20.0,
            width: 8.0,
            height: 20.0,
            test_id: format!("c{id}"),
        });
        frame1.push(PaintOp::EndNode);
    }
    frame1.push(PaintOp::EndNode);
    let snapshot1 = inspector
        .ingest_frame(1, 1.0, 800, 600, &frame1, &[], &[])
        .expect("frame 1");
    assert_eq!(snapshot1.metrics.total_nodes, 61);

    // Text dump must have 62 lines (1 header + 61 nodes) and valid JSON with all 61 nodes
    let text = inspector.format_tree_text();
    assert_eq!(text.lines().count(), 62, "truncated text dump:\n{text}");
    let json = inspector.to_json_summary();
    JsonParser::validate(&json).unwrap_or_else(|error| panic!("invalid JSON ({error}): {json}"));
    assert!(json.contains("\"node_id\":61,"));

    // Hit test on the 60th child (#61)
    assert_eq!(inspector.hit_test(614.0, 25.0), vec![61, 1]);

    // Also verify InspectorSnapshot::hit_test handles 40x duplicate child edges without truncation
    let mut duplicate_snapshot = snapshot1.clone();
    if let Some(root) = duplicate_snapshot.nodes.get_mut(&1) {
        let mut duplicate_children = vec![61u64];
        duplicate_children.extend(std::iter::repeat_n(2u64, 40));
        root.children = duplicate_children;
    }
    assert_eq!(duplicate_snapshot.hit_test(614.0, 25.0), vec![61, 1]);

    // Frame 2: Retain(1, x=50) -> child #61 must shift by +50 and update last_frame_id=2
    inspector
        .ingest_frame(
            2,
            1.0,
            800,
            600,
            &[PaintOp::RetainNode {
                node_id: 1,
                x: 50.0,
                y: 0.0,
            }],
            &[],
            &[],
        )
        .expect("frame 2");
    let node61 = inspector.node(61).expect("node 61 present");
    assert_eq!(node61.bounds[0], 660.0);
    assert_eq!(node61.last_frame_id, 2);

    // Batch 3: Begin 1 { Begin 61 { Retain 1 } } -> open ancestor cycle error
    let error = inspector
        .ingest_frame(
            3,
            1.0,
            800,
            600,
            &[
                PaintOp::BeginNode {
                    node_id: 1,
                    x: 50.0,
                    y: 0.0,
                    width: 800.0,
                    height: 600.0,
                    test_id: String::from("root"),
                },
                PaintOp::BeginNode {
                    node_id: 61,
                    x: 660.0,
                    y: 20.0,
                    width: 8.0,
                    height: 20.0,
                    test_id: String::from("c61"),
                },
                PaintOp::RetainNode {
                    node_id: 1,
                    x: 50.0,
                    y: 0.0,
                },
                PaintOp::EndNode,
                PaintOp::EndNode,
            ],
            &[],
            &[],
        )
        .expect_err("ancestor cycle must be rejected");
    assert!(matches!(error, InspectorError::InvalidRetain { .. }));

    // Batch 4: DropNode 1 -> all 61 nodes removed cleanly
    let snapshot4 = inspector
        .ingest_frame(
            4,
            1.0,
            800,
            600,
            &[PaintOp::DropNode { node_id: 1 }],
            &[],
            &[],
        )
        .expect("drop node 1");
    assert_eq!(snapshot4.metrics.total_nodes, 0);
}

#[test]
fn inspector_json_f32_shortest_round_trip_and_rust_parity() {
    let mut exact_cases: Vec<f32> = vec![
        0.0,
        -0.0,
        16_777_216.0,
        1234.5677,
        1920.3333,
        0.33333334,
        10_000_000_000.0,
        0.0000001,
        f32::from_bits(1),
        f32::from_bits(2),
        f32::from_bits(0x007f_ffff),
        f32::MIN_POSITIVE,
        f32::MAX,
        -f32::MAX,
        1.0e20,
        3.4e38,
        f32::from_bits(0x3fc0_8000), // exact 1.50390625 -> Rust formats as "1.5039063"
    ];
    // Add 200 deterministic pseudo-random floats in [0, 4000)
    let mut random_state: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..200 {
        random_state = random_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let unit_value = ((random_state >> 40) as u32) as f32 / ((1u32 << 24) as f32);
        exact_cases.push(unit_value * 4000.0);
    }

    // Verify exact cases 4 at a time via node bounds in JSON export
    for chunk in exact_cases.chunks(4) {
        let bound_x = chunk[0];
        let bound_y = *chunk.get(1).unwrap_or(&0.0);
        let bound_width = *chunk.get(2).unwrap_or(&1.0);
        let bound_height = *chunk.get(3).unwrap_or(&1.0);

        let mut inspector = UiInspector::new();
        inspector
            .ingest_frame(
                1,
                0.0,
                800,
                600,
                &[
                    PaintOp::BeginNode {
                        node_id: 1,
                        x: bound_x,
                        y: bound_y,
                        width: bound_width,
                        height: bound_height,
                        test_id: String::from("f"),
                    },
                    PaintOp::EndNode,
                ],
                &[],
                &[],
            )
            .expect("ingest float chunk");

        let json = inspector.to_json_summary();
        JsonParser::validate(&json)
            .unwrap_or_else(|error| panic!("invalid JSON ({error}): {json}"));

        let expected_bounds = format!("\"bounds\":[{bound_x},{bound_y},{bound_width},{bound_height}]");
        assert!(
            json.contains(&expected_bounds),
            "JSON bounds mismatch: expected `{expected_bounds}` in `{json}`"
        );

        // Also confirm each formatted token parses back to identical f32 bit pattern
        for &value in &[bound_x, bound_y, bound_width, bound_height] {
            let formatted = format!("{value}");
            assert!(!formatted.contains('e') && !formatted.contains('E'));
            let parsed: f32 = formatted.parse().expect("parse formatted f32");
            assert_eq!(
                parsed.to_bits(),
                value.to_bits(),
                "round-trip bit mismatch for {value}"
            );
        }
    }
}

#[test]
fn inspector_text_dump_large_floats_and_unicode_debug_escaping() {
    let mut inspector = UiInspector::new();
    let label = "pua\u{E700}zwsp\u{200B}nbsp\u{00A0}ls\u{2028}bom\u{FEFF}nel\u{0085}comb:e\u{0301}";
    let value = "val\u{200B}\u{E700}\u{0085}e\u{0301}";
    let frame_time: f32 = 1.0e20;
    let x: f32 = 1.0e20;
    let y: f32 = -3.4e38;
    let width: f32 = 3.4e38;
    let height: f32 = f32::MAX;

    inspector
        .ingest_frame(
            1,
            frame_time,
            640,
            480,
            &[
                PaintOp::BeginNode {
                    node_id: 7,
                    x,
                    y,
                    width,
                    height,
                    test_id: String::from("unicode.giant"),
                },
                PaintOp::EndNode,
            ],
            &[A11yDiffOp::UpsertNode {
                node_id: 7,
                parent_id: 0,
                role: A11Y_ROLE_BUTTON,
                flags: 0,
                bounds: [x, y, width, height],
                label: String::from(label),
                value: String::from(value),
                children: Vec::new(),
            }],
            &[],
        )
        .expect("ingest unicode + giant floats");

    let text = inspector.format_tree_text();
    let expected_time = format!("time={frame_time:.2}ms");
    let expected_bounds = format!("bounds=({x:.1},{y:.1},{width:.1}x{height:.1})");
    let expected_label = format!(" label={label:?}");
    let expected_value = format!(" value={value:?}");

    assert!(text.contains(&expected_time), "missing `{expected_time}` in:\n{text}");
    assert!(text.contains(&expected_bounds), "missing `{expected_bounds}` in:\n{text}");
    assert!(text.contains(&expected_label), "missing `{expected_label}` in:\n{text}");
    assert!(text.contains(&expected_value), "missing `{expected_value}` in:\n{text}");
    assert!(text.contains("\\u{e700}"), "expected \\u{{e700}} escape in:\n{text}");
    assert!(text.contains("\\u{200b}"), "expected \\u{{200b}} escape in:\n{text}");
    assert!(text.contains("\\u{a0}"), "expected \\u{{a0}} escape in:\n{text}");
    assert!(text.contains("\\u{2028}"), "expected \\u{{2028}} escape in:\n{text}");
    assert!(text.contains("\\u{feff}"), "expected \\u{{feff}} escape in:\n{text}");
    assert!(text.contains("\\u{85}"), "expected \\u{{85}} escape in:\n{text}");
}

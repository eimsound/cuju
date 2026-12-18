//! Retained descendants, clips, reparenting, drops, and empty damage.

use cuju_platform::{A11yDiffOp, PaintOp};
use cuju_testing::{InspectorError, UiInspector};

use crate::A11Y_ROLE_BUTTON;

#[test]
fn inspector_retained_descendants_clips_reparenting_drops_and_empty_damage() {
    let mut inspector = UiInspector::new();

    ingest_clipped_tree_with_a11y_height(&mut inspector);
    retain_shifted_past_removed_clip_and_reparent(&mut inspector);
    reenter_then_widen_enclosing_clip(&mut inspector);
    idle_frame_then_reparent_after_end_node(&mut inspector);
    reject_active_subtree_drop_and_duplicate_retain(&mut inspector);
    nan_clip_collapses_to_empty();
}

fn ingest_clipped_tree_with_a11y_height(inspector: &mut UiInspector) {
    // Frame 1:
    //   1 (root)
    //     PushClip(C_outer: 10,10,100,100)
    //       2 (container @ 20,20,200,200)
    //         PushClip(C_inner: 25,25,80,80)
    //         PushTransform
    //         PushLayer
    //           3 (leaf @ 30,30,50,40, degenerate paint height fixed via A11y!)
    //           4 (sibling @ 40,80,30,20)
    //         PopLayer
    //         PopTransform
    //         PopClip
    //     PopClip
    //     5 (old_parent @ 200,20,100,100)
    //       6 (reparent_me @ 210,30,40,20)
    let frame1_paint = vec![
        PaintOp::BeginNode {
            node_id: 1,
            x: 0.0,
            y: 0.0,
            width: 600.0,
            height: 400.0,
            test_id: String::from("root"),
        },
        PaintOp::PushClip {
            bounds: [10.0, 10.0, 100.0, 100.0],
            radii: [0.0; 4],
        },
        PaintOp::BeginNode {
            node_id: 2,
            x: 20.0,
            y: 20.0,
            width: 200.0,
            height: 200.0,
            test_id: String::from("container"),
        },
        PaintOp::PushClip {
            bounds: [25.0, 25.0, 80.0, 80.0],
            radii: [0.0; 4],
        },
        PaintOp::PushTransform {
            scale: 1.0,
            translate_x: 0.0,
            translate_y: 0.0,
            pivot_x: 0.0,
            pivot_y: 0.0,
        },
        PaintOp::PushLayer {
            opacity: 0.8,
            bounds: [25.0, 25.0, 80.0, 80.0],
            radii: [0.0; 4],
            blur_sigma: 0.0,
        },
        PaintOp::BeginNode {
            node_id: 3,
            x: 30.0,
            y: 30.0,
            width: 50.0,
            height: 0.0, // degenerate paint height -> adopted from A11y
            test_id: String::from("leaf"),
        },
        PaintOp::EndNode,
        PaintOp::BeginNode {
            node_id: 4,
            x: 40.0,
            y: 80.0,
            width: 30.0,
            height: 20.0,
            test_id: String::from("sibling"),
        },
        PaintOp::EndNode,
        PaintOp::PopLayer,
        PaintOp::PopTransform,
        PaintOp::PopClip,
        PaintOp::EndNode,
        PaintOp::PopClip,
        PaintOp::BeginNode {
            node_id: 5,
            x: 200.0,
            y: 20.0,
            width: 100.0,
            height: 100.0,
            test_id: String::from("old_parent"),
        },
        PaintOp::BeginNode {
            node_id: 6,
            x: 210.0,
            y: 30.0,
            width: 40.0,
            height: 20.0,
            test_id: String::from("reparent_me"),
        },
        PaintOp::EndNode,
        PaintOp::EndNode,
        PaintOp::EndNode,
    ];
    let frame1_a11y = vec![A11yDiffOp::UpsertNode {
        node_id: 3,
        parent_id: 2,
        role: A11Y_ROLE_BUTTON,
        flags: 3,
        bounds: [30.0, 30.0, 50.0, 40.0],
        children: Vec::new(),
        label: String::from("Leaf"),
        value: String::new(),
    }];

    let snapshot1 = inspector
        .ingest_frame(1, 1.0, 600, 400, &frame1_paint, &frame1_a11y, &[])
        .expect("frame 1");
    assert_eq!(snapshot1.metrics.total_nodes, 6);
    assert_eq!(
        inspector.node(2).unwrap().clip_bounds,
        Some([10.0, 10.0, 100.0, 100.0])
    );
    assert_eq!(inspector.node(3).unwrap().bounds, [30.0, 30.0, 50.0, 40.0]);
    assert_eq!(
        inspector.node(3).unwrap().clip_bounds,
        Some([25.0, 25.0, 80.0, 80.0])
    );
    assert_eq!(inspector.node(3).unwrap().transform_depth, 1);
    assert_eq!(inspector.node(3).unwrap().layer_depth, 1);
}

fn retain_shifted_past_removed_clip_and_reparent(inspector: &mut UiInspector) {
    // Frame 2:
    // - Enclosing PushClip(C_outer) REMOVED!
    // - Container(2) retained shifted by (+150, +60) -> completely past old C_outer (10..110)!
    // - Child(6) reparented from omitted OldParent(5) directly under Root(1)!
    // - DropNode(5) after EndNode(1) + DropNode(9999) unknown -> exact dropped_nodes == 1 (no double count!)
    // - Empty damage_rects with partial retention + rebuild/drop -> is_full_damage == true, ratio == 1.0!
    let frame2_paint = vec![
        PaintOp::BeginNode {
            node_id: 1,
            x: 0.0,
            y: 0.0,
            width: 600.0,
            height: 400.0,
            test_id: String::from("root"),
        },
        PaintOp::RetainNode {
            node_id: 2,
            x: 170.0, // +150
            y: 80.0,  // +60
        },
        PaintOp::RetainNode {
            node_id: 6,
            x: 300.0,
            y: 120.0,
        },
        PaintOp::EndNode,
        PaintOp::DropNode { node_id: 5 },
        PaintOp::DropNode { node_id: 9999 },
    ];
    let snapshot2 = inspector
        .ingest_frame(2, 1.0, 600, 400, &frame2_paint, &[], &[])
        .expect("frame 2");

    assert_eq!(snapshot2.metrics.total_nodes, 5);
    assert_eq!(snapshot2.metrics.rebuilt_nodes, 1);
    assert_eq!(snapshot2.metrics.retained_nodes, 4); // 2, 3, 4, 6
    assert_eq!(
        snapshot2.metrics.dropped_nodes, 1,
        "dropped_nodes must be exactly 1 (no double count for EndNode+DropNode(5) or unknown 9999)"
    );
    assert!(
        snapshot2.metrics.is_full_damage && (snapshot2.metrics.damage_area_ratio - 1.0).abs() < 1e-6,
        "empty damage_rects with partial retention + rebuild/drop must report full damage"
    );

    // Enclosing clip removed -> container 2 has clip_bounds = None; leaf 3 shifted by (+150,+60)
    // keeps its shifted internal clip [175, 85, 80, 80] and relative depths (1, 1)!
    let node2 = inspector.node(2).expect("node 2");
    assert_eq!(node2.clip_bounds, None);
    assert_eq!(node2.transform_depth, 0);
    assert_eq!(node2.layer_depth, 0);
    assert_eq!(node2.bounds, [170.0, 80.0, 200.0, 200.0]);

    let node3 = inspector.node(3).expect("node 3");
    assert_eq!(
        node3.bounds,
        [180.0, 90.0, 50.0, 40.0],
        "RetainNode shift with empty a11y_ops must shift leaf bounds without overwriting from stale A11y"
    );
    assert_eq!(node3.clip_bounds, Some([175.0, 85.0, 80.0, 80.0]));
    assert_eq!(node3.transform_depth, 1);
    assert_eq!(node3.layer_depth, 1);
    // Hit test at shifted leaf center (205, 110) succeeds (was outside old C_outer 10..110!)
    assert_eq!(inspector.hit_test(205.0, 110.0), vec![3, 2, 1]);

    // Reparented node 6 survived while old parent 5 was removed!
    assert!(inspector.node(5).is_none());
    let node6 = inspector.node(6).expect("reparented node 6 must survive");
    assert_eq!(node6.parent_id, Some(1));
    assert_eq!(node6.bounds, [300.0, 120.0, 40.0, 20.0]);
}

fn reenter_then_widen_enclosing_clip(inspector: &mut UiInspector) {
    // Frame 3: Re-enter enclosing PushClip(C_wide: 160, 80, 60, 100) + enclosing PushTransform!
    let frame3_paint = vec![
        PaintOp::BeginNode {
            node_id: 1,
            x: 0.0,
            y: 0.0,
            width: 600.0,
            height: 400.0,
            test_id: String::from("root"),
        },
        PaintOp::PushClip {
            bounds: [160.0, 80.0, 60.0, 100.0],
            radii: [0.0; 4],
        },
        PaintOp::PushTransform {
            scale: 1.0,
            translate_x: 0.0,
            translate_y: 0.0,
            pivot_x: 0.0,
            pivot_y: 0.0,
        },
        PaintOp::RetainNode {
            node_id: 2,
            x: 170.0,
            y: 80.0,
        },
        PaintOp::PopTransform,
        PaintOp::PopClip,
        PaintOp::RetainNode {
            node_id: 6,
            x: 300.0,
            y: 120.0,
        },
        PaintOp::EndNode,
    ];
    let _snapshot3 = inspector
        .ingest_frame(3, 1.0, 600, 400, &frame3_paint, &[], &[])
        .expect("frame 3");
    assert_eq!(
        inspector.node(2).unwrap().clip_bounds,
        Some([160.0, 80.0, 60.0, 100.0])
    );
    assert_eq!(inspector.node(2).unwrap().transform_depth, 1);
    // Intersection of C_wide [160..220, 80..180] and shifted C_inner [175..255, 85..165]
    // = [175..220, 85..165] => [175, 85, 45, 80]
    assert_eq!(
        inspector.node(3).unwrap().clip_bounds,
        Some([175.0, 85.0, 45.0, 80.0])
    );
    assert_eq!(inspector.node(3).unwrap().transform_depth, 2);
    assert_eq!(inspector.node(3).unwrap().layer_depth, 1);

    // Frame 4: Widen enclosing PushClip to [160, 80, 200, 200] -> clip widens cleanly back to full C_inner!
    let frame4_paint = vec![
        PaintOp::BeginNode {
            node_id: 1,
            x: 0.0,
            y: 0.0,
            width: 600.0,
            height: 400.0,
            test_id: String::from("root"),
        },
        PaintOp::PushClip {
            bounds: [160.0, 80.0, 200.0, 200.0],
            radii: [0.0; 4],
        },
        PaintOp::RetainNode {
            node_id: 2,
            x: 170.0,
            y: 80.0,
        },
        PaintOp::PopClip,
        PaintOp::RetainNode {
            node_id: 6,
            x: 300.0,
            y: 120.0,
        },
        PaintOp::EndNode,
    ];
    inspector
        .ingest_frame(4, 1.0, 600, 400, &frame4_paint, &[], &[])
        .expect("frame 4 widen");
    assert_eq!(
        inspector.node(2).unwrap().clip_bounds,
        Some([160.0, 80.0, 200.0, 200.0])
    );
    assert_eq!(
        inspector.node(3).unwrap().clip_bounds,
        Some([175.0, 85.0, 80.0, 80.0])
    );
}

fn idle_frame_then_reparent_after_end_node(inspector: &mut UiInspector) {
    // Frame 5: Truly idle frame (empty paint_ops + empty damage_rects) -> NOT full damage
    let snapshot5 = inspector
        .ingest_frame(5, 0.2, 600, 400, &[], &[], &[])
        .expect("frame 5 idle");
    assert_eq!(snapshot5.metrics.rebuilt_nodes, 0);
    assert_eq!(snapshot5.metrics.retained_nodes, 0);
    assert_eq!(snapshot5.metrics.dropped_nodes, 0);
    assert!(!snapshot5.metrics.is_full_damage);
    assert_eq!(snapshot5.metrics.damage_area_ratio, 0.0);

    // Frame 6: Reparent child 4 out of rebuilt parent 2 AFTER EndNode(2), plus build-then-drop count invariant
    let frame6_paint = vec![
        PaintOp::BeginNode {
            node_id: 1,
            x: 0.0,
            y: 0.0,
            width: 600.0,
            height: 400.0,
            test_id: String::from("root"),
        },
        PaintOp::BeginNode {
            node_id: 2,
            x: 170.0,
            y: 80.0,
            width: 200.0,
            height: 200.0,
            test_id: String::from("container"),
        },
        PaintOp::RetainNode {
            node_id: 3,
            x: 180.0,
            y: 90.0,
        },
        PaintOp::EndNode,
        // Node 4 was previously under 2 and is retained under 1 AFTER EndNode(2)!
        PaintOp::RetainNode {
            node_id: 4,
            x: 400.0,
            y: 200.0,
        },
        PaintOp::RetainNode {
            node_id: 6,
            x: 300.0,
            y: 120.0,
        },
        PaintOp::BeginNode {
            node_id: 7,
            x: 10.0,
            y: 10.0,
            width: 20.0,
            height: 20.0,
            test_id: String::from("temp"),
        },
        PaintOp::EndNode,
        PaintOp::DropNode { node_id: 7 },
        PaintOp::EndNode,
    ];
    let snapshot6 = inspector
        .ingest_frame(6, 1.0, 600, 400, &frame6_paint, &[], &[])
        .expect("frame 6");
    assert!(
        inspector.node(4).is_some(),
        "post-EndNode reparented node 4 must survive"
    );
    assert_eq!(inspector.node(4).unwrap().parent_id, Some(1));
    assert!(
        inspector.node(7).is_none(),
        "dropped temp node 7 must be absent"
    );
    assert!(
        snapshot6.metrics.rebuilt_nodes + snapshot6.metrics.retained_nodes
            <= snapshot6.metrics.total_nodes,
        "rebuilt + retained must never exceed total_nodes after DropNode"
    );
}

fn reject_active_subtree_drop_and_duplicate_retain(inspector: &mut UiInspector) {
    // Active-subtree DropNode rejection: dropping ancestor 2 while descendant 3 is open on stack!
    let bad_drop = inspector
        .ingest_frame(
            7,
            1.0,
            600,
            400,
            &[
                PaintOp::BeginNode {
                    node_id: 1,
                    x: 0.0,
                    y: 0.0,
                    width: 600.0,
                    height: 400.0,
                    test_id: String::from("root"),
                },
                PaintOp::BeginNode {
                    node_id: 2,
                    x: 0.0,
                    y: 0.0,
                    width: 200.0,
                    height: 200.0,
                    test_id: String::from("container"),
                },
                PaintOp::BeginNode {
                    node_id: 3,
                    x: 0.0,
                    y: 0.0,
                    width: 50.0,
                    height: 40.0,
                    test_id: String::from("leaf"),
                },
                PaintOp::DropNode { node_id: 2 },
                PaintOp::EndNode,
                PaintOp::EndNode,
                PaintOp::EndNode,
            ],
            &[],
            &[],
        )
        .expect_err("DropNode on ancestor of active open node must fail");
    assert!(matches!(bad_drop, InspectorError::InvalidDrop { node_id: 2, .. }));

    // Duplicate node_id in the same frame must be rejected
    let duplicate_error = inspector
        .ingest_frame(
            7,
            1.0,
            600,
            400,
            &[
                PaintOp::BeginNode {
                    node_id: 1,
                    x: 0.0,
                    y: 0.0,
                    width: 600.0,
                    height: 400.0,
                    test_id: String::from("root"),
                },
                PaintOp::RetainNode {
                    node_id: 6,
                    x: 300.0,
                    y: 120.0,
                },
                PaintOp::RetainNode {
                    node_id: 6,
                    x: 300.0,
                    y: 120.0,
                },
                PaintOp::EndNode,
            ],
            &[],
            &[],
        )
        .expect_err("duplicate RetainNode in same frame must fail");
    assert!(matches!(
        duplicate_error,
        InspectorError::InvalidRetain { node_id: 6, .. }
    ));
}

fn nan_clip_collapses_to_empty() {
    // NaN PushClip must collapse clip_bounds to empty (not preserve parent clip)
    let mut nan_inspector = UiInspector::new();
    nan_inspector
        .ingest_frame(
            1,
            1.0,
            200,
            200,
            &[
                PaintOp::PushClip {
                    bounds: [0.0, 0.0, 200.0, 200.0],
                    radii: [0.0; 4],
                },
                PaintOp::PushClip {
                    bounds: [f32::NAN, 0.0, 100.0, 100.0],
                    radii: [0.0; 4],
                },
                PaintOp::BeginNode {
                    node_id: 1,
                    x: 10.0,
                    y: 10.0,
                    width: 50.0,
                    height: 50.0,
                    test_id: String::from("nan_clipped"),
                },
                PaintOp::EndNode,
                PaintOp::PopClip,
                PaintOp::PopClip,
            ],
            &[],
            &[],
        )
        .expect("NaN clip frame");
    assert_eq!(
        nan_inspector.node(1).unwrap().clip_bounds,
        Some([0.0, 0.0, 0.0, 0.0])
    );
    assert!(nan_inspector.hit_test(25.0, 25.0).is_empty());
}

//! AccessKit bridge diffs and action forwarding.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use accesskit::{Action, ActionData, ActionRequest, Live, NodeId, Role, TreeId};
use cuju_platform::{A11yDiffOp, AccessibilityBridge, InputEvent};

use crate::tests::support::TestWaker;
use crate::{
    A11Y_ACTION_CLICK, A11Y_ACTION_SET_VALUE, A11Y_FLAG_CLICKABLE, A11Y_FLAG_CONTEXT_MENU,
    A11Y_FLAG_FOCUSABLE, A11Y_ROLE_ALERT, A11Y_ROLE_BUTTON, A11Y_ROLE_GROUP, A11Y_ROLE_LABEL,
    A11Y_ROLE_STATUS, A11Y_ROLE_TEXT_INPUT, A11Y_ROLE_WINDOW, LinuxAccessibilityBridge,
};

#[test]
fn accessibility_bridge_applies_diffs_and_forwards_actions() {
    let waker = Arc::new(TestWaker {
        wakes: AtomicUsize::new(0),
    });
    let mut bridge = LinuxAccessibilityBridge::new_headless(Some(waker.clone()));

    bridge
        .apply_diff(&[
            A11yDiffOp::SetRoot {
                root_id: 1,
                focus_id: 2,
            },
            A11yDiffOp::UpsertNode {
                node_id: 1,
                parent_id: 0,
                role: A11Y_ROLE_WINDOW,
                flags: 0,
                bounds: [0.0, 0.0, 800.0, 600.0],
                children: vec![2, 3, 999], // 999 is missing -> must be filtered out safely
                label: String::from("Cuju Gallery"),
                value: String::new(),
            },
            A11yDiffOp::UpsertNode {
                node_id: 2,
                parent_id: 1,
                role: A11Y_ROLE_BUTTON,
                flags: A11Y_FLAG_FOCUSABLE | A11Y_FLAG_CLICKABLE,
                bounds: [20.0, 30.0, 120.0, 40.0],
                children: vec![1], // cycle back to root -> must be prevented safely
                label: String::from("Increment"),
                value: String::new(),
            },
            A11yDiffOp::UpsertNode {
                node_id: 3,
                parent_id: 1,
                role: A11Y_ROLE_TEXT_INPUT,
                flags: A11Y_FLAG_FOCUSABLE,
                bounds: [20.0, 80.0, 240.0, 32.0],
                children: vec![],
                label: String::from("Name"),
                value: String::from("Alice"),
            },
            A11yDiffOp::UpsertNode {
                node_id: 777, // Orphaned node not referenced by root -> excluded from TreeUpdate
                parent_id: 888,
                role: A11Y_ROLE_LABEL,
                flags: 0,
                bounds: [0.0; 4],
                children: vec![],
                label: String::from("Orphan"),
                value: String::new(),
            },
        ])
        .expect("apply initial a11y diff");

    assert_initial_tree_filters_bad_edges(&bridge);
    assert_focus_change_and_removal_update_tree(&mut bridge);
    assert_action_requests_are_forwarded(&mut bridge, &waker);
    assert_removing_focused_node_falls_back_to_root(&mut bridge);
    #[cfg(target_os = "linux")]
    assert_unix_adapter_accepts_diff();
}

#[test]
fn messages_are_live_and_context_menus_are_declared() {
    let mut bridge = LinuxAccessibilityBridge::new_headless(None);
    let node = |node_id, role, flags, children| A11yDiffOp::UpsertNode {
        node_id,
        parent_id: 0,
        role,
        flags,
        bounds: [0.0, 0.0, 10.0, 10.0],
        children,
        label: String::from("Saved"),
        value: String::new(),
    };
    bridge
        .apply_diff(&[
            A11yDiffOp::SetRoot {
                root_id: 1,
                focus_id: 0,
            },
            node(1, A11Y_ROLE_WINDOW, 0, vec![2, 3, 4, 5]),
            node(2, A11Y_ROLE_ALERT, 0, vec![]),
            node(3, A11Y_ROLE_STATUS, 0, vec![]),
            node(4, A11Y_ROLE_LABEL, 0, vec![]),
            node(5, A11Y_ROLE_GROUP, A11Y_FLAG_CONTEXT_MENU, vec![]),
        ])
        .expect("apply a11y diff");
    let update = bridge.latest_tree_update().expect("tree update");
    let get = |id| {
        &update
            .nodes
            .iter()
            .find(|(node_id, _)| *node_id == NodeId(id))
            .expect("node")
            .1
    };
    assert_eq!(get(2).live(), Some(Live::Assertive));
    assert_eq!(get(3).live(), Some(Live::Polite));
    assert_eq!(get(4).live(), None);
    assert!(get(5).supports_action(Action::ShowContextMenu));
    assert!(!get(4).supports_action(Action::ShowContextMenu));
}

fn assert_initial_tree_filters_bad_edges(bridge: &LinuxAccessibilityBridge) {
    let update = bridge
        .latest_tree_update()
        .expect("tree update should be built");
    assert_eq!(update.tree.as_ref().map(|tree| tree.root), Some(NodeId(1)));
    assert_eq!(update.focus, NodeId(2));
    assert_eq!(update.nodes.len(), 3, "orphan 777 must not be included");

    let root_node = &update
        .nodes
        .iter()
        .find(|(id, _)| *id == NodeId(1))
        .expect("root node")
        .1;
    assert_eq!(root_node.role(), Role::Window);
    assert_eq!(root_node.label(), Some("Cuju Gallery"));
    assert_eq!(root_node.children(), &[NodeId(2), NodeId(3)]);

    let button_node = &update
        .nodes
        .iter()
        .find(|(id, _)| *id == NodeId(2))
        .expect("button node")
        .1;
    assert_eq!(button_node.role(), Role::Button);
    assert_eq!(button_node.label(), Some("Increment"));
    assert!(
        button_node.children().is_empty(),
        "cycle edge to root must be dropped"
    );
    assert_eq!(
        button_node.bounds(),
        Some(accesskit::Rect::new(20.0, 30.0, 140.0, 70.0))
    );

    let text_field_node = &update
        .nodes
        .iter()
        .find(|(id, _)| *id == NodeId(3))
        .expect("textfield node")
        .1;
    assert_eq!(text_field_node.role(), Role::TextInput);
    assert_eq!(text_field_node.value(), Some("Alice"));
}

fn assert_focus_change_and_removal_update_tree(bridge: &mut LinuxAccessibilityBridge) {
    // Change focus to textfield, then remove button
    bridge
        .apply_diff(&[
            A11yDiffOp::SetFocus { node_id: 3 },
            A11yDiffOp::RemoveNode { node_id: 2 },
        ])
        .expect("apply incremental diff");

    let update2 = bridge.latest_tree_update().expect("second update");
    assert_eq!(update2.focus, NodeId(3));
    assert_eq!(update2.nodes.len(), 2);
    let root2 = &update2
        .nodes
        .iter()
        .find(|(id, _)| *id == NodeId(1))
        .expect("root2")
        .1;
    assert_eq!(root2.children(), &[NodeId(3)]);
}

fn assert_action_requests_are_forwarded(bridge: &mut LinuxAccessibilityBridge, waker: &TestWaker) {
    // Simulate AccessKit ActionRequests and verify poll_actions() + waker wakeup
    bridge.dispatch_action_request(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: NodeId(3),
        data: None,
    });
    bridge.dispatch_action_request(ActionRequest {
        action: Action::SetValue,
        target_tree: TreeId::ROOT,
        target_node: NodeId(3),
        data: Some(ActionData::Value(Box::from("Bob"))),
    });

    assert_eq!(waker.wakes.load(Ordering::Relaxed), 2);
    let actions = bridge.poll_actions();
    assert_eq!(
        actions,
        vec![
            InputEvent::A11yAction {
                node_id: 3,
                action: A11Y_ACTION_CLICK,
                value: String::new(),
            },
            InputEvent::A11yAction {
                node_id: 3,
                action: A11Y_ACTION_SET_VALUE,
                value: String::from("Bob"),
            },
        ]
    );
}

fn assert_removing_focused_node_falls_back_to_root(bridge: &mut LinuxAccessibilityBridge) {
    // Removing the currently focused node falls back focus safely to root
    bridge
        .apply_diff(&[A11yDiffOp::RemoveNode { node_id: 3 }])
        .expect("remove focused node");
    let update3 = bridge.latest_tree_update().expect("third update");
    assert_eq!(update3.focus, NodeId(1));
    assert_eq!(update3.nodes.len(), 1);
}

#[cfg(target_os = "linux")]
fn assert_unix_adapter_accepts_diff() {
    use crate::{A11Y_FLAG_CHECKED, A11Y_FLAG_DISABLED, A11Y_ROLE_CHECK_BOX};

    // Live accesskit_unix::Adapter construction & update must not panic even without AT-SPI
    let mut unix_bridge = LinuxAccessibilityBridge::new_unix(None);
    unix_bridge.set_window_focused(true);
    unix_bridge
        .apply_diff(&[
            A11yDiffOp::SetRoot {
                root_id: 10,
                focus_id: 11,
            },
            A11yDiffOp::UpsertNode {
                node_id: 10,
                parent_id: 0,
                role: A11Y_ROLE_WINDOW,
                flags: 0,
                bounds: [0.0, 0.0, 640.0, 480.0],
                children: vec![11],
                label: String::from("Unix Window"),
                value: String::new(),
            },
            A11yDiffOp::UpsertNode {
                node_id: 11,
                parent_id: 10,
                role: A11Y_ROLE_CHECK_BOX,
                flags: A11Y_FLAG_CHECKED | A11Y_FLAG_DISABLED,
                bounds: [10.0, 10.0, 24.0, 24.0],
                children: vec![],
                label: String::from("Enable"),
                value: String::new(),
            },
        ])
        .expect("apply diff to unix bridge");
    let unix_tree = unix_bridge.latest_tree_update().expect("unix tree");
    let checkbox = &unix_tree
        .nodes
        .iter()
        .find(|(id, _)| *id == NodeId(11))
        .expect("checkbox")
        .1;
    assert_eq!(checkbox.role(), Role::CheckBox);
    assert!(checkbox.is_disabled());
    assert_eq!(checkbox.toggled(), Some(accesskit::Toggled::True));
    assert!(unix_bridge.poll_actions().is_empty());
}

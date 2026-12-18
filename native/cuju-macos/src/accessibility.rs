//! macOS VoiceOver / `NSAccessibility` + AccessKit accessibility bridge implementing
//! [`cuju_platform::AccessibilityBridge`].
//!
//! Currently this is an in-process AccessKit tree mirror plus `NSAccessibilityPostNotification`
//! bridge: retained-tree mirroring, cycle-free [`accesskit::TreeUpdate`] generation, role/flag
//! mapping, and [`accesskit::ActionRequest`] translation are delegated to
//! [`cuju_services::LinuxAccessibilityBridge::new_headless`], while `NSAccessibilityRole` mapping
//! and `NSAccessibilityPostNotification` VoiceOver announcements live here pending full
//! `accesskit_macos` / `NSAccessibilityElement` tree wiring on real macOS hardware.

use std::sync::Arc;

use accesskit::{ActionRequest, Role, TreeUpdate};
use cuju_platform::{A11yDiffOp, AccessibilityBridge, InputEvent, PlatformError, PlatformWaker};
use cuju_services::LinuxAccessibilityBridge;

pub use cuju_platform::{
    A11Y_ACTION_BLUR, A11Y_ACTION_CLICK, A11Y_ACTION_COLLAPSE, A11Y_ACTION_DECREMENT,
    A11Y_ACTION_EXPAND, A11Y_ACTION_FOCUS, A11Y_ACTION_INCREMENT, A11Y_ACTION_SCROLL_INTO_VIEW,
    A11Y_ACTION_SET_VALUE, A11Y_ACTION_SHOW_CONTEXT_MENU, A11Y_FLAG_CHECKED, A11Y_FLAG_CLICKABLE,
    A11Y_FLAG_CONTEXT_MENU, A11Y_FLAG_DISABLED, A11Y_FLAG_EXPANDED, A11Y_FLAG_FOCUSABLE,
    A11Y_FLAG_HIDDEN, A11Y_FLAG_MIXED, A11Y_FLAG_MODAL, A11Y_FLAG_READ_ONLY, A11Y_FLAG_REQUIRED,
    A11Y_FLAG_SELECTED, A11Y_ROLE_ALERT, A11Y_ROLE_BUTTON, A11Y_ROLE_CHECK_BOX, A11Y_ROLE_DIALOG,
    A11Y_ROLE_GENERIC, A11Y_ROLE_GROUP, A11Y_ROLE_HEADING, A11Y_ROLE_IMAGE, A11Y_ROLE_LABEL,
    A11Y_ROLE_LINK, A11Y_ROLE_LIST, A11Y_ROLE_LIST_ITEM, A11Y_ROLE_MENU, A11Y_ROLE_MENU_ITEM,
    A11Y_ROLE_MULTILINE_TEXT_INPUT, A11Y_ROLE_PASSWORD_INPUT, A11Y_ROLE_PROGRESS_INDICATOR,
    A11Y_ROLE_RADIO_BUTTON, A11Y_ROLE_SCROLL_VIEW, A11Y_ROLE_SLIDER, A11Y_ROLE_STATUS,
    A11Y_ROLE_SWITCH, A11Y_ROLE_TAB, A11Y_ROLE_TAB_LIST, A11Y_ROLE_TAB_PANEL, A11Y_ROLE_TEXT_INPUT,
    A11Y_ROLE_TOOLTIP, A11Y_ROLE_WINDOW,
};
pub use cuju_services::accessibility::{map_role, translate_action_request};

#[cfg(target_os = "macos")]
use crate::abi::Id;
#[cfg(target_os = "macos")]
use crate::objc::{NIL, nsstring_from_str};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn NSAccessibilityPostNotification(element: Id, notification: Id);
}

/// Maps an [`accesskit::Role`] to its macOS `NSAccessibilityRole` identifier string.
pub const fn ns_accessibility_role_name(role: Role) -> &'static str {
    match role {
        Role::Window => "AXWindow",
        Role::Group | Role::GenericContainer | Role::TabPanel => "AXGroup",
        Role::Label | Role::Status | Role::Alert => "AXStaticText",
        Role::Button => "AXButton",
        Role::TextInput | Role::PasswordInput => "AXTextField",
        Role::MultilineTextInput => "AXTextArea",
        Role::CheckBox | Role::Switch => "AXCheckBox",
        Role::RadioButton => "AXRadioButton",
        Role::Slider => "AXSlider",
        Role::ProgressIndicator => "AXProgressIndicator",
        Role::Heading => "AXHeading",
        Role::Image => "AXImage",
        Role::Link => "AXLink",
        Role::List => "AXList",
        Role::ListItem => "AXRow",
        Role::Menu => "AXMenu",
        Role::MenuItem => "AXMenuItem",
        Role::TabList => "AXTabGroup",
        Role::Tab => "AXRadioButton",
        Role::ScrollView => "AXScrollArea",
        Role::Dialog => "AXSheet",
        Role::Tooltip => "AXHelpTag",
        _ => "AXUnknown",
    }
}

/// macOS accessibility bridge delegating AccessKit tree mirroring & action translation to
/// [`cuju_services::LinuxAccessibilityBridge::new_headless`] and posting VoiceOver
/// (`NSAccessibilityPostNotification`) announcements when attached to a live AppKit `NSView`.
///
/// Note: `MacAccessibilityBridge` is currently an in-process AccessKit tree mirror +
/// `NSAccessibilityPostNotification` bridge pending `accesskit_macos` / `NSAccessibilityElement`
/// tree wiring on real macOS hardware.
pub struct MacAccessibilityBridge {
    core_bridge: LinuxAccessibilityBridge,
    #[cfg(target_os = "macos")]
    host_view: Id,
    window_focused: bool,
}

impl MacAccessibilityBridge {
    /// Creates a new macOS accessibility bridge (optionally wired to a [`PlatformWaker`]).
    pub fn new(waker: Option<Arc<dyn PlatformWaker>>) -> Self {
        Self {
            core_bridge: LinuxAccessibilityBridge::new_headless(waker),
            #[cfg(target_os = "macos")]
            host_view: NIL,
            window_focused: false,
        }
    }

    /// Attaches a live AppKit `NSView*` for `NSAccessibilityPostNotification` announcements.
    ///
    /// # Safety
    /// `ns_view` must remain valid while attached (or be detached via `attach_ns_view(null_mut())`
    /// before the view is released).
    #[cfg(target_os = "macos")]
    pub unsafe fn attach_ns_view(&mut self, ns_view: Id) {
        self.host_view = ns_view;
    }

    /// Updates window focus state and notifies VoiceOver when attached to a live `NSView`.
    pub fn set_window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
        self.core_bridge.set_window_focused(focused);
        #[cfg(target_os = "macos")]
        if focused && !self.host_view.is_null() {
            self.post_ns_notification("AXFocusedUIElementChanged");
        }
    }

    /// Returns whether the host window is currently marked focused.
    pub fn is_window_focused(&self) -> bool {
        self.window_focused
    }

    /// Returns a clone of the most recently validated [`TreeUpdate`].
    pub fn latest_tree_update(&self) -> Option<TreeUpdate> {
        self.core_bridge.latest_tree_update()
    }

    /// Feeds an [`ActionRequest`] from VoiceOver or tests into the queued action stream.
    pub fn dispatch_action_request(&mut self, request: ActionRequest) {
        self.core_bridge.dispatch_action_request(request);
    }

    #[cfg(target_os = "macos")]
    fn post_ns_notification(&self, name: &str) {
        if self.host_view.is_null() {
            return;
        }
        if let Some(ns_name) = nsstring_from_str(name) {
            unsafe {
                NSAccessibilityPostNotification(self.host_view, ns_name.as_ptr());
            }
        }
    }
}

impl AccessibilityBridge for MacAccessibilityBridge {
    fn apply_diff(&mut self, operations: &[A11yDiffOp]) -> Result<(), PlatformError> {
        #[cfg(target_os = "macos")]
        let previous_focus = self
            .core_bridge
            .latest_tree_update()
            .map(|update| update.focus);

        self.core_bridge.apply_diff(operations)?;

        #[cfg(target_os = "macos")]
        if !operations.is_empty()
            && !self.host_view.is_null()
            && let Some(latest_update) = self.core_bridge.latest_tree_update()
        {
            self.post_ns_notification("AXLayoutChanged");
            if Some(latest_update.focus) != previous_focus {
                self.post_ns_notification("AXFocusedUIElementChanged");
            }
        }
        Ok(())
    }

    fn poll_actions(&mut self) -> Vec<InputEvent> {
        self.core_bridge.poll_actions()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use accesskit::{Action, ActionData, Live, NodeId, TreeId};

    use super::*;

    struct CountingWaker {
        wake_count: AtomicUsize,
    }

    impl CountingWaker {
        fn new() -> Self {
            Self {
                wake_count: AtomicUsize::new(0),
            }
        }

        fn count(&self) -> usize {
            self.wake_count.load(Ordering::SeqCst)
        }
    }

    impl PlatformWaker for CountingWaker {
        fn wake(&self) -> Result<(), PlatformError> {
            self.wake_count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn post(&self, _task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
            Ok(())
        }
    }

    #[test]
    fn mac_accessibility_bridge_diff_and_focus_roundtrip() {
        let mut bridge = MacAccessibilityBridge::new(None);
        assert!(bridge.latest_tree_update().is_none());
        assert!(!bridge.is_window_focused());

        bridge.set_window_focused(true);
        assert!(bridge.is_window_focused());

        let initial_operations = vec![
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
                children: vec![2, 3],
                label: String::from("Main Window"),
                value: String::new(),
            },
            A11yDiffOp::UpsertNode {
                node_id: 2,
                parent_id: 1,
                role: A11Y_ROLE_BUTTON,
                flags: A11Y_FLAG_FOCUSABLE | A11Y_FLAG_CLICKABLE,
                bounds: [20.0, 30.0, 120.0, 40.0],
                children: Vec::new(),
                label: String::from("Submit"),
                value: String::new(),
            },
            A11yDiffOp::UpsertNode {
                node_id: 3,
                parent_id: 1,
                role: A11Y_ROLE_ALERT,
                flags: 0,
                bounds: [20.0, 80.0, 200.0, 24.0],
                children: Vec::new(),
                label: String::from("Saved"),
                value: String::new(),
            },
        ];

        bridge
            .apply_diff(&initial_operations)
            .expect("initial diff should succeed");

        let update = bridge
            .latest_tree_update()
            .expect("tree update should be built after root and nodes are upserted");
        assert_eq!(update.focus, NodeId(2));
        assert_eq!(update.nodes.len(), 3);
        let button_node = &update
            .nodes
            .iter()
            .find(|(node_id, _)| *node_id == NodeId(2))
            .expect("button node must exist")
            .1;
        assert_eq!(button_node.role(), Role::Button);
        assert_eq!(button_node.label(), Some("Submit"));
        assert_eq!(ns_accessibility_role_name(button_node.role()), "AXButton");

        let alert_node = &update
            .nodes
            .iter()
            .find(|(node_id, _)| *node_id == NodeId(3))
            .expect("alert node must exist")
            .1;
        assert_eq!(alert_node.live(), Some(Live::Assertive));
        assert_eq!(
            ns_accessibility_role_name(alert_node.role()),
            "AXStaticText"
        );

        // Removing the focused node must fall focus back to root and prune child links.
        bridge
            .apply_diff(&[A11yDiffOp::RemoveNode { node_id: 2 }])
            .expect("remove diff should succeed");
        let after_remove = bridge
            .latest_tree_update()
            .expect("tree update should still exist after removing child");
        assert_eq!(after_remove.focus, NodeId(1));
        assert_eq!(after_remove.nodes.len(), 2);

        // Explicit SetFocus to remaining child updates focus.
        bridge
            .apply_diff(&[A11yDiffOp::SetFocus { node_id: 3 }])
            .expect("focus diff should succeed");
        assert_eq!(
            bridge.latest_tree_update().expect("tree update").focus,
            NodeId(3)
        );
    }

    #[test]
    fn mac_accessibility_bridge_action_dispatch_and_waker_roundtrip() {
        let waker = Arc::new(CountingWaker::new());
        let mut bridge =
            MacAccessibilityBridge::new(Some(Arc::clone(&waker) as Arc<dyn PlatformWaker>));

        bridge.dispatch_action_request(ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: NodeId(42),
            data: None,
        });
        bridge.dispatch_action_request(ActionRequest {
            action: Action::SetValue,
            target_tree: TreeId::ROOT,
            target_node: NodeId(43),
            data: Some(ActionData::Value(Box::from("hello macOS"))),
        });
        bridge.dispatch_action_request(ActionRequest {
            action: Action::Increment,
            target_tree: TreeId::ROOT,
            target_node: NodeId(44),
            data: Some(ActionData::NumericValue(7.5)),
        });

        assert_eq!(waker.count(), 3);
        let actions = bridge.poll_actions();
        assert_eq!(
            actions,
            vec![
                InputEvent::A11yAction {
                    node_id: 42,
                    action: A11Y_ACTION_CLICK,
                    value: String::new(),
                },
                InputEvent::A11yAction {
                    node_id: 43,
                    action: A11Y_ACTION_SET_VALUE,
                    value: String::from("hello macOS"),
                },
                InputEvent::A11yAction {
                    node_id: 44,
                    action: A11Y_ACTION_INCREMENT,
                    value: String::from("7.5"),
                },
            ]
        );
        assert!(bridge.poll_actions().is_empty());
    }

    #[test]
    fn ns_accessibility_role_name_covers_core_roles() {
        assert_eq!(ns_accessibility_role_name(Role::Window), "AXWindow");
        assert_eq!(ns_accessibility_role_name(Role::Group), "AXGroup");
        assert_eq!(
            ns_accessibility_role_name(Role::GenericContainer),
            "AXGroup"
        );
        assert_eq!(ns_accessibility_role_name(Role::Button), "AXButton");
        assert_eq!(ns_accessibility_role_name(Role::TextInput), "AXTextField");
        assert_eq!(
            ns_accessibility_role_name(Role::PasswordInput),
            "AXTextField"
        );
        assert_eq!(
            ns_accessibility_role_name(Role::MultilineTextInput),
            "AXTextArea"
        );
        assert_eq!(ns_accessibility_role_name(Role::CheckBox), "AXCheckBox");
        assert_eq!(ns_accessibility_role_name(Role::Switch), "AXCheckBox");
        assert_eq!(
            ns_accessibility_role_name(Role::RadioButton),
            "AXRadioButton"
        );
        assert_eq!(ns_accessibility_role_name(Role::Slider), "AXSlider");
        assert_eq!(ns_accessibility_role_name(Role::Dialog), "AXSheet");
        assert_eq!(ns_accessibility_role_name(Role::Tooltip), "AXHelpTag");
        assert_eq!(ns_accessibility_role_name(Role::Unknown), "AXUnknown");
    }
}

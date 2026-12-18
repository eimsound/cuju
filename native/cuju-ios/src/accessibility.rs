//! iOS / iPadOS VoiceOver accessibility bridge implementing [`cuju_platform::AccessibilityBridge`].
//!
//! Mirrors incremental [`A11yDiffOp`] batches into a validated [`accesskit::TreeUpdate`], posts
//! `UIAccessibilityPostNotification` screen/layout/announcement events to VoiceOver, and queues
//! assistive actions back to Cuju core as [`InputEvent::A11yAction`].

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use accesskit::{
    Action, ActionData, ActionRequest, Node, NodeId, Rect, Role, Toggled, TreeId, TreeInfo,
    TreeUpdate,
};
use cuju_platform::{A11yDiffOp, AccessibilityBridge, InputEvent, PlatformError, PlatformWaker};

use crate::abi::uikit;
use crate::objc::{AutoreleasePool, Id, NIL, nsstring_from_str};

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {
    fn UIAccessibilityPostNotification(notification: u32, argument: Id);
    fn UIAccessibilityIsVoiceOverRunning() -> bool;
}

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

#[derive(Clone, Debug)]
struct RetainedNode {
    role: u32,
    flags: u32,
    bounds: [f32; 4],
    children: Vec<u64>,
    label: String,
    value: String,
}

/// iOS / iPadOS VoiceOver accessibility bridge implementing [`AccessibilityBridge`].
pub struct IosAccessibilityBridge {
    root_id: Option<u64>,
    focus_id: Option<u64>,
    window_focused: bool,
    nodes: BTreeMap<u64, RetainedNode>,
    last_update: Option<TreeUpdate>,
    pending_actions: Arc<Mutex<VecDeque<InputEvent>>>,
    waker: Option<Arc<dyn PlatformWaker>>,
}

impl IosAccessibilityBridge {
    /// Creates a new iOS accessibility bridge optionally connected to a [`PlatformWaker`].
    pub fn new(waker: Option<Arc<dyn PlatformWaker>>) -> Self {
        Self {
            root_id: None,
            focus_id: None,
            window_focused: true,
            nodes: BTreeMap::new(),
            last_update: None,
            pending_actions: Arc::new(Mutex::new(VecDeque::new())),
            waker,
        }
    }

    /// Returns whether VoiceOver is currently running on the iOS device.
    pub fn is_voiceover_running() -> bool {
        unsafe { UIAccessibilityIsVoiceOverRunning() }
    }

    /// Updates the window focus state mirrored by the bridge.
    pub fn set_window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
    }

    /// Returns the most recently built [`accesskit::TreeUpdate`], if any.
    pub fn last_tree_update(&self) -> Option<&TreeUpdate> {
        self.last_update.as_ref()
    }

    /// Posts an announcement string to VoiceOver via `UIAccessibilityAnnouncementNotification`.
    pub fn announce(&self, message: &str) {
        if message.is_empty() {
            return;
        }
        let _pool = AutoreleasePool::push();
        if let Some(ns_msg) = nsstring_from_str(message) {
            unsafe {
                UIAccessibilityPostNotification(
                    uikit::A11Y_NOTIFICATION_ANNOUNCEMENT,
                    ns_msg.as_ptr(),
                );
            }
        }
    }

    /// Enqueues an incoming [`accesskit::ActionRequest`] translated into [`InputEvent::A11yAction`].
    pub fn enqueue_action_request(&mut self, request: &ActionRequest) {
        if let Some(ev) = translate_action_request(request) {
            self.enqueue_action(ev);
        }
    }

    /// Enqueues an explicit [`InputEvent::A11yAction`] and wakes the event loop.
    pub fn enqueue_action(&mut self, event: InputEvent) {
        if let Ok(mut q) = self.pending_actions.lock() {
            q.push_back(event);
        }
        if let Some(ref waker) = self.waker {
            let _ = waker.wake();
        }
    }

    fn apply_op(&mut self, op: &A11yDiffOp) {
        match op {
            A11yDiffOp::SetRoot { root_id, focus_id } => {
                self.root_id = (*root_id != 0).then_some(*root_id);
                self.focus_id = (*focus_id != 0).then_some(*focus_id);
            }
            A11yDiffOp::UpsertNode {
                node_id,
                role,
                flags,
                bounds,
                children,
                label,
                value,
                ..
            } => {
                if *node_id == 0 {
                    return;
                }
                self.nodes.insert(
                    *node_id,
                    RetainedNode {
                        role: *role,
                        flags: *flags,
                        bounds: *bounds,
                        children: children.clone(),
                        label: label.clone(),
                        value: value.clone(),
                    },
                );
            }
            A11yDiffOp::RemoveNode { node_id } => {
                self.nodes.remove(node_id);
                for node in self.nodes.values_mut() {
                    node.children.retain(|&c| c != *node_id);
                }
                if self.focus_id == Some(*node_id) {
                    self.focus_id = self.root_id;
                }
                if self.root_id == Some(*node_id) {
                    self.root_id = None;
                    self.focus_id = None;
                }
            }
            A11yDiffOp::SetFocus { node_id } => {
                self.focus_id = (*node_id != 0).then_some(*node_id);
            }
        }
    }

    fn build_tree_update(&self) -> Option<TreeUpdate> {
        let root_id = self.root_id?;
        if !self.nodes.contains_key(&root_id) {
            return None;
        }

        let mut visited: HashSet<u64> = HashSet::new();
        let mut queue: VecDeque<u64> = VecDeque::new();
        let mut built_nodes: Vec<(NodeId, Node)> = Vec::new();

        visited.insert(root_id);
        queue.push_back(root_id);

        while let Some(nid) = queue.pop_front() {
            let Some(retained) = self.nodes.get(&nid) else {
                continue;
            };
            let mut valid_children = Vec::with_capacity(retained.children.len());
            for &cid in &retained.children {
                if cid != 0 && self.nodes.contains_key(&cid) && visited.insert(cid) {
                    valid_children.push(NodeId(cid));
                    queue.push_back(cid);
                }
            }
            built_nodes.push((NodeId(nid), build_accesskit_node(retained, valid_children)));
        }

        let focus_id = match self.focus_id {
            Some(fid) if visited.contains(&fid) => fid,
            _ => root_id,
        };

        let mut tree_info = TreeInfo::new(NodeId(root_id));
        tree_info.toolkit_name = Some(String::from("Cuju"));
        tree_info.toolkit_version = Some(String::from(env!("CARGO_PKG_VERSION")));

        Some(TreeUpdate {
            nodes: built_nodes,
            tree: Some(tree_info),
            tree_id: TreeId::ROOT,
            focus: NodeId(focus_id),
        })
    }
}

impl AccessibilityBridge for IosAccessibilityBridge {
    fn apply_diff(&mut self, operations: &[A11yDiffOp]) -> Result<(), PlatformError> {
        if operations.is_empty() {
            return Ok(());
        }

        let previous_root = self.root_id;
        let mut layout_changed = false;
        for operation in operations {
            if matches!(
                operation,
                A11yDiffOp::UpsertNode { .. } | A11yDiffOp::RemoveNode { .. }
            ) {
                layout_changed = true;
            }
            self.apply_op(operation);
        }

        self.last_update = self.build_tree_update();

        let _pool = AutoreleasePool::push();
        if self.root_id != previous_root {
            unsafe {
                UIAccessibilityPostNotification(uikit::A11Y_NOTIFICATION_SCREEN_CHANGED, NIL);
            }
        } else if layout_changed {
            unsafe {
                UIAccessibilityPostNotification(uikit::A11Y_NOTIFICATION_LAYOUT_CHANGED, NIL);
            }
        }

        Ok(())
    }

    fn poll_actions(&mut self) -> Vec<InputEvent> {
        if let Ok(mut q) = self.pending_actions.lock() {
            q.drain(..).collect()
        } else {
            Vec::new()
        }
    }
}

const fn map_role(role: u32) -> Role {
    match role {
        A11Y_ROLE_GENERIC => Role::GenericContainer,
        A11Y_ROLE_WINDOW => Role::Window,
        A11Y_ROLE_GROUP => Role::Group,
        A11Y_ROLE_LABEL => Role::Label,
        A11Y_ROLE_BUTTON => Role::Button,
        A11Y_ROLE_TEXT_INPUT => Role::TextInput,
        A11Y_ROLE_MULTILINE_TEXT_INPUT => Role::MultilineTextInput,
        A11Y_ROLE_PASSWORD_INPUT => Role::PasswordInput,
        A11Y_ROLE_CHECK_BOX => Role::CheckBox,
        A11Y_ROLE_SWITCH => Role::Switch,
        A11Y_ROLE_RADIO_BUTTON => Role::RadioButton,
        A11Y_ROLE_SLIDER => Role::Slider,
        A11Y_ROLE_PROGRESS_INDICATOR => Role::ProgressIndicator,
        A11Y_ROLE_HEADING => Role::Heading,
        A11Y_ROLE_IMAGE => Role::Image,
        A11Y_ROLE_LINK => Role::Link,
        A11Y_ROLE_LIST => Role::List,
        A11Y_ROLE_LIST_ITEM => Role::ListItem,
        A11Y_ROLE_MENU => Role::Menu,
        A11Y_ROLE_MENU_ITEM => Role::MenuItem,
        A11Y_ROLE_TAB_LIST => Role::TabList,
        A11Y_ROLE_TAB => Role::Tab,
        A11Y_ROLE_TAB_PANEL => Role::TabPanel,
        A11Y_ROLE_SCROLL_VIEW => Role::ScrollView,
        A11Y_ROLE_DIALOG => Role::Dialog,
        A11Y_ROLE_TOOLTIP => Role::Tooltip,
        A11Y_ROLE_STATUS => Role::Status,
        A11Y_ROLE_ALERT => Role::Alert,
        _ => Role::Unknown,
    }
}

fn build_accesskit_node(retained: &RetainedNode, children: Vec<NodeId>) -> Node {
    let mut node = Node::new(map_role(retained.role));
    if !retained.label.is_empty() {
        node.set_label(retained.label.clone());
    }
    if !retained.value.is_empty() {
        node.set_value(retained.value.clone());
    }
    let [x, y, width, height] = retained.bounds;
    if x.is_finite() && y.is_finite() && width.is_finite() && height.is_finite() {
        node.set_bounds(Rect::new(
            f64::from(x),
            f64::from(y),
            f64::from(x + width.max(0.0)),
            f64::from(y + height.max(0.0)),
        ));
    }
    if !children.is_empty() {
        node.set_children(children);
    }

    let flags = retained.flags;
    if (flags & A11Y_FLAG_FOCUSABLE) != 0 {
        node.add_action(Action::Focus);
        node.add_action(Action::Blur);
    }
    if (flags & A11Y_FLAG_CLICKABLE) != 0 {
        node.add_action(Action::Click);
    }
    if (flags & A11Y_FLAG_CONTEXT_MENU) != 0 {
        node.add_action(Action::ShowContextMenu);
    }
    if (flags & A11Y_FLAG_DISABLED) != 0 {
        node.set_disabled();
    }
    if (flags & A11Y_FLAG_READ_ONLY) != 0 {
        node.set_read_only();
    }
    if (flags & A11Y_FLAG_HIDDEN) != 0 {
        node.set_hidden();
    }
    if (flags & A11Y_FLAG_MIXED) != 0 {
        node.set_toggled(Toggled::Mixed);
    } else if (flags & A11Y_FLAG_CHECKED) != 0 {
        node.set_toggled(Toggled::True);
    }
    if (flags & A11Y_FLAG_SELECTED) != 0 {
        node.set_selected(true);
    }
    if (flags & A11Y_FLAG_EXPANDED) != 0 {
        node.set_expanded(true);
    }
    if (flags & A11Y_FLAG_MODAL) != 0 {
        node.set_modal();
    }
    if (flags & A11Y_FLAG_REQUIRED) != 0 {
        node.set_required();
    }

    node
}

fn translate_action_request(request: &ActionRequest) -> Option<InputEvent> {
    let action = match request.action {
        Action::Click => A11Y_ACTION_CLICK,
        Action::Focus => A11Y_ACTION_FOCUS,
        Action::Blur => A11Y_ACTION_BLUR,
        Action::SetValue | Action::ReplaceSelectedText => A11Y_ACTION_SET_VALUE,
        Action::Increment => A11Y_ACTION_INCREMENT,
        Action::Decrement => A11Y_ACTION_DECREMENT,
        Action::Expand => A11Y_ACTION_EXPAND,
        Action::Collapse => A11Y_ACTION_COLLAPSE,
        Action::ScrollIntoView => A11Y_ACTION_SCROLL_INTO_VIEW,
        Action::ShowContextMenu => A11Y_ACTION_SHOW_CONTEXT_MENU,
        _ => return None,
    };

    let value = match &request.data {
        Some(ActionData::Value(text)) => text.to_string(),
        Some(ActionData::NumericValue(n)) => n.to_string(),
        Some(ActionData::CustomAction(id)) => id.to_string(),
        _ => String::new(),
    };

    Some(InputEvent::A11yAction {
        node_id: request.target_node.0,
        action,
        value,
    })
}

//! Linux AT-SPI accessibility bridge implementing [`cuju_platform::AccessibilityBridge`]
//! via `accesskit` and `accesskit_unix`.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, Live, Node, NodeId, Rect, Role, Toggled,
    TreeId, TreeInfo, TreeUpdate,
};
#[cfg(target_os = "linux")]
use accesskit::{ActivationHandler, DeactivationHandler};
use cuju_platform::{A11yDiffOp, AccessibilityBridge, InputEvent, PlatformError, PlatformWaker};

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

#[derive(Default)]
struct A11yTreeMirror {
    root_id: Option<u64>,
    focus_id: Option<u64>,
    nodes: BTreeMap<u64, RetainedNode>,
    last_update: Option<TreeUpdate>,
}

impl A11yTreeMirror {
    fn apply_op(&mut self, operation: &A11yDiffOp) {
        match operation {
            A11yDiffOp::SetRoot { root_id, focus_id } => {
                self.root_id = (*root_id != 0).then_some(*root_id);
                self.focus_id = (*focus_id != 0).then_some(*focus_id);
            }
            A11yDiffOp::UpsertNode {
                node_id,
                parent_id: _,
                role,
                flags,
                bounds,
                children,
                label,
                value,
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
                    node.children.retain(|&child_id| child_id != *node_id);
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

    /// Builds a guaranteed-consistent, cycle-free, orphan-free [`TreeUpdate`] rooted at `root_id`.
    ///
    /// Returns `None` if no root is set or the root node has not yet been upserted.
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

        while let Some(node_id) = queue.pop_front() {
            let Some(retained) = self.nodes.get(&node_id) else {
                continue;
            };

            let mut valid_children: Vec<NodeId> = Vec::with_capacity(retained.children.len());
            for &child_id in &retained.children {
                if child_id != 0 && self.nodes.contains_key(&child_id) && visited.insert(child_id) {
                    valid_children.push(NodeId(child_id));
                    queue.push_back(child_id);
                }
            }

            let accesskit_node = build_accesskit_node(retained, valid_children);
            built_nodes.push((NodeId(node_id), accesskit_node));
        }

        let focus_id = match self.focus_id {
            Some(candidate_focus_id) if visited.contains(&candidate_focus_id) => candidate_focus_id,
            _ => root_id,
        };

        let mut tree_information = TreeInfo::new(NodeId(root_id));
        tree_information.toolkit_name = Some(String::from("Cuju"));
        tree_information.toolkit_version = Some(String::from(env!("CARGO_PKG_VERSION")));

        Some(TreeUpdate {
            nodes: built_nodes,
            tree: Some(tree_information),
            tree_id: TreeId::ROOT,
            focus: NodeId(focus_id),
        })
    }
}

/// Converts a Cuju wire role integer into an [`accesskit::Role`].
pub const fn map_role(role: u32) -> Role {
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

/// Converts an [`accesskit::ActionRequest`] into a Cuju [`InputEvent::A11yAction`].
pub fn translate_action_request(request: &ActionRequest) -> Option<InputEvent> {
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
        Some(ActionData::NumericValue(number)) => number.to_string(),
        Some(ActionData::CustomAction(id)) => id.to_string(),
        _ => String::new(),
    };

    Some(InputEvent::A11yAction {
        node_id: request.target_node.0,
        action,
        value,
    })
}

fn build_accesskit_node(retained: &RetainedNode, children: Vec<NodeId>) -> Node {
    let role = map_role(retained.role);
    let mut node = Node::new(role);

    if !retained.label.is_empty() {
        node.set_label(retained.label.clone());
    }
    if !retained.value.is_empty() {
        node.set_value(retained.value.clone());
    }

    let [x, y, width, height] = retained.bounds;
    if x.is_finite() && y.is_finite() && width.is_finite() && height.is_finite() {
        let left = f64::from(x);
        let top = f64::from(y);
        let right = left + f64::from(width.max(0.0));
        let bottom = top + f64::from(height.max(0.0));
        node.set_bounds(Rect::new(left, top, right, bottom));
    }

    let flags = retained.flags;
    if flags & A11Y_FLAG_DISABLED != 0 {
        node.set_disabled();
    }
    if flags & A11Y_FLAG_READ_ONLY != 0 {
        node.set_read_only();
    }
    if flags & A11Y_FLAG_HIDDEN != 0 {
        node.set_hidden();
    }
    if flags & A11Y_FLAG_MODAL != 0 {
        node.set_modal();
    }
    if flags & A11Y_FLAG_REQUIRED != 0 {
        node.set_required();
    }
    if flags & A11Y_FLAG_SELECTED != 0 {
        node.set_selected(true);
    }
    if flags & A11Y_FLAG_EXPANDED != 0 {
        node.set_expanded(true);
    }
    if matches!(role, Role::CheckBox | Role::Switch | Role::RadioButton) {
        let toggled = if flags & A11Y_FLAG_MIXED != 0 {
            Toggled::Mixed
        } else if flags & A11Y_FLAG_CHECKED != 0 {
            Toggled::True
        } else {
            Toggled::False
        };
        node.set_toggled(toggled);
    }

    // Supported actions from explicit flags and semantic role defaults.
    if flags & A11Y_FLAG_FOCUSABLE != 0 {
        node.add_action(Action::Focus);
    }
    if flags & A11Y_FLAG_CLICKABLE != 0 {
        node.add_action(Action::Click);
    }
    if flags & A11Y_FLAG_CONTEXT_MENU != 0 {
        node.add_action(Action::ShowContextMenu);
    }
    match role {
        Role::Alert => node.set_live(Live::Assertive),
        Role::Status => node.set_live(Live::Polite),
        Role::Button | Role::CheckBox | Role::Switch | Role::RadioButton | Role::Link | Role::MenuItem | Role::Tab => {
            node.add_action(Action::Click);
            node.add_action(Action::Focus);
        }
        Role::TextInput | Role::MultilineTextInput | Role::PasswordInput => {
            node.add_action(Action::Focus);
            node.add_action(Action::SetValue);
        }
        Role::Slider => {
            node.add_action(Action::Focus);
            node.add_action(Action::SetValue);
            node.add_action(Action::Increment);
            node.add_action(Action::Decrement);
        }
        _ => {}
    }

    if !children.is_empty() {
        node.set_children(children);
    }

    node
}

#[cfg(target_os = "linux")]
struct SharedActivationHandler {
    mirror: Arc<Mutex<A11yTreeMirror>>,
}

#[cfg(target_os = "linux")]
impl ActivationHandler for SharedActivationHandler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        let guard = self.mirror.lock().ok()?;
        guard.build_tree_update()
    }
}

#[derive(Clone)]
struct SharedActionHandler {
    queue: Arc<Mutex<VecDeque<InputEvent>>>,
    waker: Option<Arc<dyn PlatformWaker>>,
}

impl ActionHandler for SharedActionHandler {
    fn do_action(&mut self, request: ActionRequest) {
        if let Some(event) = translate_action_request(&request) {
            if let Ok(mut queue) = self.queue.lock() {
                queue.push_back(event);
            }
            if let Some(ref waker) = self.waker {
                let _ = waker.wake();
            }
        }
    }
}

#[cfg(target_os = "linux")]
struct SharedDeactivationHandler;

#[cfg(target_os = "linux")]
impl DeactivationHandler for SharedDeactivationHandler {
    fn deactivate_accessibility(&mut self) {}
}

enum AdapterBackend {
    #[cfg(target_os = "linux")]
    Unix(accesskit_unix::Adapter),
    Headless,
}

/// Accessibility bridge translating [`A11yDiffOp`] streams into AccessKit `TreeUpdate`s
/// and forwarding assistive technology [`ActionRequest`]s back as [`InputEvent::A11yAction`].
pub struct LinuxAccessibilityBridge {
    mirror: Arc<Mutex<A11yTreeMirror>>,
    action_queue: Arc<Mutex<VecDeque<InputEvent>>>,
    action_handler: SharedActionHandler,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    backend: AdapterBackend,
}

impl LinuxAccessibilityBridge {
    /// Creates a live AT-SPI accessibility bridge backed by [`accesskit_unix::Adapter`].
    #[cfg(target_os = "linux")]
    pub fn new_unix(waker: Option<Arc<dyn PlatformWaker>>) -> Self {
        let mirror = Arc::new(Mutex::new(A11yTreeMirror::default()));
        let action_queue = Arc::new(Mutex::new(VecDeque::new()));
        let action_handler = SharedActionHandler {
            queue: Arc::clone(&action_queue),
            waker,
        };
        let adapter = accesskit_unix::Adapter::new(
            SharedActivationHandler {
                mirror: Arc::clone(&mirror),
            },
            action_handler.clone(),
            SharedDeactivationHandler,
        );
        Self {
            mirror,
            action_queue,
            action_handler,
            backend: AdapterBackend::Unix(adapter),
        }
    }

    /// Creates a deterministic in-process bridge without spawning an AT-SPI bus adapter
    /// (for headless runs and unit tests).
    pub fn new_headless(waker: Option<Arc<dyn PlatformWaker>>) -> Self {
        let mirror = Arc::new(Mutex::new(A11yTreeMirror::default()));
        let action_queue = Arc::new(Mutex::new(VecDeque::new()));
        let action_handler = SharedActionHandler {
            queue: Arc::clone(&action_queue),
            waker,
        };
        Self {
            mirror,
            action_queue,
            action_handler,
            backend: AdapterBackend::Headless,
        }
    }

    /// Updates window focus state on the underlying `accesskit_unix::Adapter`, if active.
    pub fn set_window_focused(&mut self, focused: bool) {
        #[cfg(target_os = "linux")]
        if let AdapterBackend::Unix(adapter) = &mut self.backend {
            adapter.update_window_focus_state(focused);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = focused;
    }

    /// Returns a clone of the most recently validated [`TreeUpdate`] built from applied diffs.
    pub fn latest_tree_update(&self) -> Option<TreeUpdate> {
        self.mirror.lock().ok()?.last_update.clone()
    }

    /// Feeds an [`ActionRequest`] directly through the bridge's [`ActionHandler`] pipeline
    /// (useful for deterministic testing without an external screen reader).
    pub fn dispatch_action_request(&mut self, request: ActionRequest) {
        self.action_handler.do_action(request);
    }
}

impl AccessibilityBridge for LinuxAccessibilityBridge {
    fn apply_diff(&mut self, operations: &[A11yDiffOp]) -> Result<(), PlatformError> {
        let maybe_update = {
            let mut guard = self.mirror.lock().map_err(|_| {
                PlatformError::Backend(String::from("accessibility tree mirror lock poisoned"))
            })?;
            for operation in operations {
                guard.apply_op(operation);
            }
            let update = guard.build_tree_update();
            guard.last_update = update.clone();
            update
        };

        #[cfg(target_os = "linux")]
        if let (AdapterBackend::Unix(adapter), Some(update)) = (&mut self.backend, maybe_update) {
            adapter.update_if_active(|| update);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = maybe_update;
        Ok(())
    }

    fn poll_actions(&mut self) -> Vec<InputEvent> {
        let Ok(mut queue) = self.action_queue.lock() else {
            return Vec::new();
        };
        queue.drain(..).collect()
    }
}

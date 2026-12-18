//! Android Accessibility bridge implementing [`cuju_platform::AccessibilityBridge`].
//!
//! Retains an `accesskit::TreeUpdate` mirror plus a virtual node map for Android
//! `AccessibilityNodeProvider` JNI queries, records/emits `TYPE_WINDOW_CONTENT_CHANGED` and
//! `TYPE_VIEW_ACCESSIBILITY_FOCUSED` events, and queues Android accessibility actions
//! (`ACTION_CLICK`, `ACTION_SET_TEXT`, `ACTION_SCROLL_*`, etc.) back into
//! [`cuju_platform::InputEvent::A11yAction`].

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use accesskit::{Action, Live, Node, NodeId, Rect, Role, Toggled, TreeId, TreeInfo, TreeUpdate};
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

use crate::abi;

/// Pending Android `AccessibilityEvent` emitted for the hosting `SurfaceView`'s
/// `AccessibilityNodeProvider` to forward to `AccessibilityManager`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingAndroidA11yEvent {
    pub virtual_view_id: i32,
    pub event_type: i32,
}

/// Snapshot of a virtual Android accessibility node returned to `AccessibilityNodeProvider`.
#[derive(Clone, Debug, PartialEq)]
pub struct AndroidVirtualNode {
    pub virtual_view_id: i32,
    pub node_id: u64,
    pub parent_id: u64,
    pub android_class_name: &'static str,
    pub role: Role,
    pub bounds_pixels: [i32; 4],
    pub children_virtual_ids: Vec<i32>,
    pub label: String,
    pub value: String,
    pub enabled: bool,
    pub focusable: bool,
    pub clickable: bool,
    pub focused: bool,
    pub checked: Option<bool>,
    pub password: bool,
}

#[derive(Clone, Debug)]
struct RetainedNode {
    parent_id: u64,
    role: u32,
    flags: u32,
    bounds: [f32; 4],
    children: Vec<u64>,
    label: String,
    value: String,
}

/// Android `AccessibilityNodeProvider`-ready bridge implementing [`cuju_platform::AccessibilityBridge`].
pub struct AndroidAccessibilityBridge {
    root_id: Option<u64>,
    focus_id: Option<u64>,
    accessibility_focus_id: Option<u64>,
    window_focused: bool,
    scale_factor: f32,
    nodes: BTreeMap<u64, RetainedNode>,
    virtual_nodes: BTreeMap<i32, AndroidVirtualNode>,
    last_tree_update: Option<TreeUpdate>,
    outbound_events: VecDeque<PendingAndroidA11yEvent>,
    pending_actions: Arc<Mutex<VecDeque<InputEvent>>>,
    waker: Option<Arc<dyn PlatformWaker>>,
}

impl AndroidAccessibilityBridge {
    pub fn new(waker: Option<Arc<dyn PlatformWaker>>) -> Self {
        Self {
            root_id: None,
            focus_id: None,
            accessibility_focus_id: None,
            window_focused: true,
            scale_factor: 1.0,
            nodes: BTreeMap::new(),
            virtual_nodes: BTreeMap::new(),
            last_tree_update: None,
            outbound_events: VecDeque::new(),
            pending_actions: Arc::new(Mutex::new(VecDeque::new())),
            waker,
        }
    }

    pub fn set_window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
    }

    pub fn set_scale_factor(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0.0 {
            self.scale_factor = scale;
        }
    }

    /// Returns the most recently constructed cycle-free [`accesskit::TreeUpdate`].
    pub fn latest_tree_update(&self) -> Option<&TreeUpdate> {
        self.last_tree_update.as_ref()
    }

    /// Looks up a virtual node by Android `virtualViewId` (`-1` resolves to the root node).
    pub fn virtual_node(&self, virtual_view_id: i32) -> Option<&AndroidVirtualNode> {
        if virtual_view_id == abi::ACCESSIBILITY_HOST_VIEW_ID {
            let root = self.root_id?;
            return self.virtual_nodes.get(&node_id_to_virtual_id(root));
        }
        self.virtual_nodes.get(&virtual_view_id)
    }

    /// Drains pending Android `AccessibilityEvent`s (`TYPE_WINDOW_CONTENT_CHANGED`,
    /// `TYPE_VIEW_ACCESSIBILITY_FOCUSED`, etc.) to emit via `ViewParent.requestSendAccessibilityEvent`.
    pub fn drain_android_events(&mut self) -> Vec<PendingAndroidA11yEvent> {
        self.outbound_events.drain(..).collect()
    }

    /// Translates an Android `AccessibilityNodeProvider.performAction(virtualViewId, action, args)`
    /// call into a Cuju [`InputEvent::A11yAction`] and wakes the UI thread.
    pub fn perform_android_action(
        &mut self,
        virtual_view_id: i32,
        android_action: i32,
        text_argument: Option<&str>,
    ) -> bool {
        let Some(node) = self.virtual_node(virtual_view_id).cloned() else {
            return false;
        };

        if android_action == abi::ANDROID_A11Y_ACTION_ACCESSIBILITY_FOCUS {
            self.accessibility_focus_id = Some(node.node_id);
            self.outbound_events.push_back(PendingAndroidA11yEvent {
                virtual_view_id: node.virtual_view_id,
                event_type: abi::A11Y_EVENT_TYPE_VIEW_ACCESSIBILITY_FOCUSED,
            });
            return true;
        }
        if android_action == abi::ANDROID_A11Y_ACTION_CLEAR_ACCESSIBILITY_FOCUS {
            if self.accessibility_focus_id == Some(node.node_id) {
                self.accessibility_focus_id = None;
                self.outbound_events.push_back(PendingAndroidA11yEvent {
                    virtual_view_id: node.virtual_view_id,
                    event_type: abi::A11Y_EVENT_TYPE_VIEW_ACCESSIBILITY_FOCUS_CLEARED,
                });
            }
            return true;
        }

        let (cuju_action, value) = match android_action {
            abi::ANDROID_A11Y_ACTION_CLICK => (A11Y_ACTION_CLICK, String::new()),
            abi::ANDROID_A11Y_ACTION_LONG_CLICK => (A11Y_ACTION_SHOW_CONTEXT_MENU, String::new()),
            abi::ANDROID_A11Y_ACTION_FOCUS => (A11Y_ACTION_FOCUS, String::new()),
            abi::ANDROID_A11Y_ACTION_CLEAR_FOCUS => (A11Y_ACTION_BLUR, String::new()),
            abi::ANDROID_A11Y_ACTION_SET_TEXT => (
                A11Y_ACTION_SET_VALUE,
                text_argument.unwrap_or("").to_owned(),
            ),
            abi::ANDROID_A11Y_ACTION_SCROLL_FORWARD => (A11Y_ACTION_INCREMENT, String::new()),
            abi::ANDROID_A11Y_ACTION_SCROLL_BACKWARD => (A11Y_ACTION_DECREMENT, String::new()),
            abi::ANDROID_A11Y_ACTION_EXPAND => (A11Y_ACTION_EXPAND, String::new()),
            abi::ANDROID_A11Y_ACTION_COLLAPSE => (A11Y_ACTION_COLLAPSE, String::new()),
            _ => return false,
        };

        {
            let mut guard = self
                .pending_actions
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.push_back(InputEvent::A11yAction {
                node_id: node.node_id,
                action: cuju_action,
                value,
            });
        }
        if let Some(ref waker) = self.waker {
            let _ = waker.wake();
        }
        true
    }

    fn rebuild_tree(&mut self, previous_focus: Option<u64>) {
        self.virtual_nodes.clear();
        let Some(root_id) = self.root_id else {
            self.last_tree_update = None;
            return;
        };
        if !self.nodes.contains_key(&root_id) {
            self.last_tree_update = None;
            return;
        }

        let mut visited: HashSet<u64> = HashSet::new();
        let mut queue: VecDeque<u64> = VecDeque::new();
        let mut built_nodes: Vec<(NodeId, Node)> = Vec::new();

        visited.insert(root_id);
        queue.push_back(root_id);

        let effective_focus = match self.focus_id {
            Some(focused_node_id) if self.nodes.contains_key(&focused_node_id) => focused_node_id,
            _ => root_id,
        };

        while let Some(node_id) = queue.pop_front() {
            let Some(retained) = self.nodes.get(&node_id) else {
                continue;
            };
            let mut valid_children: Vec<NodeId> = Vec::with_capacity(retained.children.len());
            let mut child_virtual_ids: Vec<i32> = Vec::with_capacity(retained.children.len());
            for &child_id in &retained.children {
                if child_id != 0 && self.nodes.contains_key(&child_id) && visited.insert(child_id) {
                    valid_children.push(NodeId(child_id));
                    child_virtual_ids.push(node_id_to_virtual_id(child_id));
                    queue.push_back(child_id);
                }
            }

            let accesskit_node = build_accesskit_node(retained, valid_children);
            let virtual_id = node_id_to_virtual_id(node_id);
            let scale = self.scale_factor;
            let [x, y, width, height] = retained.bounds;
            let bounds_pixels = [
                (x * scale).round() as i32,
                (y * scale).round() as i32,
                ((x + width.max(0.0)) * scale).round() as i32,
                ((y + height.max(0.0)) * scale).round() as i32,
            ];
            let role = map_role(retained.role);
            let checked = if matches!(role, Role::CheckBox | Role::Switch | Role::RadioButton) {
                Some((retained.flags & A11Y_FLAG_CHECKED) != 0)
            } else {
                None
            };

            self.virtual_nodes.insert(
                virtual_id,
                AndroidVirtualNode {
                    virtual_view_id: virtual_id,
                    node_id,
                    parent_id: retained.parent_id,
                    android_class_name: android_class_for_role(role),
                    role,
                    bounds_pixels,
                    children_virtual_ids: child_virtual_ids,
                    label: retained.label.clone(),
                    value: retained.value.clone(),
                    enabled: (retained.flags & A11Y_FLAG_DISABLED) == 0,
                    focusable: (retained.flags & A11Y_FLAG_FOCUSABLE) != 0,
                    clickable: (retained.flags & A11Y_FLAG_CLICKABLE) != 0
                        || matches!(
                            role,
                            Role::Button
                                | Role::CheckBox
                                | Role::Switch
                                | Role::RadioButton
                                | Role::Link
                        ),
                    focused: node_id == effective_focus && self.window_focused,
                    checked,
                    password: role == Role::PasswordInput,
                },
            );

            built_nodes.push((NodeId(node_id), accesskit_node));
        }

        let focus_id = if visited.contains(&effective_focus) {
            effective_focus
        } else {
            root_id
        };

        let mut tree_info = TreeInfo::new(NodeId(root_id));
        tree_info.toolkit_name = Some(String::from("Cuju"));
        tree_info.toolkit_version = Some(String::from(env!("CARGO_PKG_VERSION")));

        self.last_tree_update = Some(TreeUpdate {
            nodes: built_nodes,
            tree: Some(tree_info),
            tree_id: TreeId::ROOT,
            focus: NodeId(focus_id),
        });

        self.outbound_events.push_back(PendingAndroidA11yEvent {
            virtual_view_id: abi::ACCESSIBILITY_HOST_VIEW_ID,
            event_type: abi::A11Y_EVENT_TYPE_WINDOW_CONTENT_CHANGED,
        });
        if previous_focus != Some(focus_id) {
            self.outbound_events.push_back(PendingAndroidA11yEvent {
                virtual_view_id: node_id_to_virtual_id(focus_id),
                event_type: abi::A11Y_EVENT_TYPE_VIEW_ACCESSIBILITY_FOCUSED,
            });
        }
    }
}

impl AccessibilityBridge for AndroidAccessibilityBridge {
    fn apply_diff(&mut self, operations: &[A11yDiffOp]) -> Result<(), PlatformError> {
        if operations.is_empty() {
            return Ok(());
        }
        let previous_focus = self.focus_id;
        for operation in operations {
            match operation {
                A11yDiffOp::SetRoot { root_id, focus_id } => {
                    self.root_id = (*root_id != 0).then_some(*root_id);
                    self.focus_id = (*focus_id != 0).then_some(*focus_id);
                }
                A11yDiffOp::UpsertNode {
                    node_id,
                    parent_id,
                    role,
                    flags,
                    bounds,
                    children,
                    label,
                    value,
                } => {
                    if *node_id == 0 {
                        continue;
                    }
                    self.nodes.insert(
                        *node_id,
                        RetainedNode {
                            parent_id: *parent_id,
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
        self.rebuild_tree(previous_focus);
        Ok(())
    }

    fn poll_actions(&mut self) -> Vec<InputEvent> {
        let mut guard = self
            .pending_actions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        guard.drain(..).collect()
    }
}

const fn node_id_to_virtual_id(node_id: u64) -> i32 {
    let masked = (node_id & 0x7FFF_FFFF) as i32;
    if masked <= 0 { 1 } else { masked }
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

const fn android_class_for_role(role: Role) -> &'static str {
    match role {
        Role::Button | Role::MenuItem | Role::Tab => "android.widget.Button",
        Role::CheckBox => "android.widget.CheckBox",
        Role::Switch => "android.widget.Switch",
        Role::RadioButton => "android.widget.RadioButton",
        Role::TextInput | Role::MultilineTextInput | Role::PasswordInput => {
            "android.widget.EditText"
        }
        Role::Label | Role::Heading | Role::Status | Role::Alert => "android.widget.TextView",
        Role::Image => "android.widget.ImageView",
        Role::Slider => "android.widget.SeekBar",
        Role::ProgressIndicator => "android.widget.ProgressBar",
        Role::List => "android.widget.ListView",
        Role::ScrollView => "android.widget.ScrollView",
        Role::Dialog => "android.app.Dialog",
        _ => "android.view.View",
    }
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
        node.set_bounds(Rect::new(
            f64::from(x),
            f64::from(y),
            f64::from(x) + f64::from(width.max(0.0)),
            f64::from(y) + f64::from(height.max(0.0)),
        ));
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
        _ => {}
    }
    if !children.is_empty() {
        node.set_children(children);
    }
    node
}

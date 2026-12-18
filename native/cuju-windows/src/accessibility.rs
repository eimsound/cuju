//! Windows AccessKit accessibility tree bridge and minimal UI Automation (UIA) COM root scaffold
//! implementing [`cuju_platform::AccessibilityBridge`].
//!
//! [`Win32AccessibilityBridge`] maintains the full validated [`accesskit::TreeUpdate`] model
//! (exposed via [`Win32AccessibilityBridge::latest_tree_update`]), translates assistive-technology
//! [`accesskit::ActionRequest`]s back into [`InputEvent::A11yAction`], and exposes the
//! `WM_GETOBJECT` / `UiaReturnRawElementProvider` integration seam via dynamic loading of
//! `uiautomationcore.dll`.
//!
//! **Current status**: [`UiaRootProvider`] is currently a minimal COM `IRawElementProviderSimple`
//! root scaffold/placeholder (returning empty properties and no pattern providers yet). Full live
//! UIA fragment-tree exposure / `accesskit_windows` wiring is pending Windows real-device
//! integration.

#![cfg(target_os = "windows")]

use core::ffi::c_void;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, Node, NodeId, Rect, Role, Toggled, TreeId,
    TreeInfo, TreeUpdate,
};
use cuju_platform::{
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
    A11Y_ROLE_TOOLTIP, A11Y_ROLE_WINDOW, A11yDiffOp, AccessibilityBridge, InputEvent,
    PlatformError, PlatformWaker,
};

use crate::abi::{GUID, HRESULT, HWND, LPARAM, LRESULT, WPARAM, Win32Variant, hresult, iid, wm};
use crate::com::DynamicLibrary;

type UiaReturnRawElementProviderFn =
    unsafe extern "system" fn(HWND, WPARAM, LPARAM, *mut c_void) -> LRESULT;
type UiaClientsAreListeningFn = unsafe extern "system" fn() -> i32;
type UiaHostProviderFromHwndFn = unsafe extern "system" fn(HWND, *mut *mut c_void) -> HRESULT;

const PROVIDER_OPTIONS_SERVER_SIDE_PROVIDER: u32 = 0x2;

/// Minimal pure-Rust COM `IRawElementProviderSimple` root scaffold/placeholder returned to Windows
/// UIA on `WM_GETOBJECT` (`UiaRootObjectId`).
///
/// This provider currently answers `QueryInterface`, `ProviderOptions`, and host provider
/// delegation while returning empty properties and no pattern providers. Full live UIA
/// fragment-tree exposure / `accesskit_windows` wiring is pending Windows real-device integration.
#[repr(C)]
pub struct UiaRootProvider {
    vtbl: *const UiaRootProviderVtbl,
    ref_count: AtomicU32,
    hwnd: HWND,
    host_provider_fn: Option<UiaHostProviderFromHwndFn>,
}

#[repr(C)]
struct UiaRootProviderVtbl {
    query_interface:
        unsafe extern "system" fn(*mut UiaRootProvider, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut UiaRootProvider) -> u32,
    release: unsafe extern "system" fn(*mut UiaRootProvider) -> u32,
    get_provider_options: unsafe extern "system" fn(*mut UiaRootProvider, *mut u32) -> HRESULT,
    get_pattern_provider:
        unsafe extern "system" fn(*mut UiaRootProvider, i32, *mut *mut c_void) -> HRESULT,
    get_property_value:
        unsafe extern "system" fn(*mut UiaRootProvider, i32, *mut Win32Variant) -> HRESULT,
    get_host_raw_element_provider:
        unsafe extern "system" fn(*mut UiaRootProvider, *mut *mut c_void) -> HRESULT,
}

static UIA_ROOT_PROVIDER_VTBL: UiaRootProviderVtbl = UiaRootProviderVtbl {
    query_interface: uia_root_qi,
    add_ref: uia_root_add_ref,
    release: uia_root_release,
    get_provider_options: uia_root_get_provider_options,
    get_pattern_provider: uia_root_get_pattern_provider,
    get_property_value: uia_root_get_property_value,
    get_host_raw_element_provider: uia_root_get_host_provider,
};

unsafe extern "system" fn uia_root_qi(
    this: *mut UiaRootProvider,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return hresult::E_POINTER;
    }
    let id = unsafe { *riid };
    if id == iid::IUNKNOWN || id == iid::IRAW_ELEMENT_PROVIDER_SIMPLE {
        unsafe {
            *ppv = this as *mut c_void;
            uia_root_add_ref(this);
        }
        hresult::S_OK
    } else {
        unsafe { *ppv = core::ptr::null_mut() };
        hresult::E_NOINTERFACE
    }
}

unsafe extern "system" fn uia_root_add_ref(this: *mut UiaRootProvider) -> u32 {
    unsafe { (*this).ref_count.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn uia_root_release(this: *mut UiaRootProvider) -> u32 {
    let prev = unsafe { (*this).ref_count.fetch_sub(1, Ordering::Release) };
    if prev == 1 {
        core::sync::atomic::fence(Ordering::Acquire);
        unsafe { drop(Box::from_raw(this)) };
    }
    prev.saturating_sub(1)
}

unsafe extern "system" fn uia_root_get_provider_options(
    _this: *mut UiaRootProvider,
    ret_val: *mut u32,
) -> HRESULT {
    if ret_val.is_null() {
        return hresult::E_POINTER;
    }
    unsafe { *ret_val = PROVIDER_OPTIONS_SERVER_SIDE_PROVIDER };
    hresult::S_OK
}

unsafe extern "system" fn uia_root_get_pattern_provider(
    _this: *mut UiaRootProvider,
    _pattern_id: i32,
    ret_val: *mut *mut c_void,
) -> HRESULT {
    if ret_val.is_null() {
        return hresult::E_POINTER;
    }
    unsafe { *ret_val = core::ptr::null_mut() };
    hresult::S_OK
}

unsafe extern "system" fn uia_root_get_property_value(
    _this: *mut UiaRootProvider,
    _property_id: i32,
    ret_val: *mut Win32Variant,
) -> HRESULT {
    if ret_val.is_null() {
        return hresult::E_POINTER;
    }
    // Zero-initialize Win32 VARIANT (VT_EMPTY = 0; 24 bytes on 64-bit, 16 bytes on 32-bit).
    unsafe { *ret_val = Win32Variant::empty() };
    hresult::S_OK
}

unsafe extern "system" fn uia_root_get_host_provider(
    this: *mut UiaRootProvider,
    ret_val: *mut *mut c_void,
) -> HRESULT {
    if ret_val.is_null() {
        return hresult::E_POINTER;
    }
    let provider = unsafe { &*this };
    if let Some(host_fn) = provider.host_provider_fn
        && !provider.hwnd.is_null()
    {
        return unsafe { host_fn(provider.hwnd, ret_val) };
    }
    unsafe { *ret_val = core::ptr::null_mut() };
    hresult::S_OK
}

impl UiaRootProvider {
    /// Allocates a ref-counted `UiaRootProvider` COM object (`ref_count = 1`) for `hwnd`.
    pub fn new_raw(hwnd: HWND, host_provider_fn: Option<UiaHostProviderFromHwndFn>) -> *mut c_void {
        Box::into_raw(Box::new(Self {
            vtbl: &UIA_ROOT_PROVIDER_VTBL,
            ref_count: AtomicU32::new(1),
            hwnd,
            host_provider_fn,
        })) as *mut c_void
    }

    /// Releases one COM reference on a raw `UiaRootProvider` pointer.
    ///
    /// # Safety
    /// `raw` must be a valid pointer returned by [`Self::new_raw`].
    pub unsafe fn release_raw(raw: *mut c_void) {
        if !raw.is_null() {
            unsafe { uia_root_release(raw as *mut UiaRootProvider) };
        }
    }
}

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
struct A11yMirror {
    root_id: Option<u64>,
    focus_id: Option<u64>,
    window_focused: bool,
    nodes: BTreeMap<u64, RetainedNode>,
    last_update: Option<TreeUpdate>,
}

impl A11yMirror {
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
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        let mut built_nodes = Vec::new();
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

/// Windows AccessKit accessibility tree bridge implementing [`AccessibilityBridge`].
///
/// Maintains the full [`accesskit::TreeUpdate`] model ([`Self::latest_tree_update`]) and action
/// queue while pairing it with the minimal [`UiaRootProvider`] COM root scaffold until full UIA
/// fragment-tree / `accesskit_windows` integration is wired on real Windows hardware.
pub struct Win32AccessibilityBridge {
    mirror: Arc<Mutex<A11yMirror>>,
    action_queue: Arc<Mutex<VecDeque<InputEvent>>>,
    waker: Option<Arc<dyn PlatformWaker>>,
    uia_lib: Option<DynamicLibrary>,
    uia_return_raw_provider: Option<UiaReturnRawElementProviderFn>,
    uia_clients_listening: Option<UiaClientsAreListeningFn>,
    uia_host_provider_from_hwnd: Option<UiaHostProviderFromHwndFn>,
}

impl Win32AccessibilityBridge {
    /// Creates a new Windows UIA accessibility bridge, dynamically resolving
    /// `uiautomationcore.dll` when available.
    pub fn new(waker: Option<Arc<dyn PlatformWaker>>) -> Self {
        let uia_lib = DynamicLibrary::load("uiautomationcore.dll");
        let uia_return_raw_provider = uia_lib
            .as_ref()
            .and_then(|lib| lib.get_symbol(c"UiaReturnRawElementProvider"))
            .map(|p| unsafe {
                core::mem::transmute::<*mut c_void, UiaReturnRawElementProviderFn>(p)
            });
        let uia_clients_listening = uia_lib
            .as_ref()
            .and_then(|lib| lib.get_symbol(c"UiaClientsAreListening"))
            .map(|p| unsafe { core::mem::transmute::<*mut c_void, UiaClientsAreListeningFn>(p) });
        let uia_host_provider_from_hwnd = uia_lib
            .as_ref()
            .and_then(|lib| lib.get_symbol(c"UiaHostProviderFromHwnd"))
            .map(|p| unsafe { core::mem::transmute::<*mut c_void, UiaHostProviderFromHwndFn>(p) });

        Self {
            mirror: Arc::new(Mutex::new(A11yMirror::default())),
            action_queue: Arc::new(Mutex::new(VecDeque::new())),
            waker,
            uia_lib,
            uia_return_raw_provider,
            uia_clients_listening,
            uia_host_provider_from_hwnd,
        }
    }

    /// Returns `true` when `uiautomationcore.dll` is loaded and at least one UIA client is active.
    pub fn uia_clients_listening(&self) -> bool {
        self.uia_clients_listening
            .map(|f| unsafe { f() != 0 })
            .unwrap_or(false)
    }

    /// Updates cached window focus state for UIA focus synchronization.
    pub fn set_window_focused(&mut self, focused: bool) {
        if let Ok(mut guard) = self.mirror.lock() {
            guard.window_focused = focused;
        }
    }

    /// Returns a clone of the latest validated AccessKit [`TreeUpdate`].
    pub fn latest_tree_update(&self) -> Option<TreeUpdate> {
        self.mirror.lock().ok()?.last_update.clone()
    }

    /// Enqueues an AccessKit [`ActionRequest`] translated into [`InputEvent::A11yAction`].
    pub fn dispatch_action_request(&mut self, request: ActionRequest) {
        if let Some(event) = translate_action_request(&request) {
            if let Ok(mut queue) = self.action_queue.lock() {
                queue.push_back(event);
            }
            if let Some(ref waker) = self.waker {
                let _ = waker.wake();
            }
        }
    }

    /// `WM_GETOBJECT` integration seam forwarding `UiaRootObjectId` (`-25`) to
    /// `UiaReturnRawElementProvider` when a raw `IRawElementProviderSimple*` is supplied.
    ///
    /// # Safety
    /// `hwnd` must be a valid window handle and `raw_provider` (if non-null) must point to a valid
    /// COM `IRawElementProviderSimple` implementation.
    pub unsafe fn handle_wm_getobject(
        &self,
        hwnd: HWND,
        w_param: WPARAM,
        l_param: LPARAM,
        raw_provider: *mut c_void,
    ) -> Option<LRESULT> {
        if l_param != wm::UIA_ROOT_OBJECT_ID || raw_provider.is_null() {
            return None;
        }
        let _keep_loaded = self.uia_lib.as_ref()?;
        let func = self.uia_return_raw_provider?;
        Some(unsafe { func(hwnd, w_param, l_param, raw_provider) })
    }

    /// Handles `WM_GETOBJECT` for `hwnd` using an automatically constructed [`UiaRootProvider`]
    /// minimal COM `IRawElementProviderSimple` root scaffold/placeholder (full UIA fragment-tree
    /// exposure is pending Windows real-device integration).
    ///
    /// # Safety
    /// `hwnd` must be a valid live Win32 window handle.
    pub unsafe fn handle_wm_getobject_for_hwnd(
        &self,
        hwnd: HWND,
        w_param: WPARAM,
        l_param: LPARAM,
    ) -> Option<LRESULT> {
        if l_param != wm::UIA_ROOT_OBJECT_ID {
            return None;
        }
        let provider = UiaRootProvider::new_raw(hwnd, self.uia_host_provider_from_hwnd);
        let res = unsafe { self.handle_wm_getobject(hwnd, w_param, l_param, provider) };
        unsafe { UiaRootProvider::release_raw(provider) };
        res
    }
}

impl ActionHandler for Win32AccessibilityBridge {
    fn do_action(&mut self, request: ActionRequest) {
        self.dispatch_action_request(request);
    }
}

impl AccessibilityBridge for Win32AccessibilityBridge {
    fn apply_diff(&mut self, operations: &[A11yDiffOp]) -> Result<(), PlatformError> {
        let mut guard = self.mirror.lock().map_err(|_| {
            PlatformError::Backend(String::from(
                "Win32 accessibility tree mirror lock poisoned",
            ))
        })?;
        for operation in operations {
            guard.apply_op(operation);
        }
        guard.last_update = guard.build_tree_update();
        Ok(())
    }

    fn poll_actions(&mut self) -> Vec<InputEvent> {
        let Ok(mut queue) = self.action_queue.lock() else {
            return Vec::new();
        };
        queue.drain(..).collect()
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

fn build_accesskit_node(retained: &RetainedNode, children: Vec<NodeId>) -> Node {
    let role = map_role(retained.role);
    let mut node = Node::new(role);
    if !retained.label.is_empty() {
        node.set_label(retained.label.clone());
    }
    if !retained.value.is_empty() {
        node.set_value(retained.value.clone());
    }
    let [x, y, w, h] = retained.bounds;
    if x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() {
        let x0 = f64::from(x);
        let y0 = f64::from(y);
        node.set_bounds(Rect::new(
            x0,
            y0,
            x0 + f64::from(w.max(0.0)),
            y0 + f64::from(h.max(0.0)),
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
    if !children.is_empty() {
        node.set_children(children);
    }
    node
}

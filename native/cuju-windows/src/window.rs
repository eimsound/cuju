//! Native Win32 [`Win32Window`] (`PlatformWindow`) and [`Win32Popup`] (`PlatformPopup`) with
//! custom title-bar hit testing, DPI-aware live resize, minimized/cloaked/occluded frame gating,
//! UTF-16 surrogate pair & IMM32 text input, `WM_POINTER*` & wheel input, DWM/DirectComposition
//! backdrop materials, OLE `IDropTarget` `CF_HDROP` drag-and-drop, UIA `WM_GETOBJECT` delegation,
//! and `SetTimer` delayed frames.

#![cfg(target_os = "windows")]

use core::ffi::c_void;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cuju_platform::{
    CursorShape, KeyModifiers, MaterialSupport, PlatformError, PlatformPopup, PlatformWindow,
    PointerButton, PopupAlignment, PopupPlacement, PopupRequest, PopupSide, SurfaceHandle,
    SurfaceSize, TextInputRect, TitleBarStyle, WindowActionKind, WindowConfig, WindowEvent,
    WindowEvents, WindowMaterial, WindowState,
};

use crate::abi::{
    APPBARDATA, BOOL, COMPOSITIONFORM, CREATESTRUCTW, DWORD, FORMATETC, GUID, HANDLE, HCURSOR,
    HIMC, HINSTANCE, HMONITOR, HRESULT, HWND, LPARAM, LRESULT, MARGINS, MINMAXINFO, MONITORINFO,
    NCCALCSIZE_PARAMS, PAINTSTRUCT, POINT, RECT, STGMEDIUM, TRACKMOUSEEVENT, UINT,
    WINDOWCOMPOSITIONATTRIBDATA, WINDOWPLACEMENT, WNDCLASSEXW, WPARAM, hresult, iid, vtable_slot,
    wm,
};
use crate::accessibility::Win32AccessibilityBridge;
use crate::com::{DynamicLibrary, from_wide, to_wide_null, vtable_entry};
use crate::hit_test::{
    AutoHideTaskbarEdge, FrameMetrics, HitTestFrame, compute_custom_nccalcsize,
    edge_flags_to_sc_size, ht, is_caption_button_ht,
};
use crate::input::{
    DEFAULT_PIXELS_PER_NOTCH, DoubleClickMetrics, ImeCompositionState, MultiClickTracker,
    Utf16SurrogateDecoder, Win32ModifierSnapshot, cursor_shape_to_idc, point_from_lparam,
    pointer_button_from_flags, pointer_id_from_wparam, translate_key_message,
    wheel_delta_from_wparam, wheel_delta_to_scroll_px, win_vk,
};
use crate::material::{BackdropMechanism, DwmBackdropPlan, dwm_attr, wca};
use crate::platform::{
    FramePacer, read_registry_dword, read_system_appearance, read_windows_build_number,
};

const GWLP_USERDATA: i32 = -21;
const GWL_STYLE: i32 = -16;
const CW_USEDEFAULT: i32 = 0x8000_0000_u32 as i32;
const SW_SHOWNORMAL: i32 = 1;
const SW_SHOWMINIMIZED: i32 = 2;
const SW_SHOWMAXIMIZED: i32 = 3;
const SW_SHOWNOACTIVATE: i32 = 4;
const SW_MINIMIZE: i32 = 6;
const SW_RESTORE: i32 = 9;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;
const SWP_NOOWNERZORDER: u32 = 0x0200;
const HWND_TOPMOST: HWND = (-1isize) as HWND;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const TME_LEAVE: u32 = 0x0000_0002;
const TME_NONCLIENT: u32 = 0x0000_0010;
const MA_NOACTIVATE: isize = 3;
const SM_CXSIZEFRAME: i32 = 32;
const SM_CYSIZEFRAME: i32 = 33;
const SM_CXDOUBLECLK: i32 = 36;
const SM_CYDOUBLECLK: i32 = 37;
const SM_CXPADDEDBORDER: i32 = 92;
const DELAY_FRAME_TIMER_ID: usize = 2;

const ABM_GETSTATE: DWORD = 0x0000_0004;
const ABM_GETAUTOHIDEBAREX: DWORD = 0x0000_000B;
const ABS_AUTOHIDE: usize = 0x0000_0001;
const ABE_LEFT: UINT = 0;
const ABE_TOP: UINT = 1;
const ABE_RIGHT: UINT = 2;
const ABE_BOTTOM: UINT = 3;

const CF_HDROP: u16 = 15;
const DVASPECT_CONTENT: DWORD = 1;
const TYMED_HGLOBAL: DWORD = 1;

#[repr(C)]
struct PointerInfo {
    pointer_type: u32,
    pointer_id: u32,
    frame_id: u32,
    pointer_flags: u32,
    source_device: *mut c_void,
    hwnd_target: HWND,
    pt_pixel_location: POINT,
    pt_himetric_location: POINT,
    pt_pixel_location_raw: POINT,
    pt_himetric_location_raw: POINT,
    dw_time: DWORD,
    history_count: u32,
    input_data: i32,
    dw_key_states: DWORD,
    performance_count: u64,
    button_change_type: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(lpwcx: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: HWND,
        h_menu: *mut c_void,
        h_instance: HINSTANCE,
        lp_param: *mut c_void,
    ) -> HWND;
    fn DestroyWindow(h_wnd: HWND) -> BOOL;
    fn ShowWindow(h_wnd: HWND, n_cmd_show: i32) -> BOOL;
    fn SetWindowTextW(h_wnd: HWND, lp_string: *const u16) -> BOOL;
    fn SetWindowPos(
        h_wnd: HWND,
        h_wnd_insert_after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        u_flags: u32,
    ) -> BOOL;
    fn GetClientRect(h_wnd: HWND, lp_rect: *mut RECT) -> BOOL;
    fn ScreenToClient(h_wnd: HWND, lp_point: *mut POINT) -> BOOL;
    fn ClientToScreen(h_wnd: HWND, lp_point: *mut POINT) -> BOOL;
    fn DefWindowProcW(h_wnd: HWND, msg: UINT, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
    fn SendMessageW(h_wnd: HWND, msg: UINT, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
    fn PostMessageW(h_wnd: HWND, msg: UINT, w_param: WPARAM, l_param: LPARAM) -> BOOL;
    fn SetWindowLongPtrW(h_wnd: HWND, n_index: i32, dw_new_long: isize) -> isize;
    fn GetWindowLongPtrW(h_wnd: HWND, n_index: i32) -> isize;
    fn BeginPaint(h_wnd: HWND, lp_paint: *mut PAINTSTRUCT) -> *mut c_void;
    fn EndPaint(h_wnd: HWND, lp_paint: *const PAINTSTRUCT) -> BOOL;
    fn SetCapture(h_wnd: HWND) -> HWND;
    fn ReleaseCapture() -> BOOL;
    fn TrackMouseEvent(lp_event_track: *mut TRACKMOUSEEVENT) -> BOOL;
    fn GetKeyState(n_virt_key: i32) -> i16;
    fn GetMessageTime() -> i32;
    fn GetDoubleClickTime() -> u32;
    fn LoadCursorW(h_instance: HINSTANCE, lp_cursor_name: *const u16) -> HCURSOR;
    fn SetCursor(h_cursor: HCURSOR) -> HCURSOR;
    fn IsIconic(h_wnd: HWND) -> BOOL;
    fn IsZoomed(h_wnd: HWND) -> BOOL;
    fn GetWindowPlacement(h_wnd: HWND, lpwndpl: *mut WINDOWPLACEMENT) -> BOOL;
    fn SetWindowPlacement(h_wnd: HWND, lpwndpl: *const WINDOWPLACEMENT) -> BOOL;
    fn MonitorFromWindow(hwnd: HWND, dw_flags: DWORD) -> HMONITOR;
    fn GetMonitorInfoW(h_monitor: HMONITOR, lpmi: *mut MONITORINFO) -> BOOL;
    fn SetTimer(
        h_wnd: HWND,
        n_id_event: usize,
        u_elapse: u32,
        lp_timer_func: *const c_void,
    ) -> usize;
    fn KillTimer(h_wnd: HWND, u_id_event: usize) -> BOOL;
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn GetSystemMetricsForDpi(n_index: i32, dpi: u32) -> i32;
    fn GetPointerInfo(pointer_id: u32, pointer_info: *mut PointerInfo) -> BOOL;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        dw_attribute: u32,
        pv_attribute: *const c_void,
        cb_attribute: u32,
    ) -> HRESULT;
    fn DwmGetWindowAttribute(
        hwnd: HWND,
        dw_attribute: u32,
        pv_attribute: *mut c_void,
        cb_attribute: u32,
    ) -> HRESULT;
    fn DwmExtendFrameIntoClientArea(hwnd: HWND, p_mar_inset: *const MARGINS) -> HRESULT;
}

#[link(name = "imm32")]
unsafe extern "system" {
    fn ImmGetContext(hwnd: HWND) -> HIMC;
    fn ImmReleaseContext(hwnd: HWND, himc: HIMC) -> BOOL;
    fn ImmAssociateContextEx(hwnd: HWND, himc: HIMC, dw_flags: DWORD) -> BOOL;
    fn ImmGetCompositionStringW(
        himc: HIMC,
        dw_index: DWORD,
        lp_buf: *mut c_void,
        dw_buf_len: DWORD,
    ) -> i32;
    fn ImmSetCompositionWindow(himc: HIMC, lp_comp_form: *const COMPOSITIONFORM) -> BOOL;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn RegisterDragDrop(hwnd: HWND, p_drop_target: *mut c_void) -> HRESULT;
    fn RevokeDragDrop(hwnd: HWND) -> HRESULT;
    fn ReleaseStgMedium(p_medium: *mut STGMEDIUM);
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHAppBarMessage(dw_message: DWORD, p_data: *mut APPBARDATA) -> usize;
    fn DragQueryFileW(h_drop: HANDLE, i_file: UINT, lpsz_file: *mut u16, cch: UINT) -> UINT;
}

/// Registry of live windows owned by a [`crate::platform::WindowsPlatform`] for frame tick fan-out.
#[derive(Default)]
pub(crate) struct WindowRegistry {
    entries: Vec<Rc<RefCell<WindowInner>>>,
}

impl WindowRegistry {
    pub(crate) fn insert(&mut self, inner: Rc<RefCell<WindowInner>>) {
        self.entries.push(inner);
    }

    pub(crate) fn remove(&mut self, id: u64) {
        self.entries.retain(|w| w.borrow().id != id);
    }

    pub(crate) fn collect_live_windows(&self) -> Vec<Win32WindowHandle> {
        self.entries
            .iter()
            .map(|inner| Win32WindowHandle {
                inner: Rc::clone(inner),
            })
            .collect()
    }
}

pub(crate) struct Win32WindowHandle {
    inner: Rc<RefCell<WindowInner>>,
}

impl Win32WindowHandle {
    pub(crate) fn deliver_frame_tick(&self, timestamp_milliseconds: u64) {
        let hwnd_opt = {
            let state = self.inner.borrow();
            if state.closed || !state.frame_requested || state.minimized || state.occluded {
                None
            } else {
                Some(state.hwnd)
            }
        };
        let Some(hwnd) = hwnd_opt else {
            return;
        };
        if is_window_cloaked(hwnd) {
            return;
        }
        let should_deliver = {
            let mut state = self.inner.borrow_mut();
            if state.closed || !state.frame_requested || state.minimized || state.occluded {
                false
            } else {
                state.frame_requested = false;
                true
            }
        };
        if should_deliver {
            dispatch_event(
                &self.inner,
                WindowEvent::Frame {
                    timestamp_milliseconds,
                },
            );
        }
    }
}

/// Pure-Rust COM `IDropTarget` implementation registered with `RegisterDragDrop`, reading
/// `CF_HDROP` dropped file paths via `IDataObject::GetData` + `DragQueryFileW`.
#[repr(C)]
struct ComDropTarget {
    vtbl: *const DropTargetVtbl,
    ref_count: AtomicU32,
    dropped_files: Arc<Mutex<Vec<String>>>,
}

#[repr(C)]
struct DropTargetVtbl {
    query_interface:
        unsafe extern "system" fn(*mut ComDropTarget, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut ComDropTarget) -> u32,
    release: unsafe extern "system" fn(*mut ComDropTarget) -> u32,
    drag_enter:
        unsafe extern "system" fn(*mut ComDropTarget, *mut c_void, u32, POINT, *mut u32) -> HRESULT,
    drag_over: unsafe extern "system" fn(*mut ComDropTarget, u32, POINT, *mut u32) -> HRESULT,
    drag_leave: unsafe extern "system" fn(*mut ComDropTarget) -> HRESULT,
    drop:
        unsafe extern "system" fn(*mut ComDropTarget, *mut c_void, u32, POINT, *mut u32) -> HRESULT,
}

static DROP_TARGET_VTBL: DropTargetVtbl = DropTargetVtbl {
    query_interface: drop_target_qi,
    add_ref: drop_target_add_ref,
    release: drop_target_release,
    drag_enter: drop_target_drag_enter,
    drag_over: drop_target_drag_over,
    drag_leave: drop_target_drag_leave,
    drop: drop_target_drop,
};

unsafe extern "system" fn drop_target_qi(
    this: *mut ComDropTarget,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return hresult::E_POINTER;
    }
    let id = unsafe { *riid };
    if id == iid::IUNKNOWN || id == iid::IDROPTARGET {
        unsafe {
            *ppv = this as *mut c_void;
            drop_target_add_ref(this);
        }
        hresult::S_OK
    } else {
        unsafe { *ppv = core::ptr::null_mut() };
        hresult::E_NOINTERFACE
    }
}

unsafe extern "system" fn drop_target_add_ref(this: *mut ComDropTarget) -> u32 {
    unsafe { (*this).ref_count.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn drop_target_release(this: *mut ComDropTarget) -> u32 {
    let prev = unsafe { (*this).ref_count.fetch_sub(1, Ordering::Release) };
    if prev == 1 {
        core::sync::atomic::fence(Ordering::Acquire);
        unsafe { drop(Box::from_raw(this)) };
    }
    prev.saturating_sub(1)
}

unsafe extern "system" fn drop_target_drag_enter(
    _this: *mut ComDropTarget,
    _data_obj: *mut c_void,
    _grf_key_state: u32,
    _point: POINT,
    pdw_effect: *mut u32,
) -> HRESULT {
    if !pdw_effect.is_null() {
        unsafe { *pdw_effect = 1 }; // DROPEFFECT_COPY
    }
    hresult::S_OK
}

unsafe extern "system" fn drop_target_drag_over(
    _this: *mut ComDropTarget,
    _grf_key_state: u32,
    _point: POINT,
    pdw_effect: *mut u32,
) -> HRESULT {
    if !pdw_effect.is_null() {
        unsafe { *pdw_effect = 1 };
    }
    hresult::S_OK
}

unsafe extern "system" fn drop_target_drag_leave(_this: *mut ComDropTarget) -> HRESULT {
    hresult::S_OK
}

unsafe extern "system" fn drop_target_drop(
    this: *mut ComDropTarget,
    data_obj: *mut c_void,
    _grf_key_state: u32,
    _point: POINT,
    pdw_effect: *mut u32,
) -> HRESULT {
    if !data_obj.is_null() {
        let fmt = FORMATETC {
            cf_format: CF_HDROP,
            ptd: core::ptr::null_mut(),
            dw_aspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL,
        };
        let mut medium = STGMEDIUM {
            tymed: 0,
            handle: core::ptr::null_mut(),
            p_unk_for_release: core::ptr::null_mut(),
        };
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *const FORMATETC,
                *mut STGMEDIUM,
            ) -> HRESULT =
                core::mem::transmute(vtable_entry(data_obj, vtable_slot::IDATA_OBJECT_GET_DATA));
            f(data_obj, &fmt, &mut medium)
        };
        if hr >= 0 {
            if medium.tymed == TYMED_HGLOBAL && !medium.handle.is_null() {
                let count =
                    unsafe { DragQueryFileW(medium.handle, 0xFFFF_FFFF, core::ptr::null_mut(), 0) };
                let mut paths = Vec::with_capacity(count as usize);
                for idx in 0..count {
                    let len =
                        unsafe { DragQueryFileW(medium.handle, idx, core::ptr::null_mut(), 0) };
                    if len > 0 {
                        let mut buf = vec![0u16; (len as usize) + 1];
                        let written = unsafe {
                            DragQueryFileW(medium.handle, idx, buf.as_mut_ptr(), len + 1)
                        };
                        if written > 0 {
                            paths.push(from_wide(&buf[..written as usize]));
                        }
                    }
                }
                if !paths.is_empty()
                    && let Ok(mut guard) = unsafe { (*this).dropped_files.lock() }
                {
                    guard.extend(paths);
                }
            }
            unsafe { ReleaseStgMedium(&mut medium) };
        }
    }
    if !pdw_effect.is_null() {
        unsafe { *pdw_effect = 1 };
    }
    hresult::S_OK
}

pub(crate) struct WindowInner {
    id: u64,
    hwnd: HWND,
    hinstance: HINSTANCE,
    is_popup: bool,
    popup_opaque: bool,
    events: Option<Box<dyn WindowEvents>>,
    pacer: Arc<FramePacer>,
    a11y_bridge: Arc<Win32AccessibilityBridge>,
    dropped_files: Arc<Mutex<Vec<String>>>,
    surface_size: SurfaceSize,
    scale_factor: f32,
    dpi: u32,
    focused: bool,
    state: WindowState,
    title_bar: TitleBarStyle,
    material: WindowMaterial,
    resizable: bool,
    dark: bool,
    minimum_size: Option<SurfaceSize>,
    maximum_size: Option<SurfaceSize>,
    before_fullscreen: WINDOWPLACEMENT,
    in_size_move: bool,
    minimized: bool,
    occluded: bool,
    closed: bool,
    frame_requested: bool,
    tracking_mouse_leave: bool,
    tracking_nc_leave: bool,
    nc_button_pressed: isize,
    buttons_down: u32,
    cursor_shape: CursorShape,
    surrogate_decoder: Utf16SurrogateDecoder,
    ime_state: ImeCompositionState,
    click_tracker: MultiClickTracker,
    drop_target_registered: bool,
}

/// Top-level native Win32 window implementing [`PlatformWindow`].
pub struct Win32Window {
    inner: Rc<RefCell<WindowInner>>,
    registry: Rc<RefCell<WindowRegistry>>,
    build_number: u32,
}

impl Win32Window {
    pub(crate) fn create(
        id: u64,
        hinstance: HINSTANCE,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
        pacer: Arc<FramePacer>,
        registry: Rc<RefCell<WindowRegistry>>,
        dark: bool,
    ) -> Result<Self, PlatformError> {
        register_cuju_window_class(hinstance);
        let build_number = read_windows_build_number();
        let transparency = is_transparency_enabled();
        let plan = DwmBackdropPlan::plan_window(
            config.material,
            build_number,
            dark,
            config.title_bar,
            transparency,
        );

        let mut style = wm::WS_OVERLAPPEDWINDOW | wm::WS_CLIPSIBLINGS | wm::WS_CLIPCHILDREN;
        if !config.resizable {
            style &= !(wm::WS_THICKFRAME | wm::WS_MAXIMIZEBOX);
        }
        if !config.decorated {
            style = wm::WS_POPUP | wm::WS_CLIPSIBLINGS | wm::WS_CLIPCHILDREN;
        }
        let mut ex_style = 0u32;
        if config.always_on_top {
            ex_style |= wm::WS_EX_TOPMOST;
        }
        if plan.requires_direct_composition_alpha {
            ex_style |= wm::WS_EX_NOREDIRECTIONBITMAP;
        }

        let dropped_files = Arc::new(Mutex::new(Vec::new()));
        let inner = Rc::new(RefCell::new(WindowInner {
            id,
            hwnd: core::ptr::null_mut(),
            hinstance,
            is_popup: false,
            popup_opaque: true,
            events: Some(events),
            pacer,
            a11y_bridge: Arc::new(Win32AccessibilityBridge::new(None)),
            dropped_files: Arc::clone(&dropped_files),
            surface_size: config.size,
            scale_factor: 1.0,
            dpi: 96,
            focused: false,
            state: config.state,
            title_bar: config.title_bar,
            material: config.material,
            resizable: config.resizable,
            dark,
            minimum_size: config.minimum_size,
            maximum_size: config.maximum_size,
            before_fullscreen: WINDOWPLACEMENT::default(),
            in_size_move: false,
            minimized: false,
            occluded: false,
            closed: false,
            frame_requested: false,
            tracking_mouse_leave: false,
            tracking_nc_leave: false,
            nc_button_pressed: ht::HTNOWHERE,
            buttons_down: 0,
            cursor_shape: CursorShape::Default,
            surrogate_decoder: Utf16SurrogateDecoder::new(),
            ime_state: ImeCompositionState::new(),
            click_tracker: MultiClickTracker::new(),
            drop_target_registered: false,
        }));

        let class_name = to_wide_null("CujuNativeWindow");
        let title_wide = to_wide_null(&config.title);
        // Transfer ownership via Option::take in WM_NCCREATE so CreateWindowExW failure never
        // double-frees regardless of whether WM_NCCREATE ran before failure.
        let mut create_param: Option<Rc<RefCell<WindowInner>>> = Some(Rc::clone(&inner));
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                title_wide.as_ptr(),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                config.size.width.max(1) as i32,
                config.size.height.max(1) as i32,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                hinstance,
                (&raw mut create_param) as *mut c_void,
            )
        };
        if hwnd.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "CreateWindowExW failed for Win32Window",
            )));
        }

        let geometry = query_window_geometry(hwnd);
        {
            let mut state = inner.borrow_mut();
            state.hwnd = hwnd;
            apply_geometry(&mut state, geometry);
        }

        apply_backdrop_plan(hwnd, &plan);

        // Register OLE IDropTarget for external file drag-and-drop (CF_HDROP).
        let drop_target = Box::into_raw(Box::new(ComDropTarget {
            vtbl: &DROP_TARGET_VTBL,
            ref_count: AtomicU32::new(1),
            dropped_files,
        }));
        let reg_hr = unsafe { RegisterDragDrop(hwnd, drop_target as *mut c_void) };
        unsafe { drop_target_release(drop_target) };
        if reg_hr >= 0 {
            inner.borrow_mut().drop_target_registered = true;
        }

        if config.visible {
            let cmd = match config.state {
                WindowState::Minimized => SW_SHOWMINIMIZED,
                WindowState::Maximized => SW_SHOWMAXIMIZED,
                WindowState::Normal | WindowState::Fullscreen => SW_SHOWNORMAL,
            };
            unsafe { ShowWindow(hwnd, cmd) };
        }

        registry.borrow_mut().insert(Rc::clone(&inner));
        Ok(Self {
            inner,
            registry,
            build_number,
        })
    }

    /// Notifies the window that a D3D11 frame has been presented (matches `HostWindow` hook).
    pub fn notify_frame_presented(&mut self) {
        self.inner.borrow_mut().occluded = false;
    }

    /// Marks the window occluded after `Present1` returns `DXGI_STATUS_OCCLUDED`.
    pub fn set_occluded(&mut self, occluded: bool) {
        self.inner.borrow_mut().occluded = occluded;
    }

    /// Attaches a shared [`Win32AccessibilityBridge`] to handle `WM_GETOBJECT` UIA requests.
    pub fn set_accessibility_bridge(&mut self, bridge: Arc<Win32AccessibilityBridge>) {
        self.inner.borrow_mut().a11y_bridge = bridge;
    }

    /// Drains any external file paths dropped onto the window via OLE `CF_HDROP`.
    pub fn take_dropped_files(&mut self) -> Vec<String> {
        let queue = Arc::clone(&self.inner.borrow().dropped_files);
        let Ok(mut guard) = queue.lock() else {
            return Vec::new();
        };
        core::mem::take(&mut *guard)
    }
}

impl PlatformWindow for Win32Window {
    fn id(&self) -> u64 {
        self.inner.borrow().id
    }

    fn surface_handle(&self) -> SurfaceHandle {
        let state = self.inner.borrow();
        SurfaceHandle::Win32 {
            window_handle: state.hwnd,
            instance_handle: state.hinstance,
        }
    }

    fn surface_size(&self) -> SurfaceSize {
        self.inner.borrow().surface_size
    }

    fn scale_factor(&self) -> f32 {
        self.inner.borrow().scale_factor
    }

    fn is_focused(&self) -> bool {
        self.inner.borrow().focused
    }

    fn state(&self) -> WindowState {
        self.inner.borrow().state
    }

    fn request_frame(&mut self) {
        let tick_target = {
            let mut state = self.inner.borrow_mut();
            if state.closed || state.frame_requested {
                return;
            }
            state.frame_requested = true;
            if !state.minimized && !state.occluded {
                Some((state.hwnd, Arc::clone(&state.pacer)))
            } else {
                None
            }
        };
        if let Some((hwnd, pacer)) = tick_target
            && !is_window_cloaked(hwnd)
        {
            pacer.request_tick();
        }
    }

    fn request_frame_after(&mut self, delay: Duration) {
        let ms = delay.as_millis().min(u32::MAX as u128) as u32;
        if ms == 0 {
            self.request_frame();
            return;
        }
        let hwnd = {
            let state = self.inner.borrow();
            if state.closed {
                core::ptr::null_mut()
            } else {
                state.hwnd
            }
        };
        if !hwnd.is_null() {
            unsafe {
                SetTimer(hwnd, DELAY_FRAME_TIMER_ID, ms.max(1), core::ptr::null());
            }
        }
    }

    fn close(&mut self) {
        let (id, hwnd, revoke_drop) = {
            let mut state = self.inner.borrow_mut();
            if state.closed {
                return;
            }
            state.closed = true;
            let revoke = state.drop_target_registered && !state.hwnd.is_null();
            state.drop_target_registered = false;
            (state.id, state.hwnd, revoke)
        };
        self.registry.borrow_mut().remove(id);
        if revoke_drop {
            unsafe { RevokeDragDrop(hwnd) };
        }
        if !hwnd.is_null() {
            unsafe { DestroyWindow(hwnd) };
        }
    }

    fn set_title(&mut self, title: &str) {
        let hwnd = {
            let state = self.inner.borrow();
            if state.closed {
                core::ptr::null_mut()
            } else {
                state.hwnd
            }
        };
        if !hwnd.is_null() {
            let wide = to_wide_null(title);
            unsafe { SetWindowTextW(hwnd, wide.as_ptr()) };
        }
    }

    fn set_cursor(&mut self, shape: CursorShape) {
        self.inner.borrow_mut().cursor_shape = shape;
        apply_cursor_shape(shape);
    }

    fn set_ime_state(&mut self, rectangle: TextInputRect) {
        let (hwnd, scale) = {
            let state = self.inner.borrow();
            if state.closed || state.hwnd.is_null() {
                return;
            }
            (state.hwnd, state.scale_factor)
        };
        unsafe {
            if !rectangle.enabled {
                ImmAssociateContextEx(hwnd, core::ptr::null_mut(), 0);
                return;
            }
            ImmAssociateContextEx(hwnd, core::ptr::null_mut(), wm::IACE_DEFAULT);
            let himc = ImmGetContext(hwnd);
            if !himc.is_null() {
                let form = COMPOSITIONFORM {
                    dw_style: wm::CFS_POINT,
                    pt_current_pos: POINT {
                        x: (rectangle.x * scale).round() as i32,
                        y: ((rectangle.y + rectangle.height) * scale).round() as i32,
                    },
                    rc_area: RECT {
                        left: (rectangle.x * scale).round() as i32,
                        top: (rectangle.y * scale).round() as i32,
                        right: ((rectangle.x + rectangle.width) * scale).round() as i32,
                        bottom: ((rectangle.y + rectangle.height) * scale).round() as i32,
                    },
                };
                ImmSetCompositionWindow(himc, &form);
                ImmReleaseContext(hwnd, himc);
            }
        }
    }

    fn set_state(&mut self, state: WindowState) {
        let (hwnd, prev_state, before_fullscreen) = {
            let inner_state = self.inner.borrow();
            if inner_state.closed || inner_state.hwnd.is_null() {
                return;
            }
            (
                inner_state.hwnd,
                inner_state.state,
                inner_state.before_fullscreen,
            )
        };

        if prev_state == WindowState::Fullscreen && state != WindowState::Fullscreen {
            leave_fullscreen(hwnd, &before_fullscreen);
        }
        match state {
            WindowState::Normal => unsafe {
                ShowWindow(hwnd, SW_RESTORE);
            },
            WindowState::Minimized => unsafe {
                ShowWindow(hwnd, SW_MINIMIZE);
            },
            WindowState::Maximized => unsafe {
                ShowWindow(hwnd, SW_SHOWMAXIMIZED);
            },
            WindowState::Fullscreen => {
                let saved = capture_window_placement(hwnd);
                self.inner.borrow_mut().before_fullscreen = saved;
                enter_fullscreen(hwnd);
            }
        }
        self.inner.borrow_mut().state = state;
    }

    fn set_size_limits(&mut self, minimum: Option<SurfaceSize>, maximum: Option<SurfaceSize>) {
        let mut state = self.inner.borrow_mut();
        state.minimum_size = minimum;
        state.maximum_size = maximum;
    }

    fn set_appearance(&mut self, dark: bool) {
        let (hwnd, material, title_bar) = {
            let mut state = self.inner.borrow_mut();
            state.dark = dark;
            (state.hwnd, state.material, state.title_bar)
        };
        let plan = DwmBackdropPlan::plan_window(
            material,
            self.build_number,
            dark,
            title_bar,
            is_transparency_enabled(),
        );
        apply_backdrop_plan(hwnd, &plan);
    }

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        let (dark, title_bar) = {
            let state = self.inner.borrow();
            (state.dark, state.title_bar)
        };
        DwmBackdropPlan::plan_window(
            material,
            self.build_number,
            dark,
            title_bar,
            is_transparency_enabled(),
        )
        .support
    }

    fn set_window_material(&mut self, material: WindowMaterial, _blur_radius: f32) {
        let (hwnd, dark, title_bar) = {
            let mut state = self.inner.borrow_mut();
            state.material = material;
            (state.hwnd, state.dark, state.title_bar)
        };
        let plan = DwmBackdropPlan::plan_window(
            material,
            self.build_number,
            dark,
            title_bar,
            is_transparency_enabled(),
        );
        apply_backdrop_plan(hwnd, &plan);
    }

    fn perform_window_action(&mut self, action: WindowActionKind, edge_flags: u8) {
        let hwnd = self.inner.borrow().hwnd;
        if hwnd.is_null() {
            return;
        }
        match action {
            WindowActionKind::Close => unsafe {
                PostMessageW(hwnd, wm::WM_SYSCOMMAND, wm::SC_CLOSE, 0);
            },
            WindowActionKind::Minimize => unsafe {
                PostMessageW(hwnd, wm::WM_SYSCOMMAND, wm::SC_MINIMIZE, 0);
            },
            WindowActionKind::Maximize => unsafe {
                PostMessageW(hwnd, wm::WM_SYSCOMMAND, wm::SC_MAXIMIZE, 0);
            },
            WindowActionKind::Restore => unsafe {
                PostMessageW(hwnd, wm::WM_SYSCOMMAND, wm::SC_RESTORE, 0);
            },
            WindowActionKind::BeginDrag => unsafe {
                ReleaseCapture();
                SendMessageW(
                    hwnd,
                    wm::WM_SYSCOMMAND,
                    wm::SC_MOVE | ht::HTCAPTION as usize,
                    0,
                );
            },
            WindowActionKind::BeginResize => {
                if let Some(command) = edge_flags_to_sc_size(edge_flags) {
                    unsafe {
                        ReleaseCapture();
                        SendMessageW(hwnd, wm::WM_SYSCOMMAND, command, 0);
                    }
                }
            }
            WindowActionKind::SetFullscreen => self.set_state(WindowState::Fullscreen),
            WindowActionKind::UnsetFullscreen => self.set_state(WindowState::Normal),
        }
    }

    fn create_popup(
        &mut self,
        popup_id: u64,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
    ) -> Result<Box<dyn PlatformPopup>, PlatformError> {
        let (owner_hwnd, hinstance, scale_factor, dark, pacer) = {
            let state = self.inner.borrow();
            (
                state.hwnd,
                state.hinstance,
                state.scale_factor,
                state.dark,
                Arc::clone(&state.pacer),
            )
        };
        let popup = Win32Popup::create(
            popup_id,
            owner_hwnd,
            hinstance,
            scale_factor,
            dark,
            self.build_number,
            request,
            events,
            pacer,
            Rc::clone(&self.registry),
        )?;
        Ok(Box::new(popup))
    }
}

impl Drop for Win32Window {
    fn drop(&mut self) {
        self.close();
    }
}

/// Owned non-activating Win32 popup surface (`WS_POPUP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`).
pub struct Win32Popup {
    popup_id: u64,
    owner_hwnd: HWND,
    placement: PopupPlacement,
    inner: Rc<RefCell<WindowInner>>,
    registry: Rc<RefCell<WindowRegistry>>,
    build_number: u32,
}

impl Win32Popup {
    #[allow(clippy::too_many_arguments)]
    fn create(
        popup_id: u64,
        owner_hwnd: HWND,
        hinstance: HINSTANCE,
        scale: f32,
        dark: bool,
        build_number: u32,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
        pacer: Arc<FramePacer>,
        registry: Rc<RefCell<WindowRegistry>>,
    ) -> Result<Self, PlatformError> {
        register_cuju_window_class(hinstance);
        let placement = resolve_popup_placement(request);
        let mut origin = POINT {
            x: (placement.bounds[0] * scale).round() as i32,
            y: (placement.bounds[1] * scale).round() as i32,
        };
        unsafe { ClientToScreen(owner_hwnd, &mut origin) };
        let width_px = (placement.bounds[2] * scale).round().max(1.0) as i32;
        let height_px = (placement.bounds[3] * scale).round().max(1.0) as i32;

        let mut ex_style = wm::WS_EX_TOOLWINDOW | wm::WS_EX_NOACTIVATE | wm::WS_EX_TOPMOST;
        if !request.opaque {
            ex_style |= wm::WS_EX_NOREDIRECTIONBITMAP;
        }
        let style = wm::WS_POPUP | wm::WS_CLIPSIBLINGS | wm::WS_CLIPCHILDREN;

        let inner = Rc::new(RefCell::new(WindowInner {
            id: popup_id,
            hwnd: core::ptr::null_mut(),
            hinstance,
            is_popup: true,
            popup_opaque: request.opaque,
            events: Some(events),
            pacer,
            a11y_bridge: Arc::new(Win32AccessibilityBridge::new(None)),
            dropped_files: Arc::new(Mutex::new(Vec::new())),
            surface_size: SurfaceSize {
                width: width_px as u32,
                height: height_px as u32,
            },
            scale_factor: scale,
            dpi: (scale * 96.0).round().max(96.0) as u32,
            focused: false,
            state: WindowState::Normal,
            title_bar: TitleBarStyle::System,
            material: WindowMaterial::None,
            resizable: false,
            dark,
            minimum_size: None,
            maximum_size: None,
            before_fullscreen: WINDOWPLACEMENT::default(),
            in_size_move: false,
            minimized: false,
            occluded: false,
            closed: false,
            frame_requested: false,
            tracking_mouse_leave: false,
            tracking_nc_leave: false,
            nc_button_pressed: ht::HTNOWHERE,
            buttons_down: 0,
            cursor_shape: CursorShape::Default,
            surrogate_decoder: Utf16SurrogateDecoder::new(),
            ime_state: ImeCompositionState::new(),
            click_tracker: MultiClickTracker::new(),
            drop_target_registered: false,
        }));

        let class_name = to_wide_null("CujuNativeWindow");
        let empty = to_wide_null("");
        let mut create_param: Option<Rc<RefCell<WindowInner>>> = Some(Rc::clone(&inner));
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                empty.as_ptr(),
                style,
                origin.x,
                origin.y,
                width_px,
                height_px,
                owner_hwnd,
                core::ptr::null_mut(),
                hinstance,
                (&raw mut create_param) as *mut c_void,
            )
        };
        if hwnd.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "CreateWindowExW failed for Win32Popup",
            )));
        }

        inner.borrow_mut().hwnd = hwnd;
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        registry.borrow_mut().insert(Rc::clone(&inner));

        Ok(Self {
            popup_id,
            owner_hwnd,
            placement,
            inner,
            registry,
            build_number,
        })
    }
}

impl PlatformWindow for Win32Popup {
    fn id(&self) -> u64 {
        self.popup_id
    }

    fn surface_handle(&self) -> SurfaceHandle {
        let state = self.inner.borrow();
        SurfaceHandle::Win32 {
            window_handle: state.hwnd,
            instance_handle: state.hinstance,
        }
    }

    fn surface_size(&self) -> SurfaceSize {
        self.inner.borrow().surface_size
    }

    fn scale_factor(&self) -> f32 {
        self.inner.borrow().scale_factor
    }

    fn is_focused(&self) -> bool {
        false
    }

    fn request_frame(&mut self) {
        let pacer = {
            let mut state = self.inner.borrow_mut();
            if state.closed || state.frame_requested {
                return;
            }
            state.frame_requested = true;
            Arc::clone(&state.pacer)
        };
        pacer.request_tick();
    }

    fn close(&mut self) {
        let hwnd = {
            let mut state = self.inner.borrow_mut();
            if state.closed {
                return;
            }
            state.closed = true;
            state.hwnd
        };
        self.registry.borrow_mut().remove(self.popup_id);
        if !hwnd.is_null() {
            unsafe { DestroyWindow(hwnd) };
        }
    }

    fn set_title(&mut self, _title: &str) {}

    fn set_cursor(&mut self, shape: CursorShape) {
        self.inner.borrow_mut().cursor_shape = shape;
        apply_cursor_shape(shape);
    }

    fn set_ime_state(&mut self, _rectangle: TextInputRect) {}

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        let (dark, popup_opaque) = {
            let state = self.inner.borrow();
            (state.dark, state.popup_opaque)
        };
        DwmBackdropPlan::plan_popup(
            material,
            self.build_number,
            dark,
            24.0,
            popup_opaque,
            is_transparency_enabled(),
        )
        .support
    }

    fn set_window_material(&mut self, material: WindowMaterial, blur_radius: f32) {
        let (hwnd, dark, popup_opaque) = {
            let mut state = self.inner.borrow_mut();
            state.material = material;
            (state.hwnd, state.dark, state.popup_opaque)
        };
        let plan = DwmBackdropPlan::plan_popup(
            material,
            self.build_number,
            dark,
            blur_radius,
            popup_opaque,
            is_transparency_enabled(),
        );
        apply_backdrop_plan(hwnd, &plan);
    }
}

impl PlatformPopup for Win32Popup {
    fn popup_id(&self) -> u64 {
        self.popup_id
    }

    fn placement(&self) -> PopupPlacement {
        self.placement
    }

    fn reposition(&mut self, request: &PopupRequest) -> Result<(), PlatformError> {
        let placement = resolve_popup_placement(request);
        let (hwnd, scale) = {
            let state = self.inner.borrow();
            if state.closed || state.hwnd.is_null() {
                return Err(PlatformError::SurfaceLost(String::from("popup is closed")));
            }
            (state.hwnd, state.scale_factor)
        };
        let mut origin = POINT {
            x: (placement.bounds[0] * scale).round() as i32,
            y: (placement.bounds[1] * scale).round() as i32,
        };
        unsafe { ClientToScreen(self.owner_hwnd, &mut origin) };
        let w = (placement.bounds[2] * scale).round().max(1.0) as i32;
        let h = (placement.bounds[3] * scale).round().max(1.0) as i32;
        unsafe {
            SetWindowPos(hwnd, HWND_TOPMOST, origin.x, origin.y, w, h, SWP_NOACTIVATE);
        }
        self.inner.borrow_mut().surface_size = SurfaceSize {
            width: w as u32,
            height: h as u32,
        };
        self.placement = placement;
        Ok(())
    }
}

impl Drop for Win32Popup {
    fn drop(&mut self) {
        self.close();
    }
}

fn register_cuju_window_class(hinstance: HINSTANCE) {
    let class_name = to_wide_null("CujuNativeWindow");
    let wc = WNDCLASSEXW {
        cb_size: core::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfn_wnd_proc: Some(cuju_wnd_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinstance,
        h_icon: core::ptr::null_mut(),
        h_cursor: core::ptr::null_mut(),
        hbr_background: core::ptr::null_mut(),
        lpsz_menu_name: core::ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: core::ptr::null_mut(),
    };
    let _ = unsafe { RegisterClassExW(&wc) };
}

fn resolve_popup_placement(request: &PopupRequest) -> PopupPlacement {
    let [anchor_x, anchor_y, anchor_width, anchor_height] = request.anchor;
    let [popup_width, popup_height] = request.size;
    let x = match request.side {
        PopupSide::Left => anchor_x - request.gap - popup_width,
        PopupSide::Right => anchor_x + anchor_width + request.gap,
        PopupSide::Below | PopupSide::Above => match request.alignment {
            PopupAlignment::Leading => anchor_x,
            PopupAlignment::Center => anchor_x + (anchor_width - popup_width) * 0.5,
            PopupAlignment::Trailing => anchor_x + anchor_width - popup_width,
        },
    } + request.offset[0];
    let y = match request.side {
        PopupSide::Above => anchor_y - request.gap - popup_height,
        PopupSide::Below => anchor_y + anchor_height + request.gap,
        PopupSide::Left | PopupSide::Right => match request.alignment {
            PopupAlignment::Leading => anchor_y,
            PopupAlignment::Center => anchor_y + (anchor_height - popup_height) * 0.5,
            PopupAlignment::Trailing => anchor_y + anchor_height - popup_height,
        },
    } + request.offset[1];
    PopupPlacement {
        bounds: [x, y, popup_width.max(1.0), popup_height.max(1.0)],
        side: request.side,
    }
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut cloaked: u32 = 0;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            dwm_attr::DWMWA_CLOAKED,
            (&raw mut cloaked) as *mut c_void,
            core::mem::size_of::<u32>() as u32,
        ) >= 0
            && cloaked != 0
    }
}

fn is_transparency_enabled() -> bool {
    !read_registry_dword(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "EnableTransparency",
    )
    .is_some_and(|v| v == 0)
}

fn query_autohide_taskbar_edge(hwnd: HWND) -> AutoHideTaskbarEdge {
    let mut state_data = APPBARDATA {
        cb_size: core::mem::size_of::<APPBARDATA>() as DWORD,
        h_wnd: core::ptr::null_mut(),
        u_callback_message: 0,
        u_edge: 0,
        rc: RECT::default(),
        l_param: 0,
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut state_data) };
    if (state & ABS_AUTOHIDE) == 0 {
        return AutoHideTaskbarEdge::None;
    }

    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cb_size: core::mem::size_of::<MONITORINFO>() as DWORD,
        ..MONITORINFO::default()
    };
    if hmon.is_null() || unsafe { GetMonitorInfoW(hmon, &mut mi) } == 0 {
        return AutoHideTaskbarEdge::None;
    }

    for (edge_id, edge_enum) in [
        (ABE_BOTTOM, AutoHideTaskbarEdge::Bottom),
        (ABE_TOP, AutoHideTaskbarEdge::Top),
        (ABE_LEFT, AutoHideTaskbarEdge::Left),
        (ABE_RIGHT, AutoHideTaskbarEdge::Right),
    ] {
        let mut edge_data = APPBARDATA {
            cb_size: core::mem::size_of::<APPBARDATA>() as DWORD,
            h_wnd: core::ptr::null_mut(),
            u_callback_message: 0,
            u_edge: edge_id,
            rc: mi.rc_monitor,
            l_param: 0,
        };
        if unsafe { SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut edge_data) } != 0 {
            return edge_enum;
        }
    }
    AutoHideTaskbarEdge::None
}

fn apply_backdrop_plan(hwnd: HWND, plan: &DwmBackdropPlan) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        let dark_val = plan.dark_mode_value;
        let _ = DwmSetWindowAttribute(
            hwnd,
            plan.dark_mode_attr,
            (&raw const dark_val) as *const c_void,
            core::mem::size_of::<u32>() as u32,
        );
        if let Some(margins) = plan.extend_frame_margins {
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
        match plan.mechanism {
            BackdropMechanism::None => {}
            BackdropMechanism::DwmSystemBackdrop { backdrop_type } => {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    dwm_attr::DWMWA_SYSTEMBACKDROP_TYPE,
                    (&raw const backdrop_type) as *const c_void,
                    core::mem::size_of::<u32>() as u32,
                );
            }
            BackdropMechanism::DwmMicaEffect { enabled } => {
                let val: u32 = u32::from(enabled);
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    dwm_attr::DWMWA_MICA_EFFECT,
                    (&raw const val) as *const c_void,
                    core::mem::size_of::<u32>() as u32,
                );
            }
            BackdropMechanism::Win10CompositionAccent { mut policy } => {
                if let Some(user32) = DynamicLibrary::load("user32.dll")
                    && let Some(sym) = user32.get_symbol(c"SetWindowCompositionAttribute")
                {
                    type SetWcaFn =
                        unsafe extern "system" fn(HWND, *mut WINDOWCOMPOSITIONATTRIBDATA) -> BOOL;
                    let f: SetWcaFn = core::mem::transmute(sym);
                    let mut data = WINDOWCOMPOSITIONATTRIBDATA {
                        attrib: wca::WCA_ACCENT_POLICY,
                        pv_data: (&raw mut policy) as *mut c_void,
                        cb_data: core::mem::size_of_val(&policy),
                    };
                    let _ = f(hwnd, &mut data);
                }
            }
            BackdropMechanism::PopupDirectCompositionAcrylic(params) => {
                if params.use_host_backdrop_brush {
                    let on: u32 = 1;
                    let _ = DwmSetWindowAttribute(
                        hwnd,
                        dwm_attr::DWMWA_USE_HOSTBACKDROPBRUSH,
                        (&raw const on) as *const c_void,
                        core::mem::size_of::<u32>() as u32,
                    );
                }
            }
        }
    }
}

fn apply_cursor_shape(shape: CursorShape) {
    match cursor_shape_to_idc(shape) {
        Some(idc_id) => unsafe {
            let hcursor = LoadCursorW(core::ptr::null_mut(), idc_id as *const u16);
            if !hcursor.is_null() {
                SetCursor(hcursor);
            }
        },
        None => unsafe {
            SetCursor(core::ptr::null_mut());
        },
    }
}

fn read_frame_metrics(dpi: u32) -> FrameMetrics {
    let cx = unsafe { GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) };
    let cy = unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) };
    let pad = unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
    if cx > 0 && cy > 0 {
        FrameMetrics {
            cx_size_frame: cx,
            cy_size_frame: cy,
            padded_border: pad.max(0),
            dpi,
        }
    } else {
        FrameMetrics::for_dpi(dpi)
    }
}

#[derive(Clone, Copy)]
struct QueriedGeometry {
    minimized: bool,
    dpi: u32,
    scale_factor: f32,
    surface_size: Option<SurfaceSize>,
}

fn query_window_geometry(hwnd: HWND) -> QueriedGeometry {
    if hwnd.is_null() {
        return QueriedGeometry {
            minimized: false,
            dpi: 96,
            scale_factor: 1.0,
            surface_size: None,
        };
    }
    let minimized = unsafe { IsIconic(hwnd) != 0 };
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let scale_factor = (dpi as f32) / 96.0;
    let mut rc = RECT::default();
    let surface_size = if unsafe { GetClientRect(hwnd, &mut rc) } != 0 {
        Some(SurfaceSize {
            width: rc.width() as u32,
            height: rc.height() as u32,
        })
    } else {
        None
    };
    QueriedGeometry {
        minimized,
        dpi,
        scale_factor,
        surface_size,
    }
}

fn apply_geometry(state: &mut WindowInner, geometry: QueriedGeometry) {
    state.minimized = geometry.minimized;
    state.dpi = geometry.dpi;
    state.scale_factor = geometry.scale_factor;
    if let Some(surface_size) = geometry.surface_size {
        state.surface_size = surface_size;
    }
}

fn current_modifiers() -> KeyModifiers {
    let is_down = |vk: u32| unsafe { GetKeyState(vk as i32) < 0 };
    let is_toggled = |vk: u32| unsafe { (GetKeyState(vk as i32) & 1) != 0 };
    Win32ModifierSnapshot {
        shift_down: is_down(win_vk::VK_SHIFT),
        control_down: is_down(win_vk::VK_CONTROL),
        alt_down: is_down(win_vk::VK_MENU),
        left_win_down: is_down(win_vk::VK_LWIN),
        right_win_down: is_down(win_vk::VK_RWIN),
        caps_lock_toggled: is_toggled(win_vk::VK_CAPITAL),
        num_lock_toggled: is_toggled(win_vk::VK_NUMLOCK),
    }
    .to_key_modifiers()
}

fn capture_window_placement(hwnd: HWND) -> WINDOWPLACEMENT {
    let mut pl = WINDOWPLACEMENT {
        length: core::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..WINDOWPLACEMENT::default()
    };
    unsafe { GetWindowPlacement(hwnd, &mut pl) };
    pl
}

fn enter_fullscreen(hwnd: HWND) {
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    unsafe {
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            style & !((wm::WS_CAPTION | wm::WS_THICKFRAME) as isize),
        );
    }
    let mut mi = MONITORINFO {
        cb_size: core::mem::size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if unsafe { GetMonitorInfoW(hmon, &mut mi) } != 0 {
        unsafe {
            SetWindowPos(
                hwnd,
                core::ptr::null_mut(),
                mi.rc_monitor.left,
                mi.rc_monitor.top,
                mi.rc_monitor.width(),
                mi.rc_monitor.height(),
                SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
        }
    }
}

fn leave_fullscreen(hwnd: HWND, before_fullscreen: &WINDOWPLACEMENT) {
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    unsafe {
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            style | ((wm::WS_CAPTION | wm::WS_THICKFRAME) as isize),
        );
        SetWindowPlacement(hwnd, before_fullscreen);
        SetWindowPos(
            hwnd,
            core::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE
                | SWP_NOSIZE
                | SWP_NOZORDER
                | SWP_NOOWNERZORDER
                | SWP_FRAMECHANGED
                | SWP_NOACTIVATE,
        );
    }
}

fn dispatch_event(inner: &Rc<RefCell<WindowInner>>, event: WindowEvent) {
    let (id, mut events) = {
        let mut state = inner.borrow_mut();
        (state.id, state.events.take())
    };
    if let Some(ref mut cb) = events {
        cb.on_event(id, event);
    }
    let mut state = inner.borrow_mut();
    if state.events.is_none() {
        state.events = events;
    }
}

fn read_imm_string(himc: HIMC, flag: u32) -> Option<String> {
    let bytes = unsafe { ImmGetCompositionStringW(himc, flag, core::ptr::null_mut(), 0) };
    if bytes <= 0 {
        return None;
    }
    let units = (bytes as usize) / 2;
    let mut buf = vec![0u16; units];
    let written = unsafe {
        ImmGetCompositionStringW(himc, flag, buf.as_mut_ptr() as *mut c_void, bytes as u32)
    };
    if written <= 0 {
        return None;
    }
    Some(from_wide(&buf[..(written as usize) / 2]))
}

unsafe extern "system" fn cuju_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if msg == wm::WM_NCCREATE {
        let cs = l_param as *const CREATESTRUCTW;
        if !cs.is_null() {
            let slot = unsafe { (*cs).lp_create_params } as *mut Option<Rc<RefCell<WindowInner>>>;
            if !slot.is_null()
                && let Some(rc) = unsafe { (*slot).take() }
            {
                rc.borrow_mut().hwnd = hwnd;
                let raw_inner = Rc::into_raw(rc) as isize;
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_inner) };
            }
        }
        return unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) };
    }

    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<WindowInner>;
    if raw.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) };
    }

    // Borrow an Rc clone without consuming the HWND's reference (released on WM_NCDESTROY).
    unsafe { Rc::increment_strong_count(raw) };
    let inner: Rc<RefCell<WindowInner>> = unsafe { Rc::from_raw(raw) };

    let result = handle_window_message(&inner, hwnd, msg, w_param, l_param);

    if msg == wm::WM_NCDESTROY {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Rc::from_raw(raw));
        }
    }

    result
}

fn handle_window_message(
    inner: &Rc<RefCell<WindowInner>>,
    hwnd: HWND,
    msg: UINT,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match msg {
        wm::WM_MOUSEACTIVATE => {
            if inner.borrow().is_popup {
                return MA_NOACTIVATE;
            }
            unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
        }
        wm::WM_GETOBJECT => {
            if l_param == wm::UIA_ROOT_OBJECT_ID {
                let bridge = Arc::clone(&inner.borrow().a11y_bridge);
                if let Some(res) =
                    unsafe { bridge.handle_wm_getobject_for_hwnd(hwnd, w_param, l_param) }
                {
                    return res;
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
        }
        wm::WM_ERASEBKGND => 1,
        wm::WM_PAINT => {
            let mut ps = unsafe { core::mem::zeroed::<PAINTSTRUCT>() };
            unsafe {
                BeginPaint(hwnd, &mut ps);
                EndPaint(hwnd, &ps);
            }
            0
        }
        wm::WM_NCCALCSIZE if w_param != 0 => {
            let (custom, fullscreen, dpi) = {
                let state = inner.borrow();
                (
                    state.title_bar == TitleBarStyle::Custom,
                    state.state == WindowState::Fullscreen,
                    state.dpi,
                )
            };
            if !custom || fullscreen {
                return unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) };
            }
            let params = l_param as *mut NCCALCSIZE_PARAMS;
            let orig = unsafe { (*params).rgrc[0] };
            let def_res = unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) };
            let after_def = unsafe { (*params).rgrc[0] };
            let metrics = read_frame_metrics(dpi);
            let maximized = unsafe { IsZoomed(hwnd) != 0 };
            let auto_hide = if maximized {
                query_autohide_taskbar_edge(hwnd)
            } else {
                AutoHideTaskbarEdge::None
            };
            unsafe {
                (*params).rgrc[0] = compute_custom_nccalcsize(
                    orig, after_def, metrics, maximized, fullscreen, auto_hide,
                );
            }
            def_res
        }
        wm::WM_NCHITTEST => {
            let (custom, fullscreen, resizable, dpi, size) = {
                let state = inner.borrow();
                (
                    state.title_bar == TitleBarStyle::Custom,
                    state.state == WindowState::Fullscreen,
                    state.resizable,
                    state.dpi,
                    state.surface_size,
                )
            };
            let def_ht = unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) };
            if !custom || fullscreen {
                return def_ht;
            }
            let (screen_x, screen_y) = point_from_lparam(l_param);
            let mut point = POINT {
                x: screen_x,
                y: screen_y,
            };
            unsafe { ScreenToClient(hwnd, &mut point) };
            let frame = HitTestFrame {
                client_width_px: size.width as i32,
                client_height_px: size.height as i32,
                metrics: read_frame_metrics(dpi),
                resizable,
                maximized: unsafe { IsZoomed(hwnd) != 0 },
                fullscreen,
                custom_title_bar: custom,
            };
            let (win_id, events) = {
                let mut state = inner.borrow_mut();
                (state.id, state.events.take())
            };
            let resolved = frame.resolve(def_ht, point.x, point.y, |lx, ly| {
                events
                    .as_ref()
                    .map_or(cuju_platform::FrameHit::Client, |cb| {
                        cb.hit_test_frame(win_id, lx, ly)
                    })
            });
            let mut state = inner.borrow_mut();
            if state.events.is_none() {
                state.events = events;
            }
            resolved
        }
        wm::WM_NCMOUSEMOVE => {
            let (screen_x, screen_y) = point_from_lparam(l_param);
            let mut point = POINT {
                x: screen_x,
                y: screen_y,
            };
            unsafe { ScreenToClient(hwnd, &mut point) };
            let (need_track, scale) = {
                let state = inner.borrow();
                (!state.tracking_nc_leave, state.scale_factor)
            };
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cb_size: core::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dw_flags: TME_LEAVE | TME_NONCLIENT,
                    hwnd_track: hwnd,
                    dw_hover_time: 0,
                };
                let ok = unsafe { TrackMouseEvent(&mut tme) != 0 };
                inner.borrow_mut().tracking_nc_leave = ok;
            }
            dispatch_event(
                inner,
                WindowEvent::PointerMove {
                    x: (point.x as f32) / scale,
                    y: (point.y as f32) / scale,
                    modifiers: current_modifiers(),
                },
            );
            unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
        }
        wm::WM_NCMOUSELEAVE => {
            inner.borrow_mut().tracking_nc_leave = false;
            dispatch_event(inner, WindowEvent::PointerLeave);
            unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
        }
        wm::WM_NCLBUTTONDOWN if is_caption_button_ht(w_param as isize) => {
            inner.borrow_mut().nc_button_pressed = w_param as isize;
            0
        }
        wm::WM_NCLBUTTONUP => {
            let pressed = {
                let mut state = inner.borrow_mut();
                let prev = state.nc_button_pressed;
                state.nc_button_pressed = ht::HTNOWHERE;
                prev
            };
            if pressed == ht::HTNOWHERE {
                return unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) };
            }
            if pressed == w_param as isize {
                let cmd = match pressed {
                    ht::HTMINBUTTON => wm::SC_MINIMIZE,
                    ht::HTMAXBUTTON => {
                        if unsafe { IsZoomed(hwnd) != 0 } {
                            wm::SC_RESTORE
                        } else {
                            wm::SC_MAXIMIZE
                        }
                    }
                    _ => wm::SC_CLOSE,
                };
                unsafe { SendMessageW(hwnd, wm::WM_SYSCOMMAND, cmd, l_param) };
            }
            0
        }
        wm::WM_NCLBUTTONDBLCLK if is_caption_button_ht(w_param as isize) => 0,
        wm::WM_GETMINMAXINFO => {
            let mmi = l_param as *mut MINMAXINFO;
            if !mmi.is_null() {
                let (minimum_size, maximum_size, scale) = {
                    let state = inner.borrow();
                    (state.minimum_size, state.maximum_size, state.scale_factor)
                };
                if let Some(minimum) = minimum_size {
                    unsafe {
                        (*mmi).pt_min_track_size.x = (minimum.width as f32 * scale).round() as i32;
                        (*mmi).pt_min_track_size.y = (minimum.height as f32 * scale).round() as i32;
                    }
                }
                if let Some(maximum) = maximum_size {
                    unsafe {
                        (*mmi).pt_max_track_size.x = (maximum.width as f32 * scale).round() as i32;
                        (*mmi).pt_max_track_size.y = (maximum.height as f32 * scale).round() as i32;
                    }
                }
            }
            0
        }
        wm::WM_SIZE => {
            if w_param == wm::SIZE_MINIMIZED {
                {
                    let mut state = inner.borrow_mut();
                    state.minimized = true;
                    state.state = WindowState::Minimized;
                }
                dispatch_event(inner, WindowEvent::StateChanged(WindowState::Minimized));
                return 0;
            }
            let geometry = query_window_geometry(hwnd);
            let (surface_size, scale, in_size_move, new_state) = {
                let mut state = inner.borrow_mut();
                apply_geometry(&mut state, geometry);
                state.minimized = false;
                let new_state = if state.state == WindowState::Fullscreen {
                    WindowState::Fullscreen
                } else if w_param == wm::SIZE_MAXIMIZED {
                    WindowState::Maximized
                } else {
                    WindowState::Normal
                };
                let changed = new_state != state.state;
                state.state = new_state;
                (
                    state.surface_size,
                    state.scale_factor,
                    state.in_size_move,
                    changed.then_some(new_state),
                )
            };
            if let Some(window_state) = new_state {
                dispatch_event(inner, WindowEvent::StateChanged(window_state));
            }
            dispatch_event(
                inner,
                WindowEvent::Resize {
                    width_pixels: surface_size.width,
                    height_pixels: surface_size.height,
                    scale,
                },
            );
            // Live resize: deliver requested frame synchronously inside WM_SIZE while dragging.
            if in_size_move {
                let deliver_now = {
                    let mut state = inner.borrow_mut();
                    if state.frame_requested {
                        state.frame_requested = false;
                        true
                    } else {
                        false
                    }
                };
                if deliver_now {
                    dispatch_event(
                        inner,
                        WindowEvent::Frame {
                            timestamp_milliseconds: unsafe { GetMessageTime() as u32 as u64 },
                        },
                    );
                }
            }
            0
        }
        wm::WM_DPICHANGED => {
            let suggested = l_param as *const RECT;
            if !suggested.is_null() {
                let rect = unsafe { *suggested };
                unsafe {
                    SetWindowPos(
                        hwnd,
                        core::ptr::null_mut(),
                        rect.left,
                        rect.top,
                        rect.width(),
                        rect.height(),
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            let geometry = query_window_geometry(hwnd);
            let (surface_size, scale) = {
                let mut state = inner.borrow_mut();
                apply_geometry(&mut state, geometry);
                (state.surface_size, state.scale_factor)
            };
            dispatch_event(
                inner,
                WindowEvent::Resize {
                    width_pixels: surface_size.width,
                    height_pixels: surface_size.height,
                    scale,
                },
            );
            0
        }
        wm::WM_ENTERSIZEMOVE => {
            inner.borrow_mut().in_size_move = true;
            0
        }
        wm::WM_EXITSIZEMOVE => {
            inner.borrow_mut().in_size_move = false;
            0
        }
        wm::WM_TIMER if w_param == DELAY_FRAME_TIMER_ID => {
            unsafe { KillTimer(hwnd, DELAY_FRAME_TIMER_ID) };
            let tick_pacer = {
                let mut state = inner.borrow_mut();
                state.frame_requested = true;
                if !state.minimized && !state.occluded {
                    Some(Arc::clone(&state.pacer))
                } else {
                    None
                }
            };
            if let Some(pacer) = tick_pacer
                && !is_window_cloaked(hwnd)
            {
                pacer.request_tick();
            }
            0
        }
        wm::WM_SETTINGCHANGE
        | wm::WM_SYSCOLORCHANGE
        | wm::WM_THEMECHANGED
        | wm::WM_DWMCOLORIZATIONCOLORCHANGED => {
            let app = read_system_appearance();
            dispatch_event(inner, WindowEvent::Appearance(app));
            unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
        }
        wm::WM_SETFOCUS => {
            inner.borrow_mut().focused = true;
            dispatch_event(inner, WindowEvent::Focus { focused: true });
            0
        }
        wm::WM_KILLFOCUS => {
            {
                let mut state = inner.borrow_mut();
                state.focused = false;
                state.nc_button_pressed = ht::HTNOWHERE;
                state.surrogate_decoder.reset();
                state.click_tracker.reset();
            }
            dispatch_event(inner, WindowEvent::Focus { focused: false });
            0
        }
        wm::WM_SETCURSOR => {
            if (l_param & 0xFFFF) == ht::HTCLIENT {
                let shape = inner.borrow().cursor_shape;
                apply_cursor_shape(shape);
                return 1;
            }
            unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
        }
        wm::WM_MOUSEMOVE => {
            let (px, py) = point_from_lparam(l_param);
            let (need_track, scale) = {
                let state = inner.borrow();
                (
                    !state.tracking_mouse_leave && state.buttons_down == 0,
                    state.scale_factor,
                )
            };
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cb_size: core::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dw_flags: TME_LEAVE,
                    hwnd_track: hwnd,
                    dw_hover_time: 0,
                };
                let ok = unsafe { TrackMouseEvent(&mut tme) != 0 };
                inner.borrow_mut().tracking_mouse_leave = ok;
            }
            dispatch_event(
                inner,
                WindowEvent::PointerMove {
                    x: (px as f32) / scale,
                    y: (py as f32) / scale,
                    modifiers: current_modifiers(),
                },
            );
            0
        }
        wm::WM_MOUSELEAVE => {
            inner.borrow_mut().tracking_mouse_leave = false;
            dispatch_event(inner, WindowEvent::PointerLeave);
            0
        }
        wm::WM_CANCELMODE => {
            {
                let mut state = inner.borrow_mut();
                state.buttons_down = 0;
                state.nc_button_pressed = ht::HTNOWHERE;
            }
            dispatch_event(inner, WindowEvent::PointerCancel);
            0
        }
        wm::WM_LBUTTONDOWN | wm::WM_RBUTTONDOWN | wm::WM_MBUTTONDOWN => {
            let button = match msg {
                wm::WM_LBUTTONDOWN => PointerButton::Primary,
                wm::WM_RBUTTONDOWN => PointerButton::Secondary,
                _ => PointerButton::Middle,
            };
            let (px, py) = point_from_lparam(l_param);
            let now_ms = unsafe { GetMessageTime() as u32 };
            let dc_time = unsafe { GetDoubleClickTime() };
            let dpi = inner.borrow().dpi;
            let cx = unsafe { GetSystemMetricsForDpi(SM_CXDOUBLECLK, dpi) };
            let cy = unsafe { GetSystemMetricsForDpi(SM_CYDOUBLECLK, dpi) };
            let (need_capture, scale, click_count) = {
                let mut state = inner.borrow_mut();
                let need_cap = state.buttons_down == 0;
                state.buttons_down += 1;
                let count = state.click_tracker.register_press(
                    button,
                    px,
                    py,
                    now_ms,
                    DoubleClickMetrics {
                        time_ms: dc_time,
                        cx_px: cx,
                        cy_px: cy,
                    },
                );
                (need_cap, state.scale_factor, count)
            };
            if need_capture {
                unsafe { SetCapture(hwnd) };
            }
            dispatch_event(
                inner,
                WindowEvent::PointerDown {
                    x: (px as f32) / scale,
                    y: (py as f32) / scale,
                    button,
                    click_count,
                    modifiers: current_modifiers(),
                },
            );
            0
        }
        wm::WM_LBUTTONUP | wm::WM_RBUTTONUP | wm::WM_MBUTTONUP => {
            let button = match msg {
                wm::WM_LBUTTONUP => PointerButton::Primary,
                wm::WM_RBUTTONUP => PointerButton::Secondary,
                _ => PointerButton::Middle,
            };
            let (px, py) = point_from_lparam(l_param);
            let (need_release, scale) = {
                let mut state = inner.borrow_mut();
                state.buttons_down = state.buttons_down.saturating_sub(1);
                (state.buttons_down == 0, state.scale_factor)
            };
            if need_release {
                unsafe { ReleaseCapture() };
            }
            dispatch_event(
                inner,
                WindowEvent::PointerUp {
                    x: (px as f32) / scale,
                    y: (py as f32) / scale,
                    button,
                    modifiers: current_modifiers(),
                },
            );
            0
        }
        wm::WM_MOUSEWHEEL | wm::WM_MOUSEHWHEEL => {
            let (screen_x, screen_y) = point_from_lparam(l_param);
            let mut point = POINT {
                x: screen_x,
                y: screen_y,
            };
            unsafe { ScreenToClient(hwnd, &mut point) };
            let scale = inner.borrow().scale_factor;
            let raw_delta = wheel_delta_from_wparam(w_param);
            let (dx, dy) = wheel_delta_to_scroll_px(
                raw_delta,
                msg == wm::WM_MOUSEHWHEEL,
                DEFAULT_PIXELS_PER_NOTCH,
            );
            dispatch_event(
                inner,
                WindowEvent::Scroll {
                    x: (point.x as f32) / scale,
                    y: (point.y as f32) / scale,
                    dx,
                    dy,
                    modifiers: current_modifiers(),
                },
            );
            0
        }
        wm::WM_POINTERDOWN
        | wm::WM_POINTERUPDATE
        | wm::WM_POINTERUP
        | wm::WM_POINTERLEAVE
        | wm::WM_POINTERCAPTURECHANGED => {
            let pid = u32::from(pointer_id_from_wparam(w_param));
            let mut info = unsafe { core::mem::zeroed::<PointerInfo>() };
            if unsafe { GetPointerInfo(pid, &mut info) } != 0 {
                let mut point = info.pt_pixel_location;
                unsafe { ScreenToClient(hwnd, &mut point) };
                let scale = inner.borrow().scale_factor;
                let x = (point.x as f32) / scale;
                let y = (point.y as f32) / scale;
                let modifiers = current_modifiers();
                let button = pointer_button_from_flags(info.pointer_flags);
                let event = match msg {
                    wm::WM_POINTERDOWN => WindowEvent::PointerDown {
                        x,
                        y,
                        button: if button == PointerButton::None {
                            PointerButton::Primary
                        } else {
                            button
                        },
                        click_count: 1,
                        modifiers,
                    },
                    wm::WM_POINTERUPDATE => WindowEvent::PointerMove { x, y, modifiers },
                    wm::WM_POINTERUP => WindowEvent::PointerUp {
                        x,
                        y,
                        button: if button == PointerButton::None {
                            PointerButton::Primary
                        } else {
                            button
                        },
                        modifiers,
                    },
                    wm::WM_POINTERLEAVE => WindowEvent::PointerLeave,
                    _ => WindowEvent::PointerCancel,
                };
                dispatch_event(inner, event);
            }
            0
        }
        wm::WM_KEYDOWN | wm::WM_SYSKEYDOWN => {
            if let Some(event) =
                translate_key_message(true, w_param as u32, l_param, current_modifiers())
            {
                dispatch_event(inner, event);
            }
            if msg == wm::WM_SYSKEYDOWN {
                unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
            } else {
                0
            }
        }
        wm::WM_KEYUP | wm::WM_SYSKEYUP => {
            if let Some(event) =
                translate_key_message(false, w_param as u32, l_param, current_modifiers())
            {
                dispatch_event(inner, event);
            }
            if msg == wm::WM_SYSKEYUP {
                unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
            } else {
                0
            }
        }
        wm::WM_CHAR => {
            let decoded = inner
                .borrow_mut()
                .surrogate_decoder
                .push_code_unit(w_param as u16);
            if let Some(text) = decoded {
                dispatch_event(inner, WindowEvent::TextInput { text });
            }
            0
        }
        wm::WM_IME_SETCONTEXT => {
            let masked = l_param & !(wm::ISC_SHOWUICOMPOSITIONWINDOW as isize);
            unsafe { DefWindowProcW(hwnd, msg, w_param, masked) }
        }
        wm::WM_IME_STARTCOMPOSITION => {
            inner.borrow_mut().ime_state.on_start_composition();
            0
        }
        wm::WM_IME_COMPOSITION => {
            let flags = l_param as u32;
            let himc = unsafe { ImmGetContext(hwnd) };
            let mut events = Vec::new();
            if !himc.is_null() {
                let result_str = if flags & wm::GCS_RESULTSTR != 0 {
                    read_imm_string(himc, wm::GCS_RESULTSTR)
                } else {
                    None
                };
                let comp_str = if flags & wm::GCS_COMPSTR != 0 {
                    read_imm_string(himc, wm::GCS_COMPSTR)
                } else {
                    None
                };
                let cursor_position = if flags & wm::GCS_CURSORPOS != 0 {
                    let position = unsafe {
                        ImmGetCompositionStringW(himc, wm::GCS_CURSORPOS, core::ptr::null_mut(), 0)
                    };
                    (position >= 0).then_some(position as u32)
                } else {
                    None
                };
                unsafe { ImmReleaseContext(hwnd, himc) };
                events = inner.borrow_mut().ime_state.on_composition_update(
                    result_str.as_deref(),
                    comp_str.as_deref(),
                    cursor_position,
                );
            }
            for event in events {
                dispatch_event(inner, event);
            }
            0
        }
        wm::WM_IME_ENDCOMPOSITION => {
            if let Some(event) = inner.borrow_mut().ime_state.on_end_composition() {
                dispatch_event(inner, event);
            }
            0
        }
        wm::WM_CLOSE => {
            dispatch_event(inner, WindowEvent::CloseRequested);
            0
        }
        wm::WM_DESTROY => {
            let revoke_drop = {
                let mut state = inner.borrow_mut();
                state.closed = true;
                let revoke = state.drop_target_registered;
                state.drop_target_registered = false;
                revoke
            };
            if revoke_drop {
                unsafe { RevokeDragDrop(hwnd) };
            }
            dispatch_event(inner, WindowEvent::Closed);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

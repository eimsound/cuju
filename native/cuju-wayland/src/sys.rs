//! Low-level FFI declarations for `libwayland-client`, `libwayland-cursor`, and
//! `wayland-scanner`-generated protocol interface tables.

#![allow(dead_code)]

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::ptr;

/// C ABI layout matching `struct wl_message` in `<wayland-util.h>`.
#[repr(C)]
pub struct WlMessage {
    pub name: *const c_char,
    pub signature: *const c_char,
    pub types: *const *const WlInterface,
}

// Generated Wayland protocol tables are immutable static descriptors.
unsafe impl Sync for WlMessage {}

/// C ABI layout matching `struct wl_interface` in `<wayland-util.h>`.
#[repr(C)]
pub struct WlInterface {
    pub name: *const c_char,
    pub version: c_int,
    pub method_count: c_int,
    pub methods: *const WlMessage,
    pub event_count: c_int,
    pub events: *const WlMessage,
}

unsafe impl Sync for WlInterface {}

/// Opaque `struct wl_display`.
#[repr(C)]
pub struct WlDisplay {
    _private: [u8; 0],
}

/// Opaque `struct wl_proxy`.
#[repr(C)]
pub struct WlProxy {
    _private: [u8; 0],
}

/// C ABI layout matching `struct wl_array` in `<wayland-util.h>`.
#[repr(C)]
pub struct WlArray {
    pub size: usize,
    pub alloc: usize,
    pub data: *mut c_void,
}

/// C ABI layout matching `union wl_argument` in `<wayland-util.h>`.
#[repr(C)]
#[derive(Clone, Copy)]
pub union WlArgument {
    pub i: i32,
    pub u: u32,
    pub f: i32,
    pub s: *const c_char,
    pub o: *mut WlProxy,
    pub n: u32,
    pub a: *mut WlArray,
    pub h: i32,
}

impl WlArgument {
    pub const fn int(value: i32) -> Self {
        Self { i: value }
    }

    pub const fn uint(value: u32) -> Self {
        Self { u: value }
    }

    pub const fn fixed(value: i32) -> Self {
        Self { f: value }
    }

    pub const fn string(value: *const c_char) -> Self {
        Self { s: value }
    }

    pub const fn object(value: *mut WlProxy) -> Self {
        Self { o: value }
    }

    pub const fn new_id() -> Self {
        Self { o: ptr::null_mut() }
    }

    pub const fn fd(value: i32) -> Self {
        Self { h: value }
    }
}

/// C ABI layout matching `struct wl_cursor_image` in `<wayland-cursor.h>`.
#[repr(C)]
pub struct WlCursorImage {
    pub width: u32,
    pub height: u32,
    pub hotspot_x: u32,
    pub hotspot_y: u32,
    pub delay: u32,
}

/// C ABI layout matching `struct wl_cursor` in `<wayland-cursor.h>`.
#[repr(C)]
pub struct WlCursor {
    pub image_count: c_uint,
    pub images: *mut *mut WlCursorImage,
    pub name: *mut c_char,
}

/// Opaque `struct wl_cursor_theme`.
#[repr(C)]
pub struct WlCursorTheme {
    _private: [u8; 0],
}

/// Callback type matching `wl_dispatcher_func_t` in `<wayland-util.h>`.
pub type WlDispatcherFunc = unsafe extern "C" fn(
    dispatcher_data: *const c_void,
    target: *mut c_void,
    opcode: u32,
    message: *const WlMessage,
    arguments: *mut WlArgument,
) -> c_int;

/// `WL_MARSHAL_FLAG_DESTROY` (`1 << 0`).
pub const WL_MARSHAL_FLAG_DESTROY: u32 = 1 << 0;

/// Converts a Wayland `wl_fixed_t` (24.8 fixed point) to `f64`.
#[inline]
pub fn wl_fixed_to_f64(value: i32) -> f64 {
    f64::from(value) / 256.0
}

/// Converts a Wayland `wl_fixed_t` (24.8 fixed point) to `f32`.
#[inline]
pub fn wl_fixed_to_f32(value: i32) -> f32 {
    wl_fixed_to_f64(value) as f32
}

/// Reads an interface's C name string safely.
pub fn interface_name(interface: &'static WlInterface) -> &'static str {
    assert!(!interface.name.is_null());
    // SAFETY: Wayland protocol `wl_interface` descriptors contain static NUL-terminated UTF-8 names.
    unsafe {
        CStr::from_ptr(interface.name)
            .to_str()
            .expect("wl_interface.name must be valid UTF-8")
    }
}

unsafe extern "C" {
    // ---- libwayland-client core functions ----
    pub fn wl_display_connect(name: *const c_char) -> *mut WlDisplay;
    pub fn wl_display_disconnect(display: *mut WlDisplay);
    pub fn wl_display_get_fd(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_dispatch_pending(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_roundtrip(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_flush(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_prepare_read(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_read_events(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_cancel_read(display: *mut WlDisplay);
    pub fn wl_display_get_error(display: *mut WlDisplay) -> c_int;
    pub fn wl_display_get_protocol_error(
        display: *mut WlDisplay,
        interface: *mut *const WlInterface,
        id: *mut u32,
    ) -> u32;

    pub fn wl_proxy_marshal_array_flags(
        proxy: *mut WlProxy,
        opcode: u32,
        interface: *const WlInterface,
        version: u32,
        flags: u32,
        arguments: *mut WlArgument,
    ) -> *mut WlProxy;
    pub fn wl_proxy_add_dispatcher(
        proxy: *mut WlProxy,
        dispatcher_function: WlDispatcherFunc,
        dispatcher_data: *const c_void,
        data: *mut c_void,
    ) -> c_int;
    pub fn wl_proxy_get_user_data(proxy: *mut WlProxy) -> *mut c_void;
    pub fn wl_proxy_get_version(proxy: *mut WlProxy) -> u32;
    pub fn wl_proxy_get_id(proxy: *mut WlProxy) -> u32;
    pub fn wl_proxy_destroy(proxy: *mut WlProxy);

    // ---- libwayland-cursor functions ----
    pub fn wl_cursor_theme_load(
        name: *const c_char,
        size: c_int,
        shm: *mut WlProxy,
    ) -> *mut WlCursorTheme;
    pub fn wl_cursor_theme_destroy(theme: *mut WlCursorTheme);
    pub fn wl_cursor_theme_get_cursor(
        theme: *mut WlCursorTheme,
        name: *const c_char,
    ) -> *mut WlCursor;
    pub fn wl_cursor_image_get_buffer(image: *mut WlCursorImage) -> *mut WlProxy;

    // ---- Core Wayland interfaces (from libwayland-client) ----
    pub static wl_display_interface: WlInterface;
    pub static wl_registry_interface: WlInterface;
    pub static wl_callback_interface: WlInterface;
    pub static wl_compositor_interface: WlInterface;
    pub static wl_shm_interface: WlInterface;
    pub static wl_surface_interface: WlInterface;
    pub static wl_region_interface: WlInterface;
    pub static wl_subcompositor_interface: WlInterface;
    pub static wl_subsurface_interface: WlInterface;
    pub static wl_seat_interface: WlInterface;
    pub static wl_pointer_interface: WlInterface;
    pub static wl_keyboard_interface: WlInterface;
    pub static wl_touch_interface: WlInterface;
    pub static wl_data_offer_interface: WlInterface;
    pub static wl_data_source_interface: WlInterface;
    pub static wl_data_device_interface: WlInterface;
    pub static wl_data_device_manager_interface: WlInterface;

    // ---- Generated extension interfaces (from build.rs wayland-scanner private-code) ----
    pub static xdg_wm_base_interface: WlInterface;
    pub static xdg_positioner_interface: WlInterface;
    pub static xdg_surface_interface: WlInterface;
    pub static xdg_toplevel_interface: WlInterface;
    pub static xdg_popup_interface: WlInterface;

    pub static wp_viewporter_interface: WlInterface;
    pub static wp_viewport_interface: WlInterface;

    pub static wp_fractional_scale_manager_v1_interface: WlInterface;
    pub static wp_fractional_scale_v1_interface: WlInterface;

    pub static wp_cursor_shape_manager_v1_interface: WlInterface;
    pub static wp_cursor_shape_device_v1_interface: WlInterface;

    pub static zxdg_decoration_manager_v1_interface: WlInterface;
    pub static zxdg_toplevel_decoration_v1_interface: WlInterface;

    pub static zwp_text_input_manager_v3_interface: WlInterface;
    pub static zwp_text_input_v3_interface: WlInterface;

    pub static xdg_activation_v1_interface: WlInterface;
    pub static xdg_activation_token_v1_interface: WlInterface;

    pub static ext_background_effect_manager_v1_interface: WlInterface;
    pub static ext_background_effect_surface_v1_interface: WlInterface;
}

// ---- Request & event opcodes / protocol enums ----

pub mod op {
    // wl_display
    pub const WL_DISPLAY_GET_REGISTRY: u32 = 1;

    // wl_registry
    pub const WL_REGISTRY_BIND: u32 = 0;
    pub const WL_REGISTRY_EV_GLOBAL: u32 = 0;
    pub const WL_REGISTRY_EV_GLOBAL_REMOVE: u32 = 1;

    // wl_callback
    pub const WL_CALLBACK_EV_DONE: u32 = 0;

    // wl_compositor
    pub const WL_COMPOSITOR_CREATE_SURFACE: u32 = 0;
    pub const WL_COMPOSITOR_CREATE_REGION: u32 = 1;

    // wl_region
    pub const WL_REGION_DESTROY: u32 = 0;
    pub const WL_REGION_ADD: u32 = 1;

    // wl_subcompositor
    pub const WL_SUBCOMPOSITOR_DESTROY: u32 = 0;

    // wl_surface
    pub const WL_SURFACE_DESTROY: u32 = 0;
    pub const WL_SURFACE_ATTACH: u32 = 1;
    pub const WL_SURFACE_FRAME: u32 = 3;
    pub const WL_SURFACE_COMMIT: u32 = 6;
    pub const WL_SURFACE_SET_BUFFER_SCALE: u32 = 8;
    pub const WL_SURFACE_DAMAGE_BUFFER: u32 = 9;
    pub const WL_SURFACE_EV_PREFERRED_BUFFER_SCALE: u32 = 2;

    // wl_seat
    pub const WL_SEAT_GET_POINTER: u32 = 0;
    pub const WL_SEAT_GET_KEYBOARD: u32 = 1;
    pub const WL_SEAT_GET_TOUCH: u32 = 2;
    pub const WL_SEAT_RELEASE: u32 = 3;
    pub const WL_SEAT_EV_CAPABILITIES: u32 = 0;
    pub const WL_SEAT_CAP_POINTER: u32 = 1;
    pub const WL_SEAT_CAP_KEYBOARD: u32 = 2;
    pub const WL_SEAT_CAP_TOUCH: u32 = 4;

    // wl_pointer
    pub const WL_POINTER_SET_CURSOR: u32 = 0;
    pub const WL_POINTER_RELEASE: u32 = 1;
    pub const WL_POINTER_EV_ENTER: u32 = 0;
    pub const WL_POINTER_EV_LEAVE: u32 = 1;
    pub const WL_POINTER_EV_MOTION: u32 = 2;
    pub const WL_POINTER_EV_BUTTON: u32 = 3;
    pub const WL_POINTER_EV_AXIS: u32 = 4;
    pub const WL_POINTER_EV_FRAME: u32 = 5;
    pub const WL_POINTER_EV_AXIS_SOURCE: u32 = 6;
    pub const WL_POINTER_EV_AXIS_STOP: u32 = 7;
    pub const WL_POINTER_EV_AXIS_VALUE120: u32 = 9;
    pub const WL_POINTER_BTN_PRESSED: u32 = 1;
    pub const WL_POINTER_AXIS_VERTICAL: u32 = 0;
    pub const WL_POINTER_AXIS_HORIZONTAL: u32 = 1;

    // wl_keyboard
    pub const WL_KEYBOARD_RELEASE: u32 = 0;
    pub const WL_KEYBOARD_EV_KEYMAP: u32 = 0;
    pub const WL_KEYBOARD_EV_ENTER: u32 = 1;
    pub const WL_KEYBOARD_EV_LEAVE: u32 = 2;
    pub const WL_KEYBOARD_EV_KEY: u32 = 3;
    pub const WL_KEYBOARD_EV_MODIFIERS: u32 = 4;
    pub const WL_KEYBOARD_EV_REPEAT_INFO: u32 = 5;
    pub const WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1: u32 = 1;
    pub const WL_KEYBOARD_KEY_STATE_PRESSED: u32 = 1;

    // wl_touch
    pub const WL_TOUCH_RELEASE: u32 = 0;
    pub const WL_TOUCH_EV_DOWN: u32 = 0;
    pub const WL_TOUCH_EV_UP: u32 = 1;
    pub const WL_TOUCH_EV_MOTION: u32 = 2;
    pub const WL_TOUCH_EV_CANCEL: u32 = 4;

    // wl_data_device_manager / wl_data_device / wl_data_source / wl_data_offer
    pub const WL_DATA_DEVICE_MANAGER_CREATE_DATA_SOURCE: u32 = 0;
    pub const WL_DATA_DEVICE_MANAGER_GET_DATA_DEVICE: u32 = 1;
    pub const WL_DATA_DEVICE_SET_SELECTION: u32 = 1;
    pub const WL_DATA_DEVICE_RELEASE: u32 = 2;
    pub const WL_DATA_DEVICE_EV_DATA_OFFER: u32 = 0;
    pub const WL_DATA_DEVICE_EV_ENTER: u32 = 1;
    pub const WL_DATA_DEVICE_EV_SELECTION: u32 = 5;
    pub const WL_DATA_SOURCE_OFFER: u32 = 0;
    pub const WL_DATA_SOURCE_DESTROY: u32 = 1;
    pub const WL_DATA_SOURCE_EV_SEND: u32 = 1;
    pub const WL_DATA_SOURCE_EV_CANCELLED: u32 = 2;
    pub const WL_DATA_OFFER_RECEIVE: u32 = 1;
    pub const WL_DATA_OFFER_DESTROY: u32 = 2;
    pub const WL_DATA_OFFER_EV_OFFER: u32 = 0;

    // xdg_wm_base
    pub const XDG_WM_BASE_DESTROY: u32 = 0;
    pub const XDG_WM_BASE_CREATE_POSITIONER: u32 = 1;
    pub const XDG_WM_BASE_GET_XDG_SURFACE: u32 = 2;
    pub const XDG_WM_BASE_PONG: u32 = 3;
    pub const XDG_WM_BASE_EV_PING: u32 = 0;

    // xdg_positioner
    pub const XDG_POSITIONER_DESTROY: u32 = 0;
    pub const XDG_POSITIONER_SET_SIZE: u32 = 1;
    pub const XDG_POSITIONER_SET_ANCHOR_RECT: u32 = 2;
    pub const XDG_POSITIONER_SET_ANCHOR: u32 = 3;
    pub const XDG_POSITIONER_SET_GRAVITY: u32 = 4;
    pub const XDG_POSITIONER_SET_CONSTRAINT_ADJUSTMENT: u32 = 5;
    pub const XDG_POSITIONER_SET_OFFSET: u32 = 6;
    pub const XDG_POSITIONER_SET_REACTIVE: u32 = 7;

    pub const XDG_POSITIONER_ANCHOR_NONE: u32 = 0;
    pub const XDG_POSITIONER_ANCHOR_TOP: u32 = 1;
    pub const XDG_POSITIONER_ANCHOR_BOTTOM: u32 = 2;
    pub const XDG_POSITIONER_ANCHOR_LEFT: u32 = 3;
    pub const XDG_POSITIONER_ANCHOR_RIGHT: u32 = 4;
    pub const XDG_POSITIONER_ANCHOR_TOP_LEFT: u32 = 5;
    pub const XDG_POSITIONER_ANCHOR_BOTTOM_LEFT: u32 = 6;
    pub const XDG_POSITIONER_ANCHOR_TOP_RIGHT: u32 = 7;
    pub const XDG_POSITIONER_ANCHOR_BOTTOM_RIGHT: u32 = 8;

    pub const XDG_POSITIONER_GRAVITY_NONE: u32 = 0;
    pub const XDG_POSITIONER_GRAVITY_TOP: u32 = 1;
    pub const XDG_POSITIONER_GRAVITY_BOTTOM: u32 = 2;
    pub const XDG_POSITIONER_GRAVITY_LEFT: u32 = 3;
    pub const XDG_POSITIONER_GRAVITY_RIGHT: u32 = 4;
    pub const XDG_POSITIONER_GRAVITY_TOP_LEFT: u32 = 5;
    pub const XDG_POSITIONER_GRAVITY_BOTTOM_LEFT: u32 = 6;
    pub const XDG_POSITIONER_GRAVITY_TOP_RIGHT: u32 = 7;
    pub const XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT: u32 = 8;

    pub const XDG_POSITIONER_CA_NONE: u32 = 0;
    pub const XDG_POSITIONER_CA_SLIDE_X: u32 = 1;
    pub const XDG_POSITIONER_CA_SLIDE_Y: u32 = 2;
    pub const XDG_POSITIONER_CA_FLIP_X: u32 = 4;
    pub const XDG_POSITIONER_CA_FLIP_Y: u32 = 8;
    pub const XDG_POSITIONER_CA_RESIZE_X: u32 = 16;
    pub const XDG_POSITIONER_CA_RESIZE_Y: u32 = 32;

    // xdg_surface
    pub const XDG_SURFACE_DESTROY: u32 = 0;
    pub const XDG_SURFACE_GET_TOPLEVEL: u32 = 1;
    pub const XDG_SURFACE_GET_POPUP: u32 = 2;
    pub const XDG_SURFACE_SET_WINDOW_GEOMETRY: u32 = 3;
    pub const XDG_SURFACE_ACK_CONFIGURE: u32 = 4;
    pub const XDG_SURFACE_EV_CONFIGURE: u32 = 0;

    // xdg_toplevel
    pub const XDG_TOPLEVEL_DESTROY: u32 = 0;
    pub const XDG_TOPLEVEL_SET_TITLE: u32 = 2;
    pub const XDG_TOPLEVEL_SET_APP_ID: u32 = 3;
    pub const XDG_TOPLEVEL_SHOW_WINDOW_MENU: u32 = 4;
    pub const XDG_TOPLEVEL_MOVE: u32 = 5;
    pub const XDG_TOPLEVEL_RESIZE: u32 = 6;
    pub const XDG_TOPLEVEL_SET_MAX_SIZE: u32 = 7;
    pub const XDG_TOPLEVEL_SET_MIN_SIZE: u32 = 8;
    pub const XDG_TOPLEVEL_SET_MAXIMIZED: u32 = 9;
    pub const XDG_TOPLEVEL_UNSET_MAXIMIZED: u32 = 10;
    pub const XDG_TOPLEVEL_SET_FULLSCREEN: u32 = 11;
    pub const XDG_TOPLEVEL_UNSET_FULLSCREEN: u32 = 12;
    pub const XDG_TOPLEVEL_SET_MINIMIZED: u32 = 13;
    pub const XDG_TOPLEVEL_EV_CONFIGURE: u32 = 0;
    pub const XDG_TOPLEVEL_EV_CLOSE: u32 = 1;

    pub const XDG_TOPLEVEL_STATE_MAXIMIZED: u32 = 1;
    pub const XDG_TOPLEVEL_STATE_FULLSCREEN: u32 = 2;
    pub const XDG_TOPLEVEL_STATE_ACTIVATED: u32 = 4;
    pub const XDG_TOPLEVEL_STATE_TILED_LEFT: u32 = 5;
    pub const XDG_TOPLEVEL_STATE_TILED_RIGHT: u32 = 6;
    pub const XDG_TOPLEVEL_STATE_TILED_TOP: u32 = 7;
    pub const XDG_TOPLEVEL_STATE_TILED_BOTTOM: u32 = 8;

    pub const XDG_TOPLEVEL_RESIZE_EDGE_NONE: u32 = 0;
    pub const XDG_TOPLEVEL_RESIZE_EDGE_TOP: u32 = 1;
    pub const XDG_TOPLEVEL_RESIZE_EDGE_BOTTOM: u32 = 2;
    pub const XDG_TOPLEVEL_RESIZE_EDGE_LEFT: u32 = 4;
    pub const XDG_TOPLEVEL_RESIZE_EDGE_TOP_LEFT: u32 = 5;
    pub const XDG_TOPLEVEL_RESIZE_EDGE_BOTTOM_LEFT: u32 = 6;
    pub const XDG_TOPLEVEL_RESIZE_EDGE_RIGHT: u32 = 8;
    pub const XDG_TOPLEVEL_RESIZE_EDGE_TOP_RIGHT: u32 = 9;
    pub const XDG_TOPLEVEL_RESIZE_EDGE_BOTTOM_RIGHT: u32 = 10;

    // xdg_popup
    pub const XDG_POPUP_DESTROY: u32 = 0;
    pub const XDG_POPUP_GRAB: u32 = 1;
    pub const XDG_POPUP_REPOSITION: u32 = 2;
    pub const XDG_POPUP_EV_CONFIGURE: u32 = 0;
    pub const XDG_POPUP_EV_POPUP_DONE: u32 = 1;

    // wp_viewporter / wp_viewport
    pub const WP_VIEWPORTER_DESTROY: u32 = 0;
    pub const WP_VIEWPORTER_GET_VIEWPORT: u32 = 1;
    pub const WP_VIEWPORT_DESTROY: u32 = 0;
    pub const WP_VIEWPORT_SET_DESTINATION: u32 = 2;

    // wp_fractional_scale_manager_v1 / wp_fractional_scale_v1
    pub const WP_FRACTIONAL_SCALE_MGR_DESTROY: u32 = 0;
    pub const WP_FRACTIONAL_SCALE_MGR_GET: u32 = 1;
    pub const WP_FRACTIONAL_SCALE_DESTROY: u32 = 0;
    pub const WP_FRACTIONAL_SCALE_EV_PREFERRED_SCALE: u32 = 0;

    // wp_cursor_shape_manager_v1 / wp_cursor_shape_device_v1
    pub const WP_CURSOR_SHAPE_MGR_DESTROY: u32 = 0;
    pub const WP_CURSOR_SHAPE_MGR_GET_POINTER: u32 = 1;
    pub const WP_CURSOR_SHAPE_DEV_DESTROY: u32 = 0;
    pub const WP_CURSOR_SHAPE_DEV_SET_SHAPE: u32 = 1;

    // zxdg_decoration_manager_v1 / zxdg_toplevel_decoration_v1
    pub const ZXDG_DECORATION_MGR_DESTROY: u32 = 0;
    pub const ZXDG_DECORATION_MGR_GET: u32 = 1;
    pub const ZXDG_TOPLEVEL_DECORATION_DESTROY: u32 = 0;
    pub const ZXDG_TOPLEVEL_DECORATION_SET_MODE: u32 = 1;
    pub const ZXDG_TOPLEVEL_DECORATION_EV_CONFIGURE: u32 = 0;
    pub const ZXDG_DECORATION_MODE_CLIENT_SIDE: u32 = 1;
    pub const ZXDG_DECORATION_MODE_SERVER_SIDE: u32 = 2;

    // zwp_text_input_manager_v3 / zwp_text_input_v3
    pub const ZWP_TEXT_INPUT_MGR_DESTROY: u32 = 0;
    pub const ZWP_TEXT_INPUT_MGR_GET: u32 = 1;
    pub const ZWP_TEXT_INPUT_DESTROY: u32 = 0;
    pub const ZWP_TEXT_INPUT_ENABLE: u32 = 1;
    pub const ZWP_TEXT_INPUT_DISABLE: u32 = 2;
    pub const ZWP_TEXT_INPUT_SET_CONTENT_TYPE: u32 = 5;
    pub const ZWP_TEXT_INPUT_SET_CURSOR_RECTANGLE: u32 = 6;
    pub const ZWP_TEXT_INPUT_COMMIT: u32 = 7;
    pub const ZWP_TEXT_INPUT_EV_ENTER: u32 = 0;
    pub const ZWP_TEXT_INPUT_EV_LEAVE: u32 = 1;
    pub const ZWP_TEXT_INPUT_EV_PREEDIT_STRING: u32 = 2;
    pub const ZWP_TEXT_INPUT_EV_COMMIT_STRING: u32 = 3;
    pub const ZWP_TEXT_INPUT_EV_DELETE_SURROUNDING_TEXT: u32 = 4;
    pub const ZWP_TEXT_INPUT_EV_DONE: u32 = 5;

    // xdg_activation_v1 / xdg_activation_token_v1
    pub const XDG_ACTIVATION_DESTROY: u32 = 0;
    pub const XDG_ACTIVATION_GET_TOKEN: u32 = 1;
    pub const XDG_ACTIVATION_ACTIVATE: u32 = 2;
    pub const XDG_ACTIVATION_TOKEN_SET_SERIAL: u32 = 0;
    pub const XDG_ACTIVATION_TOKEN_SET_APP_ID: u32 = 1;
    pub const XDG_ACTIVATION_TOKEN_SET_SURFACE: u32 = 2;
    pub const XDG_ACTIVATION_TOKEN_COMMIT: u32 = 3;
    pub const XDG_ACTIVATION_TOKEN_DESTROY: u32 = 4;
    pub const XDG_ACTIVATION_TOKEN_EV_DONE: u32 = 0;

    // ext_background_effect_manager_v1 / ext_background_effect_surface_v1
    pub const EXT_BG_EFFECT_MGR_DESTROY: u32 = 0;
    pub const EXT_BG_EFFECT_MGR_GET: u32 = 1;
    pub const EXT_BG_EFFECT_MGR_EV_CAPABILITIES: u32 = 0;
    pub const EXT_BG_EFFECT_CAP_BLUR: u32 = 1;
    pub const EXT_BG_EFFECT_SURFACE_DESTROY: u32 = 0;
    pub const EXT_BG_EFFECT_SURFACE_SET_BLUR_REGION: u32 = 1;
}

// ---- Thin marshaling wrappers ----

/// Marshals a Wayland request that returns no new proxy and does not destroy the target.
///
/// # Safety
/// `proxy` must be a live `wl_proxy` whose interface accepts `opcode` and the exact argument
/// signature represented by `arguments`.
#[inline]
pub unsafe fn marshal(proxy: *mut WlProxy, opcode: u32, arguments: &mut [WlArgument]) {
    let arguments_pointer = if arguments.is_empty() {
        ptr::null_mut()
    } else {
        arguments.as_mut_ptr()
    };
    unsafe {
        let version = wl_proxy_get_version(proxy);
        wl_proxy_marshal_array_flags(proxy, opcode, ptr::null(), version, 0, arguments_pointer);
    }
}

/// Marshals a destructor request (`WL_MARSHAL_FLAG_DESTROY`).
///
/// # Safety
/// `proxy` must be either null or a live `wl_proxy` whose interface defines a zero-argument
/// destructor at `opcode`, and `proxy` must not be used after this call.
#[inline]
pub unsafe fn marshal_destroy(proxy: *mut WlProxy, opcode: u32) {
    if proxy.is_null() {
        return;
    }
    unsafe {
        let version = wl_proxy_get_version(proxy);
        wl_proxy_marshal_array_flags(
            proxy,
            opcode,
            ptr::null(),
            version,
            WL_MARSHAL_FLAG_DESTROY,
            ptr::null_mut(),
        );
    }
}

/// Marshals a constructor request returning a new proxy with `interface` inheriting the parent's version.
///
/// # Safety
/// `proxy` must be a live `wl_proxy` whose request `opcode` constructs an object of `interface`
/// with arguments matching `arguments`.
#[inline]
pub unsafe fn marshal_new(
    proxy: *mut WlProxy,
    opcode: u32,
    interface: &'static WlInterface,
    arguments: &mut [WlArgument],
) -> *mut WlProxy {
    unsafe {
        let version = wl_proxy_get_version(proxy);
        wl_proxy_marshal_array_flags(
            proxy,
            opcode,
            interface,
            version,
            0,
            arguments.as_mut_ptr(),
        )
    }
}

/// Marshals a constructor request returning a new proxy with an explicit `version`.
///
/// # Safety
/// `proxy` must be a live `wl_proxy` whose request `opcode` constructs an object of `interface`
/// at `version` with arguments matching `arguments`.
#[inline]
pub unsafe fn marshal_new_versioned(
    proxy: *mut WlProxy,
    opcode: u32,
    interface: &'static WlInterface,
    version: u32,
    arguments: &mut [WlArgument],
) -> *mut WlProxy {
    unsafe {
        wl_proxy_marshal_array_flags(
            proxy,
            opcode,
            interface,
            version,
            0,
            arguments.as_mut_ptr(),
        )
    }
}

/// Binds a registry global with `wl_registry.bind`.
///
/// # Safety
/// `registry` must be a live `wl_registry` proxy and `name`/`version` must match an advertised global.
pub unsafe fn registry_bind(
    registry: *mut WlProxy,
    name: u32,
    interface: &'static WlInterface,
    version: u32,
) -> *mut WlProxy {
    let mut arguments = [
        WlArgument::uint(name),
        WlArgument::string(interface.name),
        WlArgument::uint(version),
        WlArgument::new_id(),
    ];
    unsafe {
        marshal_new_versioned(
            registry,
            op::WL_REGISTRY_BIND,
            interface,
            version,
            &mut arguments,
        )
    }
}

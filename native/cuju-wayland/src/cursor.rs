//! Pointer cursor management via `wp_cursor_shape_v1` with `libwayland-cursor` theme fallback.

use std::env;
use std::ffi::CString;
use std::ptr;

use cuju_platform::CursorShape;

use crate::sys::{
    self, WlArgument, WlCursorImage, WlCursorTheme, WlProxy, op, wl_cursor_image_get_buffer,
    wl_cursor_theme_destroy, wl_cursor_theme_get_cursor, wl_cursor_theme_load,
    wl_surface_interface, wp_cursor_shape_device_v1_interface,
};

/// `wp_cursor_shape_device_v1::shape` numeric values from `cursor-shape-v1.xml`.
pub mod wp_shape {
    pub const DEFAULT: u32 = 1;
    pub const POINTER: u32 = 4;
    pub const PROGRESS: u32 = 5;
    pub const WAIT: u32 = 6;
    pub const CROSSHAIR: u32 = 8;
    pub const TEXT: u32 = 9;
    pub const MOVE: u32 = 13;
    pub const NOT_ALLOWED: u32 = 15;
    pub const GRAB: u32 = 16;
    pub const GRABBING: u32 = 17;
    pub const E_RESIZE: u32 = 18;
    pub const N_RESIZE: u32 = 19;
    pub const NE_RESIZE: u32 = 20;
    pub const NW_RESIZE: u32 = 21;
    pub const S_RESIZE: u32 = 22;
    pub const SE_RESIZE: u32 = 23;
    pub const SW_RESIZE: u32 = 24;
    pub const W_RESIZE: u32 = 25;
    pub const EW_RESIZE: u32 = 26;
    pub const NS_RESIZE: u32 = 27;
    pub const NESW_RESIZE: u32 = 28;
    pub const NWSE_RESIZE: u32 = 29;
}

/// Maps a [`CursorShape`] to its `wp_cursor_shape_device_v1::shape` enum value, or `None` when
/// the cursor should be hidden.
pub const fn cursor_shape_to_wp_shape(shape: CursorShape) -> Option<u32> {
    match shape {
        CursorShape::Default => Some(wp_shape::DEFAULT),
        CursorShape::Pointer => Some(wp_shape::POINTER),
        CursorShape::Text => Some(wp_shape::TEXT),
        CursorShape::Crosshair => Some(wp_shape::CROSSHAIR),
        CursorShape::Move => Some(wp_shape::MOVE),
        CursorShape::Grab => Some(wp_shape::GRAB),
        CursorShape::Grabbing => Some(wp_shape::GRABBING),
        CursorShape::Wait => Some(wp_shape::WAIT),
        CursorShape::Progress => Some(wp_shape::PROGRESS),
        CursorShape::NotAllowed => Some(wp_shape::NOT_ALLOWED),
        CursorShape::ResizeN => Some(wp_shape::N_RESIZE),
        CursorShape::ResizeS => Some(wp_shape::S_RESIZE),
        CursorShape::ResizeE => Some(wp_shape::E_RESIZE),
        CursorShape::ResizeW => Some(wp_shape::W_RESIZE),
        CursorShape::ResizeNe => Some(wp_shape::NE_RESIZE),
        CursorShape::ResizeNw => Some(wp_shape::NW_RESIZE),
        CursorShape::ResizeSe => Some(wp_shape::SE_RESIZE),
        CursorShape::ResizeSw => Some(wp_shape::SW_RESIZE),
        CursorShape::ResizeEw => Some(wp_shape::EW_RESIZE),
        CursorShape::ResizeNs => Some(wp_shape::NS_RESIZE),
        CursorShape::ResizeNesw => Some(wp_shape::NESW_RESIZE),
        CursorShape::ResizeNwse => Some(wp_shape::NWSE_RESIZE),
        CursorShape::Hidden => None,
    }
}

/// Returns `(css_name, legacy_x11_name)` cursor theme lookup names for `libwayland-cursor`.
pub const fn cursor_shape_to_theme_names(shape: CursorShape) -> Option<(&'static str, &'static str)> {
    match shape {
        CursorShape::Default => Some(("default", "left_ptr")),
        CursorShape::Pointer => Some(("pointer", "hand2")),
        CursorShape::Text => Some(("text", "xterm")),
        CursorShape::Crosshair => Some(("crosshair", "crosshair")),
        CursorShape::Move => Some(("move", "fleur")),
        CursorShape::Grab => Some(("grab", "hand1")),
        CursorShape::Grabbing => Some(("grabbing", "fleur")),
        CursorShape::Wait => Some(("wait", "watch")),
        CursorShape::Progress => Some(("progress", "left_ptr_watch")),
        CursorShape::NotAllowed => Some(("not-allowed", "crossed_circle")),
        CursorShape::ResizeN => Some(("n-resize", "top_side")),
        CursorShape::ResizeS => Some(("s-resize", "bottom_side")),
        CursorShape::ResizeE => Some(("e-resize", "right_side")),
        CursorShape::ResizeW => Some(("w-resize", "left_side")),
        CursorShape::ResizeNe => Some(("ne-resize", "top_right_corner")),
        CursorShape::ResizeNw => Some(("nw-resize", "top_left_corner")),
        CursorShape::ResizeSe => Some(("se-resize", "bottom_right_corner")),
        CursorShape::ResizeSw => Some(("sw-resize", "bottom_left_corner")),
        CursorShape::ResizeEw => Some(("ew-resize", "sb_h_double_arrow")),
        CursorShape::ResizeNs => Some(("ns-resize", "sb_v_double_arrow")),
        CursorShape::ResizeNesw => Some(("nesw-resize", "bottom_left_corner")),
        CursorShape::ResizeNwse => Some(("nwse-resize", "bottom_right_corner")),
        CursorShape::Hidden => None,
    }
}

/// Manages the active pointer cursor through `wp_cursor_shape_v1` or `libwayland-cursor`.
pub struct WaylandCursor {
    shape_device: *mut WlProxy,
    theme: *mut WlCursorTheme,
    theme_scale: i32,
    theme_unavailable: bool,
    surface: *mut WlProxy,
    current: CursorShape,
}

impl WaylandCursor {
    /// Creates a cursor manager bound to the given pointer if `cursor_shape_manager` is present.
    ///
    /// # Safety
    /// Any non-null proxy arguments must be live Wayland proxies on the active display.
    pub unsafe fn new(cursor_shape_manager: *mut WlProxy, pointer: *mut WlProxy) -> Self {
        let mut cursor = Self {
            shape_device: ptr::null_mut(),
            theme: ptr::null_mut(),
            theme_scale: 0,
            theme_unavailable: false,
            surface: ptr::null_mut(),
            current: CursorShape::Default,
        };
        unsafe {
            cursor.ensure_shape_device(cursor_shape_manager, pointer);
        }
        cursor
    }

    /// Creates the `wp_cursor_shape_device_v1` if both manager and pointer exist.
    ///
    /// # Safety
    /// Any non-null proxy arguments must be live Wayland proxies on the active display.
    pub unsafe fn ensure_shape_device(
        &mut self,
        cursor_shape_manager: *mut WlProxy,
        pointer: *mut WlProxy,
    ) {
        if self.shape_device.is_null() && !cursor_shape_manager.is_null() && !pointer.is_null() {
            let mut arguments = [WlArgument::new_id(), WlArgument::object(pointer)];
            self.shape_device = unsafe {
                sys::marshal_new(
                    cursor_shape_manager,
                    op::WP_CURSOR_SHAPE_MGR_GET_POINTER,
                    &wp_cursor_shape_device_v1_interface,
                    &mut arguments,
                )
            };
        }
    }

    /// Releases the shape device when `wl_pointer` is torn down.
    ///
    /// # Safety
    /// Must be called while the owning `wl_display` connection is still alive.
    pub unsafe fn on_pointer_destroyed(&mut self) {
        if !self.shape_device.is_null() {
            unsafe {
                sys::marshal_destroy(self.shape_device, op::WP_CURSOR_SHAPE_DEV_DESTROY);
            }
            self.shape_device = ptr::null_mut();
        }
    }

    /// Applies `shape` for the pointer entry `serial` at integer surface `scale`.
    ///
    /// # Safety
    /// Non-null `compositor`, `shm`, and `pointer` must be live Wayland proxies on the active display.
    pub unsafe fn set(
        &mut self,
        compositor: *mut WlProxy,
        shm: *mut WlProxy,
        pointer: *mut WlProxy,
        serial: u32,
        shape: CursorShape,
        scale: i32,
    ) {
        self.current = shape;
        if pointer.is_null() {
            return;
        }
        let Some(wayland_protocol_shape) = cursor_shape_to_wp_shape(shape) else {
            // Hidden cursor: attach NULL surface.
            let mut arguments = [
                WlArgument::uint(serial),
                WlArgument::object(ptr::null_mut()),
                WlArgument::int(0),
                WlArgument::int(0),
            ];
            unsafe {
                sys::marshal(pointer, op::WL_POINTER_SET_CURSOR, &mut arguments);
            }
            return;
        };

        if !self.shape_device.is_null() {
            let mut arguments = [
                WlArgument::uint(serial),
                WlArgument::uint(wayland_protocol_shape),
            ];
            unsafe {
                sys::marshal(
                    self.shape_device,
                    op::WP_CURSOR_SHAPE_DEV_SET_SHAPE,
                    &mut arguments,
                );
            }
            return;
        }

        unsafe {
            self.set_from_theme(compositor, shm, pointer, serial, shape, scale.max(1));
        }
    }

    unsafe fn set_from_theme(
        &mut self,
        compositor: *mut WlProxy,
        shm: *mut WlProxy,
        pointer: *mut WlProxy,
        serial: u32,
        shape: CursorShape,
        scale: i32,
    ) {
        if self.theme_unavailable || compositor.is_null() || shm.is_null() {
            return;
        }
        if (self.theme.is_null() || self.theme_scale != scale)
            && !unsafe { self.load_theme(shm, scale) }
        {
            return;
        }

        let image = unsafe { self.find_theme_image(shape) };
        if image.is_null() {
            return;
        }
        let buffer = unsafe { wl_cursor_image_get_buffer(image) };
        if buffer.is_null() {
            return;
        }

        if self.surface.is_null() {
            let mut arguments = [WlArgument::new_id()];
            self.surface = unsafe {
                sys::marshal_new(
                    compositor,
                    op::WL_COMPOSITOR_CREATE_SURFACE,
                    &wl_surface_interface,
                    &mut arguments,
                )
            };
            if self.surface.is_null() {
                return;
            }
        }

        let (width, height, hotspot_x, hotspot_y) = unsafe {
            (
                (*image).width as i32,
                (*image).height as i32,
                ((*image).hotspot_x as i32) / scale,
                ((*image).hotspot_y as i32) / scale,
            )
        };

        unsafe {
            let mut scale_arguments = [WlArgument::int(scale)];
            sys::marshal(
                self.surface,
                op::WL_SURFACE_SET_BUFFER_SCALE,
                &mut scale_arguments,
            );

            let mut attach_arguments = [
                WlArgument::object(buffer),
                WlArgument::int(0),
                WlArgument::int(0),
            ];
            sys::marshal(self.surface, op::WL_SURFACE_ATTACH, &mut attach_arguments);

            let mut damage_arguments = [
                WlArgument::int(0),
                WlArgument::int(0),
                WlArgument::int(width),
                WlArgument::int(height),
            ];
            sys::marshal(
                self.surface,
                op::WL_SURFACE_DAMAGE_BUFFER,
                &mut damage_arguments,
            );

            sys::marshal(self.surface, op::WL_SURFACE_COMMIT, &mut []);

            let mut set_arguments = [
                WlArgument::uint(serial),
                WlArgument::object(self.surface),
                WlArgument::int(hotspot_x),
                WlArgument::int(hotspot_y),
            ];
            sys::marshal(pointer, op::WL_POINTER_SET_CURSOR, &mut set_arguments);
        }
    }

    /// Replaces the loaded theme with one for `scale`; returns `false` if no theme is available.
    unsafe fn load_theme(&mut self, shm: *mut WlProxy, scale: i32) -> bool {
        if !self.theme.is_null() {
            unsafe {
                wl_cursor_theme_destroy(self.theme);
            }
            self.theme = ptr::null_mut();
        }
        let base_size = env::var("XCURSOR_SIZE")
            .ok()
            .and_then(|value| value.parse::<i32>().ok())
            .filter(|&size| size > 0)
            .unwrap_or(24);
        let theme_name = env::var("XCURSOR_THEME")
            .ok()
            .filter(|value| !value.is_empty())
            .and_then(|value| CString::new(value).ok());
        let name_pointer = theme_name
            .as_ref()
            .map_or(ptr::null(), |name| name.as_ptr());
        self.theme =
            unsafe { wl_cursor_theme_load(name_pointer, base_size.saturating_mul(scale), shm) };
        self.theme_scale = scale;
        if self.theme.is_null() {
            self.theme_unavailable = true;
            return false;
        }
        true
    }

    /// First image of the theme cursor for `shape` (CSS name, then X11 name), or null.
    unsafe fn find_theme_image(&self, shape: CursorShape) -> *mut WlCursorImage {
        let Some((css, x11)) = cursor_shape_to_theme_names(shape) else {
            return ptr::null_mut();
        };
        let css_name = CString::new(css).ok();
        let x11_name = CString::new(x11).ok();
        let mut cursor = css_name.as_ref().map_or(ptr::null_mut(), |name| unsafe {
            wl_cursor_theme_get_cursor(self.theme, name.as_ptr())
        });
        if cursor.is_null() {
            cursor = x11_name.as_ref().map_or(ptr::null_mut(), |name| unsafe {
                wl_cursor_theme_get_cursor(self.theme, name.as_ptr())
            });
        }
        if cursor.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            if (*cursor).image_count == 0 || (*cursor).images.is_null() {
                return ptr::null_mut();
            }
            *(*cursor).images
        }
    }

    /// Destroys all Wayland cursor resources before display disconnect.
    ///
    /// # Safety
    /// Must be called before `wl_display_disconnect`.
    pub unsafe fn destroy(&mut self) {
        unsafe {
            self.on_pointer_destroyed();
        }
        if !self.surface.is_null() {
            unsafe {
                sys::marshal_destroy(self.surface, op::WL_SURFACE_DESTROY);
            }
            self.surface = ptr::null_mut();
        }
        if !self.theme.is_null() {
            unsafe {
                wl_cursor_theme_destroy(self.theme);
            }
            self.theme = ptr::null_mut();
        }
    }
}

impl Drop for WaylandCursor {
    fn drop(&mut self) {
        // SAFETY: `destroy` is idempotent and nulls out all pointers.
        unsafe {
            self.destroy();
        }
    }
}

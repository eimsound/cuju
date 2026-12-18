//! `WaylandWindow`: `xdg_toplevel` window handle.

use std::cell::RefCell;
use std::ffi::{CString, c_void};
use std::ptr;
use std::rc::Rc;
use std::time::Duration;

use cuju_platform::{
    CursorShape, MaterialSupport, PlatformError, PlatformPopup, PlatformWaker, PlatformWindow,
    PopupRequest, SurfaceHandle, SurfaceSize, TextInputRect, WindowActionKind, WindowEvents,
    WindowMaterial, WindowState,
};

use super::dispatch::{ProxyTag, attach_dispatcher_raw};
use super::popup::create_popup_for_owner;
use super::state::{DisplayState, close_window_detached};
use super::window_entry::WindowEntry;
use crate::sys::{self, WlArgument, op, xdg_activation_token_v1_interface};

/// Top-level native Wayland window (`xdg_toplevel`) implementing [`cuju_platform::PlatformWindow`].
pub struct WaylandWindow {
    pub(super) id: u64,
    pub(super) state: Rc<RefCell<DisplayState>>,
}

impl WaylandWindow {
    /// Makes the window act as if the user had just pressed something.
    #[cfg(test)]
    pub(crate) fn pretend_input(&self) {
        if let Some(seat) = &mut self.state.borrow_mut().seat {
            seat.last_input_serial = 1;
        }
    }

    /// Notifies the Wayland backend that a buffer has been presented/committed for this surface
    /// (for example via Vulkan `vkQueuePresentKHR`), marking the surface as mapped and avoiding
    /// a redundant post-frame empty commit for the current `WindowEvent::Frame` callback.
    pub fn notify_frame_presented(&mut self) {
        let mut state = self.state.borrow_mut();
        if let Some(window) = state.windows.get_mut(&self.id)
            && !window.closed
        {
            window.surface_mapped = true;
            window.frame_committed_in_callback = true;
            if !window.frame_callback.is_null() {
                window.frame_throttled = true;
            }
        }
    }

    /// Comes to the front with an `xdg_activation_v1` token that another program got for this one.
    pub fn activate(&mut self, token: &str) {
        let state = self.state.borrow_mut();
        let activation = state.globals.activation;
        let Ok(token) = CString::new(token) else {
            return;
        };
        if activation.is_null() {
            return;
        }
        if let Some(window) = state.windows.get(&self.id)
            && !window.closed
            && !window.surface.is_null()
        {
            let mut arguments = [
                WlArgument::string(token.as_ptr()),
                WlArgument::object(window.surface),
            ];
            unsafe {
                sys::marshal(activation, op::XDG_ACTIVATION_ACTIVATE, &mut arguments);
            }
        }
        state.flush();
    }

    /// Requests focus/activation through `xdg_activation_v1` if advertised by the compositor.
    pub fn request_activation(&mut self) {
        let mut state = self.state.borrow_mut();
        let activation = state.globals.activation;
        if activation.is_null() {
            return;
        }
        let dispatch_context = state.dispatch_context;
        let seat_details = state
            .seat
            .as_ref()
            .map(|seat| (seat.proxy, seat.last_input_serial));
        {
            let Some(window) = state.windows.get_mut(&self.id) else {
                return;
            };
            if window.closed || window.surface.is_null() {
                return;
            }
            if !window.activation_token.is_null() {
                unsafe {
                    sys::marshal_destroy(
                        window.activation_token,
                        op::XDG_ACTIVATION_TOKEN_DESTROY,
                    );
                }
                window.activation_token = ptr::null_mut();
            }
            let mut token_arguments = [WlArgument::new_id()];
            let token = unsafe {
                sys::marshal_new(
                    activation,
                    op::XDG_ACTIVATION_GET_TOKEN,
                    &xdg_activation_token_v1_interface,
                    &mut token_arguments,
                )
            };
            if token.is_null() {
                return;
            }
            // Attach dispatcher BEFORE committing the token or flushing the display.
            attach_dispatcher_raw(
                dispatch_context,
                token,
                ProxyTag::WindowActivationToken,
                self.id,
            );
            window.activation_token = token;
            unsafe {
                if let Some((seat_proxy, serial)) = seat_details
                    && !seat_proxy.is_null()
                    && serial != 0
                {
                    let mut serial_arguments =
                        [WlArgument::uint(serial), WlArgument::object(seat_proxy)];
                    sys::marshal(
                        token,
                        op::XDG_ACTIVATION_TOKEN_SET_SERIAL,
                        &mut serial_arguments,
                    );
                }
                if let Ok(app_id_cstring) = CString::new(window.app_id.as_str()) {
                    let mut app_id_arguments = [WlArgument::string(app_id_cstring.as_ptr())];
                    sys::marshal(
                        token,
                        op::XDG_ACTIVATION_TOKEN_SET_APP_ID,
                        &mut app_id_arguments,
                    );
                }
                let mut surface_arguments = [WlArgument::object(window.surface)];
                sys::marshal(
                    token,
                    op::XDG_ACTIVATION_TOKEN_SET_SURFACE,
                    &mut surface_arguments,
                );
                sys::marshal(token, op::XDG_ACTIVATION_TOKEN_COMMIT, &mut []);
            }
        }
        state.flush();
    }
}

impl PlatformWindow for WaylandWindow {
    fn id(&self) -> u64 {
        self.id
    }

    fn surface_handle(&self) -> SurfaceHandle {
        let state = self.state.borrow();
        let surface = state
            .windows
            .get(&self.id)
            .map_or(ptr::null_mut(), |window| window.surface);
        SurfaceHandle::Wayland {
            display: state.display.cast::<c_void>(),
            surface: surface.cast::<c_void>(),
        }
    }

    fn surface_size(&self) -> SurfaceSize {
        self.state
            .borrow()
            .windows
            .get(&self.id)
            .map_or(SurfaceSize { width: 1, height: 1 }, WindowEntry::pixel_size)
    }

    fn scale_factor(&self) -> f32 {
        self.state
            .borrow()
            .windows
            .get(&self.id)
            .map_or(1.0, WindowEntry::scale_factor)
    }

    fn is_focused(&self) -> bool {
        self.state
            .borrow()
            .windows
            .get(&self.id)
            .is_some_and(|window| window.focused)
    }

    fn state(&self) -> WindowState {
        self.state
            .borrow()
            .windows
            .get(&self.id)
            .map_or(WindowState::Normal, |window| window.state)
    }

    fn request_frame(&mut self) {
        let mut state = self.state.borrow_mut();
        if let Some(window) = state.windows.get_mut(&self.id)
            && !window.closed
        {
            window.frame_timer.disarm();
            window.frame_pending = true;
        }
        let _ = state.waker.wake();
    }

    fn request_frame_after(&mut self, delay: Duration) {
        if delay.is_zero() {
            self.request_frame();
            return;
        }
        let mut state = self.state.borrow_mut();
        if let Some(window) = state.windows.get_mut(&self.id)
            && !window.closed
        {
            let _ = window.frame_timer.arm_once(delay);
        }
        let _ = state.waker.wake();
    }

    fn close(&mut self) {
        close_window_detached(&self.state, self.id);
    }

    fn set_title(&mut self, title: &str) {
        let mut state = self.state.borrow_mut();
        if let Some(window) = state.windows.get_mut(&self.id) {
            if window.closed || window.toplevel.is_null() {
                return;
            }
            window.title = title.to_owned();
            if let Ok(title_cstring) = CString::new(title) {
                unsafe {
                    let mut arguments = [WlArgument::string(title_cstring.as_ptr())];
                    sys::marshal(window.toplevel, op::XDG_TOPLEVEL_SET_TITLE, &mut arguments);
                }
            }
        }
        state.flush();
    }

    fn set_cursor(&mut self, shape: CursorShape) {
        let mut state = self.state.borrow_mut();
        let effective = if let Some(window) = state.windows.get_mut(&self.id) {
            window.cursor = shape;
            window.client_side_decoration_cursor_override.unwrap_or(shape)
        } else {
            shape
        };
        state.apply_cursor_for_window(self.id, effective);
    }

    fn set_ime_state(&mut self, rectangle: TextInputRect) {
        self.state
            .borrow_mut()
            .update_ime_for_window(self.id, rectangle);
    }

    fn set_state(&mut self, state: WindowState) {
        self.state.borrow_mut().request_window_state(self.id, state);
    }

    fn set_size_limits(&mut self, minimum: Option<SurfaceSize>, maximum: Option<SurfaceSize>) {
        let mut state = self.state.borrow_mut();
        if let Some(window) = state.windows.get_mut(&self.id) {
            if window.closed || window.toplevel.is_null() {
                return;
            }
            window.min_size = minimum.map(|size| (size.width as i32, size.height as i32));
            window.max_size = maximum.map(|size| (size.width as i32, size.height as i32));
        }
        if let Some(window) = state.windows.get(&self.id) {
            state.send_size_limits(window);
            if !window.surface.is_null() {
                unsafe {
                    sys::marshal(window.surface, op::WL_SURFACE_COMMIT, &mut []);
                }
            }
        }
        state.flush();
    }

    fn set_appearance(&mut self, dark: bool) {
        if let Some(window) = self.state.borrow_mut().windows.get_mut(&self.id) {
            window.dark = dark;
        }
    }

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        let state = self.state.borrow();
        if state.globals.can_blur()
            && matches!(material, WindowMaterial::Blur | WindowMaterial::Acrylic)
        {
            MaterialSupport::Blur
        } else {
            MaterialSupport::None
        }
    }

    fn set_window_material(&mut self, material: WindowMaterial, blur_radius: f32) {
        let mut state = self.state.borrow_mut();
        let globals_pointer = &raw const state.globals;
        if let Some(window) = state.windows.get_mut(&self.id) {
            if window.closed {
                return;
            }
            window.material = material;
            window.blur_radius = blur_radius;
            // SAFETY: `globals` is read-only and disjoint from `windows`.
            unsafe {
                window.apply_blur_region(&*globals_pointer);
                if !window.surface.is_null() {
                    sys::marshal(window.surface, op::WL_SURFACE_COMMIT, &mut []);
                }
            }
        }
        state.flush();
    }

    fn perform_window_action(&mut self, action: WindowActionKind, edge_flags: u8) {
        self.state
            .borrow_mut()
            .perform_window_action(self.id, action, edge_flags);
    }

    fn create_popup(
        &mut self,
        popup_id: u64,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
    ) -> Result<Box<dyn PlatformPopup>, PlatformError> {
        create_popup_for_owner(&self.state, self.id, popup_id, request, events)
    }
}

impl Drop for WaylandWindow {
    fn drop(&mut self) {
        close_window_detached(&self.state, self.id);
    }
}

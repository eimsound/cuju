//! Shared connection state: window registry lookups, flushing, window closing, and teardown.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::CStr;
use std::os::fd::RawFd;
use std::ptr;
use std::rc::Rc;

use cuju_platform::{PlatformError, SystemAppearance, WindowEvent, WindowEvents};

use super::dispatch::DispatchContext;
use super::globals::Globals;
use super::seat::SeatState;
use super::window_entry::WindowEntry;
use crate::loop_fd::WaylandWaker;
use crate::sys::{
    self, WlDisplay, WlInterface, WlProxy, op, wl_display_disconnect, wl_display_flush,
    wl_display_get_error, wl_display_get_protocol_error, wl_proxy_destroy,
};

pub(super) struct DisplayState {
    pub(super) display: *mut WlDisplay,
    pub(super) wayland_fd: RawFd,
    pub(super) registry: *mut WlProxy,
    pub(super) dispatch_context: *mut DispatchContext,
    pub(super) waker: WaylandWaker,
    pub(super) globals: Globals,
    pub(super) seat: Option<SeatState>,
    pub(super) windows: HashMap<u64, WindowEntry>,
    pub(super) surface_to_window: HashMap<usize, u64>,
    pub(super) pending_events: VecDeque<(u64, WindowEvent)>,
    pub(super) next_window_id: u64,
    pub(super) appearance: SystemAppearance,
    pub(super) quit_requested: bool,
    pub(super) disconnected: bool,
    pub(super) fatal_error: Option<String>,
}

/// Closes window `id` (and any child popups) and drops collected `Box<dyn WindowEvents>`
/// strictly AFTER releasing the `RefCell<DisplayState>` mutable borrow.
pub(super) fn close_window_detached(state: &Rc<RefCell<DisplayState>>, id: u64) {
    let Ok(mut display_state) = state.try_borrow_mut() else {
        return;
    };
    let dropped_events = display_state.close_window(id);
    drop(display_state);
    drop(dropped_events);
}

impl DisplayState {
    pub(super) fn flush(&self) {
        if !self.disconnected && !self.display.is_null() {
            // SAFETY: `self.display` is a valid connected `wl_display`.
            unsafe {
                wl_display_flush(self.display);
            }
        }
    }

    pub(super) fn check_display_error(&mut self) -> Result<(), PlatformError> {
        if let Some(message) = &self.fatal_error {
            return Err(PlatformError::SurfaceLost(message.clone()));
        }
        if self.disconnected || self.display.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "Wayland display is disconnected",
            )));
        }
        let error_code = unsafe { wl_display_get_error(self.display) };
        if error_code == 0 {
            return Ok(());
        }
        let mut interface: *const WlInterface = ptr::null();
        let mut object_id: u32 = 0;
        let protocol_code =
            unsafe { wl_display_get_protocol_error(self.display, &mut interface, &mut object_id) };
        let reason = if error_code == libc::EPROTO && !interface.is_null() {
            let name = unsafe { CStr::from_ptr((*interface).name) }.to_string_lossy();
            format!("Wayland protocol error {protocol_code} on {name}@{object_id}")
        } else {
            format!("Wayland display error {error_code}")
        };
        self.disconnected = true;
        self.fatal_error = Some(reason.clone());
        Err(PlatformError::SurfaceLost(reason))
    }

    pub(super) fn focus_root_of(&self, mut id: u64) -> u64 {
        let mut guard = 0;
        while guard < 32 {
            guard += 1;
            let Some(window) = self.windows.get(&id) else {
                break;
            };
            if let Some(popup) = &window.popup {
                id = popup.parent_id;
            } else {
                break;
            }
        }
        id
    }

    pub(super) fn surface_origin_in_root(&self, mut id: u64) -> [f32; 2] {
        let mut origin_x = 0.0f32;
        let mut origin_y = 0.0f32;
        let mut guard = 0;
        while guard < 32 {
            guard += 1;
            let Some(window) = self.windows.get(&id) else {
                break;
            };
            let Some(popup) = &window.popup else {
                break;
            };
            origin_x += popup.placement.bounds[0] - popup.margin as f32;
            origin_y += popup.placement.bounds[1] - popup.margin as f32;
            id = popup.parent_id;
        }
        [origin_x, origin_y]
    }

    fn close_window_into(
        &mut self,
        id: u64,
        dropped_events: &mut Vec<(u64, Box<dyn WindowEvents>)>,
    ) {
        // Close child popups first (xdg-shell requires topmost popups destroyed before parents).
        let child_ids: Vec<u64> = self
            .windows
            .values()
            .filter(|window| {
                window
                    .popup
                    .as_ref()
                    .is_some_and(|popup| popup.parent_id == id)
            })
            .map(|window| window.id)
            .collect();
        for child_id in child_ids {
            self.close_window_into(child_id, dropped_events);
        }

        let Some(mut window) = self.windows.remove(&id) else {
            return;
        };
        if !window.surface.is_null() {
            self.surface_to_window.remove(&(window.surface as usize));
        }
        if let Some(seat) = &mut self.seat {
            if seat.pointer_window_id == Some(id) {
                seat.pointer_window_id = None;
            }
            if seat.keyboard_window_id == Some(id) {
                seat.keyboard_window_id = None;
                seat.stop_repeat();
            }
            seat.touches.retain(|touch| touch.window_id != id);
            seat.grabbing_popups.retain(|&popup_id| popup_id != id);
            if let Some(text_input) = &mut seat.text_input {
                text_input.on_window_destroyed(id);
            }
        }
        unsafe {
            window.destroy_proxies();
        }
        if let Some(events) = window.events.take() {
            dropped_events.push((id, events));
        }
    }

    fn close_window(&mut self, id: u64) -> Vec<(u64, Box<dyn WindowEvents>)> {
        let mut dropped_events = Vec::new();
        self.close_window_into(id, &mut dropped_events);
        self.flush();
        dropped_events
    }

    pub(super) fn request_child_popups_close(&mut self, parent_id: u64) {
        let popup_ids: Vec<u64> = self
            .windows
            .values()
            .filter(|window| {
                window
                    .popup
                    .as_ref()
                    .is_some_and(|popup| popup.parent_id == parent_id)
            })
            .map(|window| window.id)
            .collect();
        for popup_id in popup_ids {
            self.pending_events
                .push_back((popup_id, WindowEvent::CloseRequested));
        }
    }
}

impl Drop for DisplayState {
    fn drop(&mut self) {
        // Destroy all remaining windows (popups first, then toplevels).
        let ids: Vec<u64> = self.windows.keys().copied().collect();
        let mut dropped_events = Vec::new();
        for id in ids {
            dropped_events.extend(self.close_window(id));
        }
        drop(dropped_events);
        if let Some(mut seat) = self.seat.take() {
            unsafe {
                seat.destroy();
            }
        }

        // Destroy globals cleanly in reverse dependency order.
        unsafe {
            if !self.globals.background_effect_manager.is_null() {
                sys::marshal_destroy(
                    self.globals.background_effect_manager,
                    op::EXT_BG_EFFECT_MGR_DESTROY,
                );
            }
            if !self.globals.activation.is_null() {
                sys::marshal_destroy(self.globals.activation, op::XDG_ACTIVATION_DESTROY);
            }
            if !self.globals.data_device_manager.is_null() {
                wl_proxy_destroy(self.globals.data_device_manager);
            }
            if !self.globals.text_input_manager.is_null() {
                sys::marshal_destroy(
                    self.globals.text_input_manager,
                    op::ZWP_TEXT_INPUT_MGR_DESTROY,
                );
            }
            if !self.globals.cursor_shape_manager.is_null() {
                sys::marshal_destroy(
                    self.globals.cursor_shape_manager,
                    op::WP_CURSOR_SHAPE_MGR_DESTROY,
                );
            }
            if !self.globals.fractional_scale_manager.is_null() {
                sys::marshal_destroy(
                    self.globals.fractional_scale_manager,
                    op::WP_FRACTIONAL_SCALE_MGR_DESTROY,
                );
            }
            if !self.globals.viewporter.is_null() {
                sys::marshal_destroy(self.globals.viewporter, op::WP_VIEWPORTER_DESTROY);
            }
            if !self.globals.decoration_manager.is_null() {
                sys::marshal_destroy(
                    self.globals.decoration_manager,
                    op::ZXDG_DECORATION_MGR_DESTROY,
                );
            }
            if !self.globals.wm_base.is_null() {
                sys::marshal_destroy(self.globals.wm_base, op::XDG_WM_BASE_DESTROY);
            }
            if !self.globals.subcompositor.is_null() {
                sys::marshal_destroy(self.globals.subcompositor, op::WL_SUBCOMPOSITOR_DESTROY);
            }
            if !self.globals.shm.is_null() {
                wl_proxy_destroy(self.globals.shm);
            }
            if !self.globals.compositor.is_null() {
                wl_proxy_destroy(self.globals.compositor);
            }
            if !self.registry.is_null() {
                wl_proxy_destroy(self.registry);
            }
            if !self.display.is_null() {
                wl_display_flush(self.display);
                wl_display_disconnect(self.display);
                self.display = ptr::null_mut();
            }
            // Free `DispatchContext` ONLY after `wl_display_disconnect` completes.
            if !self.dispatch_context.is_null() {
                drop(Box::from_raw(self.dispatch_context));
                self.dispatch_context = ptr::null_mut();
            }
        }
    }
}

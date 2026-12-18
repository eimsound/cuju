//! Window requests: size limits, state changes, move/resize/menu actions, and activation.

use std::ptr;

use cuju_platform::{WindowActionKind, WindowEvent, WindowState};

use super::state::DisplayState;
use super::window_entry::WindowEntry;
use crate::clever_ffi;
use crate::sys::{self, WlArgument, WlProxy, op};

impl DisplayState {
    pub(super) fn send_size_limits(&self, window: &WindowEntry) {
        if window.toplevel.is_null() {
            return;
        }
        let (min_width, min_height) = window.min_size.unwrap_or((0, 0));
        let (max_width, max_height) = window.max_size.unwrap_or((0, 0));
        unsafe {
            let mut min_arguments = [
                WlArgument::int(min_width.max(0)),
                WlArgument::int(min_height.max(0)),
            ];
            sys::marshal(
                window.toplevel,
                op::XDG_TOPLEVEL_SET_MIN_SIZE,
                &mut min_arguments,
            );
            let mut max_arguments = [
                WlArgument::int(max_width.max(0)),
                WlArgument::int(max_height.max(0)),
            ];
            sys::marshal(
                window.toplevel,
                op::XDG_TOPLEVEL_SET_MAX_SIZE,
                &mut max_arguments,
            );
        }
    }

    pub(super) fn request_window_state(&mut self, id: u64, target: WindowState) {
        let Some(window) = self.windows.get_mut(&id) else {
            return;
        };
        if window.closed || window.toplevel.is_null() {
            return;
        }
        unsafe {
            match target {
                WindowState::Normal => {
                    sys::marshal(window.toplevel, op::XDG_TOPLEVEL_UNSET_MAXIMIZED, &mut []);
                    if window.state == WindowState::Fullscreen || window.pending_fullscreen {
                        sys::marshal(
                            window.toplevel,
                            op::XDG_TOPLEVEL_UNSET_FULLSCREEN,
                            &mut [],
                        );
                    }
                }
                WindowState::Maximized => {
                    if window.state == WindowState::Fullscreen {
                        sys::marshal(
                            window.toplevel,
                            op::XDG_TOPLEVEL_UNSET_FULLSCREEN,
                            &mut [],
                        );
                    }
                    sys::marshal(window.toplevel, op::XDG_TOPLEVEL_SET_MAXIMIZED, &mut []);
                }
                WindowState::Fullscreen => {
                    let mut arguments = [WlArgument::object(ptr::null_mut())];
                    sys::marshal(
                        window.toplevel,
                        op::XDG_TOPLEVEL_SET_FULLSCREEN,
                        &mut arguments,
                    );
                }
                WindowState::Minimized => {
                    sys::marshal(window.toplevel, op::XDG_TOPLEVEL_SET_MINIMIZED, &mut []);
                }
            }
        }
        self.flush();
    }

    pub(super) fn perform_window_action(
        &mut self,
        id: u64,
        action: WindowActionKind,
        edge_flags: u8,
    ) {
        match action {
            WindowActionKind::Close => {
                self.pending_events
                    .push_back((id, WindowEvent::CloseRequested));
            }
            WindowActionKind::Minimize => self.request_window_state(id, WindowState::Minimized),
            WindowActionKind::Maximize => self.request_window_state(id, WindowState::Maximized),
            WindowActionKind::Restore => self.request_window_state(id, WindowState::Normal),
            WindowActionKind::SetFullscreen => {
                self.request_window_state(id, WindowState::Fullscreen)
            }
            WindowActionKind::UnsetFullscreen => self.request_window_state(id, WindowState::Normal),
            WindowActionKind::BeginDrag => {
                self.hand_pointer_over(id, op::XDG_TOPLEVEL_MOVE, None);
            }
            WindowActionKind::BeginResize => {
                if let Some(edge) = validate_resize_edge(edge_flags) {
                    self.hand_pointer_over(id, op::XDG_TOPLEVEL_RESIZE, Some(edge));
                }
            }
        }
    }

    /// Lets the compositor move or resize the window with the button that is held. It keeps the
    /// release of that button to itself, so the press is cancelled here.
    fn hand_pointer_over(&mut self, id: u64, opcode: u32, edge: Option<u32>) {
        let (Some(window), Some(seat)) = (self.windows.get(&id), &self.seat) else {
            return;
        };
        if window.toplevel.is_null() || seat.proxy.is_null() || seat.last_input_serial == 0 {
            return;
        }
        let mut arguments = vec![
            WlArgument::object(seat.proxy),
            WlArgument::uint(seat.last_input_serial),
        ];
        arguments.extend(edge.map(WlArgument::uint));
        unsafe { sys::marshal(window.toplevel, opcode, &mut arguments) };
        self.flush();
        self.pending_events
            .push_back((id, WindowEvent::PointerCancel));
    }

    pub(super) unsafe fn on_activation_token_event(
        &mut self,
        id: u64,
        proxy: *mut WlProxy,
        opcode: u32,
        arguments: *mut WlArgument,
    ) {
        if opcode != op::XDG_ACTIVATION_TOKEN_EV_DONE {
            return;
        }
        let token = unsafe { (*arguments.add(0)).s };
        let activation = self.globals.activation;
        if let Some(window) = self.windows.get_mut(&id) {
            if !activation.is_null() && !window.surface.is_null() && !token.is_null() {
                unsafe {
                    let mut activate_arguments =
                        [WlArgument::string(token), WlArgument::object(window.surface)];
                    sys::marshal(
                        activation,
                        op::XDG_ACTIVATION_ACTIVATE,
                        &mut activate_arguments,
                    );
                }
            }
            if window.activation_token == proxy {
                unsafe {
                    sys::marshal_destroy(proxy, op::XDG_ACTIVATION_TOKEN_DESTROY);
                }
                window.activation_token = ptr::null_mut();
            }
        }
    }
}

fn validate_resize_edge(edge_flags: u8) -> Option<u32> {
    clever_ffi::validate_resize_edge(edge_flags)
}

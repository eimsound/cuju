//! Surface, scale, decoration, toplevel, and popup configure events.

use cuju_platform::{CursorShape, PopupPlacement, TitleBarStyle, WindowEvent, WindowState};

use super::state::DisplayState;
use super::window_entry::WindowEntry;
use crate::popup::infer_popup_side;
use crate::sys::{self, WlArgument, WlArray, op};

impl DisplayState {
    fn push_coalesced_resize(&mut self, id: u64, event: WindowEvent) {
        if let Some((last_id, last_event)) = self.pending_events.back_mut()
            && *last_id == id
            && matches!(last_event, WindowEvent::Resize { .. })
        {
            *last_event = event;
        } else {
            self.pending_events.push_back((id, event));
        }
    }

    pub(super) unsafe fn on_surface_event(
        &mut self,
        id: u64,
        opcode: u32,
        arguments: *mut WlArgument,
    ) {
        if opcode != op::WL_SURFACE_EV_PREFERRED_BUFFER_SCALE {
            return;
        }
        let factor = unsafe { (*arguments.add(0)).i }.max(1);
        let resize_event = if let Some(window) = self.windows.get_mut(&id) {
            if !window.fractional_scale.is_null() {
                return;
            }
            if window.buffer_scale == factor {
                return;
            }
            window.buffer_scale = factor;
            if window.configured {
                unsafe {
                    window.apply_surface_scale();
                }
                let pixels = window.pixel_size();
                Some(WindowEvent::Resize {
                    width_pixels: pixels.width,
                    height_pixels: pixels.height,
                    scale: window.scale_factor(),
                })
            } else {
                None
            }
        } else {
            None
        };
        if let Some(event) = resize_event {
            self.push_coalesced_resize(id, event);
        }
    }

    pub(super) unsafe fn on_fractional_scale_event(
        &mut self,
        id: u64,
        opcode: u32,
        arguments: *mut WlArgument,
    ) {
        if opcode != op::WP_FRACTIONAL_SCALE_EV_PREFERRED_SCALE {
            return;
        }
        let scale120 = unsafe { (*arguments.add(0)).u };
        if scale120 == 0 {
            return;
        }
        let resize_event = if let Some(window) = self.windows.get_mut(&id) {
            if window.scale120 == scale120 {
                return;
            }
            window.scale120 = scale120;
            if window.configured {
                unsafe {
                    window.apply_surface_scale();
                }
                let pixels = window.pixel_size();
                Some(WindowEvent::Resize {
                    width_pixels: pixels.width,
                    height_pixels: pixels.height,
                    scale: window.scale_factor(),
                })
            } else {
                None
            }
        } else {
            None
        };
        if let Some(event) = resize_event {
            self.push_coalesced_resize(id, event);
        }
    }

    pub(super) unsafe fn on_decoration_event(
        &mut self,
        id: u64,
        opcode: u32,
        arguments: *mut WlArgument,
    ) {
        if opcode != op::ZXDG_TOPLEVEL_DECORATION_EV_CONFIGURE {
            return;
        }
        let mode = unsafe { (*arguments.add(0)).u };
        if let Some(window) = self.windows.get_mut(&id) {
            window.client_side_decoration_active = mode == op::ZXDG_DECORATION_MODE_CLIENT_SIDE
                || window.title_bar == TitleBarStyle::Custom
                || !window.decorated;
        }
    }

    pub(super) unsafe fn on_toplevel_event(
        &mut self,
        id: u64,
        opcode: u32,
        arguments: *mut WlArgument,
    ) {
        if opcode == op::XDG_TOPLEVEL_EV_CLOSE {
            self.pending_events
                .push_back((id, WindowEvent::CloseRequested));
            return;
        }
        if opcode != op::XDG_TOPLEVEL_EV_CONFIGURE {
            return;
        }
        let width = unsafe { (*arguments.add(0)).i };
        let height = unsafe { (*arguments.add(1)).i };
        let states_pointer = unsafe { (*arguments.add(2)).a };

        let Some(window) = self.windows.get_mut(&id) else {
            return;
        };
        window.pending_width = width;
        window.pending_height = height;
        window.pending_maximized = false;
        window.pending_fullscreen = false;
        window.pending_activated = false;

        if !states_pointer.is_null() {
            let array: &WlArray = unsafe { &*states_pointer };
            if !array.data.is_null() && array.size >= size_of::<u32>() {
                let count = array.size / size_of::<u32>();
                let states = unsafe { std::slice::from_raw_parts(array.data.cast::<u32>(), count) };
                for &state in states {
                    match state {
                        op::XDG_TOPLEVEL_STATE_MAXIMIZED => window.pending_maximized = true,
                        op::XDG_TOPLEVEL_STATE_FULLSCREEN => window.pending_fullscreen = true,
                        op::XDG_TOPLEVEL_STATE_ACTIVATED => window.pending_activated = true,
                        _ => {}
                    }
                }
            }
        }
    }

    pub(super) unsafe fn on_popup_event(
        &mut self,
        id: u64,
        opcode: u32,
        arguments: *mut WlArgument,
    ) {
        if opcode == op::XDG_POPUP_EV_POPUP_DONE {
            self.pending_events
                .push_back((id, WindowEvent::CloseRequested));
            return;
        }
        if opcode == op::XDG_POPUP_EV_CONFIGURE {
            let x = unsafe { (*arguments.add(0)).i };
            let y = unsafe { (*arguments.add(1)).i };
            let width = unsafe { (*arguments.add(2)).i };
            let height = unsafe { (*arguments.add(3)).i };
            if let Some(window) = self.windows.get_mut(&id)
                && let Some(popup) = &mut window.popup
            {
                popup.pending_x = x;
                popup.pending_y = y;
                popup.pending_width = width;
                popup.pending_height = height;
            }
        }
    }

    pub(super) unsafe fn on_xdg_surface_event(
        &mut self,
        id: u64,
        opcode: u32,
        arguments: *mut WlArgument,
    ) {
        if opcode != op::XDG_SURFACE_EV_CONFIGURE {
            return;
        }
        let serial = unsafe { (*arguments.add(0)).u };
        let is_popup = self
            .windows
            .get(&id)
            .is_some_and(|window| window.popup.is_some());

        if is_popup {
            self.configure_popup(id, serial);
        } else {
            self.configure_toplevel(id, serial);
        }
    }

    fn configure_popup(&mut self, id: u64, serial: u32) {
        let owner_origin = self
            .windows
            .get(&id)
            .and_then(|window| window.popup.as_ref())
            .and_then(|popup| self.windows.get(&popup.parent_id))
            .map_or([0.0, 0.0], WindowEntry::geometry_origin);

        let resize_event = if let Some(window) = self.windows.get_mut(&id) {
            window.ack_configure(serial);
            let first = !window.configured;
            window.configured = true;
            if first {
                window.frame_throttled = false;
            }
            window.commit_popup_configure(owner_origin, first)
        } else {
            None
        };
        if let Some(event) = resize_event {
            self.pending_events.push_back((id, event));
        }
    }

    fn configure_toplevel(&mut self, id: u64, serial: u32) {
        let mut state_changed: Option<WindowState> = None;
        let mut resize_event: Option<WindowEvent> = None;
        let mut should_dismiss_popups = false;
        let mut restore_cursor: Option<CursorShape> = None;

        if let Some(window) = self.windows.get_mut(&id) {
            window.ack_configure(serial);
            let first = !window.configured;
            window.configured = true;

            let old_width = window.logical_width;
            let old_height = window.logical_height;
            let old_state = window.state;

            let new_state = window.commit_toplevel_configure();

            let size_changed =
                old_width != window.logical_width || old_height != window.logical_height;
            if size_changed {
                unsafe {
                    window.apply_blur_region(&self.globals);
                }
            }
            if !first {
                if size_changed {
                    should_dismiss_popups = true;
                    let pixels = window.pixel_size();
                    resize_event = Some(WindowEvent::Resize {
                        width_pixels: pixels.width,
                        height_pixels: pixels.height,
                        scale: window.scale_factor(),
                    });
                }
                if new_state != old_state {
                    should_dismiss_popups = true;
                    state_changed = Some(new_state);
                    if matches!(new_state, WindowState::Maximized | WindowState::Fullscreen)
                        && window.client_side_decoration_cursor_override.take().is_some()
                    {
                        restore_cursor = Some(window.cursor);
                    }
                }
            }
        }

        if let Some(shape) = restore_cursor {
            self.apply_cursor_for_window(id, shape);
        }

        if should_dismiss_popups {
            self.request_child_popups_close(id);
        }
        if let Some(event) = resize_event {
            self.push_coalesced_resize(id, event);
        }
        if let Some(window_state) = state_changed {
            self.pending_events
                .push_back((id, WindowEvent::StateChanged(window_state)));
        }
    }
}

impl WindowEntry {
    fn ack_configure(&self, serial: u32) {
        if !self.xdg_surface.is_null() {
            let mut acknowledge_arguments = [WlArgument::uint(serial)];
            unsafe {
                sys::marshal(
                    self.xdg_surface,
                    op::XDG_SURFACE_ACK_CONFIGURE,
                    &mut acknowledge_arguments,
                );
            }
        }
    }

    /// Commits the pending popup position and size; returns the resize event to deliver, if any.
    fn commit_popup_configure(&mut self, owner_origin: [f32; 2], first: bool) -> Option<WindowEvent> {
        let popup = self.popup.as_mut()?;
        let content_width = popup.pending_width.max(1);
        let content_height = popup.pending_height.max(1);
        let new_margin = popup.pending_margin;
        let new_logical_width = content_width + 2 * new_margin;
        let new_logical_height = content_height + 2 * new_margin;
        let bounds = [
            popup.pending_x as f32 + owner_origin[0],
            popup.pending_y as f32 + owner_origin[1],
            content_width as f32,
            content_height as f32,
        ];
        let side = infer_popup_side(&popup.request, bounds);
        popup.placement = PopupPlacement { bounds, side };
        let resized = content_width != popup.content_width
            || content_height != popup.content_height
            || new_margin != popup.margin
            || new_logical_width != self.logical_width
            || new_logical_height != self.logical_height;
        popup.margin = new_margin;
        popup.content_width = content_width;
        popup.content_height = content_height;
        self.logical_width = new_logical_width;
        self.logical_height = new_logical_height;
        unsafe {
            let mut geometry = [
                WlArgument::int(popup.margin),
                WlArgument::int(popup.margin),
                WlArgument::int(content_width),
                WlArgument::int(content_height),
            ];
            sys::marshal(
                self.xdg_surface,
                op::XDG_SURFACE_SET_WINDOW_GEOMETRY,
                &mut geometry,
            );
            self.apply_surface_scale();
        }
        if first || resized {
            let pixels = self.pixel_size();
            Some(WindowEvent::Resize {
                width_pixels: pixels.width,
                height_pixels: pixels.height,
                scale: self.scale_factor(),
            })
        } else {
            None
        }
    }

    /// Commits the pending toplevel size and state, updates window geometry, and returns the state.
    fn commit_toplevel_configure(&mut self) -> WindowState {
        let old_state = self.state;
        let new_state = if self.pending_fullscreen {
            WindowState::Fullscreen
        } else if self.pending_maximized {
            WindowState::Maximized
        } else {
            WindowState::Normal
        };

        let mut width = if self.pending_width > 0 {
            self.pending_width
        } else if new_state == WindowState::Normal && old_state != WindowState::Normal {
            self.normal_width.max(1)
        } else {
            self.logical_width
        };
        let mut height = if self.pending_height > 0 {
            self.pending_height
        } else if new_state == WindowState::Normal && old_state != WindowState::Normal {
            self.normal_height.max(1)
        } else {
            self.logical_height
        };
        self.clamp_logical_size(&mut width, &mut height);
        self.logical_width = width;
        self.logical_height = height;
        if new_state == WindowState::Normal {
            self.normal_width = width;
            self.normal_height = height;
        }
        self.state = new_state;

        unsafe {
            self.apply_surface_scale();
            let mut geometry = [
                WlArgument::int(0),
                WlArgument::int(0),
                WlArgument::int(self.logical_width),
                WlArgument::int(self.logical_height),
            ];
            sys::marshal(
                self.xdg_surface,
                op::XDG_SURFACE_SET_WINDOW_GEOMETRY,
                &mut geometry,
            );
        }
        new_state
    }
}

//! Pointer motion, buttons, wheel accumulation, and cursor shape updates.

use cuju_platform::{CursorShape, KeyModifiers, PointerButton, WindowEvent};

use super::state::DisplayState;
use super::window_entry::WindowEntry;
use crate::sys::{self, WlArgument, op};

// Linux input event button codes (`linux/input-event-codes.h`).
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;

// Pointer multi-click and wheel thresholds (matching Fuju `WaylandSeat`).
const PIXELS_PER_NOTCH: f32 = 48.0;
const DOUBLE_CLICK_TIME_MS: u32 = 400;
const DOUBLE_CLICK_DISTANCE_PX: f32 = 5.0;

impl DisplayState {
    pub(super) fn apply_cursor_for_window(&mut self, id: u64, shape: CursorShape) {
        let scale = self
            .windows
            .get(&id)
            .map_or(1, WindowEntry::cursor_scale);
        let compositor = self.globals.compositor;
        let shm = self.globals.shm;
        if let Some(seat) = &mut self.seat
            && seat.pointer_window_id == Some(id)
        {
            let pointer = seat.pointer;
            let serial = seat.pointer_enter_serial;
            if let Some(cursor) = &mut seat.cursor {
                unsafe {
                    cursor.set(compositor, shm, pointer, serial, shape, scale);
                }
            }
        }
        self.flush();
    }

    pub(super) unsafe fn on_pointer_event(&mut self, opcode: u32, arguments: *mut WlArgument) {
        match opcode {
            op::WL_POINTER_EV_ENTER => unsafe { self.on_pointer_enter(arguments) },
            op::WL_POINTER_EV_LEAVE => self.on_pointer_leave(),
            op::WL_POINTER_EV_MOTION => unsafe { self.on_pointer_motion(arguments) },
            op::WL_POINTER_EV_BUTTON => unsafe { self.on_pointer_button(arguments) },
            op::WL_POINTER_EV_AXIS => unsafe { self.on_pointer_axis(arguments) },
            op::WL_POINTER_EV_AXIS_VALUE120 => unsafe { self.on_pointer_axis_value120(arguments) },
            op::WL_POINTER_EV_AXIS_SOURCE | op::WL_POINTER_EV_AXIS_STOP => {}
            op::WL_POINTER_EV_FRAME => {
                self.flush_pointer_scroll();
            }
            _ => {}
        }
    }

    unsafe fn on_pointer_enter(&mut self, arguments: *mut WlArgument) {
        let compositor = self.globals.compositor;
        let shm = self.globals.shm;
        let serial = unsafe { (*arguments.add(0)).u };
        let surface = unsafe { (*arguments.add(1)).o };
        let x = sys::wl_fixed_to_f32(unsafe { (*arguments.add(2)).f });
        let y = sys::wl_fixed_to_f32(unsafe { (*arguments.add(3)).f });
        let window_id = self.surface_to_window.get(&(surface as usize)).copied();
        let (cursor_shape, cursor_scale) = window_id
            .and_then(|id| self.windows.get(&id))
            .map_or((CursorShape::Default, 1), |window| {
                (window.cursor, window.cursor_scale())
            });
        let modifiers = if let Some(seat) = &mut self.seat {
            seat.pointer_enter_serial = serial;
            seat.pointer_window_id = window_id;
            seat.pointer_x = x;
            seat.pointer_y = y;
            if window_id.is_some() {
                let pointer_proxy = seat.pointer;
                if let Some(cursor) = &mut seat.cursor {
                    unsafe {
                        cursor.set(
                            compositor,
                            shm,
                            pointer_proxy,
                            serial,
                            cursor_shape,
                            cursor_scale,
                        );
                    }
                }
            }
            seat.xkb.modifiers()
        } else {
            KeyModifiers::empty()
        };
        if let Some(id) = window_id {
            self.pending_events
                .push_back((id, WindowEvent::PointerMove { x, y, modifiers }));
        }
    }

    fn on_pointer_leave(&mut self) {
        let previous = self
            .seat
            .as_mut()
            .and_then(|seat| seat.pointer_window_id.take());
        if let Some(id) = previous {
            if let Some(window) = self.windows.get_mut(&id) {
                window.client_side_decoration_cursor_override = None;
            }
            self.pending_events
                .push_back((id, WindowEvent::PointerLeave));
        }
    }

    unsafe fn on_pointer_motion(&mut self, arguments: *mut WlArgument) {
        let x = sys::wl_fixed_to_f32(unsafe { (*arguments.add(1)).f });
        let y = sys::wl_fixed_to_f32(unsafe { (*arguments.add(2)).f });
        if let Some(seat) = &mut self.seat {
            seat.pointer_x = x;
            seat.pointer_y = y;
            if let Some(id) = seat.pointer_window_id {
                let modifiers = seat.xkb.modifiers();
                let next = WindowEvent::PointerMove { x, y, modifiers };
                if let Some((last_id, last_event)) = self.pending_events.back_mut()
                    && *last_id == id
                    && matches!(last_event, WindowEvent::PointerMove { .. })
                {
                    *last_event = next;
                } else {
                    self.pending_events.push_back((id, next));
                }
            }
        }
    }

    unsafe fn on_pointer_button(&mut self, arguments: *mut WlArgument) {
        let serial = unsafe { (*arguments.add(0)).u };
        let time = unsafe { (*arguments.add(1)).u };
        let raw_button = unsafe { (*arguments.add(2)).u };
        let pressed = unsafe { (*arguments.add(3)).u } == op::WL_POINTER_BTN_PRESSED;

        let button = match raw_button {
            BTN_LEFT => PointerButton::Primary,
            BTN_RIGHT => PointerButton::Secondary,
            BTN_MIDDLE => PointerButton::Middle,
            _ => PointerButton::None,
        };

        if let Some(seat) = &mut self.seat {
            seat.last_input_serial = serial;
            if pressed {
                seat.grab_serial = serial;
            }
            if button == PointerButton::None {
                return;
            }
            let Some(id) = seat.pointer_window_id else {
                return;
            };
            let x = seat.pointer_x;
            let y = seat.pointer_y;
            let modifiers = seat.xkb.modifiers();
            if pressed {
                let repeated = button == seat.last_press_button
                    && time.wrapping_sub(seat.last_press_time) <= DOUBLE_CLICK_TIME_MS
                    && (x - seat.last_press_x).abs() <= DOUBLE_CLICK_DISTANCE_PX
                    && (y - seat.last_press_y).abs() <= DOUBLE_CLICK_DISTANCE_PX;
                seat.click_count = if repeated {
                    seat.click_count.saturating_add(1)
                } else {
                    1
                };
                seat.last_press_time = time;
                seat.last_press_button = button;
                seat.last_press_x = x;
                seat.last_press_y = y;
                self.pending_events.push_back((
                    id,
                    WindowEvent::PointerDown {
                        x,
                        y,
                        button,
                        click_count: seat.click_count,
                        modifiers,
                    },
                ));
            } else {
                self.pending_events.push_back((
                    id,
                    WindowEvent::PointerUp {
                        x,
                        y,
                        button,
                        modifiers,
                    },
                ));
            }
        }
    }

    unsafe fn on_pointer_axis(&mut self, arguments: *mut WlArgument) {
        let axis = unsafe { (*arguments.add(1)).u };
        let value = sys::wl_fixed_to_f32(unsafe { (*arguments.add(2)).f });
        let flush_now = if let Some(seat) = &mut self.seat {
            if !seat.wheel {
                if axis == op::WL_POINTER_AXIS_VERTICAL {
                    seat.scroll_y += value;
                } else if axis == op::WL_POINTER_AXIS_HORIZONTAL {
                    seat.scroll_x += value;
                }
            }
            seat.scrolled = true;
            seat.version < 5
        } else {
            false
        };
        if flush_now {
            self.flush_pointer_scroll();
        }
    }

    unsafe fn on_pointer_axis_value120(&mut self, arguments: *mut WlArgument) {
        let axis = unsafe { (*arguments.add(0)).u };
        let value120 = unsafe { (*arguments.add(1)).i };
        if let Some(seat) = &mut self.seat {
            if !seat.wheel {
                seat.wheel = true;
                seat.scroll_x = 0.0;
                seat.scroll_y = 0.0;
            }
            let notches = value120 as f32 / 120.0;
            if axis == op::WL_POINTER_AXIS_VERTICAL {
                seat.scroll_y += notches * PIXELS_PER_NOTCH;
            } else if axis == op::WL_POINTER_AXIS_HORIZONTAL {
                seat.scroll_x += notches * PIXELS_PER_NOTCH;
            }
            seat.scrolled = true;
        }
    }

    fn flush_pointer_scroll(&mut self) {
        let Some(seat) = &mut self.seat else {
            return;
        };
        if !seat.scrolled {
            return;
        }
        let dx = seat.scroll_x;
        let dy = seat.scroll_y;
        seat.scroll_x = 0.0;
        seat.scroll_y = 0.0;
        seat.scrolled = false;
        seat.wheel = false;
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        if let Some(id) = seat.pointer_window_id {
            self.pending_events.push_back((
                id,
                WindowEvent::Scroll {
                    x: seat.pointer_x,
                    y: seat.pointer_y,
                    dx,
                    dy,
                    modifiers: seat.xkb.modifiers(),
                },
            ));
        }
    }
}

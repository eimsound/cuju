//! Touch point tracking and dispatch.

use cuju_platform::{PointerButton, WindowEvent};

use super::seat::TouchPoint;
use super::state::DisplayState;
use crate::sys::{self, WlArgument, op};

impl DisplayState {
    pub(super) unsafe fn on_touch_event(&mut self, opcode: u32, arguments: *mut WlArgument) {
        match opcode {
            op::WL_TOUCH_EV_DOWN => {
                let serial = unsafe { (*arguments.add(0)).u };
                let surface = unsafe { (*arguments.add(2)).o };
                let touch_id = unsafe { (*arguments.add(3)).i };
                let x = sys::wl_fixed_to_f32(unsafe { (*arguments.add(4)).f });
                let y = sys::wl_fixed_to_f32(unsafe { (*arguments.add(5)).f });
                let Some(window_id) = self.surface_to_window.get(&(surface as usize)).copied()
                else {
                    return;
                };
                if let Some(seat) = &mut self.seat {
                    seat.last_input_serial = serial;
                    seat.grab_serial = serial;
                    seat.touches.push(TouchPoint {
                        id: touch_id,
                        window_id,
                        x,
                        y,
                    });
                    let modifiers = seat.xkb.modifiers();
                    self.pending_events.push_back((
                        window_id,
                        WindowEvent::PointerDown {
                            x,
                            y,
                            button: PointerButton::Primary,
                            click_count: 1,
                            modifiers,
                        },
                    ));
                }
            }
            op::WL_TOUCH_EV_UP => {
                let touch_id = unsafe { (*arguments.add(2)).i };
                if let Some(seat) = &mut self.seat
                    && let Some(position) = seat
                        .touches
                        .iter()
                        .position(|touch_point| touch_point.id == touch_id)
                {
                    let touch_point = seat.touches.swap_remove(position);
                    let modifiers = seat.xkb.modifiers();
                    self.pending_events.push_back((
                        touch_point.window_id,
                        WindowEvent::PointerUp {
                            x: touch_point.x,
                            y: touch_point.y,
                            button: PointerButton::Primary,
                            modifiers,
                        },
                    ));
                }
            }
            op::WL_TOUCH_EV_MOTION => {
                let touch_id = unsafe { (*arguments.add(1)).i };
                let x = sys::wl_fixed_to_f32(unsafe { (*arguments.add(2)).f });
                let y = sys::wl_fixed_to_f32(unsafe { (*arguments.add(3)).f });
                if let Some(seat) = &mut self.seat
                    && let Some(touch_point) = seat
                        .touches
                        .iter_mut()
                        .find(|touch_point| touch_point.id == touch_id)
                {
                    touch_point.x = x;
                    touch_point.y = y;
                    let window_id = touch_point.window_id;
                    let modifiers = seat.xkb.modifiers();
                    self.pending_events
                        .push_back((window_id, WindowEvent::PointerMove { x, y, modifiers }));
                }
            }
            op::WL_TOUCH_EV_CANCEL => {
                if let Some(seat) = &mut self.seat {
                    let points = std::mem::take(&mut seat.touches);
                    for touch_point in points {
                        self.pending_events
                            .push_back((touch_point.window_id, WindowEvent::PointerCancel));
                    }
                }
            }
            _ => {}
        }
    }
}

//! Keyboard focus, key translation, and repeat dispatch.

use std::time::Duration;

use cuju_platform::WindowEvent;

use super::state::DisplayState;
use crate::sys::{WlArgument, op};

impl DisplayState {
    pub(super) unsafe fn on_keyboard_event(&mut self, opcode: u32, arguments: *mut WlArgument) {
        match opcode {
            op::WL_KEYBOARD_EV_KEYMAP => {
                let format = unsafe { (*arguments.add(0)).u };
                let fd = unsafe { (*arguments.add(1)).h };
                let size = unsafe { (*arguments.add(2)).u };
                if let Some(seat) = &mut self.seat {
                    unsafe {
                        seat.xkb.load_from_wayland_fd(format, fd, size);
                    }
                } else if fd >= 0 {
                    unsafe {
                        libc::close(fd);
                    }
                }
            }
            op::WL_KEYBOARD_EV_ENTER => {
                let serial = unsafe { (*arguments.add(0)).u };
                let surface = unsafe { (*arguments.add(1)).o };
                let target_root = self
                    .surface_to_window
                    .get(&(surface as usize))
                    .copied()
                    .map(|id| self.focus_root_of(id));
                let previous = if let Some(seat) = &mut self.seat {
                    seat.last_input_serial = serial;
                    let previous = seat.keyboard_window_id;
                    seat.keyboard_window_id = target_root;
                    previous
                } else {
                    None
                };
                if previous != target_root {
                    if let Some(old_id) = previous {
                        if let Some(window) = self.windows.get_mut(&old_id) {
                            window.focused = false;
                        }
                        self.pending_events
                            .push_back((old_id, WindowEvent::Focus { focused: false }));
                    }
                    if let Some(new_id) = target_root {
                        if let Some(window) = self.windows.get_mut(&new_id) {
                            window.focused = true;
                        }
                        self.pending_events
                            .push_back((new_id, WindowEvent::Focus { focused: true }));
                    }
                }
            }
            op::WL_KEYBOARD_EV_LEAVE => {
                let previous = if let Some(seat) = &mut self.seat {
                    seat.stop_repeat();
                    seat.keyboard_window_id.take()
                } else {
                    None
                };
                if let Some(old_id) = previous {
                    if let Some(window) = self.windows.get_mut(&old_id) {
                        window.focused = false;
                    }
                    self.pending_events
                        .push_back((old_id, WindowEvent::Focus { focused: false }));
                }
            }
            op::WL_KEYBOARD_EV_KEY => {
                let serial = unsafe { (*arguments.add(0)).u };
                let evdev_code = unsafe { (*arguments.add(2)).u };
                let pressed = unsafe { (*arguments.add(3)).u } == op::WL_KEYBOARD_KEY_STATE_PRESSED;
                if let Some(seat) = &mut self.seat {
                    seat.last_input_serial = serial;
                }
                self.dispatch_key(evdev_code, pressed, false);
            }
            op::WL_KEYBOARD_EV_MODIFIERS => {
                let depressed = unsafe { (*arguments.add(1)).u };
                let latched = unsafe { (*arguments.add(2)).u };
                let locked = unsafe { (*arguments.add(3)).u };
                let group = unsafe { (*arguments.add(4)).u };
                if let Some(seat) = &mut self.seat {
                    seat.xkb.update_mask(depressed, latched, locked, group);
                }
            }
            op::WL_KEYBOARD_EV_REPEAT_INFO => {
                let rate = unsafe { (*arguments.add(0)).i }.max(0);
                let delay = unsafe { (*arguments.add(1)).i }.max(0);
                if let Some(seat) = &mut self.seat {
                    seat.repeat_rate = rate;
                    seat.repeat_delay_milliseconds = delay;
                }
            }
            _ => {}
        }
    }

    pub(super) fn dispatch_key(&mut self, evdev_code: u32, pressed: bool, repeat: bool) {
        let Some(seat) = &mut self.seat else {
            return;
        };

        if pressed && !repeat {
            seat.stop_repeat();
            if seat.repeat_rate > 0 && seat.xkb.key_repeats(evdev_code) {
                let initial =
                    Duration::from_millis(seat.repeat_delay_milliseconds.max(1) as u64);
                let interval =
                    Duration::from_millis((1000 / seat.repeat_rate.max(1)).max(1) as u64);
                if seat.repeat_timer.arm_repeating(initial, interval).is_ok() {
                    seat.repeat_evdev_key = Some(evdev_code);
                }
            }
        } else if !pressed && seat.repeat_evdev_key == Some(evdev_code) {
            seat.stop_repeat();
        }

        let Some(window_id) = seat.keyboard_window_id else {
            return;
        };
        let translated = seat.xkb.translate(evdev_code, pressed);
        if pressed {
            self.pending_events.push_back((
                window_id,
                WindowEvent::KeyDown {
                    key_code: translated.key_code,
                    modifiers: translated.modifiers,
                    repeat,
                },
            ));
            if let Some(text) = translated.text {
                self.pending_events
                    .push_back((window_id, WindowEvent::TextInput { text }));
            }
        } else {
            self.pending_events.push_back((
                window_id,
                WindowEvent::KeyUp {
                    key_code: translated.key_code,
                    modifiers: translated.modifiers,
                },
            ));
        }
    }
}

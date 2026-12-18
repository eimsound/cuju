//! `zwp_text_input_v3` events and IME state updates.

use cuju_platform::TextInputRect;

use super::state::DisplayState;
use crate::ime::WaylandTextInput;
use crate::sys::{WlArgument, op};

impl DisplayState {
    pub(super) fn update_ime_for_window(&mut self, id: u64, rectangle: TextInputRect) {
        if let Some(window) = self.windows.get_mut(&id) {
            window.ime_rectangle = rectangle;
        }
        let entered_surface = self
            .seat
            .as_ref()
            .and_then(|seat| seat.text_input.as_ref())
            .and_then(WaylandTextInput::entered_surface_id);
        let popup_offset = match entered_surface {
            Some(surface_id) if surface_id != id => self.surface_origin_in_root(surface_id),
            _ => [0.0, 0.0],
        };
        if let Some(seat) = &mut self.seat
            && let Some(text_input) = &mut seat.text_input
        {
            unsafe {
                text_input.update(id, rectangle, popup_offset);
            }
        }
        self.flush();
    }

    pub(super) unsafe fn on_text_input_event(&mut self, opcode: u32, arguments: *mut WlArgument) {
        match opcode {
            op::ZWP_TEXT_INPUT_EV_ENTER => {
                let surface = unsafe { (*arguments.add(0)).o };
                let Some(surface_id) = self.surface_to_window.get(&(surface as usize)).copied()
                else {
                    return;
                };
                let root_id = self.focus_root_of(surface_id);
                let rectangle = self
                    .windows
                    .get(&root_id)
                    .map_or_else(TextInputRect::default, |window| window.ime_rectangle);
                let offset = if surface_id != root_id {
                    self.surface_origin_in_root(surface_id)
                } else {
                    [0.0, 0.0]
                };
                if let Some(seat) = &mut self.seat
                    && let Some(text_input) = &mut seat.text_input
                {
                    unsafe {
                        text_input.on_enter(root_id, surface_id, rectangle, offset);
                    }
                }
            }
            op::ZWP_TEXT_INPUT_EV_LEAVE => {
                let clear = self
                    .seat
                    .as_mut()
                    .and_then(|seat| seat.text_input.as_mut())
                    .and_then(WaylandTextInput::on_leave);
                if let Some(event) = clear {
                    self.pending_events.push_back(event);
                }
            }
            op::ZWP_TEXT_INPUT_EV_PREEDIT_STRING => {
                let text = unsafe { (*arguments.add(0)).s };
                let begin = unsafe { (*arguments.add(1)).i };
                let end = unsafe { (*arguments.add(2)).i };
                if let Some(seat) = &mut self.seat
                    && let Some(text_input) = &mut seat.text_input
                {
                    unsafe {
                        text_input.on_preedit_string(text, begin, end);
                    }
                }
            }
            op::ZWP_TEXT_INPUT_EV_COMMIT_STRING => {
                let text = unsafe { (*arguments.add(0)).s };
                if let Some(seat) = &mut self.seat
                    && let Some(text_input) = &mut seat.text_input
                {
                    unsafe {
                        text_input.on_commit_string(text);
                    }
                }
            }
            op::ZWP_TEXT_INPUT_EV_DELETE_SURROUNDING_TEXT => {
                let before = unsafe { (*arguments.add(0)).u };
                let after = unsafe { (*arguments.add(1)).u };
                if let Some(seat) = &mut self.seat
                    && let Some(text_input) = &mut seat.text_input
                {
                    text_input.on_delete_surrounding_text(before, after);
                }
            }
            op::ZWP_TEXT_INPUT_EV_DONE => {
                let serial = unsafe { (*arguments.add(0)).u };
                let root_id = self
                    .seat
                    .as_ref()
                    .and_then(|seat| seat.text_input.as_ref())
                    .and_then(WaylandTextInput::entered_root_id);
                let ime_active = root_id
                    .and_then(|id| self.windows.get(&id))
                    .is_some_and(|window| window.ime_rectangle.enabled);
                let events = self
                    .seat
                    .as_mut()
                    .and_then(|seat| seat.text_input.as_mut())
                    .map(|text_input| text_input.on_done(serial, ime_active))
                    .unwrap_or_default();
                for event in events {
                    self.pending_events.push_back(event);
                }
            }
            _ => {}
        }
    }
}

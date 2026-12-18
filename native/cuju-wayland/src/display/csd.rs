//! Client-side titlebar hit-testing: caption drags, edge resizes, buttons, and the window menu.

use cuju_platform::{
    CursorShape, FrameHit, PointerButton, WindowActionKind, WindowEvent, WindowEvents, WindowState,
};

use super::platform::WaylandPlatform;
use super::state::DisplayState;
use crate::clever_ffi::{self, CsdDownAction};
use crate::sys::{self, WlArgument, op};

/// What a pointer event did to the custom frame, applied around event delivery.
pub(super) struct FrameHitOutcome {
    /// The frame handled the event, so the window handler must not see it.
    pub(super) consumed: bool,
    /// Frame button held after this event (`Client` when none).
    pub(super) pressed: FrameHit,
    /// Window action to run after the event handler has been restored.
    pub(super) post_action: Option<WindowActionKind>,
    /// New resize-cursor override, when it changed.
    pub(super) cursor_update: Option<Option<CursorShape>>,
}

impl FrameHitOutcome {
    pub(super) fn unhandled(pressed: FrameHit) -> Self {
        Self {
            consumed: false,
            pressed,
            post_action: None,
            cursor_update: None,
        }
    }
}

impl WaylandPlatform {
    /// Hit-tests a pointer event against the custom frame and runs the resulting press actions.
    ///
    /// `events` was taken out of the display state, and the state is never borrowed while
    /// `hit_test_frame` runs, so the handler may re-enter window methods.
    pub(super) fn route_frame_hit(
        &self,
        window_id: u64,
        event: &WindowEvent,
        events: &mut dyn WindowEvents,
        previous_pressed: FrameHit,
        previous_client_side_decoration_cursor: Option<CursorShape>,
    ) -> FrameHitOutcome {
        let mut outcome = FrameHitOutcome::unhandled(previous_pressed);
        match event {
            WindowEvent::PointerMove { x, y, .. } => {
                let hit = events.hit_test_frame(window_id, *x, *y);
                outcome.cursor_update =
                    clever_ffi::csd_route_pointer_move(hit, previous_client_side_decoration_cursor);
            }
            WindowEvent::PointerDown {
                x,
                y,
                button,
                click_count,
                ..
            } => {
                let hit = events.hit_test_frame(window_id, *x, *y);
                let window_state = self.state.borrow().window_state(window_id);
                let decision = clever_ffi::csd_route_pointer_down(
                    hit,
                    *button,
                    *click_count,
                    window_state,
                    previous_pressed,
                );
                outcome.consumed = decision.consumed;
                outcome.pressed = decision.pressed;
                match decision.action {
                    CsdDownAction::None => {}
                    CsdDownAction::ToggleState(next_state) => {
                        let mut state = self.state.borrow_mut();
                        state.request_child_popups_close(window_id);
                        state.request_window_state(window_id, next_state);
                    }
                    CsdDownAction::BeginDrag => {
                        let mut state = self.state.borrow_mut();
                        state.request_child_popups_close(window_id);
                        state.perform_window_action(window_id, WindowActionKind::BeginDrag, 0);
                    }
                    CsdDownAction::BeginResize(edge) => {
                        let mut state = self.state.borrow_mut();
                        state.request_child_popups_close(window_id);
                        state.perform_window_action(window_id, WindowActionKind::BeginResize, edge);
                    }
                    CsdDownAction::ShowWindowMenu => {
                        self.state.borrow_mut().show_window_menu(window_id, *x, *y);
                    }
                }
            }
            WindowEvent::PointerUp { x, y, button, .. }
                if *button == PointerButton::Primary && previous_pressed != FrameHit::Client =>
            {
                let hit = events.hit_test_frame(window_id, *x, *y);
                let window_state = self.state.borrow().window_state(window_id);
                let decision = clever_ffi::csd_route_pointer_up(
                    hit,
                    *button,
                    window_state,
                    previous_pressed,
                );
                outcome.pressed = decision.pressed;
                outcome.post_action = decision.post_action;
            }
            _ => {}
        }
        outcome
    }
}

impl DisplayState {
    fn show_window_menu(&mut self, window_id: u64, x: f32, y: f32) {
        self.request_child_popups_close(window_id);
        let seat_details = self
            .seat
            .as_ref()
            .map(|seat| (seat.proxy, seat.last_input_serial));
        if let (Some(window), Some((seat_proxy, serial))) =
            (self.windows.get(&window_id), seat_details)
            && !window.toplevel.is_null()
            && !seat_proxy.is_null()
            && serial != 0
        {
            unsafe {
                let mut arguments = [
                    WlArgument::object(seat_proxy),
                    WlArgument::uint(serial),
                    WlArgument::int(x as i32),
                    WlArgument::int(y as i32),
                ];
                sys::marshal(
                    window.toplevel,
                    op::XDG_TOPLEVEL_SHOW_WINDOW_MENU,
                    &mut arguments,
                );
            }
            self.flush();
        }
    }

    fn window_state(&self, window_id: u64) -> WindowState {
        self.windows
            .get(&window_id)
            .map_or(WindowState::Normal, |window| window.state)
    }

    /// Stores the resize-cursor override and shows it, or the window's own cursor when cleared.
    pub(super) fn set_csd_cursor_override(
        &mut self,
        window_id: u64,
        override_shape: Option<CursorShape>,
    ) {
        let shape_to_apply = if let Some(window) = self.windows.get_mut(&window_id) {
            window.client_side_decoration_cursor_override = override_shape;
            override_shape.unwrap_or(window.cursor)
        } else {
            override_shape.unwrap_or(CursorShape::Default)
        };
        self.apply_cursor_for_window(window_id, shape_to_apply);
    }
}

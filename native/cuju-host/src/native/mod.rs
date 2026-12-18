//! Pull-driven native host core wrapping the shared [`cuju_runner::HostEngine`].

mod poll;
mod present;

use std::time::Instant;

use cuju_platform::{FrameHit, Renderer, WindowEvent};
use cuju_runner::{EventDispatchTarget, HostEngine, HostWindow};

/// Pull-driven host core combining [`HostEngine`] with poll/present sequencing state.
///
/// `engine` is declared first so its drop-ordered platform resources (`popups` -> `renderer` ->
/// `window`) tear down strictly before `Platform` drops.
pub(super) struct NativeCore<W: HostWindow, R: Renderer> {
    pub(super) engine: HostEngine<W, R>,
    pub(super) frame_ready_timestamp: Option<u64>,
    pub(super) frame_start_instant: Option<Instant>,
    pub(super) initial_sync_sent: bool,
    pub(super) next_frame_sequence: u64,
}

impl<W: HostWindow, R: Renderer> NativeCore<W, R> {
    pub(super) fn new(engine: HostEngine<W, R>) -> Self {
        Self {
            engine,
            frame_ready_timestamp: None,
            frame_start_instant: None,
            initial_sync_sent: false,
            next_frame_sequence: 0,
        }
    }

    pub(crate) fn handle_window_event(&mut self, _window_id: u64, event: WindowEvent) {
        if let Some(timestamp) = self.engine.handle_window_event(event) {
            self.frame_ready_timestamp = Some(timestamp);
        }
    }

    pub(crate) fn drain_reentrant_events(&mut self) {
        for (window_id, event) in self.engine.take_reentrant_events() {
            self.handle_window_event(window_id, event);
        }
    }
}

impl<W: HostWindow, R: Renderer> EventDispatchTarget for NativeCore<W, R> {
    fn drain_reentrant_events(&mut self) {
        NativeCore::drain_reentrant_events(self);
    }

    fn on_window_event(&mut self, window_id: u64, event: WindowEvent) {
        NativeCore::handle_window_event(self, window_id, event);
    }

    fn hit_test_frame(&self, x: f32, y: f32) -> FrameHit {
        self.engine.hit_test_frame(x, y)
    }
}

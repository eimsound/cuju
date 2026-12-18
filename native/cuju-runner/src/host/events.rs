//! Generic re-entrancy-safe `WindowEvents` bridge shared by `cuju-runner` and `cuju-host`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Weak;
use std::sync::{Arc, Mutex};

use cuju_platform::{FrameHit, PlatformWaker, Renderer, WindowEvent, WindowEvents};

use crate::host::HostCore;
use crate::host::window::HostWindow;

/// Target receiving window events and CSD hit-test queries from [`HostEventBridge`].
pub trait EventDispatchTarget {
    /// Drains any re-entrant events previously buffered while this target was mutably borrowed.
    fn drain_reentrant_events(&mut self);

    /// Handles a single incoming [`WindowEvent`] for `window_id`.
    fn on_window_event(&mut self, window_id: u64, event: WindowEvent);

    /// Classifies `(x, y)` in logical pixels for client-side decoration resize borders.
    fn hit_test_frame(&self, x: f32, y: f32) -> FrameHit;
}

/// Re-entrancy-safe [`WindowEvents`] adapter forwarding window callbacks into any
/// `Rc<RefCell<T>>` implementing [`EventDispatchTarget`].
pub struct HostEventBridge<T: EventDispatchTarget> {
    target: Weak<RefCell<T>>,
    reentrant_events: Arc<Mutex<VecDeque<(u64, WindowEvent)>>>,
    waker: Arc<dyn PlatformWaker>,
}

impl<T: EventDispatchTarget> HostEventBridge<T> {
    pub fn new(
        target: Weak<RefCell<T>>,
        reentrant_events: Arc<Mutex<VecDeque<(u64, WindowEvent)>>>,
        waker: Arc<dyn PlatformWaker>,
    ) -> Self {
        Self {
            target,
            reentrant_events,
            waker,
        }
    }
}

impl<T: EventDispatchTarget> WindowEvents for HostEventBridge<T> {
    fn on_event(&mut self, window_id: u64, event: WindowEvent) {
        let Some(strong) = self.target.upgrade() else {
            return;
        };
        if let Ok(mut target) = strong.try_borrow_mut() {
            target.drain_reentrant_events();
            target.on_window_event(window_id, event);
        } else {
            if matches!(event, WindowEvent::RendererReset) {
                let message = "WindowEvent::RendererReset hit the re-entrant fallback queue because the host target was already mutably borrowed; synchronous swapchain drop invariant violated";
                crate::services_bridge::log_warning(message);
                debug_assert!(false, "{message}");
            }
            if let Ok(mut queue) = self.reentrant_events.lock() {
                queue.push_back((window_id, event));
            }
            let _ = self.waker.wake();
        }
    }

    fn hit_test_frame(&self, _window_id: u64, x: f32, y: f32) -> FrameHit {
        let Some(strong) = self.target.upgrade() else {
            return FrameHit::Client;
        };
        let Ok(target) = strong.try_borrow() else {
            return FrameHit::Client;
        };
        target.hit_test_frame(x, y)
    }
}

impl<W: HostWindow, R: Renderer> HostCore<W, R> {
    pub(super) fn handle_window_event(&mut self, _window_id: u64, event: WindowEvent) {
        if let Some(timestamp_milliseconds) = self.engine.handle_window_event(event) {
            let base_mode = self.engine.base_render_mode();
            if let Err(error) = self.step_and_render(timestamp_milliseconds, base_mode) {
                self.engine.record_fatal_error(error.to_string());
            }
        }
    }

    pub(super) fn drain_reentrant_events(&mut self) {
        for (window_id, event) in self.engine.take_reentrant_events() {
            self.handle_window_event(window_id, event);
        }
    }
}

impl<W: HostWindow, R: Renderer> EventDispatchTarget for HostCore<W, R> {
    fn drain_reentrant_events(&mut self) {
        HostCore::drain_reentrant_events(self);
    }

    fn on_window_event(&mut self, window_id: u64, event: WindowEvent) {
        HostCore::handle_window_event(self, window_id, event);
    }

    fn hit_test_frame(&self, x: f32, y: f32) -> FrameHit {
        self.engine.hit_test_frame(x, y)
    }
}

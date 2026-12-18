//! Where the threads of the native executor leave events for the next UI frame.

use std::sync::{Arc, Condvar, Mutex};

use cuju_platform::{EffectEvent, PlatformWaker};

use crate::effects::native::SharedState;

#[derive(Clone)]
pub(super) struct EventSink {
    pub(super) shared: Arc<(Mutex<SharedState>, Condvar, Condvar)>,
    pub(super) waker: Option<Arc<dyn PlatformWaker>>,
}

impl EventSink {
    /// Delivers the result of `task_id`. `false` means that the task was cancelled.
    pub(super) fn finish(&self, task_id: u64, event: EffectEvent) -> bool {
        let emitted = self
            .shared
            .0
            .lock()
            .is_ok_and(|mut state| state.finish_task(task_id, event));
        if emitted {
            self.wake();
        }
        emitted
    }

    /// Whether a task that has not started yet was cancelled.
    pub(super) fn take_cancelled(&self, task_id: u64) -> bool {
        self.shared
            .0
            .lock()
            .is_ok_and(|mut state| state.take_cancelled(task_id))
    }

    pub(super) fn fail(&self, task_id: u64, error_code: u32, message: String) {
        self.finish(
            task_id,
            EffectEvent::TaskError {
                task_id,
                error_code,
                message,
            },
        );
    }

    /// Delivers an event that is not the result of a task.
    pub(super) fn push(&self, event: EffectEvent) {
        if let Ok(mut state) = self.shared.0.lock() {
            state.push_event(event);
        }
        self.wake();
    }

    /// Lets the host raise its window with a token of the window system.
    #[cfg(target_os = "linux")]
    pub(super) fn activate_window(&self, token: String) {
        if let Ok(mut state) = self.shared.0.lock() {
            state.set_activation_token(token);
        }
        self.wake();
    }

    fn wake(&self) {
        if let Some(waker) = &self.waker {
            let _ = waker.wake();
        }
    }
}

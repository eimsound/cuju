//! Lost-wakeup-safe `PlatformWaker` wrapper and cancellable auto-quit timer guard.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cuju_platform::{PlatformError, PlatformWaker};

use crate::host::engine::{HostAsyncInbox, HostAsyncMessage};
use crate::host::error::RunnerError;

/// [`PlatformWaker`] wrapper that re-arms the underlying event loop signal whenever a posted
/// task or coalesced wake is drained.
///
/// `WaylandPlatform::poll_once(-1)` drains waker tasks (clearing its `eventfd`) before blocking in
/// `poll(2)`. Re-arming `inner.wake()` at the end of each drained task guarantees that work queued
/// between `drain_async_and_deferred()` and `poll_once(-1)` causes `poll(2)` to return
/// immediately so the host loop drains async messages without lost-wakeup deadlocks or busy spins.
pub struct RewakeOnDrainWaker {
    inner: Arc<dyn PlatformWaker>,
    wake_pending: Arc<AtomicBool>,
}

impl RewakeOnDrainWaker {
    pub fn new(inner: Arc<dyn PlatformWaker>) -> Self {
        Self {
            inner,
            wake_pending: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl PlatformWaker for RewakeOnDrainWaker {
    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        let inner = Arc::clone(&self.inner);
        self.inner.post(Box::new(move || {
            task();
            let _ = inner.wake();
        }))
    }

    fn wake(&self) -> Result<(), PlatformError> {
        if self
            .wake_pending
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let inner = Arc::clone(&self.inner);
            let pending = Arc::clone(&self.wake_pending);
            match self.inner.post(Box::new(move || {
                pending.store(false, Ordering::Release);
                let _ = inner.wake();
            })) {
                Ok(()) => Ok(()),
                Err(error) => {
                    self.wake_pending.store(false, Ordering::Release);
                    Err(error)
                }
            }
        } else {
            Ok(())
        }
    }
}

/// Cancellable background timer thread that posts [`HostAsyncMessage::AutoQuit`] after
/// `delay_milliseconds` and wakes the platform event loop. Cancels and joins cleanly on drop.
pub struct AutoQuitGuard {
    cancel: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl AutoQuitGuard {
    pub fn spawn(
        thread_name: &str,
        delay_milliseconds: u64,
        inbox: HostAsyncInbox,
        waker: Arc<dyn PlatformWaker>,
    ) -> Result<Self, RunnerError> {
        let cancel = Arc::new((Mutex::new(false), Condvar::new()));
        let cancel_background = Arc::clone(&cancel);
        let handle = thread::Builder::new()
            .name(String::from(thread_name))
            .spawn(move || {
                let (lock, condition_variable) = &*cancel_background;
                let guard = lock
                    .lock()
                    .unwrap_or_else(|poison_error| poison_error.into_inner());
                let (guard, _) = condition_variable
                    .wait_timeout_while(
                        guard,
                        Duration::from_millis(delay_milliseconds),
                        |canceled| !*canceled,
                    )
                    .unwrap_or_else(|poison_error| poison_error.into_inner());
                if *guard {
                    return;
                }
                drop(guard);
                if let Ok(mut queue) = inbox.lock() {
                    queue.push_back(HostAsyncMessage::AutoQuit);
                }
                let _ = waker.wake();
            })
            .map_err(|error| {
                RunnerError::Message(format!("failed to spawn auto-quit timer thread: {error}"))
            })?;
        Ok(Self {
            cancel,
            handle: Some(handle),
        })
    }
}

impl Drop for AutoQuitGuard {
    fn drop(&mut self) {
        let (lock, condition_variable) = &*self.cancel;
        if let Ok(mut guard) = lock.lock() {
            *guard = true;
            condition_variable.notify_all();
        }
        if let Some(handle) = self.handle.take()
            && handle.thread().id() != thread::current().id()
        {
            let _ = handle.join();
        }
    }
}

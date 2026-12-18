//! Queueing `PlatformWaker` double.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use cuju_platform::{PlatformError, PlatformWaker};

/// Thread-safe waker and task queue for [`HeadlessPlatform`].
///
/// [`HeadlessPlatform`]: crate::HeadlessPlatform
#[derive(Default)]
pub struct HeadlessWaker {
    tasks: Mutex<VecDeque<Box<dyn FnOnce() + Send>>>,
    post_count: AtomicUsize,
    wake_count: AtomicUsize,
}

impl std::fmt::Debug for HeadlessWaker {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HeadlessWaker")
            .field("pending_posts", &self.pending_posts())
            .field("post_count", &self.post_count())
            .field("wake_count", &self.wake_count())
            .finish()
    }
}

impl HeadlessWaker {
    /// Creates a new empty headless waker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Total number of closures posted via [`PlatformWaker::post`].
    pub fn post_count(&self) -> usize {
        self.post_count.load(Ordering::SeqCst)
    }

    /// Total number of wake signals sent (including implicit wakes from `post`).
    pub fn wake_count(&self) -> usize {
        self.wake_count.load(Ordering::SeqCst)
    }

    /// Number of queued closures waiting to run.
    pub fn pending_posts(&self) -> usize {
        self.tasks
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len()
    }

    /// Runs the oldest posted closure, returning `true` if one ran.
    pub fn run_one_posted(&self) -> bool {
        let task = {
            let mut guard = self.tasks.lock().unwrap_or_else(|error| error.into_inner());
            guard.pop_front()
        };
        if let Some(callback) = task {
            callback();
            true
        } else {
            false
        }
    }

    /// Runs all posted closures (including tasks posted transitively) and returns how many ran.
    pub fn drain_posted(&self) -> usize {
        let mut count = 0;
        while self.run_one_posted() {
            count += 1;
        }
        count
    }
}

impl PlatformWaker for HeadlessWaker {
    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        {
            let mut guard = self.tasks.lock().unwrap_or_else(|error| error.into_inner());
            guard.push_back(task);
        }
        self.post_count.fetch_add(1, Ordering::SeqCst);
        self.wake_count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn wake(&self) -> Result<(), PlatformError> {
        self.wake_count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

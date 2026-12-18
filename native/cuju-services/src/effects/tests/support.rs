//! Shared test doubles: counting waker, recording launcher, and event polling.

use std::thread;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cuju_platform::{EffectEvent, EffectExecutor, PlatformError, PlatformWaker};

use crate::effects::UrlLauncher;
use crate::effects::native::NativeEffectExecutor;

pub(super) struct CountingWaker(pub(super) AtomicUsize);

impl PlatformWaker for CountingWaker {
    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        task();
        Ok(())
    }
    fn wake(&self) -> Result<(), PlatformError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

pub(super) struct RecordingLauncher(pub(super) Mutex<Vec<String>>);

impl UrlLauncher for RecordingLauncher {
    fn open_url(&self, url: &str) -> Result<(), String> {
        self.0.lock().unwrap().push(url.to_owned());
        Ok(())
    }
}

pub(super) fn poll_until(
    executor: &mut NativeEffectExecutor,
    expected: usize,
    timeout: Duration,
) -> Vec<EffectEvent> {
    let start = Instant::now();
    let mut output = Vec::new();
    while output.len() < expected && start.elapsed() < timeout {
        output.extend(executor.poll_events());
        if output.len() < expected {
            thread::sleep(Duration::from_millis(5));
        }
    }
    output
}

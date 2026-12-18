//! Manual monotonic clock.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Deterministic manual monotonic clock (millisecond resolution).
#[derive(Clone, Debug)]
pub struct ManualClock {
    now_milliseconds: Arc<AtomicU64>,
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new(0)
    }
}

impl ManualClock {
    /// Creates a manual clock starting at `initial_milliseconds`.
    pub fn new(initial_milliseconds: u64) -> Self {
        Self {
            now_milliseconds: Arc::new(AtomicU64::new(initial_milliseconds)),
        }
    }

    /// Returns the current clock time in milliseconds.
    pub fn now_ms(&self) -> u64 {
        self.now_milliseconds.load(Ordering::SeqCst)
    }

    /// Returns the current clock time as a [`Duration`].
    pub fn now(&self) -> Duration {
        Duration::from_millis(self.now_ms())
    }

    /// Advances the clock by `delta`, rounding up sub-millisecond non-zero durations to at least 1 ms,
    /// and returns the new timestamp in milliseconds.
    pub fn advance(&self, delta: Duration) -> u64 {
        let mut milliseconds = delta.as_millis().min(u64::MAX as u128) as u64;
        if milliseconds == 0 && !delta.is_zero() {
            milliseconds = 1;
        }
        self.advance_ms(milliseconds)
    }

    /// Advances the clock by `delta_milliseconds` milliseconds and returns the new timestamp.
    pub fn advance_ms(&self, delta_milliseconds: u64) -> u64 {
        let previous = self
            .now_milliseconds
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |value| {
                Some(value.saturating_add(delta_milliseconds))
            })
            .unwrap_or_else(|value| value);
        previous.saturating_add(delta_milliseconds)
    }
}

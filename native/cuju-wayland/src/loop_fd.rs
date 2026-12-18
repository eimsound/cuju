//! Linux `eventfd`, `timerfd`, and monotonic clock primitives for the zero-busy-wait event loop.

use std::collections::VecDeque;
use std::io;
use std::os::fd::RawFd;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cuju_platform::{PlatformError, PlatformWaker};

/// Returns a monotonic timestamp in milliseconds (`CLOCK_MONOTONIC`).
pub fn monotonic_ms() -> u64 {
    let mut timestamp = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `timestamp` is a valid stack-allocated `timespec`.
    let result_code = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timestamp) };
    if result_code != 0 {
        return 0;
    }
    let seconds = u64::try_from(timestamp.tv_sec).unwrap_or(0);
    let nanoseconds = u64::try_from(timestamp.tv_nsec).unwrap_or(0);
    seconds
        .saturating_mul(1_000)
        .saturating_add(nanoseconds / 1_000_000)
}

/// Internal shared state of [`WaylandWaker`].
struct WakerInner {
    event_fd: RawFd,
    tasks: Mutex<VecDeque<Box<dyn FnOnce() + Send>>>,
}

impl Drop for WakerInner {
    fn drop(&mut self) {
        if self.event_fd >= 0 {
            // SAFETY: `event_fd` is exclusively owned by `WakerInner` and never closed elsewhere.
            unsafe {
                libc::close(self.event_fd);
            }
            self.event_fd = -1;
        }
    }
}

/// Thread-safe Linux `eventfd`-backed [`PlatformWaker`].
#[derive(Clone)]
pub struct WaylandWaker {
    inner: Arc<WakerInner>,
}

impl WaylandWaker {
    /// Creates a new `eventfd`-backed waker (`EFD_NONBLOCK | EFD_CLOEXEC`).
    pub fn new() -> Result<Self, PlatformError> {
        // SAFETY: `eventfd` with valid flags has no memory safety preconditions.
        let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if fd < 0 {
            return Err(PlatformError::InitializationFailed(format!(
                "eventfd creation failed: {}",
                io::Error::last_os_error()
            )));
        }
        Ok(Self {
            inner: Arc::new(WakerInner {
                event_fd: fd,
                tasks: Mutex::new(VecDeque::new()),
            }),
        })
    }

    /// Returns the underlying `eventfd` descriptor for `poll(2)`.
    pub fn fd(&self) -> RawFd {
        self.inner.event_fd
    }

    /// Clears the `eventfd` counter and drains all currently queued closures.
    ///
    /// Releases the internal mutex before returning so executing drained tasks may safely post
    /// additional work without deadlocking.
    pub fn drain_tasks(&self) -> Vec<Box<dyn FnOnce() + Send>> {
        let mut counter: u64 = 0;
        loop {
            // SAFETY: Reading an 8-byte `u64` from a valid `eventfd`.
            let bytes_read = unsafe {
                libc::read(
                    self.inner.event_fd,
                    (&raw mut counter).cast::<libc::c_void>(),
                    size_of::<u64>(),
                )
            };
            if bytes_read < 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
            break;
        }

        let mut guard = self
            .inner
            .tasks
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        guard.drain(..).collect()
    }

    fn signal_fd(&self) -> Result<(), PlatformError> {
        let increment: u64 = 1;
        loop {
            // SAFETY: Writing an 8-byte `u64` to a valid `eventfd`.
            let bytes_written = unsafe {
                libc::write(
                    self.inner.event_fd,
                    (&raw const increment).cast::<libc::c_void>(),
                    size_of::<u64>(),
                )
            };
            if bytes_written == size_of::<u64>() as isize {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::EINTR) => continue,
                // Counter saturated (extremely unlikely) means the fd is already readable.
                Some(libc::EAGAIN) => return Ok(()),
                _ => {
                    return Err(PlatformError::Backend(format!(
                        "eventfd write failed: {error}"
                    )));
                }
            }
        }
    }
}

impl PlatformWaker for WaylandWaker {
    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        {
            let mut guard = self
                .inner
                .tasks
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.push_back(task);
        }
        self.signal_fd()
    }

    fn wake(&self) -> Result<(), PlatformError> {
        self.signal_fd()
    }
}

/// Owned Linux `timerfd` (`CLOCK_MONOTONIC`, `TFD_NONBLOCK | TFD_CLOEXEC`).
pub struct TimerFd {
    fd: RawFd,
    armed: bool,
}

impl TimerFd {
    /// Creates a new disarmed `timerfd`.
    pub fn new() -> Result<Self, PlatformError> {
        // SAFETY: `timerfd_create` with valid clock & flags has no memory safety preconditions.
        let fd = unsafe {
            libc::timerfd_create(
                libc::CLOCK_MONOTONIC,
                libc::TFD_NONBLOCK | libc::TFD_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(PlatformError::InitializationFailed(format!(
                "timerfd_create failed: {}",
                io::Error::last_os_error()
            )));
        }
        Ok(Self { fd, armed: false })
    }

    /// Returns the raw descriptor for `poll(2)`.
    pub fn fd(&self) -> RawFd {
        self.fd
    }

    /// Returns `true` while the timer is armed.
    pub fn is_armed(&self) -> bool {
        self.armed
    }

    /// Arms the timer for a single expiration after `delay`.
    ///
    /// A zero duration is clamped to 1 nanosecond because `it_value = {0, 0}` disarms `timerfd`.
    pub fn arm_once(&mut self, delay: Duration) -> Result<(), PlatformError> {
        let initial = duration_to_nonzero_timespec(delay);
        let timer_specification = libc::itimerspec {
            it_interval: libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: initial,
        };
        self.set_spec(&timer_specification)?;
        self.armed = true;
        Ok(())
    }

    /// Arms a repeating timer (used for Wayland client-side keyboard repeat).
    pub fn arm_repeating(
        &mut self,
        initial: Duration,
        interval: Duration,
    ) -> Result<(), PlatformError> {
        let timer_specification = libc::itimerspec {
            it_interval: duration_to_nonzero_timespec(interval),
            it_value: duration_to_nonzero_timespec(initial),
        };
        self.set_spec(&timer_specification)?;
        self.armed = true;
        Ok(())
    }

    /// Disarms the timer so it produces zero wakeups while idle.
    pub fn disarm(&mut self) {
        if !self.armed {
            return;
        }
        let timer_specification = libc::itimerspec {
            it_interval: libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
        };
        let _ = self.set_spec(&timer_specification);
        self.armed = false;
    }

    /// Reads and returns the expiration count (`0` if not yet expired).
    pub fn read_expirations(&mut self, is_oneshot: bool) -> u64 {
        let mut expirations: u64 = 0;
        loop {
            // SAFETY: Reading an 8-byte `u64` from a valid `timerfd`.
            let bytes_read = unsafe {
                libc::read(
                    self.fd,
                    (&raw mut expirations).cast::<libc::c_void>(),
                    size_of::<u64>(),
                )
            };
            if bytes_read == size_of::<u64>() as isize {
                if is_oneshot {
                    self.armed = false;
                }
                return expirations;
            }
            if bytes_read < 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
            }
            return 0;
        }
    }

    fn set_spec(&self, timer_specification: &libc::itimerspec) -> Result<(), PlatformError> {
        // SAFETY: `self.fd` is a valid `timerfd` and `timer_specification` is valid.
        let result_code = unsafe {
            libc::timerfd_settime(self.fd, 0, timer_specification, std::ptr::null_mut())
        };
        if result_code != 0 {
            return Err(PlatformError::Backend(format!(
                "timerfd_settime failed: {}",
                io::Error::last_os_error()
            )));
        }
        Ok(())
    }
}

impl Drop for TimerFd {
    fn drop(&mut self) {
        if self.fd >= 0 {
            // SAFETY: `self.fd` is exclusively owned by `TimerFd`.
            unsafe {
                libc::close(self.fd);
            }
            self.fd = -1;
        }
    }
}

fn duration_to_nonzero_timespec(duration: Duration) -> libc::timespec {
    if duration.is_zero() {
        return libc::timespec {
            tv_sec: 0,
            tv_nsec: 1,
        };
    }
    let seconds = i64::try_from(duration.as_secs()).unwrap_or(i64::MAX);
    let nanoseconds = i64::from(duration.subsec_nanos());
    libc::timespec {
        tv_sec: seconds,
        tv_nsec: nanoseconds,
    }
}

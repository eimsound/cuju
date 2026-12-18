//! `SIGTERM` hot-reload flag: signal handler installation and reload-request queries.

use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(unix)]
static SIGTERM_INSTALLED: AtomicBool = AtomicBool::new(false);
static RELOAD_REQUESTED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn handle_sigterm(_signal: libc::c_int) {
    RELOAD_REQUESTED.store(true, Ordering::Release);
}

#[cfg(unix)]
pub(super) fn install_sigterm_handler() {
    if SIGTERM_INSTALLED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        unsafe {
            let mut signal_action: libc::sigaction = std::mem::zeroed();
            signal_action.sa_sigaction = handle_sigterm as *const () as usize;
            libc::sigemptyset(&mut signal_action.sa_mask);
            // Deliberately omit SA_RESTART so blocking `poll(2)` returns EINTR immediately.
            signal_action.sa_flags = 0;
            let _ = libc::sigaction(libc::SIGTERM, &signal_action, std::ptr::null_mut());
        }
    }
}

#[cfg(not(unix))]
pub(super) fn install_sigterm_handler() {}

/// Returns whether a `SIGTERM` hot-reload signal has been received.
pub fn is_reload_requested() -> bool {
    RELOAD_REQUESTED.load(Ordering::Acquire)
}

/// Test helper to simulate receiving `SIGTERM`.
pub fn trigger_reload_for_test() {
    RELOAD_REQUESTED.store(true, Ordering::Release);
}

/// Test helper to clear the simulated `SIGTERM` flag.
pub fn reset_reload_for_test() {
    RELOAD_REQUESTED.store(false, Ordering::Release);
}

//! `SIGTERM` hot-reload flag: conditional signal handler installation and reload-request queries.

use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::sync::Mutex;

static RELOAD_REQUESTED: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
static PREVIOUS_SIGTERM_ACTION: Mutex<Option<libc::sigaction>> = Mutex::new(None);

#[cfg(unix)]
extern "C" fn handle_sigterm(_signal: libc::c_int) {
    RELOAD_REQUESTED.store(true, Ordering::Release);
}

/// Resets `RELOAD_REQUESTED` on `cuju_host_open` and installs (or restores) the `SIGTERM`-as-reload
/// handler strictly when `enable_sigterm_reload` (`CUJU_STATE_FILE` configured) is `true`.
///
/// Standalone shipped production apps run without `CUJU_STATE_FILE`, so their default OS `SIGTERM`
/// disposition (`SIG_DFL`) is never intercepted.
pub(super) fn configure_reload_signal(enable_sigterm_reload: bool) {
    RELOAD_REQUESTED.store(false, Ordering::Release);
    #[cfg(unix)]
    {
        let mut guard = PREVIOUS_SIGTERM_ACTION
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if enable_sigterm_reload {
            if guard.is_none() {
                unsafe {
                    let mut signal_action: libc::sigaction = std::mem::zeroed();
                    let mut previous_action: libc::sigaction = std::mem::zeroed();
                    signal_action.sa_sigaction = handle_sigterm as *const () as usize;
                    libc::sigemptyset(&mut signal_action.sa_mask);
                    // Deliberately omit SA_RESTART so blocking `poll(2)` returns EINTR immediately.
                    signal_action.sa_flags = 0;
                    if libc::sigaction(libc::SIGTERM, &signal_action, &raw mut previous_action) == 0
                    {
                        *guard = Some(previous_action);
                    }
                }
            }
        } else if let Some(previous_action) = guard.take() {
            unsafe {
                let _ = libc::sigaction(libc::SIGTERM, &raw const previous_action, std::ptr::null_mut());
            }
        }
    }
    #[cfg(not(unix))]
    let _ = enable_sigterm_reload;
}

/// Clears `RELOAD_REQUESTED` at the start of `cuju_host_open`.
pub(super) fn reset_reload_on_open() {
    RELOAD_REQUESTED.store(false, Ordering::Release);
}

#[cfg(all(test, unix))]
pub(crate) fn is_sigterm_handler_installed() -> bool {
    PREVIOUS_SIGTERM_ACTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .is_some()
}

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

//! Thread-local session table and the `extern "C"` exports bound by `cuju-host-bridge` (`libcuju_host_bridge.a`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::slice;

use cuju_host_abi::{
    FnCujuHostClose, FnCujuHostLoadState, FnCujuHostLoadStateLen, FnCujuHostOpen,
    FnCujuHostPollLen, FnCujuHostPollRead, FnCujuHostPresent, FnCujuHostSaveState,
};
use cuju_platform::decode_host_app_config;

use crate::reload::reset_reload_on_open;
use crate::session::HostSession;
use crate::{CUJU_HOST_ERR, CUJU_HOST_RELOAD};

#[cfg(target_os = "android")]
fn log_host_error(message: &str) {
    use std::ffi::{CString, c_char, c_int};

    const ANDROID_LOG_ERROR: c_int = 6;

    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    let sanitized = if message.contains('\0') {
        message.replace('\0', " ")
    } else {
        message.to_owned()
    };
    if let Ok(c_message) = CString::new(sanitized) {
        // Safety: `c"cuju-host"` and `c_message` are valid NUL-terminated C strings.
        unsafe {
            __android_log_write(ANDROID_LOG_ERROR, c"cuju-host".as_ptr(), c_message.as_ptr());
        }
    }
}

#[cfg(not(target_os = "android"))]
fn log_host_error(message: &str) {
    eprintln!("{message}");
}

struct HostSessionEntry {
    session: HostSession,
    poisoned: bool,
}

struct HostSessionTable {
    next_id: u64,
    sessions: HashMap<u64, HostSessionEntry>,
}

impl HostSessionTable {
    fn new() -> Self {
        Self {
            next_id: 1,
            sessions: HashMap::new(),
        }
    }

    fn insert(&mut self, session: HostSession) -> u64 {
        let mut id = self.next_id;
        while id == 0 || id >= CUJU_HOST_RELOAD || self.sessions.contains_key(&id) {
            id = id.wrapping_add(1);
            if id == 0 {
                id = 1;
            }
        }
        self.next_id = id.wrapping_add(1);
        self.sessions.insert(
            id,
            HostSessionEntry {
                session,
                poisoned: false,
            },
        );
        id
    }
}

thread_local! {
    static SESSIONS: RefCell<HostSessionTable> = RefCell::new(HostSessionTable::new());
}

/// Executes `operation` against the session identified by `handle`.
///
/// If `operation` unwinds with a panic, `catch_unwind` intercepts it before crossing the
/// `extern "C"` boundary and permanently poisons `handle` so every subsequent non-`close` call
/// immediately returns [`CUJU_HOST_ERR`] rather than touching half-mutated Vulkan/window state.
fn with_session_guarded(
    handle: u64,
    operation_name: &'static str,
    operation: impl FnOnce(&mut HostSession) -> Result<u64, String>,
) -> u64 {
    if handle == 0 {
        return CUJU_HOST_ERR;
    }
    let precheck = SESSIONS.with(|table| {
        let Ok(session_table) = table.try_borrow() else {
            return Err(false);
        };
        match session_table.sessions.get(&handle) {
            Some(entry) if !entry.poisoned => Ok(()),
            Some(_) => Err(true),
            None => Err(false),
        }
    });
    match precheck {
        Ok(()) => {}
        Err(true) => {
            log_host_error(&format!(
                "cuju-host: {operation_name} rejected on poisoned session {handle}"
            ));
            return CUJU_HOST_ERR;
        }
        Err(false) => return CUJU_HOST_ERR,
    }

    match catch_unwind(AssertUnwindSafe(|| {
        SESSIONS.with(|table| {
            let mut session_table = table.borrow_mut();
            let Some(entry) = session_table.sessions.get_mut(&handle) else {
                return CUJU_HOST_ERR;
            };
            if entry.poisoned {
                return CUJU_HOST_ERR;
            }
            match operation(&mut entry.session) {
                Ok(value) => value,
                Err(error) => {
                    log_host_error(&format!("cuju-host: {operation_name} failed: {error}"));
                    CUJU_HOST_ERR
                }
            }
        })
    })) {
        Ok(result) => result,
        Err(_) => {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                SESSIONS.with(|table| {
                    if let Ok(mut session_table) = table.try_borrow_mut()
                        && let Some(entry) = session_table.sessions.get_mut(&handle)
                    {
                        entry.poisoned = true;
                    }
                });
                log_host_error(&format!(
                    "cuju-host: panic caught in {operation_name}; poisoning session {handle}"
                ));
            }));
            CUJU_HOST_ERR
        }
    }
}

#[cfg(test)]
pub(crate) fn simulate_session_panic_for_test(handle: u64) -> u64 {
    with_session_guarded(handle, "simulated_test_panic", |_session| {
        panic!("simulated session panic across FFI guard");
    })
}

pub(super) unsafe fn bytes_from_raw<'a>(pointer: *const u8, length: u64) -> Option<&'a [u8]> {
    if length == 0 {
        return Some(&[]);
    }
    if pointer.is_null() || length > isize::MAX as u64 {
        return None;
    }
    // Safety: caller guarantees `pointer` points to `length` readable bytes for this call,
    // and we verified `length <= isize::MAX` to uphold `slice::from_raw_parts` preconditions.
    Some(unsafe { slice::from_raw_parts(pointer, length as usize) })
}

pub(super) unsafe fn bytes_from_raw_mut<'a>(pointer: *mut u8, length: u64) -> Option<&'a mut [u8]> {
    if length == 0 {
        return Some(&mut []);
    }
    if pointer.is_null() || length > isize::MAX as u64 {
        return None;
    }
    // Safety: caller guarantees `pointer` points to `length` writable bytes for this call,
    // and we verified `length <= isize::MAX` to uphold `slice::from_raw_parts_mut` preconditions.
    Some(unsafe { slice::from_raw_parts_mut(pointer, length as usize) })
}

/// Opens a native or headless Cuju host session.
///
/// # Safety
/// If `config_length > 0`, `config_pointer` must be valid for reads of `config_length` bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuju_host_open(config_pointer: *const u8, config_length: u64) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        reset_reload_on_open();
        let Some(config_bytes) = (unsafe { bytes_from_raw(config_pointer, config_length) }) else {
            log_host_error("cuju-host: cuju_host_open received invalid config pointer/length");
            return 0;
        };
        let app_config = match decode_host_app_config(config_bytes) {
            Ok(config) => config,
            Err(error) => {
                log_host_error(&format!(
                    "cuju-host: failed to decode CujuAppConfig: {error}"
                ));
                return 0;
            }
        };
        match HostSession::open(&app_config) {
            Ok(session) => SESSIONS.with(|table| table.borrow_mut().insert(session)),
            Err(error) => {
                log_host_error(&format!("cuju-host: failed to open host session: {error}"));
                0
            }
        }
    }))
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn cuju_host_load_state_len(handle: u64) -> u64 {
    with_session_guarded(handle, "load_state_len", HostSession::load_state_len)
}

/// Copies the prepared hot-reload state snapshot into `output_pointer[..output_length]`.
///
/// # Safety
/// If `output_length > 0`, `output_pointer` must be valid for writes of `output_length` bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuju_host_load_state(
    handle: u64,
    output_pointer: *mut u8,
    output_length: u64,
) -> u64 {
    if handle == 0 {
        return CUJU_HOST_ERR;
    }
    let Some(output) = (unsafe { bytes_from_raw_mut(output_pointer, output_length) }) else {
        return CUJU_HOST_ERR;
    };
    with_session_guarded(handle, "load_state", |session| session.load_state(output))
}

/// Atomically persists a hot-reload state snapshot from `data_pointer[..data_length]`.
///
/// # Safety
/// If `data_length > 0`, `data_pointer` must be valid for reads of `data_length` bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuju_host_save_state(
    handle: u64,
    data_pointer: *const u8,
    data_length: u64,
) -> u64 {
    if handle == 0 {
        return CUJU_HOST_ERR;
    }
    let Some(data) = (unsafe { bytes_from_raw(data_pointer, data_length) }) else {
        return CUJU_HOST_ERR;
    };
    with_session_guarded(handle, "save_state", |session| {
        session.save_state(data).map(|()| 0)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cuju_host_poll_len(handle: u64) -> u64 {
    with_session_guarded(handle, "poll_len", HostSession::poll_len)
}

/// Copies the prepared poll payload into `output_pointer[..output_length]`.
///
/// # Safety
/// If `output_length > 0`, `output_pointer` must be valid for writes of `output_length` bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuju_host_poll_read(
    handle: u64,
    output_pointer: *mut u8,
    output_length: u64,
) -> u64 {
    if handle == 0 {
        return CUJU_HOST_ERR;
    }
    let Some(output) = (unsafe { bytes_from_raw_mut(output_pointer, output_length) }) else {
        return CUJU_HOST_ERR;
    };
    with_session_guarded(handle, "poll_read", |session| session.poll_read(output))
}

/// Presents an encoded frame payload from `frame_pointer[..frame_length]`.
///
/// # Safety
/// If `frame_length > 0`, `frame_pointer` must be valid for reads of `frame_length` bytes for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuju_host_present(
    handle: u64,
    frame_pointer: *const u8,
    frame_length: u64,
) -> u64 {
    if handle == 0 {
        return CUJU_HOST_ERR;
    }
    let Some(frame_bytes) = (unsafe { bytes_from_raw(frame_pointer, frame_length) }) else {
        return CUJU_HOST_ERR;
    };
    with_session_guarded(handle, "present", |session| {
        session.present(frame_bytes).map(|()| 0)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn cuju_host_close(handle: u64) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        if handle == 0 {
            return CUJU_HOST_ERR;
        }
        let removed = SESSIONS.with(|table| {
            let Ok(mut session_table) = table.try_borrow_mut() else {
                return None;
            };
            session_table.sessions.remove(&handle)
        });
        let Some(mut entry) = removed else {
            return CUJU_HOST_ERR;
        };
        if !entry.poisoned {
            entry.session.close();
        }
        drop(entry);
        0
    }))
    .unwrap_or(CUJU_HOST_ERR)
}

const _: FnCujuHostOpen = cuju_host_open;
const _: FnCujuHostLoadStateLen = cuju_host_load_state_len;
const _: FnCujuHostLoadState = cuju_host_load_state;
const _: FnCujuHostSaveState = cuju_host_save_state;
const _: FnCujuHostPollLen = cuju_host_poll_len;
const _: FnCujuHostPollRead = cuju_host_poll_read;
const _: FnCujuHostPresent = cuju_host_present;
const _: FnCujuHostClose = cuju_host_close;

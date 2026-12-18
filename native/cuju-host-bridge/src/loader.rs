//! Five-platform lazy dynamic loader and executable-relative path construction for
//! `cuju-host-bridge`.

use core::cell::UnsafeCell;
use core::ptr;

use cuju_host_abi::{
    CUJU_HOST_LIB_ENV_CSTR, CUJU_HOST_LIB_NAME, CUJU_HOST_LIB_NAME_CSTR, SYM_CUJU_HOST_CLOSE,
    SYM_CUJU_HOST_LOAD_STATE, SYM_CUJU_HOST_LOAD_STATE_LEN, SYM_CUJU_HOST_OPEN,
    SYM_CUJU_HOST_POLL_LEN, SYM_CUJU_HOST_POLL_READ, SYM_CUJU_HOST_PRESENT,
    SYM_CUJU_HOST_SAVE_STATE,
};

pub(crate) type FnOpen = unsafe extern "C" fn(*const u8, u64) -> u64;
pub(crate) type FnU64 = unsafe extern "C" fn(u64) -> u64;
pub(crate) type FnRead = unsafe extern "C" fn(u64, *mut u8, u64) -> u64;
pub(crate) type FnWrite = unsafe extern "C" fn(u64, *const u8, u64) -> u64;

pub(crate) struct BridgeTable {
    pub(crate) open: Option<FnOpen>,
    pub(crate) load_state_len: Option<FnU64>,
    pub(crate) load_state: Option<FnRead>,
    pub(crate) save_state: Option<FnWrite>,
    pub(crate) poll_len: Option<FnU64>,
    pub(crate) poll_read: Option<FnRead>,
    pub(crate) present: Option<FnWrite>,
    pub(crate) close: Option<FnU64>,
}

impl BridgeTable {
    const fn empty() -> Self {
        Self {
            open: None,
            load_state_len: None,
            load_state: None,
            save_state: None,
            poll_len: None,
            poll_read: None,
            present: None,
            close: None,
        }
    }
}

struct SyncCell<T>(UnsafeCell<T>);

// Safety: `INIT_ONCE` is synchronized internally by `pthread_once` (Unix) or
// `InitOnceExecuteOnce` (Windows), and `BRIDGE_TABLE` is written strictly inside the one-time
// initialization callback before any caller reads it.
unsafe impl<T> Sync for SyncCell<T> {}

impl<T> SyncCell<T> {
    const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    fn get(&self) -> *mut T {
        self.0.get()
    }
}

static BRIDGE_TABLE: SyncCell<BridgeTable> = SyncCell::new(BridgeTable::empty());

/// Joins the parent directory of `executable_path`, an optional `relative_directory` suffix
/// (for example `b"../Frameworks/"` on macOS or `b"Frameworks/"` on iOS), `library_name`, and a
/// trailing NUL byte into `output`, returning the byte count excluding the trailing NUL.
pub(crate) fn build_relative_path(
    executable_path: &[u8],
    relative_directory: &[u8],
    library_name: &[u8],
    allow_backslash_separator: bool,
    output: &mut [u8],
) -> Option<usize> {
    let mut separator_index: Option<usize> = None;
    let mut index = executable_path.len();
    while index > 0 {
        index -= 1;
        if let Some(&byte) = executable_path.get(index)
            && (byte == b'/' || (allow_backslash_separator && byte == b'\\'))
        {
            separator_index = Some(index);
            break;
        }
    }
    let directory_with_separator_length = separator_index?.checked_add(1)?;
    let prefix_length = directory_with_separator_length.checked_add(relative_directory.len())?;
    let total_length = prefix_length.checked_add(library_name.len())?;
    let required_capacity = total_length.checked_add(1)?;
    if required_capacity > output.len() {
        return None;
    }

    // Safety: verified `directory_with_separator_length <= executable_path.len()` and
    // `total_length + 1 <= output.len()`.
    unsafe {
        ptr::copy_nonoverlapping(
            executable_path.as_ptr(),
            output.as_mut_ptr(),
            directory_with_separator_length,
        );
        if !relative_directory.is_empty() {
            ptr::copy_nonoverlapping(
                relative_directory.as_ptr(),
                output.as_mut_ptr().add(directory_with_separator_length),
                relative_directory.len(),
            );
        }
        ptr::copy_nonoverlapping(
            library_name.as_ptr(),
            output.as_mut_ptr().add(prefix_length),
            library_name.len(),
        );
        *output.as_mut_ptr().add(total_length) = 0;
    }
    Some(total_length)
}

/// Builds `<executable_directory>/<library_name>\0` using Unix `/` path separators.
#[allow(dead_code)]
pub(crate) fn build_sibling_path(
    executable_path: &[u8],
    library_name: &[u8],
    output: &mut [u8],
) -> Option<usize> {
    build_relative_path(executable_path, b"", library_name, false, output)
}

/// Builds `<executable_directory>\<library_name>\0` (also accepting `/` separators) for Windows.
#[allow(dead_code)]
pub(crate) fn build_windows_sibling_path(
    executable_path: &[u8],
    library_name: &[u8],
    output: &mut [u8],
) -> Option<usize> {
    build_relative_path(executable_path, b"", library_name, true, output)
}

/// Builds `<executable_directory>/../Frameworks/<library_name>\0` for macOS `.app` bundles.
#[allow(dead_code)]
pub(crate) fn build_macos_frameworks_path(
    executable_path: &[u8],
    library_name: &[u8],
    output: &mut [u8],
) -> Option<usize> {
    build_relative_path(
        executable_path,
        b"../Frameworks/",
        library_name,
        false,
        output,
    )
}

/// Builds `<executable_directory>/Frameworks/<library_name>\0` for iOS `.app` bundles.
#[allow(dead_code)]
pub(crate) fn build_ios_frameworks_path(
    executable_path: &[u8],
    library_name: &[u8],
    output: &mut [u8],
) -> Option<usize> {
    build_relative_path(executable_path, b"Frameworks/", library_name, false, output)
}

/// Formats an unsigned 32-bit integer in base 10 without relying on `core::fmt`.
#[allow(dead_code)]
pub(crate) fn format_u32_decimal(mut value: u32, output: &mut [u8; 10]) -> &[u8] {
    if value == 0 {
        output[9] = b'0';
        return &output[9..];
    }
    let mut position = output.len();
    while value > 0 && position > 0 {
        position -= 1;
        output[position] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    &output[position..]
}

#[cfg(unix)]
mod unix_loader {
    use core::ffi::{CStr, c_char, c_void};
    use core::ptr;

    use super::{
        BRIDGE_TABLE, BridgeTable, CUJU_HOST_LIB_ENV_CSTR, CUJU_HOST_LIB_NAME,
        CUJU_HOST_LIB_NAME_CSTR, FnOpen, FnRead, FnU64, FnWrite, SYM_CUJU_HOST_CLOSE,
        SYM_CUJU_HOST_LOAD_STATE, SYM_CUJU_HOST_LOAD_STATE_LEN, SYM_CUJU_HOST_OPEN,
        SYM_CUJU_HOST_POLL_LEN, SYM_CUJU_HOST_POLL_READ, SYM_CUJU_HOST_PRESENT,
        SYM_CUJU_HOST_SAVE_STATE, SyncCell, build_sibling_path,
    };
    use crate::sys::{
        PATH_BUFFER_CAPACITY, PTHREAD_ONCE_INIT, PthreadOnce, RTLD_LOCAL, RTLD_NOW,
        STDERR_FILE_DESCRIPTOR, c_string_length, dlerror, dlopen, dlsym, getenv, pthread_once,
        write,
    };

    static INIT_ONCE: SyncCell<PthreadOnce> = SyncCell::new(PTHREAD_ONCE_INIT);

    fn write_stderr_bytes(bytes: &[u8]) {
        let mut written = 0usize;
        while written < bytes.len() {
            // Safety: `written < bytes.len()`, so `bytes.as_ptr().add(written)` points to
            // `bytes.len() - written` valid readable bytes.
            let result = unsafe {
                write(
                    STDERR_FILE_DESCRIPTOR,
                    bytes.as_ptr().add(written).cast::<c_void>(),
                    bytes.len() - written,
                )
            };
            if result <= 0 {
                break;
            }
            written += result as usize;
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn read_executable_path(buffer: &mut [u8]) -> Option<usize> {
        let read_length = unsafe {
            crate::sys::readlink(
                c"/proc/self/exe".as_ptr(),
                buffer.as_mut_ptr().cast::<c_char>(),
                buffer.len().saturating_sub(1),
            )
        };
        if read_length <= 0 || (read_length as usize) >= buffer.len().saturating_sub(1) {
            None
        } else {
            Some(read_length as usize)
        }
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn read_executable_path(buffer: &mut [u8]) -> Option<usize> {
        let mut capacity = u32::try_from(buffer.len()).ok()?;
        let status = unsafe {
            crate::sys::_NSGetExecutablePath(
                buffer.as_mut_ptr().cast::<c_char>(),
                &raw mut capacity,
            )
        };
        if status != 0 {
            return None;
        }
        let length = unsafe { c_string_length(buffer.as_ptr().cast::<c_char>()) };
        if length == 0 || length >= buffer.len() {
            None
        } else {
            Some(length)
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn try_open_executable_relative_library(flags: core::ffi::c_int) -> *mut c_void {
        let mut executable_buffer = [0u8; PATH_BUFFER_CAPACITY];
        let Some(executable_length) = read_executable_path(&mut executable_buffer) else {
            return ptr::null_mut();
        };
        let executable_slice = &executable_buffer[..executable_length];
        let mut candidate_buffer = [0u8; PATH_BUFFER_CAPACITY];
        if build_sibling_path(
            executable_slice,
            CUJU_HOST_LIB_NAME.as_bytes(),
            &mut candidate_buffer,
        )
        .is_none()
        {
            return ptr::null_mut();
        }
        unsafe { dlopen(candidate_buffer.as_ptr().cast::<c_char>(), flags) }
    }

    #[cfg(target_os = "macos")]
    fn try_open_executable_relative_library(flags: core::ffi::c_int) -> *mut c_void {
        let mut executable_buffer = [0u8; PATH_BUFFER_CAPACITY];
        let Some(executable_length) = read_executable_path(&mut executable_buffer) else {
            return ptr::null_mut();
        };
        let executable_slice = &executable_buffer[..executable_length];
        let mut candidate_buffer = [0u8; PATH_BUFFER_CAPACITY];
        if super::build_macos_frameworks_path(
            executable_slice,
            CUJU_HOST_LIB_NAME.as_bytes(),
            &mut candidate_buffer,
        )
        .is_some()
        {
            let handle = unsafe { dlopen(candidate_buffer.as_ptr().cast::<c_char>(), flags) };
            if !handle.is_null() {
                return handle;
            }
        }
        if build_sibling_path(
            executable_slice,
            CUJU_HOST_LIB_NAME.as_bytes(),
            &mut candidate_buffer,
        )
        .is_some()
        {
            return unsafe { dlopen(candidate_buffer.as_ptr().cast::<c_char>(), flags) };
        }
        ptr::null_mut()
    }

    #[cfg(target_os = "ios")]
    fn try_open_executable_relative_library(flags: core::ffi::c_int) -> *mut c_void {
        let mut executable_buffer = [0u8; PATH_BUFFER_CAPACITY];
        let Some(executable_length) = read_executable_path(&mut executable_buffer) else {
            return ptr::null_mut();
        };
        let executable_slice = &executable_buffer[..executable_length];
        let mut candidate_buffer = [0u8; PATH_BUFFER_CAPACITY];
        if super::build_ios_frameworks_path(
            executable_slice,
            CUJU_HOST_LIB_NAME.as_bytes(),
            &mut candidate_buffer,
        )
        .is_some()
        {
            let handle = unsafe { dlopen(candidate_buffer.as_ptr().cast::<c_char>(), flags) };
            if !handle.is_null() {
                return handle;
            }
        }
        if build_sibling_path(
            executable_slice,
            CUJU_HOST_LIB_NAME.as_bytes(),
            &mut candidate_buffer,
        )
        .is_some()
        {
            return unsafe { dlopen(candidate_buffer.as_ptr().cast::<c_char>(), flags) };
        }
        ptr::null_mut()
    }

    unsafe fn lookup_symbol<T: Copy>(library_handle: *mut c_void, symbol: &CStr) -> Option<T> {
        const {
            assert!(core::mem::size_of::<T>() == core::mem::size_of::<*mut c_void>());
        }
        let address = unsafe { dlsym(library_handle, symbol.as_ptr()) };
        if address.is_null() {
            None
        } else {
            // Safety: `T` is a C function pointer with identical size/layout to `*mut c_void`
            // and `address` is non-null.
            Some(unsafe { core::mem::transmute_copy::<*mut c_void, T>(&address) })
        }
    }

    unsafe extern "C" fn cuju_host_bridge_init() {
        let flags = RTLD_NOW | RTLD_LOCAL;
        let mut library_handle = ptr::null_mut();

        let environment_path = unsafe { getenv(CUJU_HOST_LIB_ENV_CSTR.as_ptr()) };
        if !environment_path.is_null() && unsafe { *environment_path } != 0 {
            library_handle = unsafe { dlopen(environment_path, flags) };
        }
        if library_handle.is_null() {
            library_handle = try_open_executable_relative_library(flags);
        }
        if library_handle.is_null() {
            library_handle = unsafe { dlopen(CUJU_HOST_LIB_NAME_CSTR.as_ptr(), flags) };
        }
        if library_handle.is_null() {
            let error_pointer = unsafe { dlerror() };
            write_stderr_bytes(b"cuju-host bridge: failed to load ");
            write_stderr_bytes(CUJU_HOST_LIB_NAME.as_bytes());
            write_stderr_bytes(b": ");
            if !error_pointer.is_null() {
                let error_length = unsafe { c_string_length(error_pointer) };
                let error_bytes = unsafe {
                    core::slice::from_raw_parts(error_pointer.cast::<u8>(), error_length)
                };
                write_stderr_bytes(error_bytes);
            } else {
                write_stderr_bytes(b"unknown error");
            }
            write_stderr_bytes(b"\n");
            return;
        }

        // Safety: `pthread_once` guarantees exclusive single-threaded execution of this routine
        // before any caller reads `BRIDGE_TABLE`.
        unsafe {
            *BRIDGE_TABLE.get() = BridgeTable {
                open: lookup_symbol::<FnOpen>(library_handle, SYM_CUJU_HOST_OPEN),
                load_state_len: lookup_symbol::<FnU64>(
                    library_handle,
                    SYM_CUJU_HOST_LOAD_STATE_LEN,
                ),
                load_state: lookup_symbol::<FnRead>(library_handle, SYM_CUJU_HOST_LOAD_STATE),
                save_state: lookup_symbol::<FnWrite>(library_handle, SYM_CUJU_HOST_SAVE_STATE),
                poll_len: lookup_symbol::<FnU64>(library_handle, SYM_CUJU_HOST_POLL_LEN),
                poll_read: lookup_symbol::<FnRead>(library_handle, SYM_CUJU_HOST_POLL_READ),
                present: lookup_symbol::<FnWrite>(library_handle, SYM_CUJU_HOST_PRESENT),
                close: lookup_symbol::<FnU64>(library_handle, SYM_CUJU_HOST_CLOSE),
            };
        }
    }

    #[inline]
    pub(crate) fn bridge_table() -> &'static BridgeTable {
        unsafe {
            pthread_once(INIT_ONCE.get(), cuju_host_bridge_init);
            &*BRIDGE_TABLE.get()
        }
    }
}

#[cfg(windows)]
mod windows_loader {
    use core::ffi::{CStr, c_char, c_void};
    use core::ptr;

    use super::{
        BRIDGE_TABLE, BridgeTable, CUJU_HOST_LIB_ENV_CSTR, CUJU_HOST_LIB_NAME,
        CUJU_HOST_LIB_NAME_CSTR, FnOpen, FnRead, FnU64, FnWrite, SYM_CUJU_HOST_CLOSE,
        SYM_CUJU_HOST_LOAD_STATE, SYM_CUJU_HOST_LOAD_STATE_LEN, SYM_CUJU_HOST_OPEN,
        SYM_CUJU_HOST_POLL_LEN, SYM_CUJU_HOST_POLL_READ, SYM_CUJU_HOST_PRESENT,
        SYM_CUJU_HOST_SAVE_STATE, SyncCell, build_windows_sibling_path, format_u32_decimal,
    };
    use crate::sys::{
        GetEnvironmentVariableA, GetLastError, GetModuleFileNameA, GetProcAddress, GetStdHandle,
        INIT_ONCE_STATIC_INIT, INVALID_HANDLE_VALUE, InitOnce, InitOnceExecuteOnce, LoadLibraryA,
        ModuleHandle, PATH_BUFFER_CAPACITY, STD_ERROR_HANDLE, WriteFile,
    };

    static INIT_ONCE: SyncCell<InitOnce> = SyncCell::new(INIT_ONCE_STATIC_INIT);

    fn write_stderr_bytes(bytes: &[u8]) {
        let stderr_handle = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
        if stderr_handle.is_null() || stderr_handle == INVALID_HANDLE_VALUE {
            return;
        }
        let mut written_total = 0usize;
        while written_total < bytes.len() {
            let remaining = bytes.len() - written_total;
            let chunk_length = remaining.min(u32::MAX as usize) as u32;
            let mut bytes_written = 0u32;
            let succeeded = unsafe {
                WriteFile(
                    stderr_handle,
                    bytes.as_ptr().add(written_total).cast::<c_void>(),
                    chunk_length,
                    &raw mut bytes_written,
                    ptr::null_mut(),
                )
            };
            if succeeded == 0 || bytes_written == 0 {
                break;
            }
            written_total += bytes_written as usize;
        }
    }

    fn try_load_from_environment() -> ModuleHandle {
        let mut environment_buffer = [0u8; PATH_BUFFER_CAPACITY];
        let written_length = unsafe {
            GetEnvironmentVariableA(
                CUJU_HOST_LIB_ENV_CSTR.as_ptr(),
                environment_buffer.as_mut_ptr().cast::<c_char>(),
                PATH_BUFFER_CAPACITY as u32,
            )
        } as usize;
        if written_length == 0 || written_length >= PATH_BUFFER_CAPACITY {
            return ptr::null_mut();
        }
        unsafe { LoadLibraryA(environment_buffer.as_ptr().cast::<c_char>()) }
    }

    fn try_load_executable_sibling() -> ModuleHandle {
        let mut executable_buffer = [0u8; PATH_BUFFER_CAPACITY];
        let executable_length = unsafe {
            GetModuleFileNameA(
                ptr::null_mut(),
                executable_buffer.as_mut_ptr().cast::<c_char>(),
                PATH_BUFFER_CAPACITY as u32,
            )
        } as usize;
        if executable_length == 0 || executable_length >= PATH_BUFFER_CAPACITY {
            return ptr::null_mut();
        }
        let mut sibling_buffer = [0u8; PATH_BUFFER_CAPACITY];
        if build_windows_sibling_path(
            &executable_buffer[..executable_length],
            CUJU_HOST_LIB_NAME.as_bytes(),
            &mut sibling_buffer,
        )
        .is_none()
        {
            return ptr::null_mut();
        }
        unsafe { LoadLibraryA(sibling_buffer.as_ptr().cast::<c_char>()) }
    }

    unsafe fn lookup_symbol<T: Copy>(library_handle: ModuleHandle, symbol: &CStr) -> Option<T> {
        const {
            assert!(core::mem::size_of::<T>() == core::mem::size_of::<*const c_void>());
        }
        let address = unsafe { GetProcAddress(library_handle, symbol.as_ptr()) };
        if address.is_null() {
            None
        } else {
            // Safety: `T` is a C function pointer with identical size/layout to `*const c_void`
            // and `address` is non-null.
            Some(unsafe { core::mem::transmute_copy::<*const c_void, T>(&address) })
        }
    }

    unsafe extern "system" fn cuju_host_bridge_init_once(
        _init_once: *mut InitOnce,
        _parameter: *mut c_void,
        _context: *mut *mut c_void,
    ) -> i32 {
        let mut library_handle = try_load_from_environment();
        if library_handle.is_null() {
            library_handle = try_load_executable_sibling();
        }
        if library_handle.is_null() {
            library_handle = unsafe { LoadLibraryA(CUJU_HOST_LIB_NAME_CSTR.as_ptr()) };
        }
        if library_handle.is_null() {
            let error_code = unsafe { GetLastError() };
            let mut decimal_buffer = [0u8; 10];
            let decimal_bytes = format_u32_decimal(error_code, &mut decimal_buffer);
            write_stderr_bytes(b"cuju-host bridge: failed to load ");
            write_stderr_bytes(CUJU_HOST_LIB_NAME.as_bytes());
            write_stderr_bytes(b": Win32 error ");
            write_stderr_bytes(decimal_bytes);
            write_stderr_bytes(b"\n");
            return 1;
        }

        // Safety: `InitOnceExecuteOnce` guarantees exclusive single-threaded execution of this
        // callback before any caller reads `BRIDGE_TABLE`.
        unsafe {
            *BRIDGE_TABLE.get() = BridgeTable {
                open: lookup_symbol::<FnOpen>(library_handle, SYM_CUJU_HOST_OPEN),
                load_state_len: lookup_symbol::<FnU64>(
                    library_handle,
                    SYM_CUJU_HOST_LOAD_STATE_LEN,
                ),
                load_state: lookup_symbol::<FnRead>(library_handle, SYM_CUJU_HOST_LOAD_STATE),
                save_state: lookup_symbol::<FnWrite>(library_handle, SYM_CUJU_HOST_SAVE_STATE),
                poll_len: lookup_symbol::<FnU64>(library_handle, SYM_CUJU_HOST_POLL_LEN),
                poll_read: lookup_symbol::<FnRead>(library_handle, SYM_CUJU_HOST_POLL_READ),
                present: lookup_symbol::<FnWrite>(library_handle, SYM_CUJU_HOST_PRESENT),
                close: lookup_symbol::<FnU64>(library_handle, SYM_CUJU_HOST_CLOSE),
            };
        }
        1
    }

    #[inline]
    pub(crate) fn bridge_table() -> &'static BridgeTable {
        unsafe {
            let _ = InitOnceExecuteOnce(
                INIT_ONCE.get(),
                cuju_host_bridge_init_once,
                ptr::null_mut(),
                ptr::null_mut(),
            );
            &*BRIDGE_TABLE.get()
        }
    }
}

#[cfg(unix)]
pub(crate) use unix_loader::bridge_table;
#[cfg(windows)]
pub(crate) use windows_loader::bridge_table;

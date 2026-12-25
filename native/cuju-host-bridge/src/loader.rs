//! Five-platform lazy dynamic loader and executable-relative path construction for
//! `cuju-host-bridge`.

use core::cell::UnsafeCell;
use core::ptr;

use cuju_host_abi::{
    CUJU_HOST_LIB_ENV, CUJU_HOST_LIB_ENV_CSTR, CUJU_HOST_LIB_NAME, CUJU_HOST_LIB_NAME_CSTR,
    FnCujuHostClose, FnCujuHostLoadState, FnCujuHostLoadStateLen, FnCujuHostOpen,
    FnCujuHostPollLen, FnCujuHostPollRead, FnCujuHostPresent, FnCujuHostSaveState,
    SYM_CUJU_HOST_CLOSE, SYM_CUJU_HOST_LOAD_STATE, SYM_CUJU_HOST_LOAD_STATE_LEN,
    SYM_CUJU_HOST_OPEN, SYM_CUJU_HOST_POLL_LEN, SYM_CUJU_HOST_POLL_READ, SYM_CUJU_HOST_PRESENT,
    SYM_CUJU_HOST_SAVE_STATE,
};

pub(crate) struct ResolvedHostApi {
    pub(crate) open: FnCujuHostOpen,
    pub(crate) load_state_len: FnCujuHostLoadStateLen,
    pub(crate) load_state: FnCujuHostLoadState,
    pub(crate) save_state: FnCujuHostSaveState,
    pub(crate) poll_len: FnCujuHostPollLen,
    pub(crate) poll_read: FnCujuHostPollRead,
    pub(crate) present: FnCujuHostPresent,
    pub(crate) close: FnCujuHostClose,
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

static BRIDGE_TABLE: SyncCell<Option<ResolvedHostApi>> = SyncCell::new(None);

/// Returns `true` when `bytes` contains at least one non-ASCII-whitespace byte.
pub(crate) fn has_non_whitespace_bytes(bytes: &[u8]) -> bool {
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_whitespace() {
            return true;
        }
        index += 1;
    }
    false
}

/// Trims leading and trailing ASCII whitespace from a UTF-16 slice (`[u16]`).
#[allow(dead_code)]
pub(crate) fn trim_ascii_whitespace_wide(units: &[u16]) -> &[u16] {
    let mut start = 0usize;
    while start < units.len() && is_ascii_whitespace_u16(units[start]) {
        start += 1;
    }
    let mut end = units.len();
    while end > start && is_ascii_whitespace_u16(units[end - 1]) {
        end -= 1;
    }
    &units[start..end]
}

#[inline]
const fn is_ascii_whitespace_u16(unit: u16) -> bool {
    matches!(unit, 0x09 | 0x0A | 0x0B | 0x0C | 0x0D | 0x20)
}

/// Encodes an ASCII `&str` into a NUL-terminated UTF-16 buffer, returning the code-unit count
/// excluding the trailing NUL.
#[allow(dead_code)]
pub(crate) fn encode_ascii_to_wide_nul(ascii: &[u8], output: &mut [u16]) -> Option<usize> {
    let required = ascii.len().checked_add(1)?;
    if required > output.len() {
        return None;
    }
    let mut index = 0usize;
    while index < ascii.len() {
        output[index] = u16::from(ascii[index]);
        index += 1;
    }
    output[ascii.len()] = 0;
    Some(ascii.len())
}

/// Builds `<executable_directory>\<library_name>\0` in UTF-16 (`[u16]`) for Win32 `LoadLibraryExW`,
/// accepting both `\` and `/` path separators.
#[allow(dead_code)]
pub(crate) fn build_windows_sibling_path_wide(
    executable_path: &[u16],
    library_name_ascii: &[u8],
    output: &mut [u16],
) -> Option<usize> {
    let mut separator_index: Option<usize> = None;
    let mut index = executable_path.len();
    while index > 0 {
        index -= 1;
        let unit = executable_path[index];
        if unit == u16::from(b'/') || unit == u16::from(b'\\') {
            separator_index = Some(index);
            break;
        }
    }
    let directory_with_separator_length = separator_index?.checked_add(1)?;
    let total_length = directory_with_separator_length.checked_add(library_name_ascii.len())?;
    let required_capacity = total_length.checked_add(1)?;
    if required_capacity > output.len() {
        return None;
    }
    unsafe {
        ptr::copy_nonoverlapping(
            executable_path.as_ptr(),
            output.as_mut_ptr(),
            directory_with_separator_length,
        );
    }
    let mut name_index = 0usize;
    while name_index < library_name_ascii.len() {
        output[directory_with_separator_length + name_index] =
            u16::from(library_name_ascii[name_index]);
        name_index += 1;
    }
    output[total_length] = 0;
    Some(total_length)
}

/// Returns `true` when `wide_path` is an absolute Win32 path (`C:\...`, `C:/...`, `\\...`, `/...`)
/// suitable for `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR`.
#[allow(dead_code)]
pub(crate) fn is_windows_absolute_wide_path(wide_path: &[u16]) -> bool {
    if wide_path.is_empty() {
        return false;
    }
    let first = wide_path[0];
    if first == u16::from(b'\\') || first == u16::from(b'/') {
        return true;
    }
    if wide_path.len() >= 3 {
        let is_ascii_drive =
            (first >= u16::from(b'A') && first <= u16::from(b'Z'))
                || (first >= u16::from(b'a') && first <= u16::from(b'z'));
        let has_colon = wide_path[1] == u16::from(b':');
        let has_sep =
            wide_path[2] == u16::from(b'\\') || wide_path[2] == u16::from(b'/');
        return is_ascii_drive && has_colon && has_sep;
    }
    false
}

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
        BRIDGE_TABLE, CUJU_HOST_LIB_ENV, CUJU_HOST_LIB_ENV_CSTR, CUJU_HOST_LIB_NAME,
        CUJU_HOST_LIB_NAME_CSTR, FnCujuHostClose, FnCujuHostLoadState, FnCujuHostLoadStateLen,
        FnCujuHostOpen, FnCujuHostPollLen, FnCujuHostPollRead, FnCujuHostPresent,
        FnCujuHostSaveState, ResolvedHostApi, SYM_CUJU_HOST_CLOSE, SYM_CUJU_HOST_LOAD_STATE,
        SYM_CUJU_HOST_LOAD_STATE_LEN, SYM_CUJU_HOST_OPEN, SYM_CUJU_HOST_POLL_LEN,
        SYM_CUJU_HOST_POLL_READ, SYM_CUJU_HOST_PRESENT, SYM_CUJU_HOST_SAVE_STATE, SyncCell,
        build_sibling_path, has_non_whitespace_bytes,
    };
    use crate::sys::{
        PATH_BUFFER_CAPACITY, PTHREAD_ONCE_INIT, PthreadOnce, RTLD_LOCAL, RTLD_NOW,
        STDERR_FILE_DESCRIPTOR, c_string_length, dlclose, dlerror, dlopen, dlsym, getenv,
        pthread_once, write,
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

    unsafe fn resolve_required_symbol<T: Copy>(
        library_handle: *mut c_void,
        symbol: &'static CStr,
        missing_symbol_out: &mut Option<&'static CStr>,
    ) -> Option<T> {
        if missing_symbol_out.is_some() {
            return None;
        }
        let resolved = unsafe { lookup_symbol::<T>(library_handle, symbol) };
        if resolved.is_none() {
            *missing_symbol_out = Some(symbol);
        }
        resolved
    }

    unsafe fn resolve_all_symbols(library_handle: *mut c_void) -> Result<ResolvedHostApi, &'static CStr> {
        let mut missing_symbol: Option<&'static CStr> = None;
        let open = unsafe {
            resolve_required_symbol::<FnCujuHostOpen>(
                library_handle,
                SYM_CUJU_HOST_OPEN,
                &mut missing_symbol,
            )
        };
        let load_state_len = unsafe {
            resolve_required_symbol::<FnCujuHostLoadStateLen>(
                library_handle,
                SYM_CUJU_HOST_LOAD_STATE_LEN,
                &mut missing_symbol,
            )
        };
        let load_state = unsafe {
            resolve_required_symbol::<FnCujuHostLoadState>(
                library_handle,
                SYM_CUJU_HOST_LOAD_STATE,
                &mut missing_symbol,
            )
        };
        let save_state = unsafe {
            resolve_required_symbol::<FnCujuHostSaveState>(
                library_handle,
                SYM_CUJU_HOST_SAVE_STATE,
                &mut missing_symbol,
            )
        };
        let poll_len = unsafe {
            resolve_required_symbol::<FnCujuHostPollLen>(
                library_handle,
                SYM_CUJU_HOST_POLL_LEN,
                &mut missing_symbol,
            )
        };
        let poll_read = unsafe {
            resolve_required_symbol::<FnCujuHostPollRead>(
                library_handle,
                SYM_CUJU_HOST_POLL_READ,
                &mut missing_symbol,
            )
        };
        let present = unsafe {
            resolve_required_symbol::<FnCujuHostPresent>(
                library_handle,
                SYM_CUJU_HOST_PRESENT,
                &mut missing_symbol,
            )
        };
        let close = unsafe {
            resolve_required_symbol::<FnCujuHostClose>(
                library_handle,
                SYM_CUJU_HOST_CLOSE,
                &mut missing_symbol,
            )
        };
        match (
            open,
            load_state_len,
            load_state,
            save_state,
            poll_len,
            poll_read,
            present,
            close,
        ) {
            (
                Some(open),
                Some(load_state_len),
                Some(load_state),
                Some(save_state),
                Some(poll_len),
                Some(poll_read),
                Some(present),
                Some(close),
            ) => Ok(ResolvedHostApi {
                open,
                load_state_len,
                load_state,
                save_state,
                poll_len,
                poll_read,
                present,
                close,
            }),
            _ => Err(missing_symbol.unwrap_or(SYM_CUJU_HOST_OPEN)),
        }
    }

    unsafe extern "C" fn cuju_host_bridge_init() {
        let flags = RTLD_NOW | RTLD_LOCAL;
        let mut library_handle = ptr::null_mut();
        let mut explicit_env_configured = false;

        let environment_path = unsafe { getenv(CUJU_HOST_LIB_ENV_CSTR.as_ptr()) };
        if !environment_path.is_null() {
            let env_length = unsafe { c_string_length(environment_path) };
            let env_bytes =
                unsafe { core::slice::from_raw_parts(environment_path.cast::<u8>(), env_length) };
            if has_non_whitespace_bytes(env_bytes) {
                explicit_env_configured = true;
                library_handle = unsafe { dlopen(environment_path, flags) };
            }
        }
        if !explicit_env_configured {
            if library_handle.is_null() {
                library_handle = try_open_executable_relative_library(flags);
            }
            if library_handle.is_null() {
                library_handle = unsafe { dlopen(CUJU_HOST_LIB_NAME_CSTR.as_ptr(), flags) };
            }
        }
        if library_handle.is_null() {
            let error_pointer = unsafe { dlerror() };
            write_stderr_bytes(b"cuju-host bridge: failed to load ");
            write_stderr_bytes(CUJU_HOST_LIB_NAME.as_bytes());
            if explicit_env_configured {
                write_stderr_bytes(b" (from ");
                write_stderr_bytes(CUJU_HOST_LIB_ENV.as_bytes());
                write_stderr_bytes(b")");
            }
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

        match unsafe { resolve_all_symbols(library_handle) } {
            Ok(resolved_api) => {
                // Safety: `pthread_once` guarantees exclusive single-threaded execution of this
                // routine before any caller reads `BRIDGE_TABLE`.
                unsafe {
                    *BRIDGE_TABLE.get() = Some(resolved_api);
                }
            }
            Err(missing_symbol) => {
                write_stderr_bytes(b"cuju-host bridge: missing required symbol `");
                write_stderr_bytes(missing_symbol.to_bytes());
                write_stderr_bytes(b"` in ");
                write_stderr_bytes(CUJU_HOST_LIB_NAME.as_bytes());
                write_stderr_bytes(b"\n");
                unsafe {
                    let _ = dlclose(library_handle);
                }
            }
        }
    }

    #[inline]
    pub(crate) fn bridge_table() -> Option<&'static ResolvedHostApi> {
        unsafe {
            pthread_once(INIT_ONCE.get(), cuju_host_bridge_init);
            (*BRIDGE_TABLE.get()).as_ref()
        }
    }
}

#[cfg(windows)]
mod windows_loader {
    use core::ffi::{CStr, c_void};
    use core::ptr;

    use super::{
        BRIDGE_TABLE, CUJU_HOST_LIB_ENV, CUJU_HOST_LIB_NAME, FnCujuHostClose, FnCujuHostLoadState,
        FnCujuHostLoadStateLen, FnCujuHostOpen, FnCujuHostPollLen, FnCujuHostPollRead,
        FnCujuHostPresent, FnCujuHostSaveState, ResolvedHostApi, SYM_CUJU_HOST_CLOSE,
        SYM_CUJU_HOST_LOAD_STATE, SYM_CUJU_HOST_LOAD_STATE_LEN, SYM_CUJU_HOST_OPEN,
        SYM_CUJU_HOST_POLL_LEN, SYM_CUJU_HOST_POLL_READ, SYM_CUJU_HOST_PRESENT,
        SYM_CUJU_HOST_SAVE_STATE, SyncCell, build_windows_sibling_path_wide,
        encode_ascii_to_wide_nul, format_u32_decimal, is_windows_absolute_wide_path,
        trim_ascii_whitespace_wide,
    };
    use crate::sys::{
        FreeLibrary, GetEnvironmentVariableW, GetLastError, GetModuleFileNameW, GetProcAddress,
        GetStdHandle, INIT_ONCE_STATIC_INIT, INVALID_HANDLE_VALUE, InitOnce, InitOnceExecuteOnce,
        LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW,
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

    /// Checks `CUJU_HOST_LIB` via `GetEnvironmentVariableW`.
    /// Returns `(true, handle)` when `CUJU_HOST_LIB` is set and non-whitespace, or `(false, null)`
    /// when unset or blank so empty overrides never fall into unsafe `LoadLibrary` behavior.
    fn try_load_from_environment() -> (bool, ModuleHandle) {
        let mut env_name_wide = [0u16; 32];
        if encode_ascii_to_wide_nul(CUJU_HOST_LIB_ENV.as_bytes(), &mut env_name_wide).is_none() {
            return (false, ptr::null_mut());
        }
        let mut environment_buffer = [0u16; PATH_BUFFER_CAPACITY];
        let written_length = unsafe {
            GetEnvironmentVariableW(
                env_name_wide.as_ptr(),
                environment_buffer.as_mut_ptr(),
                PATH_BUFFER_CAPACITY as u32,
            )
        } as usize;
        if written_length == 0 || written_length >= PATH_BUFFER_CAPACITY {
            return (false, ptr::null_mut());
        }
        let trimmed = trim_ascii_whitespace_wide(&environment_buffer[..written_length]);
        if trimmed.is_empty() {
            return (false, ptr::null_mut());
        }
        let mut path_buffer = [0u16; PATH_BUFFER_CAPACITY];
        if trimmed.len() + 1 > PATH_BUFFER_CAPACITY {
            return (true, ptr::null_mut());
        }
        unsafe {
            ptr::copy_nonoverlapping(trimmed.as_ptr(), path_buffer.as_mut_ptr(), trimmed.len());
        }
        path_buffer[trimmed.len()] = 0;

        let flags = if is_windows_absolute_wide_path(trimmed) {
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS
        } else {
            LOAD_LIBRARY_SEARCH_DEFAULT_DIRS
        };
        let handle = unsafe { LoadLibraryExW(path_buffer.as_ptr(), ptr::null_mut(), flags) };
        (true, handle)
    }

    fn try_load_executable_sibling() -> ModuleHandle {
        let mut executable_buffer = [0u16; PATH_BUFFER_CAPACITY];
        let executable_length = unsafe {
            GetModuleFileNameW(
                ptr::null_mut(),
                executable_buffer.as_mut_ptr(),
                PATH_BUFFER_CAPACITY as u32,
            )
        } as usize;
        if executable_length == 0 || executable_length >= PATH_BUFFER_CAPACITY {
            return ptr::null_mut();
        }
        let mut sibling_buffer = [0u16; PATH_BUFFER_CAPACITY];
        if build_windows_sibling_path_wide(
            &executable_buffer[..executable_length],
            CUJU_HOST_LIB_NAME.as_bytes(),
            &mut sibling_buffer,
        )
        .is_none()
        {
            return ptr::null_mut();
        }
        unsafe {
            LoadLibraryExW(
                sibling_buffer.as_ptr(),
                ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            )
        }
    }

    fn try_load_safe_default_dirs() -> ModuleHandle {
        let mut wide_name = [0u16; 64];
        if encode_ascii_to_wide_nul(CUJU_HOST_LIB_NAME.as_bytes(), &mut wide_name).is_none() {
            return ptr::null_mut();
        }
        // Uses `LOAD_LIBRARY_SEARCH_DEFAULT_DIRS` (application dir, user dirs, System32) and
        // NEVER searches the Current Working Directory (CWD) or untrusted `PATH`.
        unsafe {
            LoadLibraryExW(
                wide_name.as_ptr(),
                ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            )
        }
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

    unsafe fn resolve_required_symbol<T: Copy>(
        library_handle: ModuleHandle,
        symbol: &'static CStr,
        missing_symbol_out: &mut Option<&'static CStr>,
    ) -> Option<T> {
        if missing_symbol_out.is_some() {
            return None;
        }
        let resolved = unsafe { lookup_symbol::<T>(library_handle, symbol) };
        if resolved.is_none() {
            *missing_symbol_out = Some(symbol);
        }
        resolved
    }

    unsafe fn resolve_all_symbols(
        library_handle: ModuleHandle,
    ) -> Result<ResolvedHostApi, &'static CStr> {
        let mut missing_symbol: Option<&'static CStr> = None;
        let open = unsafe {
            resolve_required_symbol::<FnCujuHostOpen>(
                library_handle,
                SYM_CUJU_HOST_OPEN,
                &mut missing_symbol,
            )
        };
        let load_state_len = unsafe {
            resolve_required_symbol::<FnCujuHostLoadStateLen>(
                library_handle,
                SYM_CUJU_HOST_LOAD_STATE_LEN,
                &mut missing_symbol,
            )
        };
        let load_state = unsafe {
            resolve_required_symbol::<FnCujuHostLoadState>(
                library_handle,
                SYM_CUJU_HOST_LOAD_STATE,
                &mut missing_symbol,
            )
        };
        let save_state = unsafe {
            resolve_required_symbol::<FnCujuHostSaveState>(
                library_handle,
                SYM_CUJU_HOST_SAVE_STATE,
                &mut missing_symbol,
            )
        };
        let poll_len = unsafe {
            resolve_required_symbol::<FnCujuHostPollLen>(
                library_handle,
                SYM_CUJU_HOST_POLL_LEN,
                &mut missing_symbol,
            )
        };
        let poll_read = unsafe {
            resolve_required_symbol::<FnCujuHostPollRead>(
                library_handle,
                SYM_CUJU_HOST_POLL_READ,
                &mut missing_symbol,
            )
        };
        let present = unsafe {
            resolve_required_symbol::<FnCujuHostPresent>(
                library_handle,
                SYM_CUJU_HOST_PRESENT,
                &mut missing_symbol,
            )
        };
        let close = unsafe {
            resolve_required_symbol::<FnCujuHostClose>(
                library_handle,
                SYM_CUJU_HOST_CLOSE,
                &mut missing_symbol,
            )
        };
        match (
            open,
            load_state_len,
            load_state,
            save_state,
            poll_len,
            poll_read,
            present,
            close,
        ) {
            (
                Some(open),
                Some(load_state_len),
                Some(load_state),
                Some(save_state),
                Some(poll_len),
                Some(poll_read),
                Some(present),
                Some(close),
            ) => Ok(ResolvedHostApi {
                open,
                load_state_len,
                load_state,
                save_state,
                poll_len,
                poll_read,
                present,
                close,
            }),
            _ => Err(missing_symbol.unwrap_or(SYM_CUJU_HOST_OPEN)),
        }
    }

    unsafe extern "system" fn cuju_host_bridge_init_once(
        _init_once: *mut InitOnce,
        _parameter: *mut c_void,
        _context: *mut *mut c_void,
    ) -> i32 {
        let (explicit_env_configured, mut library_handle) = try_load_from_environment();
        if !explicit_env_configured {
            if library_handle.is_null() {
                library_handle = try_load_executable_sibling();
            }
            if library_handle.is_null() {
                library_handle = try_load_safe_default_dirs();
            }
        }
        if library_handle.is_null() {
            let error_code = unsafe { GetLastError() };
            let mut decimal_buffer = [0u8; 10];
            let decimal_bytes = format_u32_decimal(error_code, &mut decimal_buffer);
            write_stderr_bytes(b"cuju-host bridge: failed to load ");
            write_stderr_bytes(CUJU_HOST_LIB_NAME.as_bytes());
            if explicit_env_configured {
                write_stderr_bytes(b" (from ");
                write_stderr_bytes(CUJU_HOST_LIB_ENV.as_bytes());
                write_stderr_bytes(b")");
            }
            write_stderr_bytes(b": Win32 error ");
            write_stderr_bytes(decimal_bytes);
            write_stderr_bytes(b"\n");
            return 1;
        }

        match unsafe { resolve_all_symbols(library_handle) } {
            Ok(resolved_api) => {
                // Safety: `InitOnceExecuteOnce` guarantees exclusive single-threaded execution of
                // this callback before any caller reads `BRIDGE_TABLE`.
                unsafe {
                    *BRIDGE_TABLE.get() = Some(resolved_api);
                }
            }
            Err(missing_symbol) => {
                write_stderr_bytes(b"cuju-host bridge: missing required symbol `");
                write_stderr_bytes(missing_symbol.to_bytes());
                write_stderr_bytes(b"` in ");
                write_stderr_bytes(CUJU_HOST_LIB_NAME.as_bytes());
                write_stderr_bytes(b"\n");
                unsafe {
                    let _ = FreeLibrary(library_handle);
                }
            }
        }
        1
    }

    #[inline]
    pub(crate) fn bridge_table() -> Option<&'static ResolvedHostApi> {
        unsafe {
            let _ = InitOnceExecuteOnce(
                INIT_ONCE.get(),
                cuju_host_bridge_init_once,
                ptr::null_mut(),
                ptr::null_mut(),
            );
            (*BRIDGE_TABLE.get()).as_ref()
        }
    }
}

#[cfg(unix)]
pub(crate) use unix_loader::bridge_table;
#[cfg(windows)]
pub(crate) use windows_loader::bridge_table;

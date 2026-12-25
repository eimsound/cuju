//! Raw OS FFI declarations and ABI constants for `cuju-host-bridge`.
//!
//! Strictly separates POSIX (`#[cfg(unix)]`) and Win32 (`#[cfg(windows)]`) declarations so
//! Windows builds contain zero POSIX imports.

use core::ffi::{c_char, c_void};

pub(crate) const PATH_BUFFER_CAPACITY: usize = 4096;

#[cfg(unix)]
mod unix_sys {
    use core::ffi::{c_char, c_int, c_void};

    pub(crate) const STDERR_FILE_DESCRIPTOR: c_int = 2;

    #[cfg(target_os = "linux")]
    pub(crate) const RTLD_NOW: c_int = 2;
    #[cfg(all(target_os = "android", target_pointer_width = "32"))]
    pub(crate) const RTLD_NOW: c_int = 0;
    #[cfg(all(target_os = "android", target_pointer_width = "64"))]
    pub(crate) const RTLD_NOW: c_int = 2;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(crate) const RTLD_LOCAL: c_int = 0;

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(crate) const RTLD_NOW: c_int = 0x2;
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(crate) const RTLD_LOCAL: c_int = 0x4;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(crate) type PthreadOnce = c_int;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(crate) const PTHREAD_ONCE_INIT: PthreadOnce = 0;

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[repr(C)]
    pub(crate) struct PthreadOnce {
        signature: isize,
        opaque: [u8; 8],
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(crate) const PTHREAD_ONCE_INIT: PthreadOnce = PthreadOnce {
        signature: 0x30B1_BCBA,
        opaque: [0; 8],
    };

    unsafe extern "C" {
        pub(crate) fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        pub(crate) fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        pub(crate) fn dlclose(handle: *mut c_void) -> c_int;
        pub(crate) fn dlerror() -> *const c_char;
        pub(crate) fn getenv(name: *const c_char) -> *const c_char;

        #[cfg(any(target_os = "linux", target_os = "android"))]
        pub(crate) fn readlink(
            path: *const c_char,
            buffer: *mut c_char,
            buffer_size: usize,
        ) -> isize;

        #[cfg(any(target_os = "macos", target_os = "ios"))]
        pub(crate) fn _NSGetExecutablePath(buffer: *mut c_char, buffer_size: *mut u32) -> c_int;

        pub(crate) fn pthread_once(
            once_control: *mut PthreadOnce,
            init_routine: unsafe extern "C" fn(),
        ) -> c_int;
        pub(crate) fn write(file_descriptor: c_int, buffer: *const c_void, count: usize) -> isize;

        #[cfg(not(test))]
        pub(crate) fn abort() -> !;
    }
}

#[cfg(unix)]
pub(crate) use unix_sys::*;

#[cfg(windows)]
mod windows_sys {
    use core::ffi::{c_char, c_void};

    pub(crate) type Handle = *mut c_void;
    pub(crate) type ModuleHandle = *mut c_void;
    pub(crate) type ProcedureAddress = *const c_void;

    pub(crate) const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
    pub(crate) const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;
    pub(crate) const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
    pub(crate) const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x0000_1000;

    #[repr(C)]
    pub(crate) struct InitOnce {
        pointer: *mut c_void,
    }

    pub(crate) const INIT_ONCE_STATIC_INIT: InitOnce = InitOnce {
        pointer: core::ptr::null_mut(),
    };

    pub(crate) type InitOnceCallback = unsafe extern "system" fn(
        init_once: *mut InitOnce,
        parameter: *mut c_void,
        context: *mut *mut c_void,
    ) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub(crate) fn InitOnceExecuteOnce(
            init_once: *mut InitOnce,
            init_function: InitOnceCallback,
            parameter: *mut c_void,
            context: *mut *mut c_void,
        ) -> i32;
        pub(crate) fn GetEnvironmentVariableW(
            name: *const u16,
            buffer: *mut u16,
            size: u32,
        ) -> u32;
        pub(crate) fn GetModuleFileNameW(
            module: ModuleHandle,
            filename: *mut u16,
            size: u32,
        ) -> u32;
        pub(crate) fn LoadLibraryExW(
            library_file_name: *const u16,
            reserved_file: Handle,
            flags: u32,
        ) -> ModuleHandle;
        pub(crate) fn FreeLibrary(module: ModuleHandle) -> i32;
        pub(crate) fn GetProcAddress(
            module: ModuleHandle,
            procedure_name: *const c_char,
        ) -> ProcedureAddress;
        pub(crate) fn GetLastError() -> u32;
        pub(crate) fn GetStdHandle(standard_handle: u32) -> Handle;
        pub(crate) fn WriteFile(
            file: Handle,
            buffer: *const c_void,
            bytes_to_write: u32,
            bytes_written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;

        #[cfg(not(test))]
        pub(crate) fn ExitProcess(exit_code: u32) -> !;
    }
}

#[cfg(windows)]
pub(crate) use windows_sys::*;

/// Terminates the process immediately on panic in `#![no_std]` builds.
#[cfg(not(test))]
pub(crate) fn terminate_process() -> ! {
    #[cfg(unix)]
    unsafe {
        abort()
    }
    #[cfg(windows)]
    unsafe {
        ExitProcess(1)
    }
}

/// Counts bytes up to (excluding) the terminating NUL byte of a C string.
///
/// # Safety
/// `pointer` must point to a valid NUL-terminated C string.
#[allow(dead_code)]
pub(crate) unsafe fn c_string_length(pointer: *const c_char) -> usize {
    let mut length = 0usize;
    // Safety: caller guarantees `pointer` points to a NUL-terminated C string.
    while unsafe { *pointer.add(length) } != 0 {
        length += 1;
    }
    length
}

#[allow(dead_code)]
const _: usize = core::mem::size_of::<*mut c_void>();

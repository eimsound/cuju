//! Safe COM RAII smart pointer (`ComPtr`), `HRESULT` error mapping, UTF-16 string helpers,
//! hardened system DLL loading (`LoadLibraryExW` with `LOAD_LIBRARY_SEARCH_SYSTEM32` /
//! `GetProcAddress`), and COM vtable dispatch helpers.

#![cfg(target_os = "windows")]

use core::ffi::{CStr, c_void};
use core::marker::PhantomData;
use core::ptr::NonNull;

use cuju_platform::PlatformError;

use crate::abi::{GUID, HMODULE, HRESULT, failed, hresult, vtable_slot};

/// Restricts `LoadLibraryExW` to `%SystemRoot%\System32` to prevent DLL search-order hijacking.
pub const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn LoadLibraryExW(
        lp_lib_file_name: *const u16,
        h_file: *mut c_void,
        dw_flags: u32,
    ) -> HMODULE;
    pub fn FreeLibrary(h_lib_module: HMODULE) -> i32;
    pub fn GetProcAddress(h_module: HMODULE, lp_proc_name: *const i8) -> *mut c_void;
    pub fn GetModuleHandleW(lp_module_name: *const u16) -> HMODULE;
    pub fn GetLastError() -> u32;
}

/// Converts a UTF-8 Rust `&str` to a NUL-terminated UTF-16 buffer for Win32 `*W` APIs.
pub fn to_wide_null(s: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    wide.push(0);
    wide
}

/// Converts a UTF-16 slice (stopping at the first NUL if present) to a UTF-8 `String`.
pub fn from_wide(units: &[u16]) -> String {
    let len = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len])
}

/// Maps a failing Windows `HRESULT` into a typed [`PlatformError`].
pub fn hresult_to_error(context: &str, hr: HRESULT) -> PlatformError {
    let msg = format!("{context} failed (HRESULT 0x{:08X})", hr as u32);
    match hr {
        hresult::DXGI_ERROR_DEVICE_REMOVED | hresult::DXGI_ERROR_DEVICE_RESET => {
            PlatformError::SurfaceLost(msg)
        }
        hresult::E_INVALIDARG | hresult::E_POINTER => PlatformError::InvalidArgument(msg),
        hresult::E_NOTIMPL | hresult::E_NOINTERFACE => PlatformError::Unsupported(msg),
        _ => PlatformError::Backend(msg),
    }
}

/// Checks an `HRESULT`, converting any negative failure into [`PlatformError`].
#[inline]
pub fn check_hr(context: &str, hr: HRESULT) -> Result<(), PlatformError> {
    if failed(hr) {
        Err(hresult_to_error(context, hr))
    } else {
        Ok(())
    }
}

/// Reads the function pointer at `slot` from a COM object's vtable (`*(void***)obj + slot`).
///
/// # Safety
/// `obj` must point to a live COM interface whose vtable has at least `slot + 1` entries.
#[inline]
pub unsafe fn vtable_entry(obj: *mut c_void, slot: usize) -> *const c_void {
    unsafe {
        let vtbl = *(obj as *const *const *const c_void);
        *vtbl.add(slot)
    }
}

/// Calls `IUnknown::AddRef` on a non-null COM pointer.
///
/// # Safety
/// `obj` must be a valid COM interface pointer deriving from `IUnknown`.
#[inline]
pub unsafe fn com_add_ref(obj: *mut c_void) -> u32 {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 =
            core::mem::transmute(vtable_entry(obj, vtable_slot::IUNKNOWN_ADD_REF));
        f(obj)
    }
}

/// Calls `IUnknown::Release` on a non-null COM pointer.
///
/// # Safety
/// `obj` must be a valid COM interface pointer deriving from `IUnknown`.
#[inline]
pub unsafe fn com_release(obj: *mut c_void) -> u32 {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 =
            core::mem::transmute(vtable_entry(obj, vtable_slot::IUNKNOWN_RELEASE));
        f(obj)
    }
}

/// Calls `IUnknown::QueryInterface` on a non-null COM pointer.
///
/// # Safety
/// `obj` must be a valid COM interface pointer deriving from `IUnknown`.
#[inline]
pub unsafe fn com_query_interface(obj: *mut c_void, iid: &GUID, out: *mut *mut c_void) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(vtable_entry(obj, vtable_slot::IUNKNOWN_QUERY_INTERFACE));
        f(obj, iid as *const GUID, out)
    }
}

/// RAII smart pointer owning one COM reference (`IUnknown::AddRef` / `IUnknown::Release`).
///
/// The type parameter `T` is a zero-sized marker tag (or `c_void`) for type-safe separation of
/// COM interfaces without requiring generated bindings.
pub struct ComPtr<T = c_void> {
    ptr: NonNull<c_void>,
    _marker: PhantomData<*mut T>,
}

impl<T> ComPtr<T> {
    /// Adopts an already-owned COM pointer (transfers ownership without calling `AddRef`).
    ///
    /// # Safety
    /// `raw` must either be null or a valid COM interface pointer with an owned reference count.
    #[inline]
    pub unsafe fn from_raw(raw: *mut c_void) -> Option<Self> {
        NonNull::new(raw).map(|ptr| Self {
            ptr,
            _marker: PhantomData,
        })
    }

    /// Borrows a raw COM pointer and calls `AddRef` to create an owned `ComPtr`.
    ///
    /// # Safety
    /// `raw` must either be null or a valid COM interface pointer.
    #[inline]
    pub unsafe fn from_borrowed(raw: *mut c_void) -> Option<Self> {
        NonNull::new(raw).map(|ptr| {
            unsafe { com_add_ref(ptr.as_ptr()) };
            Self {
                ptr,
                _marker: PhantomData,
            }
        })
    }

    /// Returns the raw COM interface pointer.
    #[inline]
    pub const fn as_ptr(&self) -> *mut c_void {
        self.ptr.as_ptr()
    }

    /// Queries another COM interface `U` by `iid`, returning an owned `ComPtr<U>` on success.
    pub fn query_interface<U>(&self, iid: &GUID) -> Result<ComPtr<U>, PlatformError> {
        let mut out: *mut c_void = core::ptr::null_mut();
        let hr = unsafe { com_query_interface(self.ptr.as_ptr(), iid, &mut out) };
        check_hr("IUnknown::QueryInterface", hr)?;
        unsafe { ComPtr::from_raw(out) }.ok_or_else(|| {
            PlatformError::Unsupported(String::from("QueryInterface returned null pointer"))
        })
    }

    /// Transfers ownership out of `ComPtr` without calling `Release`.
    #[inline]
    pub fn into_raw(self) -> *mut c_void {
        let raw = self.ptr.as_ptr();
        core::mem::forget(self);
        raw
    }
}

impl<T> Clone for ComPtr<T> {
    fn clone(&self) -> Self {
        unsafe { com_add_ref(self.ptr.as_ptr()) };
        Self {
            ptr: self.ptr,
            _marker: PhantomData,
        }
    }
}

impl<T> Drop for ComPtr<T> {
    fn drop(&mut self) {
        unsafe {
            com_release(self.ptr.as_ptr());
        }
    }
}

/// Dynamically loaded Windows system DLL (`LoadLibraryExW` / `FreeLibrary` RAII guard).
pub struct DynamicLibrary {
    module: HMODULE,
}

impl DynamicLibrary {
    /// Loads a Windows system DLL from `%SystemRoot%\System32` (e.g. `"dwmapi.dll"`, `"dcomp.dll"`,
    /// `"d3dcompiler_47.dll"`) using `LOAD_LIBRARY_SEARCH_SYSTEM32` to prevent search-order hijacking.
    pub fn load(dll_name: &str) -> Option<Self> {
        let wide_name = to_wide_null(dll_name);
        let module = unsafe {
            LoadLibraryExW(
                wide_name.as_ptr(),
                core::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            None
        } else {
            Some(Self { module })
        }
    }

    /// Resolves an exported symbol address by ASCII C-string name.
    pub fn get_symbol(&self, symbol: &CStr) -> Option<*mut c_void> {
        let ptr = unsafe { GetProcAddress(self.module, symbol.as_ptr()) };
        if ptr.is_null() { None } else { Some(ptr) }
    }
}

impl Drop for DynamicLibrary {
    fn drop(&mut self) {
        if !self.module.is_null() {
            unsafe {
                FreeLibrary(self.module);
            }
        }
    }
}

// DynamicLibrary only holds an immutable process-wide HMODULE handle.
unsafe impl Send for DynamicLibrary {}
unsafe impl Sync for DynamicLibrary {}

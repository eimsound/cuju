//! ABI function table and the static / dynamically loaded backends providing it.

use std::ffi::CStr;
use std::path::Path;

use cuju_platform::PROTOCOL_VERSION;
use libloading::Library;

use super::error::AbiError;
use crate::{RuntimeGenerations, ffi, reset_unit_locked};

pub(super) const SYMBOL_CUJU_ABI_VERSION: &CStr = c"cuju_abi_version";
pub(super) const SYMBOL_CUJU_ADD: &CStr = c"cuju_add";
pub(super) const SYMBOL_CUJU_INIT: &CStr = c"cuju_init";
pub(super) const SYMBOL_CUJU_STEP: &CStr = c"cuju_step";
pub(super) const SYMBOL_CUJU_SAVE_STATE: &CStr = c"cuju_save_state";
pub(super) const SYMBOL_CUJU_LOAD_STATE: &CStr = c"cuju_load_state";
pub(super) const SYMBOL_CLV_BYTES_NEW: &CStr = c"clv_bytes_new";
pub(super) const SYMBOL_CLV_BYTES_DATA: &CStr = c"clv_bytes_data";
pub(super) const SYMBOL_CLV_BYTES_LEN: &CStr = c"clv_bytes_len";
pub(super) const SYMBOL_CLV_DROP: &CStr = c"clv_drop";
pub(super) const SYMBOL_CLV_TRAP_STATUS: &CStr = c"clv_trap_status";
pub(super) const SYMBOL_CLV_RESET: &CStr = c"clv_reset";

/// Single source of truth for every C ABI symbol dynamically resolved by [`DynamicBackend::load`].
pub const REQUIRED_DYNAMIC_ABI_SYMBOLS: &[&CStr] = &[
    SYMBOL_CUJU_ABI_VERSION,
    SYMBOL_CUJU_ADD,
    SYMBOL_CUJU_INIT,
    SYMBOL_CUJU_STEP,
    SYMBOL_CUJU_SAVE_STATE,
    SYMBOL_CUJU_LOAD_STATE,
    SYMBOL_CLV_BYTES_NEW,
    SYMBOL_CLV_BYTES_DATA,
    SYMBOL_CLV_BYTES_LEN,
    SYMBOL_CLV_DROP,
    SYMBOL_CLV_TRAP_STATUS,
    SYMBOL_CLV_RESET,
];

/// Optional C ABI symbols that Clever apps may define and that should be exported on Windows DLLs
/// only when actually defined in the generated C translation unit.
pub const OPTIONAL_DYNAMIC_ABI_SYMBOLS: &[&CStr] = &[c"cuju_bytes_empty"];

type FnAbiVersion = unsafe extern "C" fn(*mut u32) -> u32;
type FnAdd = unsafe extern "C" fn(u32, u32, *mut u32) -> u32;
type FnInit = unsafe extern "C" fn(u32, u32, u32, u32, *mut *mut ffi::ClvBlock, *mut u32) -> u32;
type FnStep = unsafe extern "C" fn(
    *const u8,
    u64,
    *const u8,
    u64,
    u32,
    *mut ffi::FrameHeader,
    *mut *mut ffi::ClvBlock,
    *mut *mut ffi::ClvBlock,
    *mut *mut ffi::ClvBlock,
    *mut *mut ffi::ClvBlock,
    *mut *mut ffi::ClvBlock,
    *mut u32,
) -> u32;
type FnSaveState = unsafe extern "C" fn(*const u8, u64, *mut *mut ffi::ClvBlock, *mut u32) -> u32;
type FnLoadState = unsafe extern "C" fn(*const u8, u64, *mut *mut ffi::ClvBlock, *mut u32) -> u32;
type FnBytesNew = unsafe extern "C" fn(u64) -> *mut ffi::ClvBlock;
type FnBytesData = unsafe extern "C" fn(*mut ffi::ClvBlock) -> *mut u8;
type FnBytesLen = unsafe extern "C" fn(*mut ffi::ClvBlock) -> u64;
type FnDrop = unsafe extern "C" fn(*mut ffi::ClvBlock);
type FnTrapStatus = unsafe extern "C" fn() -> u32;
type FnReset = unsafe extern "C" fn();

#[derive(Clone, Copy)]
pub(super) struct AbiVtable {
    cuju_abi_version: FnAbiVersion,
    #[allow(dead_code)]
    cuju_add: FnAdd,
    pub(super) cuju_init: FnInit,
    pub(super) cuju_step: FnStep,
    pub(super) cuju_save_state: FnSaveState,
    pub(super) cuju_load_state: FnLoadState,
    pub(super) clever_bytes_new: FnBytesNew,
    pub(super) clever_bytes_data: FnBytesData,
    pub(super) clever_bytes_length: FnBytesLen,
    pub(super) clever_drop: FnDrop,
    pub(super) clever_trap_status: FnTrapStatus,
    pub(super) clever_reset: FnReset,
}

#[cfg(feature = "static-app")]
impl AbiVtable {
    pub(super) const fn static_vtable() -> Self {
        Self {
            cuju_abi_version: ffi::cuju_abi_version,
            cuju_add: ffi::cuju_add,
            cuju_init: ffi::cuju_init,
            cuju_step: ffi::cuju_step,
            cuju_save_state: ffi::cuju_save_state,
            cuju_load_state: ffi::cuju_load_state,
            clever_bytes_new: ffi::clv_bytes_new,
            clever_bytes_data: ffi::clv_bytes_data,
            clever_bytes_length: ffi::clv_bytes_len,
            clever_drop: ffi::clv_drop,
            clever_trap_status: ffi::clv_trap_status,
            clever_reset: ffi::clv_reset,
        }
    }
}

pub(super) struct DynamicBackend {
    _library: Library,
    pub(super) vtable: AbiVtable,
}

// `Library` is `Send + Sync`, and all FFI calls through `vtable` are serialized under `CLEVER_RUNTIME_LOCK`.
unsafe impl Send for DynamicBackend {}

impl DynamicBackend {
    pub(super) fn load(
        shared_library_path: &Path,
        generations: &mut RuntimeGenerations,
    ) -> Result<Self, AbiError> {
        #[cfg(unix)]
        let library = {
            use libloading::os::unix::{Library as UnixLibrary, RTLD_LOCAL, RTLD_NOW};
            unsafe { UnixLibrary::open(Some(shared_library_path), RTLD_NOW | RTLD_LOCAL) }
                .map(Library::from)
        }
        .map_err(|error| {
            AbiError::LibraryLoad(format!("{}: {error}", shared_library_path.display()))
        })?;
        #[cfg(not(unix))]
        let library = unsafe { Library::new(shared_library_path) }.map_err(|error| {
            AbiError::LibraryLoad(format!("{}: {error}", shared_library_path.display()))
        })?;

        let vtable = AbiVtable {
            cuju_abi_version: load_sym(&library, SYMBOL_CUJU_ABI_VERSION)?,
            cuju_add: load_sym(&library, SYMBOL_CUJU_ADD)?,
            cuju_init: load_sym(&library, SYMBOL_CUJU_INIT)?,
            cuju_step: load_sym(&library, SYMBOL_CUJU_STEP)?,
            cuju_save_state: load_sym(&library, SYMBOL_CUJU_SAVE_STATE)?,
            cuju_load_state: load_sym(&library, SYMBOL_CUJU_LOAD_STATE)?,
            clever_bytes_new: load_sym(&library, SYMBOL_CLV_BYTES_NEW)?,
            clever_bytes_data: load_sym(&library, SYMBOL_CLV_BYTES_DATA)?,
            clever_bytes_length: load_sym(&library, SYMBOL_CLV_BYTES_LEN)?,
            clever_drop: load_sym(&library, SYMBOL_CLV_DROP)?,
            clever_trap_status: load_sym(&library, SYMBOL_CLV_TRAP_STATUS)?,
            clever_reset: load_sym(&library, SYMBOL_CLV_RESET)?,
        };

        if unsafe { (vtable.clever_trap_status)() } != 0 {
            reset_unit_locked(generations, vtable.clever_reset);
        }

        let mut version = 0u32;
        let status = unsafe { (vtable.cuju_abi_version)(&raw mut version) };
        if status != 0 {
            reset_unit_locked(generations, vtable.clever_reset);
            return Err(AbiError::Trap(status));
        }
        if version != PROTOCOL_VERSION {
            return Err(AbiError::AbiVersionMismatch {
                expected: PROTOCOL_VERSION,
                actual: version,
            });
        }

        Ok(Self {
            _library: library,
            vtable,
        })
    }
}

fn load_sym<T: Copy>(library: &Library, name: &CStr) -> Result<T, AbiError> {
    let symbol = unsafe { library.get::<T>(name.to_bytes_with_nul()) }.map_err(|error| {
        AbiError::LibraryLoad(format!(
            "missing symbol `{}`: {error}",
            name.to_string_lossy()
        ))
    })?;
    Ok(*symbol)
}

pub(super) enum AbiBackend {
    #[cfg(feature = "static-app")]
    Static,
    Dynamic(DynamicBackend),
    Unloaded,
}

impl AbiBackend {
    pub(super) fn is_static(&self) -> bool {
        #[cfg(feature = "static-app")]
        {
            matches!(self, Self::Static)
        }
        #[cfg(not(feature = "static-app"))]
        {
            false
        }
    }

    pub(super) fn vtable(&self) -> Result<AbiVtable, AbiError> {
        match self {
            #[cfg(feature = "static-app")]
            Self::Static => Ok(AbiVtable::static_vtable()),
            Self::Dynamic(dynamic_backend) => Ok(dynamic_backend.vtable),
            Self::Unloaded => Err(AbiError::Unloaded),
        }
    }
}

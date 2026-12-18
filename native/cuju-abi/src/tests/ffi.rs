//! Raw FFI wrapper, overflow trap, and header layout tests.

use cuju_platform::FrameHeader;

use crate::*;

#[test]
fn abi_version_smoke() {
    assert_eq!(abi_version(), Ok(1));
    assert_eq!(trap_status(), 0);
}

#[test]
fn checked_add_ok() {
    assert_eq!(add(2, 3), Ok(5));
    assert_eq!(trap_status(), 0);
}

#[test]
fn add_overflow_auto_resets_runtime() {
    assert_eq!(add(u32::MAX, 1), Err(TrapError { code: 1 }));
    assert_eq!(trap_status(), 0);
    assert_eq!(add(10, 20), Ok(30));
}

#[test]
fn raw_ffi_overflow_latches_and_recovers_after_reset() {
    let mut guard = CLEVER_RUNTIME_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    reset_unit_locked(&mut guard, ffi::clv_reset);

    let mut output = 0u32;
    let overflow_status = unsafe { ffi::cuju_add(u32::MAX, 1, &raw mut output) };
    assert_eq!(overflow_status, 1);
    assert_eq!(unsafe { ffi::clv_trap_status() }, 1);

    // Without clv_reset(), subsequent raw FFI calls remain latched with status 255.
    let latched_status = unsafe { ffi::cuju_add(10, 20, &raw mut output) };
    assert_eq!(latched_status, 255);
    assert_eq!(unsafe { ffi::clv_trap_status() }, 1);

    reset_unit_locked(&mut guard, ffi::clv_reset);
    assert_eq!(unsafe { ffi::clv_trap_status() }, 0);

    let recovered_status = unsafe { ffi::cuju_add(10, 20, &raw mut output) };
    assert_eq!(recovered_status, 0);
    assert_eq!(output, 30);
}

#[test]
fn frame_header_ffi_matches_platform_layout() {
    assert_eq!(
        core::mem::size_of::<ffi::FrameHeader>(),
        core::mem::size_of::<FrameHeader>()
    );
    assert_eq!(
        core::mem::align_of::<ffi::FrameHeader>(),
        core::mem::align_of::<FrameHeader>()
    );
    assert_eq!(core::mem::size_of::<FrameHeader>(), 64);
}

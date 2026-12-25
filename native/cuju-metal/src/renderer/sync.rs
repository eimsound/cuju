//! RAII `dispatch_semaphore_t` frame-pacing permit and Apple ABI Objective-C command-buffer
//! completion block for [`crate::MetalRenderer`].

use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;

use cuju_platform::PlatformError;

use crate::abi::Id;
use crate::objc::{msg_void_1, sel};
use crate::shaders::FRAMES_IN_FLIGHT;

pub(crate) type DispatchSemaphoreT = *mut c_void;
const DISPATCH_TIME_FOREVER: u64 = u64::MAX;
const BLOCK_HAS_COPY_DISPOSE: i32 = 1 << 25;

unsafe extern "C" {
    static _NSConcreteStackBlock: c_void;

    fn dispatch_semaphore_create(value: isize) -> DispatchSemaphoreT;
    fn dispatch_semaphore_wait(semaphore: DispatchSemaphoreT, timeout: u64) -> isize;
    fn dispatch_semaphore_signal(semaphore: DispatchSemaphoreT) -> isize;
    fn dispatch_retain(object: *mut c_void);
    fn dispatch_release(object: *mut c_void);
}

/// Owning wrapper for a `dispatch_semaphore_t` pacing `FRAMES_IN_FLIGHT` submissions.
pub(crate) struct FrameSemaphore {
    raw: DispatchSemaphoreT,
}

impl FrameSemaphore {
    pub(crate) fn new() -> Result<Self, PlatformError> {
        let raw = unsafe { dispatch_semaphore_create(FRAMES_IN_FLIGHT as isize) };
        if raw.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "dispatch_semaphore_create failed",
            )));
        }
        Ok(Self { raw })
    }

    pub(crate) fn acquire(&self) -> SemaphorePermit {
        unsafe {
            let _ = dispatch_semaphore_wait(self.raw, DISPATCH_TIME_FOREVER);
        }
        SemaphorePermit {
            semaphore: self.raw,
            disarmed: false,
        }
    }

    pub(crate) fn attach_completion_handler(&self, command_buffer: Id) {
        let mut stack_block = SemaphoreSignalBlock {
            isa: &raw const _NSConcreteStackBlock,
            flags: BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: signal_semaphore_block_invoke,
            descriptor: &raw const SIGNAL_BLOCK_DESCRIPTOR,
            semaphore: self.raw,
        };
        unsafe {
            msg_void_1(
                command_buffer,
                sel(c"addCompletedHandler:"),
                (&raw mut stack_block).cast::<c_void>(),
            );
        }
    }

    /// Drains all in-flight permits and restores the initial count before `dispatch_release` so
    /// libdispatch never traps on deallocating a semaphore with count < initial.
    pub(crate) fn drain_and_release(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                for _ in 0..FRAMES_IN_FLIGHT {
                    let _ = dispatch_semaphore_wait(self.raw, DISPATCH_TIME_FOREVER);
                }
                for _ in 0..FRAMES_IN_FLIGHT {
                    let _ = dispatch_semaphore_signal(self.raw);
                }
                dispatch_release(self.raw);
            }
            self.raw = ptr::null_mut();
        }
    }
}

impl Drop for FrameSemaphore {
    fn drop(&mut self) {
        self.drain_and_release();
    }
}

/// RAII drop guard ensuring an acquired semaphore permit is always signaled on early error
/// returns unless explicitly handed off to a committed GPU completion handler via [`Self::disarm`].
pub(crate) struct SemaphorePermit {
    semaphore: DispatchSemaphoreT,
    disarmed: bool,
}

impl SemaphorePermit {
    /// Transfers signaling responsibility to the committed GPU command buffer completion handler.
    pub(crate) fn disarm(mut self) {
        self.disarmed = true;
    }
}

impl Drop for SemaphorePermit {
    fn drop(&mut self) {
        if !self.disarmed && !self.semaphore.is_null() {
            unsafe {
                let _ = dispatch_semaphore_signal(self.semaphore);
            }
            self.disarmed = true;
        }
    }
}

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
    copy_helper: extern "C" fn(*mut SemaphoreSignalBlock, *const SemaphoreSignalBlock),
    dispose_helper: extern "C" fn(*mut SemaphoreSignalBlock),
}

#[repr(C)]
struct SemaphoreSignalBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: extern "C" fn(*mut SemaphoreSignalBlock, Id),
    descriptor: *const BlockDescriptor,
    semaphore: DispatchSemaphoreT,
}

static SIGNAL_BLOCK_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: size_of::<SemaphoreSignalBlock>(),
    copy_helper: signal_semaphore_block_copy,
    dispose_helper: signal_semaphore_block_dispose,
};

extern "C" fn signal_semaphore_block_copy(
    destination: *mut SemaphoreSignalBlock,
    source: *const SemaphoreSignalBlock,
) {
    if !destination.is_null() && !source.is_null() {
        let semaphore = unsafe { (*source).semaphore };
        unsafe { (*destination).semaphore = semaphore };
        if !semaphore.is_null() {
            unsafe { dispatch_retain(semaphore) };
        }
    }
}

extern "C" fn signal_semaphore_block_dispose(block: *mut SemaphoreSignalBlock) {
    if !block.is_null() {
        let semaphore = unsafe { (*block).semaphore };
        if !semaphore.is_null() {
            unsafe {
                (*block).semaphore = ptr::null_mut();
                dispatch_release(semaphore);
            }
        }
    }
}

extern "C" fn signal_semaphore_block_invoke(block: *mut SemaphoreSignalBlock, _command_buffer: Id) {
    if !block.is_null() {
        let semaphore = unsafe { (*block).semaphore };
        if !semaphore.is_null() {
            unsafe {
                let _ = dispatch_semaphore_signal(semaphore);
            }
        }
    }
}

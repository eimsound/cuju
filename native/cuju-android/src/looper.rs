//! Android `ALooper` + `eventfd`/`pipe2` [`PlatformWaker`] and `AChoreographer` frame pacing
//! with weak-reference window dispatch (zero UAF on dropped windows).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::io;
use std::os::fd::RawFd;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cuju_platform::{PlatformError, PlatformWaker};

use crate::abi::{self, ALooper, ndk};

/// Monotonic timestamp in milliseconds (`CLOCK_MONOTONIC`).
pub fn monotonic_ms() -> u64 {
    let mut timespec = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let result_code = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timespec) };
    if result_code != 0 {
        return 0;
    }
    let seconds = u64::try_from(timespec.tv_sec).unwrap_or(0);
    let nanoseconds = u64::try_from(timespec.tv_nsec).unwrap_or(0);
    seconds
        .saturating_mul(1_000)
        .saturating_add(nanoseconds / 1_000_000)
}

/// Signal channel registered on `ALooper_addFd` (`eventfd` preferred, `pipe2` fallback).
enum WakeFd {
    EventFd(RawFd),
    Pipe { read_fd: RawFd, write_fd: RawFd },
}

impl WakeFd {
    fn new() -> Result<Self, PlatformError> {
        let event_descriptor = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if event_descriptor >= 0 {
            return Ok(Self::EventFd(event_descriptor));
        }

        let mut pipe_descriptors = [-1i32; 2];
        if unsafe {
            libc::pipe2(
                pipe_descriptors.as_mut_ptr(),
                libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        } == 0
        {
            return Ok(Self::Pipe {
                read_fd: pipe_descriptors[0],
                write_fd: pipe_descriptors[1],
            });
        }

        Err(PlatformError::InitializationFailed(format!(
            "failed to create Android wake fd (eventfd & pipe2 failed): {}",
            io::Error::last_os_error()
        )))
    }

    fn poll_fd(&self) -> RawFd {
        match *self {
            Self::EventFd(file_descriptor) => file_descriptor,
            Self::Pipe { read_fd, .. } => read_fd,
        }
    }

    fn signal(&self) -> Result<(), PlatformError> {
        match *self {
            Self::EventFd(file_descriptor) => {
                let increment: u64 = 1;
                loop {
                    let bytes_written = unsafe {
                        libc::write(
                            file_descriptor,
                            (&raw const increment).cast::<c_void>(),
                            core::mem::size_of::<u64>(),
                        )
                    };
                    if bytes_written == core::mem::size_of::<u64>() as isize {
                        return Ok(());
                    }
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() == Some(libc::EINTR) {
                        continue;
                    }
                    if error.raw_os_error() == Some(libc::EAGAIN) {
                        return Ok(());
                    }
                    return Err(PlatformError::Backend(format!(
                        "AndroidWaker eventfd write failed: {error}"
                    )));
                }
            }
            Self::Pipe { write_fd, .. } => {
                let byte: u8 = 1;
                loop {
                    let bytes_written =
                        unsafe { libc::write(write_fd, (&raw const byte).cast::<c_void>(), 1) };
                    if bytes_written == 1 {
                        return Ok(());
                    }
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() == Some(libc::EINTR) {
                        continue;
                    }
                    if error.raw_os_error() == Some(libc::EAGAIN) {
                        return Ok(());
                    }
                    return Err(PlatformError::Backend(format!(
                        "AndroidWaker pipe write failed: {error}"
                    )));
                }
            }
        }
    }

    fn drain(&self) {
        match *self {
            Self::EventFd(file_descriptor) => {
                let mut counter: u64 = 0;
                loop {
                    let bytes_read = unsafe {
                        libc::read(
                            file_descriptor,
                            (&raw mut counter).cast::<c_void>(),
                            core::mem::size_of::<u64>(),
                        )
                    };
                    if bytes_read < 0 {
                        let error = io::Error::last_os_error();
                        if error.raw_os_error() == Some(libc::EINTR) {
                            continue;
                        }
                    }
                    break;
                }
            }
            Self::Pipe { read_fd, .. } => {
                let mut buffer = [0u8; 64];
                loop {
                    let bytes_read = unsafe {
                        libc::read(read_fd, buffer.as_mut_ptr().cast::<c_void>(), buffer.len())
                    };
                    if bytes_read > 0 {
                        continue;
                    }
                    if bytes_read < 0 {
                        let error = io::Error::last_os_error();
                        if error.raw_os_error() == Some(libc::EINTR) {
                            continue;
                        }
                    }
                    break;
                }
            }
        }
    }
}

impl Drop for WakeFd {
    fn drop(&mut self) {
        unsafe {
            match *self {
                Self::EventFd(file_descriptor) => {
                    if file_descriptor >= 0 {
                        libc::close(file_descriptor);
                    }
                }
                Self::Pipe { read_fd, write_fd } => {
                    if read_fd >= 0 {
                        libc::close(read_fd);
                    }
                    if write_fd >= 0 {
                        libc::close(write_fd);
                    }
                }
            }
        }
    }
}

/// `Send` wrapper for an acquired `ALooper*` guarded by a [`Mutex`] so `ALooper_wake` can never
/// race with `ALooper_removeFd` / `ALooper_release` during teardown.
struct LooperHandle(*mut ALooper);

// SAFETY: `ALooper*` is thread-safe for `ALooper_wake` and synchronized by the owning `Mutex`
// against `ALooper_removeFd` and `ALooper_release`.
unsafe impl Send for LooperHandle {}

/// `ALooper_callbackFunc` trampoline that drains the non-blocking wake fd (`eventfd` or pipe)
/// and returns `1` so the fd remains registered on both Android's main UI thread `ALooper`
/// (which lacks `ALOOPER_PREPARE_ALLOW_NON_CALLBACKS`) and native worker loopers.
unsafe extern "C" fn waker_fd_callback(
    file_descriptor: libc::c_int,
    _events: libc::c_int,
    _data: *mut c_void,
) -> libc::c_int {
    if file_descriptor >= 0 {
        let mut buffer = [0u8; 64];
        loop {
            let bytes_read = unsafe {
                libc::read(
                    file_descriptor,
                    buffer.as_mut_ptr().cast::<c_void>(),
                    buffer.len(),
                )
            };
            if bytes_read > 0 {
                continue;
            }
            if bytes_read < 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
            }
            break;
        }
    }
    1
}

struct AndroidWakerInner {
    wake_fd: WakeFd,
    looper: Mutex<LooperHandle>,
    closed: AtomicBool,
    tasks: Mutex<VecDeque<Box<dyn FnOnce() + Send>>>,
}

impl Drop for AndroidWakerInner {
    fn drop(&mut self) {
        self.detach_looper();
    }
}

impl AndroidWakerInner {
    fn detach_looper(&self) {
        self.closed.store(true, Ordering::Release);
        let mut guard = self
            .looper
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let looper = guard.0;
        if !looper.is_null() {
            if let Some(symbols) = ndk::symbols() {
                if let Some(remove_fd) = symbols.looper_remove_fd {
                    unsafe {
                        let _ = remove_fd(looper, self.wake_fd.poll_fd());
                    }
                }
                if let Some(release) = symbols.looper_release {
                    unsafe { release(looper) };
                }
            }
            guard.0 = core::ptr::null_mut();
        }
    }
}

/// Thread-safe Android [`PlatformWaker`] backed by `ALooper_wake` + `eventfd`/`pipe2` registered
/// with `ALooper_addFd(ALOOPER_POLL_CALLBACK, ALOOPER_EVENT_INPUT, Some(waker_fd_callback))`
/// and a mutex-guarded closure queue.
#[derive(Clone)]
pub struct AndroidWaker {
    inner: Arc<AndroidWakerInner>,
}

/// Identifier used when registering the waker fd on `ALooper` (`ALOOPER_POLL_CALLBACK = -2`).
pub const WAKER_LOOPER_IDENT: libc::c_int = abi::ALOOPER_POLL_CALLBACK;

impl AndroidWaker {
    /// Creates an [`AndroidWaker`] and attaches it to the current thread's `ALooper` (preparing
    /// one with `ALOOPER_PREPARE_ALLOW_NON_CALLBACKS` if necessary).
    pub fn new() -> Result<Self, PlatformError> {
        let wake_fd = WakeFd::new()?;
        let looper = acquire_or_prepare_looper();

        let inner = Arc::new(AndroidWakerInner {
            wake_fd,
            looper: Mutex::new(LooperHandle(looper)),
            closed: AtomicBool::new(false),
            tasks: Mutex::new(VecDeque::new()),
        });

        if !looper.is_null()
            && let Some(symbols) = ndk::symbols()
            && let Some(add_fd) = symbols.looper_add_fd
        {
            let add_result = unsafe {
                add_fd(
                    looper,
                    inner.wake_fd.poll_fd(),
                    abi::ALOOPER_POLL_CALLBACK,
                    abi::ALOOPER_EVENT_INPUT,
                    Some(waker_fd_callback),
                    core::ptr::null_mut(),
                )
            };
            if add_result != 1 {
                inner.detach_looper();
                return Err(PlatformError::InitializationFailed(String::from(
                    "ALooper_addFd failed for AndroidWaker",
                )));
            }
        }

        Ok(Self { inner })
    }

    /// Returns the underlying pollable file descriptor (`eventfd` or pipe read end).
    pub fn poll_fd(&self) -> RawFd {
        self.inner.wake_fd.poll_fd()
    }

    /// Drains the signal descriptor and returns all queued UI-thread closures.
    ///
    /// Releases the internal mutex before returning so closures may post follow-up work without
    /// deadlocking.
    pub fn drain_tasks(&self) -> Vec<Box<dyn FnOnce() + Send>> {
        self.inner.wake_fd.drain();
        let mut guard = self
            .inner
            .tasks
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        guard.drain(..).collect()
    }

    /// Detaches from `ALooper` cleanly during platform teardown.
    pub fn shutdown(&self) {
        self.inner.detach_looper();
    }
}

impl PlatformWaker for AndroidWaker {
    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        if self.inner.closed.load(Ordering::Acquire) {
            return Err(PlatformError::SurfaceLost(String::from(
                "AndroidWaker has been shut down",
            )));
        }
        {
            let mut guard = self
                .inner
                .tasks
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.push_back(task);
        }
        self.wake()
    }

    fn wake(&self) -> Result<(), PlatformError> {
        if self.inner.closed.load(Ordering::Acquire) {
            return Ok(());
        }
        self.inner.wake_fd.signal()?;
        let guard = self
            .inner
            .looper
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let looper = guard.0;
        if !looper.is_null()
            && let Some(symbols) = ndk::symbols()
            && let Some(looper_wake) = symbols.looper_wake
        {
            unsafe { looper_wake(looper) };
        }
        Ok(())
    }
}

fn acquire_or_prepare_looper() -> *mut ALooper {
    let Some(symbols) = ndk::symbols() else {
        return core::ptr::null_mut();
    };
    let mut looper = symbols
        .looper_for_thread
        .map_or(core::ptr::null_mut(), |for_thread| unsafe { for_thread() });
    if looper.is_null()
        && let Some(prepare) = symbols.looper_prepare
    {
        looper = unsafe { prepare(abi::ALOOPER_PREPARE_ALLOW_NON_CALLBACKS) };
    }
    if !looper.is_null()
        && let Some(acquire) = symbols.looper_acquire
    {
        unsafe { acquire(looper) };
    }
    looper
}

/// Polls the current thread's `ALooper` once (`timeout_milliseconds = -1` blocks until an event arrives).
pub fn poll_looper_once(timeout_milliseconds: i32) -> libc::c_int {
    let Some(symbols) = ndk::symbols() else {
        return abi::ALOOPER_POLL_ERROR;
    };
    let Some(poll_once) = symbols.looper_poll_once else {
        return abi::ALOOPER_POLL_ERROR;
    };
    let mut output_file_descriptor: libc::c_int = -1;
    let mut output_events: libc::c_int = 0;
    let mut output_data: *mut c_void = core::ptr::null_mut();
    unsafe {
        poll_once(
            timeout_milliseconds,
            &mut output_file_descriptor,
            &mut output_events,
            &mut output_data,
        )
    }
}

// ---- Weak-reference Choreographer frame dispatch registry (zero UAF) ----

/// Type-erased callback target invoked on the UI thread when `AChoreographer` fires.
pub trait FrameTarget {
    fn on_choreographer_frame(&self, timestamp_milliseconds: u64);
}

static NEXT_REGISTRY_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static UI_FRAME_REGISTRIES: RefCell<HashMap<u64, Weak<FrameTargetRegistry>>> =
        RefCell::new(HashMap::new());
}

/// Registry mapping `window_id -> Weak<dyn FrameTarget>` owned by [`crate::AndroidPlatform`].
///
/// `AChoreographer` callbacks receive a heap-allocated [`ChoreographerToken`] carrying a `Weak`
/// pointer to this registry + `window_id`. If the window or platform has already been dropped when
/// VSync fires, upgrading returns `None` and the token is freed cleanly with zero UAF.
pub struct FrameTargetRegistry {
    id: u64,
    targets: RefCell<HashMap<u64, Weak<dyn FrameTarget>>>,
}

impl Default for FrameTargetRegistry {
    fn default() -> Self {
        Self {
            id: NEXT_REGISTRY_ID.fetch_add(1, Ordering::Relaxed),
            targets: RefCell::new(HashMap::new()),
        }
    }
}

impl Drop for FrameTargetRegistry {
    fn drop(&mut self) {
        let id = self.id;
        let _ = UI_FRAME_REGISTRIES.try_with(|map| {
            map.borrow_mut().remove(&id);
        });
    }
}

impl FrameTargetRegistry {
    pub fn new() -> Rc<Self> {
        let registry = Rc::new(Self::default());
        let id = registry.id;
        let weak = Rc::downgrade(&registry);
        let _ = UI_FRAME_REGISTRIES.try_with(|map| {
            map.borrow_mut().insert(id, weak);
        });
        registry
    }

    pub const fn id(&self) -> u64 {
        self.id
    }

    pub fn register(&self, window_id: u64, target: Weak<dyn FrameTarget>) {
        self.targets.borrow_mut().insert(window_id, target);
    }

    pub fn unregister(&self, window_id: u64) {
        self.targets.borrow_mut().remove(&window_id);
    }

    pub fn clear(&self) {
        self.targets.borrow_mut().clear();
    }

    /// Dispatches a frame tick on the current UI thread via `Weak` registry and window lookup.
    pub fn dispatch_on_current_thread(
        registry_id: u64,
        window_id: u64,
        timestamp_milliseconds: u64,
    ) {
        let strong = UI_FRAME_REGISTRIES
            .try_with(|map| {
                let mut guard = map.borrow_mut();
                match guard.get(&registry_id).and_then(Weak::upgrade) {
                    Some(registry) => Some(registry),
                    None => {
                        guard.remove(&registry_id);
                        None
                    }
                }
            })
            .ok()
            .flatten();
        if let Some(registry) = strong {
            registry.dispatch(window_id, timestamp_milliseconds);
        }
    }

    fn dispatch(&self, window_id: u64, timestamp_milliseconds: u64) {
        let strong = {
            let mut map = self.targets.borrow_mut();
            match map.get(&window_id).and_then(Weak::upgrade) {
                Some(target) => Some(target),
                None => {
                    map.remove(&window_id);
                    None
                }
            }
        };
        if let Some(target) = strong {
            target.on_choreographer_frame(timestamp_milliseconds);
        }
    }
}

struct ChoreographerToken {
    registry: Weak<FrameTargetRegistry>,
    window_id: u64,
}

unsafe extern "C" fn choreographer_trampoline(frame_time_nanoseconds: i64, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` was created via `Box::into_raw` in `post_choreographer_frame` and is
    // invoked at most once by `AChoreographer`.
    let token = unsafe { Box::from_raw(data.cast::<ChoreographerToken>()) };
    let timestamp_milliseconds = if frame_time_nanoseconds > 0 {
        (frame_time_nanoseconds as u64) / 1_000_000
    } else {
        monotonic_ms()
    };
    if let Some(registry) = token.registry.upgrade() {
        registry.dispatch(token.window_id, timestamp_milliseconds);
    }
}

/// API 24–28 legacy `AChoreographer_frameCallback` trampoline (`c_long` frame time).
unsafe extern "C" fn choreographer_trampoline_legacy(
    frame_time_nanoseconds: libc::c_long,
    data: *mut c_void,
) {
    // On 32-bit Android ABIs, `long` overflows ~2.1s in nanoseconds; fall back to `monotonic_ms()`.
    #[cfg(target_pointer_width = "64")]
    let converted_nanoseconds: i64 = frame_time_nanoseconds;
    #[cfg(not(target_pointer_width = "64"))]
    let converted_nanoseconds: i64 = {
        let _ = frame_time_nanoseconds;
        0
    };
    unsafe { choreographer_trampoline(converted_nanoseconds, data) };
}

/// Posts a VSync frame callback via `AChoreographer_postFrameCallback64` (API 29+) or falls back
/// to `AChoreographer_postFrameCallback` / `AChoreographer_postFrameCallbackDelayed` (API 24–28).
///
/// Returns `true` if posted to `AChoreographer`, or `false` if `AChoreographer` is unavailable
/// on this thread (caller clears `frame_scheduled` and posts a fallback tick via [`AndroidWaker`]).
pub fn post_choreographer_frame(
    registry: &Rc<FrameTargetRegistry>,
    window_id: u64,
    delay: Option<Duration>,
) -> bool {
    let Some(symbols) = ndk::symbols() else {
        return false;
    };
    let Some(get_instance) = symbols.choreographer_get_instance else {
        return false;
    };
    let choreographer = unsafe { get_instance() };
    if choreographer.is_null() {
        return false;
    }

    let token = Box::new(ChoreographerToken {
        registry: Rc::downgrade(registry),
        window_id,
    });
    let raw_token = Box::into_raw(token).cast::<c_void>();

    if let Some(delay_duration) = delay
        && !delay_duration.is_zero()
    {
        if let Some(post_delayed) = symbols.choreographer_post_delayed_callback64 {
            let delay_milliseconds = delay_duration.as_millis().min(u32::MAX as u128) as u32;
            unsafe {
                post_delayed(
                    choreographer,
                    Some(choreographer_trampoline),
                    raw_token,
                    delay_milliseconds,
                )
            };
            return true;
        }
        if let Some(post_delayed) = symbols.choreographer_post_delayed_callback {
            let delay_milliseconds =
                delay_duration.as_millis().min(libc::c_long::MAX as u128) as libc::c_long;
            unsafe {
                post_delayed(
                    choreographer,
                    Some(choreographer_trampoline_legacy),
                    raw_token,
                    delay_milliseconds,
                )
            };
            return true;
        }
    }

    if let Some(post_callback) = symbols.choreographer_post_callback64 {
        unsafe { post_callback(choreographer, Some(choreographer_trampoline), raw_token) };
        return true;
    }

    if let Some(post_callback) = symbols.choreographer_post_callback {
        unsafe {
            post_callback(
                choreographer,
                Some(choreographer_trampoline_legacy),
                raw_token,
            )
        };
        return true;
    }

    // Reclaim token if symbol was missing.
    let _ = unsafe { Box::from_raw(raw_token.cast::<ChoreographerToken>()) };
    false
}

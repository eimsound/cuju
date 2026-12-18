//! Native macOS AppKit / CoreFoundation / GCD platform shell implementing
//! [`cuju_platform::Platform`], [`cuju_platform::PlatformWaker`], and [`cuju_platform::Clipboard`].

use core::ffi::c_void;
use core::ptr;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use cuju_platform::{
    Clipboard, Platform, PlatformCaps, PlatformError, PlatformWaker, SystemAppearance,
    WindowConfig, WindowEvents,
};

use crate::abi::{CGPoint, Class, Id, NSUInteger, Sel, appkit};
use crate::objc::{
    AutoreleasePool, ClassBuilder, NIL, NO, ObjectPtr, YES, get_class, msg_bool, msg_bool_1,
    msg_bool_2, msg_f64, msg_id, msg_id_1, msg_id_4, msg_int, msg_ns_event_other, msg_uint,
    msg_void, msg_void_1, msg_void_2, msg_void_4, nsstring_from_str, nsstring_to_string, sel,
};
use crate::window::MacWindow;

type CFRunLoopRef = *mut c_void;
type CFRunLoopTimerRef = *mut c_void;
type CFStringRef = *const c_void;
type DispatchQueueT = *mut c_void;

#[repr(C)]
struct CFRunLoopTimerContext {
    version: isize,
    info: *mut c_void,
    retain: Option<unsafe extern "C" fn(*const c_void) -> *const c_void>,
    release: Option<unsafe extern "C" fn(*const c_void)>,
    copy_description: Option<unsafe extern "C" fn(*const c_void) -> CFStringRef>,
}

unsafe extern "C" {
    static _dispatch_main_q: c_void;
    static kCFRunLoopCommonModes: CFStringRef;
    static kCFRunLoopDefaultMode: CFStringRef;

    fn dispatch_async_f(
        queue: DispatchQueueT,
        context: *mut c_void,
        work: unsafe extern "C" fn(*mut c_void),
    );
    fn CFRunLoopGetMain() -> CFRunLoopRef;
    fn CFRunLoopWakeUp(run_loop: CFRunLoopRef);
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFRunLoopTimerCreate(
        allocator: *const c_void,
        fire_date: f64,
        interval: f64,
        flags: usize,
        order: isize,
        callout: unsafe extern "C" fn(CFRunLoopTimerRef, *mut c_void),
        context: *mut CFRunLoopTimerContext,
    ) -> CFRunLoopTimerRef;
    fn CFRunLoopAddTimer(run_loop: CFRunLoopRef, timer: CFRunLoopTimerRef, mode: CFStringRef);
    fn CFRunLoopTimerInvalidate(timer: CFRunLoopTimerRef);
    fn CFRelease(object: *const c_void);
}

#[inline]
fn dispatch_main_queue() -> DispatchQueueT {
    (&raw const _dispatch_main_q) as *mut c_void
}

type TaskQueue = Arc<Mutex<VecDeque<Box<dyn FnOnce() + Send>>>>;

/// Thread-safe main-thread task queue & run-loop waker backed by `dispatch_async_f` +
/// `CFRunLoopWakeUp`.
pub struct MacWaker {
    queue: TaskQueue,
    scheduled: Arc<AtomicBool>,
}

impl MacWaker {
    pub(crate) fn new() -> Self {
        Self {
            queue: Arc::new(Mutex::new(VecDeque::new())),
            scheduled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Drains and runs all queued main-thread closures.
    pub(crate) fn drain_on_main(&self) {
        loop {
            let next = {
                let Ok(mut queue) = self.queue.lock() else {
                    return;
                };
                queue.pop_front()
            };
            let Some(task) = next else {
                break;
            };
            task();
        }
    }

    fn schedule_main_drain(&self) {
        if self
            .scheduled
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let context = Box::into_raw(Box::new((
                Arc::clone(&self.queue),
                Arc::clone(&self.scheduled),
            )));
            unsafe {
                dispatch_async_f(
                    dispatch_main_queue(),
                    context.cast::<c_void>(),
                    drain_main_trampoline,
                );
                let run_loop = CFRunLoopGetMain();
                if !run_loop.is_null() {
                    CFRunLoopWakeUp(run_loop);
                }
            }
        } else {
            unsafe {
                let run_loop = CFRunLoopGetMain();
                if !run_loop.is_null() {
                    CFRunLoopWakeUp(run_loop);
                }
            }
        }
    }
}

/// Posts a synthetic `NSEventTypeApplicationDefined` (type 15) event to `NSApp` so a blocked
/// `[NSApp nextEventMatchingMask:NSEventMaskAny untilDate:distantFuture ...]` unblocks immediately.
unsafe fn post_wakeup_ns_event() {
    let _pool = AutoreleasePool::new();
    let application_class = get_class(c"NSApplication");
    let event_class = get_class(c"NSEvent");
    if application_class.is_null() || event_class.is_null() {
        return;
    }
    let application = unsafe { msg_id(application_class, sel(c"sharedApplication")) };
    if application.is_null() {
        return;
    }
    let event = unsafe {
        msg_ns_event_other(
            event_class,
            sel(c"otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:"),
            appkit::EVENT_TYPE_APPLICATION_DEFINED,
            CGPoint::ZERO,
            0usize,
            0.0f64,
            0isize,
            NIL,
            0i16,
            0isize,
            0isize,
        )
    };
    if !event.is_null() {
        unsafe {
            msg_void_2(application, sel(c"postEvent:atStart:"), event, NO);
        }
    }
}

unsafe extern "C" fn drain_main_trampoline(context: *mut c_void) {
    if context.is_null() {
        return;
    }
    let _pool = AutoreleasePool::new();
    let (queue, scheduled) =
        unsafe { *Box::from_raw(context.cast::<(TaskQueue, Arc<AtomicBool>)>()) };
    scheduled.store(false, Ordering::Release);
    loop {
        let next = {
            let Ok(mut locked_queue) = queue.lock() else {
                break;
            };
            locked_queue.pop_front()
        };
        let Some(task) = next else {
            break;
        };
        task();
    }
    unsafe { post_wakeup_ns_event() };
}

impl PlatformWaker for MacWaker {
    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        {
            let mut queue = self.queue.lock().map_err(|_| {
                PlatformError::Backend(String::from("macOS waker queue lock poisoned"))
            })?;
            queue.push_back(task);
        }
        self.schedule_main_drain();
        Ok(())
    }

    fn wake(&self) -> Result<(), PlatformError> {
        self.schedule_main_drain();
        Ok(())
    }
}

/// Schedules a one-shot `CFRunLoopTimer` on the main run loop to invoke `callback` after `delay`.
pub(crate) fn schedule_main_timer(delay: Duration, callback: Box<dyn FnOnce() + Send>) {
    let fire_at = unsafe { CFAbsoluteTimeGetCurrent() } + delay.as_secs_f64();
    let info = Box::into_raw(Box::new(Some(callback))).cast::<c_void>();
    let mut context = CFRunLoopTimerContext {
        version: 0,
        info,
        retain: None,
        release: Some(timer_release),
        copy_description: None,
    };
    unsafe {
        let timer = CFRunLoopTimerCreate(
            ptr::null(),
            fire_at,
            0.0,
            0,
            0,
            timer_callout,
            &raw mut context,
        );
        if timer.is_null() {
            let _ = Box::from_raw(info.cast::<Option<Box<dyn FnOnce() + Send>>>());
            return;
        }
        let run_loop = CFRunLoopGetMain();
        if !run_loop.is_null() {
            CFRunLoopAddTimer(run_loop, timer, kCFRunLoopCommonModes);
        }
        CFRelease(timer.cast::<c_void>());
    }
}

unsafe extern "C" fn timer_callout(timer: CFRunLoopTimerRef, info: *mut c_void) {
    let _pool = AutoreleasePool::new();
    if !info.is_null() {
        let slot = unsafe { &mut *info.cast::<Option<Box<dyn FnOnce() + Send>>>() };
        if let Some(callback) = slot.take() {
            callback();
        }
    }
    if !timer.is_null() {
        unsafe { CFRunLoopTimerInvalidate(timer) };
    }
}

unsafe extern "C" fn timer_release(info: *const c_void) {
    if !info.is_null() {
        let _ =
            unsafe { Box::from_raw(info.cast_mut().cast::<Option<Box<dyn FnOnce() + Send>>>()) };
    }
}

/// Native macOS `NSPasteboard` clipboard implementing [`cuju_platform::Clipboard`].
pub struct MacClipboard {
    pasteboard: ObjectPtr,
    plain_text_type: ObjectPtr,
}

impl MacClipboard {
    /// Connects to `[NSPasteboard generalPasteboard]`.
    pub fn general() -> Result<Self, PlatformError> {
        let _pool = AutoreleasePool::new();
        let pasteboard_class = get_class(c"NSPasteboard");
        if pasteboard_class.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "AppKit NSPasteboard class unavailable",
            )));
        }
        let pasteboard = unsafe {
            let raw = msg_id(pasteboard_class, sel(c"generalPasteboard"));
            ObjectPtr::retain(raw)
        }
        .ok_or_else(|| {
            PlatformError::InitializationFailed(String::from(
                "NSPasteboard.generalPasteboard returned nil",
            ))
        })?;
        let plain_text_type = nsstring_from_str("public.utf8-plain-text").ok_or_else(|| {
            PlatformError::InitializationFailed(String::from(
                "failed to allocate NSPasteboardTypeString UTI",
            ))
        })?;
        Ok(Self {
            pasteboard,
            plain_text_type,
        })
    }
}

impl Clipboard for MacClipboard {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError> {
        let _pool = AutoreleasePool::new();
        unsafe {
            let ns_string = msg_id_1(
                self.pasteboard.as_ptr(),
                sel(c"stringForType:"),
                self.plain_text_type.as_ptr(),
            );
            if ns_string.is_null() {
                Ok(None)
            } else {
                Ok(Some(nsstring_to_string(ns_string)))
            }
        }
    }

    fn set_text(&mut self, text: &str) -> Result<(), PlatformError> {
        let _pool = AutoreleasePool::new();
        let value = nsstring_from_str(text).ok_or_else(|| {
            PlatformError::Backend(String::from("failed to allocate NSString for clipboard"))
        })?;
        unsafe {
            let _ = msg_int(self.pasteboard.as_ptr(), sel(c"clearContents"));
            let succeeded = msg_bool_2(
                self.pasteboard.as_ptr(),
                sel(c"setString:forType:"),
                value.as_ptr(),
                self.plain_text_type.as_ptr(),
            );
            if succeeded {
                Ok(())
            } else {
                Err(PlatformError::Backend(String::from(
                    "NSPasteboard.setString:forType: returned NO",
                )))
            }
        }
    }
}

/// Reads the current macOS appearance settings (`dark`, `high_contrast`, `reduced_motion`,
/// sRGB `accent_rgba8`).
pub fn read_system_appearance() -> SystemAppearance {
    let _pool = AutoreleasePool::new();
    unsafe {
        let application_class = get_class(c"NSApplication");
        let application = if application_class.is_null() {
            NIL
        } else {
            msg_id(application_class, sel(c"sharedApplication"))
        };

        let dark = if !application.is_null() {
            let effective_appearance = msg_id(application, sel(c"effectiveAppearance"));
            if !effective_appearance.is_null() {
                let name = msg_id(effective_appearance, sel(c"name"));
                nsstring_to_string(name).contains("Dark")
            } else {
                false
            }
        } else {
            false
        };

        let workspace_class = get_class(c"NSWorkspace");
        let workspace = if workspace_class.is_null() {
            NIL
        } else {
            msg_id(workspace_class, sel(c"sharedWorkspace"))
        };
        let high_contrast = !workspace.is_null()
            && msg_bool(
                workspace,
                sel(c"accessibilityDisplayShouldIncreaseContrast"),
            );
        let reduced_motion = !workspace.is_null()
            && msg_bool(workspace, sel(c"accessibilityDisplayShouldReduceMotion"));

        let mut accent_rgba8 = 0x007A_FFFFu32; // macOS default system blue fallback
        let color_class = get_class(c"NSColor");
        let color_space_class = get_class(c"NSColorSpace");
        if !color_class.is_null() && !color_space_class.is_null() {
            let accent = msg_id(color_class, sel(c"controlAccentColor"));
            let srgb = msg_id(color_space_class, sel(c"sRGBColorSpace"));
            if !accent.is_null() && !srgb.is_null() {
                let converted = msg_id_1(accent, sel(c"colorUsingColorSpace:"), srgb);
                if !converted.is_null() {
                    let red = (msg_f64(converted, sel(c"redComponent")).clamp(0.0, 1.0) * 255.0)
                        .round() as u32;
                    let green = (msg_f64(converted, sel(c"greenComponent")).clamp(0.0, 1.0) * 255.0)
                        .round() as u32;
                    let blue = (msg_f64(converted, sel(c"blueComponent")).clamp(0.0, 1.0) * 255.0)
                        .round() as u32;
                    accent_rgba8 = (red << 24) | (green << 16) | (blue << 8) | 0xFF;
                }
            }
        }

        SystemAppearance {
            dark,
            high_contrast,
            reduced_motion,
            accent_rgba8,
        }
    }
}

/// Opens a URL using `[NSWorkspace sharedWorkspace] openURL:`.
pub fn open_url(url: &str) -> Result<(), PlatformError> {
    let _pool = AutoreleasePool::new();
    let ns_string = nsstring_from_str(url).ok_or_else(|| {
        PlatformError::InvalidArgument(String::from("failed to build URL string"))
    })?;
    let url_class = get_class(c"NSURL");
    let workspace_class = get_class(c"NSWorkspace");
    if url_class.is_null() || workspace_class.is_null() {
        return Err(PlatformError::Unsupported(String::from(
            "AppKit NSWorkspace unavailable",
        )));
    }
    unsafe {
        let ns_url = msg_id_1(url_class, sel(c"URLWithString:"), ns_string.as_ptr());
        if ns_url.is_null() {
            return Err(PlatformError::InvalidArgument(format!(
                "invalid URL: {url}"
            )));
        }
        let workspace = msg_id(workspace_class, sel(c"sharedWorkspace"));
        let opened = msg_bool_1(workspace, sel(c"openURL:"), ns_url);
        if opened {
            Ok(())
        } else {
            Err(PlatformError::Backend(format!(
                "NSWorkspace.openURL failed for {url}"
            )))
        }
    }
}

// ---- Appearance & Application Delegate ObjC Classes ----

type AppearanceCallback = Arc<dyn Fn(SystemAppearance) + Send + Sync>;

static APPEARANCE_CALLBACK: Mutex<Option<AppearanceCallback>> = Mutex::new(None);
static APPEARANCE_OBSERVER_CLASS: OnceLock<usize> = OnceLock::new();
static APP_DELEGATE_CLASS: OnceLock<usize> = OnceLock::new();

fn appearance_observer_class() -> Class {
    let raw = *APPEARANCE_OBSERVER_CLASS.get_or_init(|| {
        if let Some(mut builder) = ClassBuilder::new(c"NSObject", c"CujuAppearanceObserver") {
            unsafe {
                builder.add_method(
                    sel(c"cujuAppearanceChanged:"),
                    cuju_appearance_changed as *const c_void,
                    c"v@:@",
                );
            }
            builder.register() as usize
        } else {
            get_class(c"CujuAppearanceObserver") as usize
        }
    });
    raw as Class
}

unsafe extern "C" fn cuju_appearance_changed(_self: Id, _selector: Sel, _notification: Id) {
    let _pool = AutoreleasePool::new();
    let current = read_system_appearance();
    if let Ok(guard) = APPEARANCE_CALLBACK.lock()
        && let Some(callback) = guard.as_ref()
    {
        callback(current);
    }
}

fn app_delegate_class() -> Class {
    let raw = *APP_DELEGATE_CLASS.get_or_init(|| {
        if let Some(mut builder) = ClassBuilder::new(c"NSObject", c"CujuAppDelegate") {
            unsafe {
                builder.add_method(
                    sel(c"applicationShouldTerminateAfterLastWindowClosed:"),
                    app_should_terminate_after_last_window_closed as *const c_void,
                    c"c@:@",
                );
                builder.add_method(
                    sel(c"applicationDidFinishLaunching:"),
                    app_did_finish_launching as *const c_void,
                    c"v@:@",
                );
            }
            builder.register() as usize
        } else {
            get_class(c"CujuAppDelegate") as usize
        }
    });
    raw as Class
}

unsafe extern "C" fn app_should_terminate_after_last_window_closed(
    _self: Id,
    _selector: Sel,
    _application: Id,
) -> i8 {
    NO
}

unsafe extern "C" fn app_did_finish_launching(_self: Id, _selector: Sel, _notification: Id) {
    let _pool = AutoreleasePool::new();
    let application_class = get_class(c"NSApplication");
    if !application_class.is_null() {
        unsafe {
            let application = msg_id(application_class, sel(c"sharedApplication"));
            if !application.is_null() {
                msg_void_1(application, sel(c"activateIgnoringOtherApps:"), YES);
            }
        }
    }
}

/// Native macOS [`Platform`] backed by `NSApplication`, `CFRunLoop`, GCD, and `NSPasteboard`.
pub struct MacPlatform {
    ns_application: Id,
    app_delegate: Option<ObjectPtr>,
    appearance_observer: Option<ObjectPtr>,
    waker: Arc<MacWaker>,
    clipboard: Option<MacClipboard>,
    next_window_id: AtomicU64,
    quit_requested: bool,
}

impl MacPlatform {
    /// Initializes `NSApplication`, sets regular activation policy, installs the delegate and
    /// system appearance observer, and connects the general `NSPasteboard`.
    pub fn new() -> Result<Self, PlatformError> {
        let _pool = AutoreleasePool::new();
        let application_class = get_class(c"NSApplication");
        if application_class.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "AppKit NSApplication class not found",
            )));
        }

        let ns_application = unsafe { msg_id(application_class, sel(c"sharedApplication")) };
        if ns_application.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "NSApplication.sharedApplication returned nil",
            )));
        }

        unsafe {
            let _ = msg_bool_1(
                ns_application,
                sel(c"setActivationPolicy:"),
                appkit::ACTIVATION_POLICY_REGULAR,
            );
        }

        let delegate_class = app_delegate_class();
        let app_delegate = if !delegate_class.is_null() {
            unsafe {
                let raw = msg_id(msg_id(delegate_class, sel(c"alloc")), sel(c"init"));
                let delegate = ObjectPtr::from_owned(raw);
                if let Some(ref delegate_object) = delegate {
                    msg_void_1(
                        ns_application,
                        sel(c"setDelegate:"),
                        delegate_object.as_ptr(),
                    );
                }
                delegate
            }
        } else {
            None
        };

        unsafe {
            msg_void(ns_application, sel(c"finishLaunching"));
        }

        let clipboard = MacClipboard::general().ok();
        let waker = Arc::new(MacWaker::new());

        Ok(Self {
            ns_application,
            app_delegate,
            appearance_observer: None,
            waker,
            clipboard,
            next_window_id: AtomicU64::new(1),
            quit_requested: false,
        })
    }

    /// Registers a callback invoked whenever macOS dark mode, high-contrast, reduced-motion, or
    /// accent color changes.
    pub fn observe_appearance<F>(&mut self, callback: F)
    where
        F: Fn(SystemAppearance) + Send + Sync + 'static,
    {
        let _pool = AutoreleasePool::new();
        if let Ok(mut slot) = APPEARANCE_CALLBACK.lock() {
            *slot = Some(Arc::new(callback));
        }
        if self.appearance_observer.is_some() {
            return;
        }
        let observer_class = appearance_observer_class();
        if observer_class.is_null() {
            return;
        }
        unsafe {
            let observer =
                ObjectPtr::from_owned(msg_id(msg_id(observer_class, sel(c"alloc")), sel(c"init")));
            let Some(observer) = observer else {
                return;
            };
            let observer_selector = sel(c"cujuAppearanceChanged:");

            let distributed_center_class = get_class(c"NSDistributedNotificationCenter");
            if !distributed_center_class.is_null() {
                let center = msg_id(distributed_center_class, sel(c"defaultCenter"));
                if let Some(name) = nsstring_from_str("AppleInterfaceThemeChangedNotification") {
                    msg_void_4(
                        center,
                        sel(c"addObserver:selector:name:object:"),
                        observer.as_ptr(),
                        observer_selector,
                        name.as_ptr(),
                        NIL,
                    );
                }
            }

            let workspace_class = get_class(c"NSWorkspace");
            if !workspace_class.is_null() {
                let workspace = msg_id(workspace_class, sel(c"sharedWorkspace"));
                let center = msg_id(workspace, sel(c"notificationCenter"));
                if let Some(name) =
                    nsstring_from_str("NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification")
                {
                    msg_void_4(
                        center,
                        sel(c"addObserver:selector:name:object:"),
                        observer.as_ptr(),
                        observer_selector,
                        name.as_ptr(),
                        NIL,
                    );
                }
            }

            let notification_center_class = get_class(c"NSNotificationCenter");
            if !notification_center_class.is_null() {
                let center = msg_id(notification_center_class, sel(c"defaultCenter"));
                if let Some(name) = nsstring_from_str("NSSystemColorsDidChangeNotification") {
                    msg_void_4(
                        center,
                        sel(c"addObserver:selector:name:object:"),
                        observer.as_ptr(),
                        observer_selector,
                        name.as_ptr(),
                        NIL,
                    );
                }
            }

            self.appearance_observer = Some(observer);
        }
    }

    /// Pumps one AppKit event loop turn (waiting up to `timeout_milliseconds`; negative waits
    /// until the next event or waker signal), returning `Ok(false)` once [`Platform::quit`] is
    /// requested.
    pub fn poll_once(&mut self, timeout_milliseconds: i32) -> Result<bool, PlatformError> {
        let _pool = AutoreleasePool::new();
        self.waker.drain_on_main();
        if self.quit_requested {
            return Ok(false);
        }

        unsafe {
            let date_class = get_class(c"NSDate");
            let until = if timeout_milliseconds < 0 {
                msg_id(date_class, sel(c"distantFuture"))
            } else if timeout_milliseconds == 0 {
                msg_id(date_class, sel(c"distantPast"))
            } else {
                let seconds = f64::from(timeout_milliseconds) / 1000.0;
                msg_id_1(date_class, sel(c"dateWithTimeIntervalSinceNow:"), seconds)
            };

            let mode = kCFRunLoopDefaultMode as Id;
            // NSEventMaskAny = usize::MAX
            let event = msg_id_4(
                self.ns_application,
                sel(c"nextEventMatchingMask:untilDate:inMode:dequeue:"),
                NSUInteger::MAX,
                until,
                mode,
                YES,
            );
            if !event.is_null() {
                let event_type = msg_uint(event, sel(c"type"));
                if event_type != appkit::EVENT_TYPE_APPLICATION_DEFINED {
                    msg_void_1(self.ns_application, sel(c"sendEvent:"), event);
                    msg_void(self.ns_application, sel(c"updateWindows"));
                }
            }
        }

        self.waker.drain_on_main();
        Ok(!self.quit_requested)
    }

    /// Opens an external URL via `NSWorkspace`.
    pub fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        open_url(url)
    }
}

impl Drop for MacPlatform {
    fn drop(&mut self) {
        let _pool = AutoreleasePool::new();
        if let Some(observer) = self.appearance_observer.take() {
            unsafe {
                let distributed_center_class = get_class(c"NSDistributedNotificationCenter");
                if !distributed_center_class.is_null() {
                    let center = msg_id(distributed_center_class, sel(c"defaultCenter"));
                    msg_void_1(center, sel(c"removeObserver:"), observer.as_ptr());
                }
                let workspace_class = get_class(c"NSWorkspace");
                if !workspace_class.is_null() {
                    let workspace = msg_id(workspace_class, sel(c"sharedWorkspace"));
                    let center = msg_id(workspace, sel(c"notificationCenter"));
                    msg_void_1(center, sel(c"removeObserver:"), observer.as_ptr());
                }
                let notification_center_class = get_class(c"NSNotificationCenter");
                if !notification_center_class.is_null() {
                    let center = msg_id(notification_center_class, sel(c"defaultCenter"));
                    msg_void_1(center, sel(c"removeObserver:"), observer.as_ptr());
                }
            }
        }
        if let Ok(mut slot) = APPEARANCE_CALLBACK.lock() {
            *slot = None;
        }
        if self.app_delegate.is_some() && !self.ns_application.is_null() {
            unsafe {
                msg_void_1(self.ns_application, sel(c"setDelegate:"), NIL);
            }
        }
        self.app_delegate = None;
    }
}

impl Platform for MacPlatform {
    type Window = MacWindow;

    fn capabilities(&self) -> PlatformCaps {
        PlatformCaps::ACCESSIBILITY
            | PlatformCaps::FRACTIONAL_SCALE
            | PlatformCaps::SERVER_DECORATION
            | PlatformCaps::CLIPBOARD
            | PlatformCaps::FILE_CHOOSER
            | PlatformCaps::WINDOW_BLUR
    }

    fn create_window(
        &mut self,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
    ) -> Result<Self::Window, PlatformError> {
        let id = self.next_window_id.fetch_add(1, Ordering::Relaxed);
        MacWindow::new(id, config, events, Arc::clone(&self.waker))
    }

    fn appearance(&self) -> SystemAppearance {
        read_system_appearance()
    }

    fn waker(&self) -> Arc<dyn PlatformWaker> {
        Arc::clone(&self.waker) as Arc<dyn PlatformWaker>
    }

    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        self.waker.post(task)
    }

    fn run(&mut self) -> Result<(), PlatformError> {
        self.quit_requested = false;
        while !self.quit_requested {
            if !self.poll_once(-1)? {
                break;
            }
        }
        Ok(())
    }

    fn quit(&mut self) {
        self.quit_requested = true;
        let _ = self.waker.wake();
        unsafe { post_wakeup_ns_event() };
    }

    fn clipboard(&mut self) -> Option<&mut dyn Clipboard> {
        self.clipboard
            .as_mut()
            .map(|clipboard| clipboard as &mut dyn Clipboard)
    }
}

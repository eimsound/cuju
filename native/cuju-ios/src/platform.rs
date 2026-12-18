//! iOS / iPadOS `UIApplication` / `UISceneSession` platform shell, main-thread `Weak` window
//! registry, `IosWaker` (`dispatch_async_f` + `CFRunLoopWakeUp`), `UITraitCollection` appearance
//! observer, `UIPasteboard` clipboard, `openURL`, and `CFRunLoopTimer` delayed frame scheduling.

use core::cell::RefCell;
use core::ffi::c_void;
use core::ptr;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::CString;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cuju_platform::{
    Clipboard, Platform, PlatformCaps, PlatformError, PlatformWaker, SurfaceSize, SystemAppearance,
    WindowConfig, WindowEvents,
};

use crate::abi::{CGFloat, uikit};
use crate::layout::{SafeAreaInsets, SceneLifecycleState, SceneRegistryState, dynamic_type_text_scale};
use crate::objc::{
    AutoreleasePool, Id, NIL, ObjCBool, ObjectPtr, get_class, msg_send, nsstring_from_str,
    nsstring_to_string, responds_to_selector, sel,
};
use crate::window::{IosWindow, WindowShared};

#[repr(C)]
struct CFRunLoopTimerContext {
    version: isize,
    info: *mut c_void,
    retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    release: Option<extern "C" fn(*const c_void)>,
    copy_description: Option<extern "C" fn(*const c_void) -> *const c_void>,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: *const c_void;
    pub(crate) static kCFRunLoopCommonModes: *const c_void;

    fn CFRelease(cf: *const c_void);
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFRunLoopWakeUp(rl: *mut c_void);
    fn CFRunLoopStop(rl: *mut c_void);
    fn CFRunLoopRunInMode(
        mode: *const c_void,
        seconds: f64,
        return_after_source_handled: bool,
    ) -> i32;
    fn CFRunLoopTimerCreate(
        allocator: *const c_void,
        fire_date: f64,
        interval: f64,
        flags: usize,
        order: isize,
        callout: extern "C" fn(*mut c_void, *mut c_void),
        context: *mut CFRunLoopTimerContext,
    ) -> *mut c_void;
    fn CFRunLoopAddTimer(rl: *mut c_void, timer: *mut c_void, mode: *const c_void);
    fn CFRunLoopRemoveTimer(rl: *mut c_void, timer: *mut c_void, mode: *const c_void);
    fn CFRunLoopTimerInvalidate(timer: *mut c_void);
}

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {
    fn UIAccessibilityIsReduceMotionEnabled() -> bool;
    pub(crate) fn UIAccessibilityIsReduceTransparencyEnabled() -> bool;
}

unsafe extern "C" {
    static mut _dispatch_main_q: c_void;
    fn dispatch_async_f(
        queue: *mut c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}

#[inline]
fn dispatch_main_queue() -> *mut c_void {
    &raw mut _dispatch_main_q
}

// ---- Main-thread Weak<RefCell<WindowShared>> registry (ZERO raw pointer UAF) ----

thread_local! {
    static WINDOW_REGISTRY: RefCell<BTreeMap<u64, Weak<RefCell<WindowShared>>>> =
        const { RefCell::new(BTreeMap::new()) };
    static NEXT_WINDOW_ID: RefCell<u64> = const { RefCell::new(1) };
}

pub(crate) fn alloc_window_id() -> u64 {
    NEXT_WINDOW_ID.with(|cell| {
        let mut next = cell.borrow_mut();
        let id = *next;
        *next = id.wrapping_add(1).max(1);
        id
    })
}

pub(crate) fn register_window(window_id: u64, weak: Weak<RefCell<WindowShared>>) {
    WINDOW_REGISTRY.with(|reg| {
        reg.borrow_mut().insert(window_id, weak);
    });
}

pub(crate) fn unregister_window(window_id: u64) {
    WINDOW_REGISTRY.with(|reg| {
        reg.borrow_mut().remove(&window_id);
    });
}

pub(crate) fn lookup_window(window_id: u64) -> Option<Rc<RefCell<WindowShared>>> {
    WINDOW_REGISTRY.with(|reg| {
        let map = reg.borrow();
        map.get(&window_id).and_then(Weak::upgrade)
    })
}

pub(crate) fn all_live_window_ids() -> Vec<u64> {
    WINDOW_REGISTRY.with(|reg| {
        let mut map = reg.borrow_mut();
        map.retain(|_, weak| weak.strong_count() > 0);
        map.keys().copied().collect()
    })
}

// ---- CFRunLoopTimer delayed frame scheduling ----

extern "C" fn delayed_frame_timer_callout(timer: *mut c_void, info: *mut c_void) {
    let window_id = info as usize as u64;
    if let Some(shared) = lookup_window(window_id) {
        let should_fire = {
            let mut st = shared.borrow_mut();
            if st.frame_timer == timer {
                st.frame_timer = ptr::null_mut();
            }
            !st.closed
        };
        if should_fire {
            crate::window::on_delayed_frame_timer(window_id);
        }
    }
    if !timer.is_null() {
        unsafe {
            CFRunLoopTimerInvalidate(timer);
            CFRelease(timer.cast::<c_void>());
        }
    }
}

pub(crate) fn schedule_delayed_frame_timer(window_id: u64, delay: Duration) -> *mut c_void {
    let fire_date = unsafe { CFAbsoluteTimeGetCurrent() } + delay.as_secs_f64().max(0.0);
    let mut ctx = CFRunLoopTimerContext {
        version: 0,
        info: window_id as usize as *mut c_void,
        retain: None,
        release: None,
        copy_description: None,
    };
    let timer = unsafe {
        CFRunLoopTimerCreate(
            ptr::null(),
            fire_date,
            0.0,
            0,
            0,
            delayed_frame_timer_callout,
            &raw mut ctx,
        )
    };
    if !timer.is_null() {
        let main_rl = unsafe { CFRunLoopGetMain() };
        if !main_rl.is_null() {
            unsafe { CFRunLoopAddTimer(main_rl, timer, kCFRunLoopCommonModes) };
        }
    }
    timer
}

pub(crate) fn cancel_delayed_frame_timer(timer: *mut c_void) {
    if timer.is_null() {
        return;
    }
    let main_rl = unsafe { CFRunLoopGetMain() };
    unsafe {
        if !main_rl.is_null() {
            CFRunLoopRemoveTimer(main_rl, timer, kCFRunLoopCommonModes);
        }
        CFRunLoopTimerInvalidate(timer);
        CFRelease(timer.cast::<c_void>());
    }
}

// ---- Thread-safe IosWaker (`dispatch_async_f` + `CFRunLoopWakeUp`) ----

struct WakerInner {
    queue: Mutex<VecDeque<Box<dyn FnOnce() + Send>>>,
    scheduled: AtomicBool,
    main_run_loop: usize,
}

impl WakerInner {
    fn drain_on_main_thread(&self) {
        self.scheduled.store(false, Ordering::Release);
        loop {
            let batch: Vec<Box<dyn FnOnce() + Send>> = match self.queue.lock() {
                Ok(mut q) => q.drain(..).collect(),
                Err(_) => break,
            };
            if batch.is_empty() {
                break;
            }
            let _pool = AutoreleasePool::push();
            for task in batch {
                task();
            }
        }
    }
}

extern "C" fn waker_main_queue_trampoline(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    // Reclaims the +1 Arc reference transferred by `IosWaker::post`.
    let inner = unsafe { Arc::from_raw(ctx as *const WakerInner) };
    inner.drain_on_main_thread();
}

/// Thread-safe [`PlatformWaker`] dispatching closures onto the iOS main queue via
/// `dispatch_async_f` and waking the main `CFRunLoop`.
#[derive(Clone)]
pub struct IosWaker {
    inner: Arc<WakerInner>,
}

impl IosWaker {
    fn new() -> Self {
        let main_rl = unsafe { CFRunLoopGetMain() } as usize;
        Self {
            inner: Arc::new(WakerInner {
                queue: Mutex::new(VecDeque::new()),
                scheduled: AtomicBool::new(false),
                main_run_loop: main_rl,
            }),
        }
    }

    /// Drains any pending posted closures synchronously on the main thread.
    pub fn drain_tasks(&self) {
        self.inner.drain_on_main_thread();
    }

    fn wake_run_loop(&self) {
        let rl = self.inner.main_run_loop as *mut c_void;
        if !rl.is_null() {
            unsafe { CFRunLoopWakeUp(rl) };
        }
    }
}

impl PlatformWaker for IosWaker {
    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        {
            let mut q = self.inner.queue.lock().map_err(|_| {
                PlatformError::Backend(String::from("IosWaker queue mutex poisoned"))
            })?;
            q.push_back(task);
        }
        if self
            .inner
            .scheduled
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let raw = Arc::into_raw(Arc::clone(&self.inner)) as *mut c_void;
            unsafe {
                dispatch_async_f(dispatch_main_queue(), raw, waker_main_queue_trampoline);
            }
        }
        self.wake_run_loop();
        Ok(())
    }

    fn wake(&self) -> Result<(), PlatformError> {
        self.wake_run_loop();
        Ok(())
    }
}

// ---- System appearance & Dynamic Type reader ----

/// Reads current iOS dark mode, high contrast, reduced motion, accent/tint color, and Dynamic Type
/// text scale factor from `UITraitCollection` and `UIAccessibility`.
pub(crate) fn read_system_appearance(ui_window: Option<Id>) -> (SystemAppearance, f32) {
    let _pool = AutoreleasePool::push();

    let mut dark = false;
    let mut high_contrast = false;
    let mut text_scale = 1.0f32;

    let mut trait_coll: Id = NIL;
    if let Some(win) = ui_window
        && !win.is_null()
        && unsafe { responds_to_selector(win, sel(c"traitCollection")) }
    {
        trait_coll = unsafe { msg_send!(win, sel(c"traitCollection") => Id) };
    }
    if trait_coll.is_null() {
        let cls = get_class(c"UITraitCollection");
        if !cls.is_null() {
            trait_coll = unsafe { msg_send!(cls, sel(c"currentTraitCollection") => Id) };
        }
    }

    if !trait_coll.is_null() {
        let style = unsafe { msg_send!(trait_coll, sel(c"userInterfaceStyle") => isize) };
        dark = style == uikit::USER_INTERFACE_STYLE_DARK;

        let contrast = unsafe { msg_send!(trait_coll, sel(c"accessibilityContrast") => isize) };
        high_contrast = contrast == uikit::ACCESSIBILITY_CONTRAST_HIGH;

        let cat_id = unsafe { msg_send!(trait_coll, sel(c"preferredContentSizeCategory") => Id) };
        if !cat_id.is_null() {
            let cat = unsafe { nsstring_to_string(cat_id) };
            text_scale = dynamic_type_text_scale(&cat);
        }
    }

    let reduced_motion = unsafe { UIAccessibilityIsReduceMotionEnabled() };

    // Default iOS systemBlue accent (#007AFF) if window tintColor cannot be queried.
    let mut accent_rgba8: u32 = 0x007A_FFFF;
    if let Some(win) = ui_window
        && !win.is_null()
    {
        let tint = unsafe { msg_send!(win, sel(c"tintColor") => Id) };
        if !tint.is_null() {
            let mut r: CGFloat = 0.0;
            let mut g: CGFloat = 0.0;
            let mut b: CGFloat = 0.0;
            let mut a: CGFloat = 1.0;
            let ok = unsafe {
                msg_send!(
                    tint,
                    sel(c"getRed:green:blue:alpha:"),
                    &raw mut r => *mut CGFloat,
                    &raw mut g => *mut CGFloat,
                    &raw mut b => *mut CGFloat,
                    &raw mut a => *mut CGFloat
                    => ObjCBool
                )
            };
            if ok {
                let to_u8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
                accent_rgba8 = (to_u8(r) << 24) | (to_u8(g) << 16) | (to_u8(b) << 8) | to_u8(a);
            }
        }
    }

    (
        SystemAppearance {
            dark,
            high_contrast,
            reduced_motion,
            accent_rgba8,
        },
        text_scale,
    )
}

/// Returns the first foreground active (or connected) `UIWindowScene*`, if any.
pub(crate) fn active_ui_window_scene() -> Option<ObjectPtr> {
    let _pool = AutoreleasePool::push();
    let app_cls = get_class(c"UIApplication");
    if app_cls.is_null() {
        return None;
    }
    let app = unsafe { msg_send!(app_cls, sel(c"sharedApplication") => Id) };
    if app.is_null() || !unsafe { responds_to_selector(app, sel(c"connectedScenes")) } {
        return None;
    }
    let scenes_set = unsafe { msg_send!(app, sel(c"connectedScenes") => Id) };
    if scenes_set.is_null() {
        return None;
    }
    let arr = unsafe { msg_send!(scenes_set, sel(c"allObjects") => Id) };
    if arr.is_null() {
        return None;
    }
    let count = unsafe { msg_send!(arr, sel(c"count") => usize) };
    let win_scene_cls = get_class(c"UIWindowScene");
    let mut fallback: Option<ObjectPtr> = None;

    for i in 0..count {
        let scene = unsafe { msg_send!(arr, sel(c"objectAtIndex:"), i => usize => Id) };
        if scene.is_null() {
            continue;
        }
        if !win_scene_cls.is_null() {
            let is_win_scene =
                unsafe { msg_send!(scene, sel(c"isKindOfClass:"), win_scene_cls => Id => ObjCBool) };
            if !is_win_scene {
                continue;
            }
        }
        let state = unsafe { msg_send!(scene, sel(c"activationState") => isize) };
        if state == uikit::SCENE_ACTIVATION_FOREGROUND_ACTIVE {
            return unsafe { ObjectPtr::from_retained(scene) };
        }
        if fallback.is_none() {
            fallback = unsafe { ObjectPtr::from_retained(scene) };
        }
    }
    fallback
}

// ---- UIPasteboard Clipboard ----

/// iOS clipboard backed by `UIPasteboard.generalPasteboard`.
#[derive(Default)]
pub struct IosClipboard;

impl Clipboard for IosClipboard {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError> {
        let _pool = AutoreleasePool::push();
        let cls = get_class(c"UIPasteboard");
        if cls.is_null() {
            return Ok(None);
        }
        let pb = unsafe { msg_send!(cls, sel(c"generalPasteboard") => Id) };
        if pb.is_null() {
            return Ok(None);
        }
        let ns_str = unsafe { msg_send!(pb, sel(c"string") => Id) };
        if ns_str.is_null() {
            Ok(None)
        } else {
            Ok(Some(unsafe { nsstring_to_string(ns_str) }))
        }
    }

    fn set_text(&mut self, text: &str) -> Result<(), PlatformError> {
        let _pool = AutoreleasePool::push();
        let cls = get_class(c"UIPasteboard");
        if cls.is_null() {
            return Err(PlatformError::Unsupported(String::from(
                "UIPasteboard class unavailable",
            )));
        }
        let pb = unsafe { msg_send!(cls, sel(c"generalPasteboard") => Id) };
        if pb.is_null() {
            return Err(PlatformError::Backend(String::from(
                "UIPasteboard.generalPasteboard returned nil",
            )));
        }
        let ns_text = nsstring_from_str(text).ok_or_else(|| {
            PlatformError::Backend(String::from("failed to allocate NSString for clipboard"))
        })?;
        unsafe {
            msg_send!(pb, sel(c"setString:"), ns_text.as_ptr() => Id => ());
        }
        Ok(())
    }
}

// ---- IosPlatform ----

/// Native iOS / iPadOS platform backend implementing [`cuju_platform::Platform`].
pub struct IosPlatform {
    waker: Arc<IosWaker>,
    clipboard: IosClipboard,
    scenes: SceneRegistryState,
    text_scale: f32,
    quit_requested: bool,
}

impl IosPlatform {
    /// Initializes the iOS / iPadOS platform backend and syncs connected `UIWindowScene`s.
    pub fn new() -> Result<Self, PlatformError> {
        let (_, text_scale) = read_system_appearance(None);
        let mut platform = Self {
            waker: Arc::new(IosWaker::new()),
            clipboard: IosClipboard,
            scenes: SceneRegistryState::new(),
            text_scale,
            quit_requested: false,
        };
        platform.sync_connected_scenes();
        Ok(platform)
    }

    /// Returns the multi-scene registry state for iPadOS Stage Manager / Split View windows.
    pub const fn scene_registry(&self) -> &SceneRegistryState {
        &self.scenes
    }

    /// Returns the most recently read Dynamic Type text scale factor (`1.0` for default `Large`).
    pub const fn text_scale(&self) -> f32 {
        self.text_scale
    }

    /// Synchronizes `UIApplication.sharedApplication.connectedScenes` into [`SceneRegistryState`].
    pub fn sync_connected_scenes(&mut self) {
        let _pool = AutoreleasePool::push();
        let app_cls = get_class(c"UIApplication");
        if app_cls.is_null() {
            return;
        }
        let app = unsafe { msg_send!(app_cls, sel(c"sharedApplication") => Id) };
        if app.is_null() || !unsafe { responds_to_selector(app, sel(c"connectedScenes")) } {
            return;
        }
        let set = unsafe { msg_send!(app, sel(c"connectedScenes") => Id) };
        if set.is_null() {
            return;
        }
        let arr = unsafe { msg_send!(set, sel(c"allObjects") => Id) };
        if arr.is_null() {
            return;
        }
        let count = unsafe { msg_send!(arr, sel(c"count") => usize) };
        let win_scene_cls = get_class(c"UIWindowScene");

        for i in 0..count {
            let scene = unsafe { msg_send!(arr, sel(c"objectAtIndex:"), i => usize => Id) };
            if scene.is_null() {
                continue;
            }
            if !win_scene_cls.is_null() {
                let ok = unsafe {
                    msg_send!(scene, sel(c"isKindOfClass:"), win_scene_cls => Id => ObjCBool)
                };
                if !ok {
                    continue;
                }
            }
            let session = unsafe { msg_send!(scene, sel(c"session") => Id) };
            let persistent_id = if !session.is_null() {
                let ns_id = unsafe { msg_send!(session, sel(c"persistentIdentifier") => Id) };
                unsafe { nsstring_to_string(ns_id) }
            } else {
                format!("scene-{i}")
            };

            let state_raw = unsafe { msg_send!(scene, sel(c"activationState") => isize) };
            let lifecycle = SceneLifecycleState::from_uikit_activation_state(state_raw);

            let screen = unsafe { msg_send!(scene, sel(c"screen") => Id) };
            let scale = if !screen.is_null() {
                (unsafe { msg_send!(screen, sel(c"scale") => CGFloat) }) as f32
            } else {
                2.0
            };

            let scene_id = if let Some(existing_id) = self.scenes.find_by_persistent_id(&persistent_id)
            {
                if let Some(rec) = self.scenes.get(existing_id) {
                    let size = rec.logical_size;
                    let safe_area = rec.safe_area;
                    self.scenes.update_geometry(existing_id, size, scale, safe_area);
                }
                existing_id
            } else {
                self.scenes.connect_scene(
                    persistent_id,
                    SurfaceSize {
                        width: 390,
                        height: 844,
                    },
                    scale,
                    SafeAreaInsets::ZERO,
                    "UICTContentSizeCategoryL",
                )
            };
            self.scenes.transition_state(scene_id, lifecycle);
        }
    }

    /// Opens an external URL via `UIApplication.sharedApplication openURL:options:completionHandler:`.
    pub fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        open_url_on_main_thread(url)
    }

    /// Pumps the main `CFRunLoop` once (waiting up to `timeout_ms`) and drains queued waker tasks.
    pub fn poll_once(&mut self, timeout_ms: i32) -> Result<bool, PlatformError> {
        self.waker.drain_tasks();
        if self.quit_requested {
            return Ok(false);
        }
        let seconds = if timeout_ms < 0 {
            0.016
        } else {
            f64::from(timeout_ms) / 1000.0
        };
        let _pool = AutoreleasePool::push();
        unsafe {
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, seconds, true);
        }
        self.waker.drain_tasks();
        Ok(!self.quit_requested)
    }
}

impl Platform for IosPlatform {
    type Window = IosWindow;

    fn capabilities(&self) -> PlatformCaps {
        PlatformCaps::TEXT_INPUT_V3
            | PlatformCaps::ACCESSIBILITY
            | PlatformCaps::FRACTIONAL_SCALE
            | PlatformCaps::CLIPBOARD
            | PlatformCaps::WINDOW_BLUR
    }

    fn create_window(
        &mut self,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
    ) -> Result<Self::Window, PlatformError> {
        let scene_id = self.scenes.active_scene_id().unwrap_or_else(|| {
            self.scenes.connect_scene(
                "default-scene",
                config.size,
                2.0,
                SafeAreaInsets::ZERO,
                "UICTContentSizeCategoryL",
            )
        });
        IosWindow::new(scene_id, config, events)
    }

    fn appearance(&self) -> SystemAppearance {
        read_system_appearance(None).0
    }

    fn waker(&self) -> Arc<dyn PlatformWaker> {
        Arc::clone(&self.waker) as Arc<dyn PlatformWaker>
    }

    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        self.waker.post(task)
    }

    fn run(&mut self) -> Result<(), PlatformError> {
        while self.poll_once(16)? {}
        Ok(())
    }

    fn quit(&mut self) {
        self.quit_requested = true;
        let rl = unsafe { CFRunLoopGetMain() };
        if !rl.is_null() {
            unsafe { CFRunLoopStop(rl) };
        }
    }

    fn clipboard(&mut self) -> Option<&mut dyn Clipboard> {
        Some(&mut self.clipboard)
    }
}

fn is_main_thread() -> bool {
    let thread_class = get_class(c"NSThread");
    if thread_class.is_null() {
        return false;
    }
    // Safety: `+[NSThread isMainThread]` returns `BOOL` (`ObjCBool`).
    unsafe { msg_send!(thread_class, sel(c"isMainThread") => ObjCBool) }
}

fn open_url_immediate(url: &str) -> Result<(), PlatformError> {
    let _pool = AutoreleasePool::push();
    let ns_string = nsstring_from_str(url).ok_or_else(|| {
        PlatformError::InvalidArgument(String::from("failed to encode URL as NSString"))
    })?;
    let url_class = get_class(c"NSURL");
    let application_class = get_class(c"UIApplication");
    let dictionary_class = get_class(c"NSDictionary");
    if url_class.is_null() || application_class.is_null() {
        return Err(PlatformError::Unsupported(String::from(
            "UIApplication/NSURL unavailable",
        )));
    }
    let ns_url =
        unsafe { msg_send!(url_class, sel(c"URLWithString:"), ns_string.as_ptr() => Id => Id) };
    if ns_url.is_null() {
        return Err(PlatformError::InvalidArgument(format!(
            "invalid URL: {url}"
        )));
    }
    let application = unsafe { msg_send!(application_class, sel(c"sharedApplication") => Id) };
    if application.is_null() {
        return Err(PlatformError::Backend(String::from(
            "UIApplication.sharedApplication returned nil",
        )));
    }
    let empty_options = if !dictionary_class.is_null() {
        unsafe { msg_send!(dictionary_class, sel(c"dictionary") => Id) }
    } else {
        NIL
    };
    unsafe {
        msg_send!(
            application,
            sel(c"openURL:options:completionHandler:"),
            ns_url => Id,
            empty_options => Id,
            NIL => Id
            => ()
        );
    }
    Ok(())
}

extern "C" fn open_url_main_thread_trampoline(context: *mut c_void) {
    if context.is_null() {
        return;
    }
    // Safety: `context` was allocated with `Box::into_raw(Box<CString>)` in
    // `open_url_on_main_thread` and transferred exclusively to this GCD callback.
    let boxed_url = unsafe { Box::from_raw(context.cast::<CString>()) };
    if let Ok(url) = boxed_url.to_str() {
        let _ = open_url_immediate(url);
    }
}

/// Validates an external URL (`http://`, `https://`, or `mailto:` with no control characters or
/// whitespace) and opens it via `UIApplication.sharedApplication openURL:options:completionHandler:`
/// safely on the main UIKit thread.
///
/// When called on the main thread, executes immediately and returns any UIKit error. When called
/// from a background thread (such as an async effect worker), dispatches asynchronously onto the
/// main GCD queue (`_dispatch_main_q`) with owned storage freed inside the trampoline.
pub fn open_url_on_main_thread(url: &str) -> Result<(), PlatformError> {
    let validated_url =
        cuju_platform::validate_open_url(url).map_err(PlatformError::InvalidArgument)?;
    if is_main_thread() {
        return open_url_immediate(validated_url);
    }
    let owned_c_string = CString::new(validated_url).map_err(|_| {
        PlatformError::InvalidArgument(String::from("URL must not contain NUL bytes"))
    })?;
    let raw_context = Box::into_raw(Box::new(owned_c_string)).cast::<c_void>();
    // Safety: ownership of `raw_context` transfers to `open_url_main_thread_trampoline`,
    // which unconditionally reclaims and drops the `Box<CString>` on the main GCD queue.
    unsafe {
        dispatch_async_f(
            dispatch_main_queue(),
            raw_context,
            open_url_main_thread_trampoline,
        );
    }
    Ok(())
}

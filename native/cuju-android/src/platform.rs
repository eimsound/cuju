//! Native Android [`AndroidPlatform`] (`Platform`), Activity lifecycle state machine,
//! JNI `ClipboardManager` (`AndroidClipboard`), `Intent.ACTION_VIEW` URL launcher, and
//! `Java_org_cuju_*` JNI bridge entrypoints.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use cuju_platform::{
    Clipboard, KeyModifiers, Platform, PlatformCaps, PlatformError, PlatformWaker,
    SystemAppearance, WindowConfig, WindowEvent, WindowEvents, WindowState,
};

use crate::abi::{
    self, ANativeWindow, JNIEnv, JavaVM, jboolean, jfloat, jint, jni, jobject, jstring, jvalue, ndk,
};
use crate::input::{AndroidMotionInput, BackGestureEdge, TouchPointerSample, vk};
use crate::insets::{DisplayInsets, MultiWindowMode, WindowInsetsState};
use crate::looper::{AndroidWaker, FrameTargetRegistry, poll_looper_once};
use crate::window::{
    AndroidWindow, WindowInner, apply_insets_and_reposition_popups, dispatch_event,
};

/// Android Activity lifecycle states (`onCreate` -> `onDestroy`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ActivityLifecycleState {
    #[default]
    Uninitialized,
    Created,
    Started,
    Resumed,
    Paused,
    Stopped,
    Destroyed,
}

/// Attached JNI Activity bridge reference (`JavaVM*` + global `Activity` reference).
struct JniActivityHandle {
    vm: JavaVM,
    activity_global: jobject,
}

// SAFETY: `JavaVM*` and JNI global references are valid across threads per the JNI specification.
unsafe impl Send for JniActivityHandle {}
unsafe impl Sync for JniActivityHandle {}

impl JniActivityHandle {
    fn with_env<R>(&self, callback: impl FnOnce(JNIEnv, jobject) -> R) -> Option<R> {
        if self.vm.is_null() || self.activity_global.is_null() {
            return None;
        }
        let (env, attached) = unsafe { jni::get_or_attach_env(self.vm)? };
        let result = callback(env, self.activity_global);
        unsafe {
            let _ = jni::exception_check_and_clear(env);
            if attached {
                jni::detach_current_thread(self.vm);
            }
        }
        Some(result)
    }
}

impl Drop for JniActivityHandle {
    fn drop(&mut self) {
        if !self.vm.is_null() && !self.activity_global.is_null() {
            if let Some((env, attached)) = unsafe { jni::get_or_attach_env(self.vm) } {
                unsafe {
                    jni::delete_global_ref(env, self.activity_global);
                    if attached {
                        jni::detach_current_thread(self.vm);
                    }
                }
            }
            self.activity_global = core::ptr::null_mut();
        }
    }
}

/// Global JNI handle shared between `Java_org_cuju_*` callbacks and [`AndroidPlatform`].
static ACTIVE_JNI_ACTIVITY: OnceLock<Mutex<Option<Arc<JniActivityHandle>>>> = OnceLock::new();

fn active_jni_slot() -> &'static Mutex<Option<Arc<JniActivityHandle>>> {
    ACTIVE_JNI_ACTIVITY.get_or_init(|| Mutex::new(None))
}

/// Queue of native events pushed from JNI `Java_org_cuju_*` callbacks onto the UI thread.
enum JniBridgeEvent {
    Lifecycle(ActivityLifecycleState),
    SurfaceCreated(*mut ANativeWindow),
    SurfaceChanged {
        width: u32,
        height: u32,
        scale: f32,
    },
    SurfaceDestroyed(Option<Arc<(Mutex<bool>, Condvar)>>),
    Configuration {
        dark: bool,
        font_scale: f32,
        multi_window: bool,
    },
    Insets {
        system_bars_pixels: [i32; 4],
        cutout_pixels: [i32; 4],
        ime_pixels: [i32; 4],
        ime_visible: bool,
    },
    Key {
        keycode: i32,
        meta_state: i32,
        is_down: bool,
        repeat_count: u32,
        unicode_char: u32,
    },
    Motion(AndroidMotionInput),
    ImePreedit {
        text: String,
        cursor_position: i32,
    },
    ImeCommit {
        text: String,
    },
    ImeFinishComposing,
    BackInvoked,
}

// SAFETY: `ANativeWindow*` is refcounted via `ANativeWindow_acquire`/`release` and safe to send.
unsafe impl Send for JniBridgeEvent {}

impl Drop for JniBridgeEvent {
    fn drop(&mut self) {
        match self {
            Self::SurfaceCreated(window_pointer) if !window_pointer.is_null() => {
                let raw_window = core::mem::replace(window_pointer, core::ptr::null_mut());
                unsafe { ndk::native_window_release(raw_window) };
            }
            Self::SurfaceDestroyed(Some(ack)) => {
                let mut completed = ack.0.lock().unwrap_or_else(|poison| poison.into_inner());
                *completed = true;
                ack.1.notify_all();
            }
            _ => {}
        }
    }
}

static JNI_BRIDGE_QUEUE: OnceLock<Mutex<(Vec<JniBridgeEvent>, Option<AndroidWaker>)>> =
    OnceLock::new();

fn jni_queue() -> &'static Mutex<(Vec<JniBridgeEvent>, Option<AndroidWaker>)> {
    JNI_BRIDGE_QUEUE.get_or_init(|| Mutex::new((Vec::new(), None)))
}

fn push_jni_event(event: JniBridgeEvent) {
    let waker = {
        let mut queue_guard = jni_queue()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        queue_guard.0.push(event);
        queue_guard.1.clone()
    };
    if let Some(active_waker) = waker {
        let _ = active_waker.wake();
    }
}

/// Android clipboard backed by JNI `ClipboardManager` (with an in-process fallback cache).
pub struct AndroidClipboard {
    jni_handle: Option<Arc<JniActivityHandle>>,
    fallback_text: Option<String>,
}

impl AndroidClipboard {
    fn new(jni_handle: Option<Arc<JniActivityHandle>>) -> Self {
        Self {
            jni_handle,
            fallback_text: None,
        }
    }

    fn set_jni_handle(&mut self, handle: Option<Arc<JniActivityHandle>>) {
        self.jni_handle = handle;
    }
}

impl Clipboard for AndroidClipboard {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError> {
        if let Some(ref handle) = self.jni_handle
            && let Some(clipboard_text) = handle.with_env(|env, activity| unsafe {
                let activity_class = jni::get_object_class(env, activity);
                if activity_class.is_null() {
                    return None;
                }
                // Calls Activity helper `public String cujuGetClipboardText()` or ClipboardManager.
                let method_id = jni::get_method_id(
                    env,
                    activity_class,
                    c"cujuGetClipboardText",
                    c"()Ljava/lang/String;",
                );
                let result = if !method_id.is_null() {
                    let java_string = jni::call_object_method_a(env, activity, method_id, &[]);
                    let rust_string = jni::jstring_to_rust(env, java_string);
                    jni::delete_local_ref(env, java_string);
                    rust_string
                } else {
                    jni::exception_check_and_clear(env);
                    None
                };
                jni::delete_local_ref(env, activity_class);
                result
            })
            && clipboard_text.is_some()
        {
            self.fallback_text = clipboard_text.clone();
            return Ok(clipboard_text);
        }
        Ok(self.fallback_text.clone())
    }

    fn set_text(&mut self, text: &str) -> Result<(), PlatformError> {
        self.fallback_text = Some(text.to_owned());
        if let Some(ref handle) = self.jni_handle {
            let _ = handle.with_env(|env, activity| unsafe {
                let activity_class = jni::get_object_class(env, activity);
                if activity_class.is_null() {
                    return;
                }
                let method_id = jni::get_method_id(
                    env,
                    activity_class,
                    c"cujuSetClipboardText",
                    c"(Ljava/lang/String;)V",
                );
                if !method_id.is_null() {
                    let java_string = jni::new_string(env, text);
                    if !java_string.is_null() {
                        let arguments = [jvalue { l: java_string }];
                        jni::call_void_method_a(env, activity, method_id, &arguments);
                        jni::delete_local_ref(env, java_string);
                    }
                } else {
                    jni::exception_check_and_clear(env);
                }
                jni::delete_local_ref(env, activity_class);
            });
        }
        Ok(())
    }
}

/// Native Android [`Platform`] implementation driven by `ALooper_pollOnce`, `AChoreographer`,
/// and JNI Activity callbacks.
pub struct AndroidPlatform {
    waker: AndroidWaker,
    frame_registry: Rc<FrameTargetRegistry>,
    windows: HashMap<u64, Weak<RefCell<WindowInner>>>,
    next_window_id: u64,
    lifecycle: ActivityLifecycleState,
    appearance: SystemAppearance,
    scale_factor: f32,
    font_scale: f32,
    multi_window_mode: MultiWindowMode,
    pending_native_window: *mut ANativeWindow,
    jni_handle: Option<Arc<JniActivityHandle>>,
    clipboard: AndroidClipboard,
    quit_requested: bool,
}

impl AndroidPlatform {
    /// Initializes an Android native platform backed by the current thread's `ALooper`.
    pub fn new() -> Result<Self, PlatformError> {
        let waker = AndroidWaker::new()?;
        {
            let mut guard = jni_queue()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.1 = Some(waker.clone());
        }
        let jni_handle = active_jni_slot()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();

        Ok(Self {
            waker,
            frame_registry: FrameTargetRegistry::new(),
            windows: HashMap::new(),
            next_window_id: 1,
            lifecycle: ActivityLifecycleState::Created,
            appearance: SystemAppearance::default(),
            scale_factor: 1.0,
            font_scale: 1.0,
            multi_window_mode: MultiWindowMode::Fullscreen,
            pending_native_window: core::ptr::null_mut(),
            clipboard: AndroidClipboard::new(jni_handle.clone()),
            jni_handle,
            quit_requested: false,
        })
    }

    /// Attaches a live Android `JavaVM*` and `Activity` reference for JNI Clipboard / Intent calls.
    ///
    /// # Safety
    /// `vm` and `env` must be valid JNI pointers and `activity` must be a valid local or global
    /// reference to an `android.app.Activity`.
    pub unsafe fn attach_activity(&mut self, vm: JavaVM, env: JNIEnv, activity: jobject) {
        let global = unsafe { jni::new_global_ref(env, activity) };
        if global.is_null() {
            return;
        }
        let handle = Arc::new(JniActivityHandle {
            vm,
            activity_global: global,
        });
        {
            let mut slot = active_jni_slot()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            *slot = Some(Arc::clone(&handle));
        }
        self.clipboard.set_jni_handle(Some(Arc::clone(&handle)));
        self.jni_handle = Some(handle);
    }

    /// Detaches the active JNI `Activity` reference (e.g. in `onDestroy`).
    pub fn detach_activity(&mut self) {
        {
            let mut slot = active_jni_slot()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            *slot = None;
        }
        self.clipboard.set_jni_handle(None);
        self.jni_handle = None;
    }

    /// Returns the current Android Activity lifecycle state.
    pub const fn lifecycle_state(&self) -> ActivityLifecycleState {
        self.lifecycle
    }

    /// Returns the current system font scale factor (`Configuration.fontScale`).
    pub const fn font_scale(&self) -> f32 {
        self.font_scale
    }

    /// Opens an external HTTP/HTTPS/mailto URL via Android `Intent.ACTION_VIEW`.
    pub fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        let Some(ref handle) = self.jni_handle else {
            return Err(PlatformError::Unsupported(String::from(
                "no attached Android Activity for Intent.ACTION_VIEW",
            )));
        };
        open_url_with_handle(handle, url)
    }

    /// Drives one `ALooper_pollOnce` iteration, draining waker closures and JNI bridge events.
    ///
    /// Returns `Ok(true)` while the loop should continue, or `Ok(false)` once `quit()` or
    /// `onDestroy` has been requested.
    pub fn poll_once(&mut self, timeout_milliseconds: i32) -> Result<bool, PlatformError> {
        self.drain_posted_and_jni();
        if self.quit_requested {
            return Ok(false);
        }

        let poll_result = poll_looper_once(timeout_milliseconds);
        if poll_result == abi::ALOOPER_POLL_ERROR {
            return Err(PlatformError::Backend(String::from(
                "ALooper_pollOnce returned ALOOPER_POLL_ERROR",
            )));
        }

        self.drain_posted_and_jni();
        Ok(!self.quit_requested)
    }

    /// Transitions the Activity lifecycle state and forwards focus/state/close events to live windows.
    pub fn on_lifecycle(&mut self, state: ActivityLifecycleState) {
        self.lifecycle = state;
        let live_windows = self.live_windows();
        match state {
            ActivityLifecycleState::Resumed => {
                for window in &live_windows {
                    window.borrow_mut().focused = true;
                    window.borrow_mut().state = WindowState::Normal;
                    dispatch_event(window, WindowEvent::Focus { focused: true });
                    dispatch_event(window, WindowEvent::StateChanged(WindowState::Normal));
                }
            }
            ActivityLifecycleState::Paused => {
                for window in &live_windows {
                    window.borrow_mut().focused = false;
                    window.borrow_mut().touch_tracker.reset();
                    dispatch_event(window, WindowEvent::Focus { focused: false });
                }
            }
            ActivityLifecycleState::Stopped => {
                for window in &live_windows {
                    window.borrow_mut().state = WindowState::Minimized;
                    dispatch_event(window, WindowEvent::StateChanged(WindowState::Minimized));
                }
            }
            ActivityLifecycleState::Destroyed => {
                for window in &live_windows {
                    dispatch_event(window, WindowEvent::CloseRequested);
                }
                self.quit_requested = true;
            }
            ActivityLifecycleState::Uninitialized
            | ActivityLifecycleState::Created
            | ActivityLifecycleState::Started => {}
        }
    }

    /// Updates dark mode, font scale, and multi-window configuration across all live windows.
    pub fn on_configuration_changed(&mut self, dark: bool, font_scale: f32, multi_window: bool) {
        self.appearance.dark = dark;
        if font_scale.is_finite() && font_scale > 0.0 {
            self.font_scale = font_scale;
        }
        self.multi_window_mode = if multi_window {
            MultiWindowMode::SplitScreen
        } else {
            MultiWindowMode::Fullscreen
        };
        let appearance = self.appearance;
        for window in self.live_windows() {
            {
                let mut state_guard = window.borrow_mut();
                state_guard.appearance = appearance;
                state_guard.insets.window_mode = self.multi_window_mode;
            }
            dispatch_event(&window, WindowEvent::Appearance(appearance));
        }
    }

    fn drain_posted_and_jni(&mut self) {
        for task in self.waker.drain_tasks() {
            task();
        }

        let jni_events: Vec<JniBridgeEvent> = {
            let mut queue_guard = jni_queue()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            std::mem::take(&mut queue_guard.0)
        };

        for mut event in jni_events {
            match &mut event {
                JniBridgeEvent::Lifecycle(lifecycle_state) => self.on_lifecycle(*lifecycle_state),
                JniBridgeEvent::SurfaceCreated(window_pointer_slot) => {
                    let window_pointer =
                        core::mem::replace(window_pointer_slot, core::ptr::null_mut());
                    let live_windows = self.live_windows();
                    if let Some(first_window) = live_windows.first() {
                        let (previous_window, width_pixels, height_pixels, scale) = {
                            let mut state_guard = first_window.borrow_mut();
                            let previous_window = state_guard.replace_native_window(window_pointer);
                            (
                                previous_window,
                                state_guard.surface_size.width,
                                state_guard.surface_size.height,
                                state_guard.scale_factor,
                            )
                        };
                        dispatch_event(first_window, WindowEvent::RendererReset);
                        if !previous_window.is_null() {
                            unsafe { ndk::native_window_release(previous_window) };
                        }
                        dispatch_event(
                            first_window,
                            WindowEvent::Resize {
                                width_pixels,
                                height_pixels,
                                scale,
                            },
                        );
                        // Release the extra ref acquired when enqueuing the JNI event.
                        unsafe { ndk::native_window_release(window_pointer) };
                    } else {
                        if !self.pending_native_window.is_null() {
                            unsafe { ndk::native_window_release(self.pending_native_window) };
                        }
                        self.pending_native_window = window_pointer;
                    }
                }
                JniBridgeEvent::SurfaceChanged {
                    width,
                    height,
                    scale,
                } => {
                    if scale.is_finite() && *scale > 0.0 {
                        self.scale_factor = *scale;
                    }
                    for window in self.live_windows() {
                        {
                            let mut state_guard = window.borrow_mut();
                            state_guard.surface_size.width = (*width).max(1);
                            state_guard.surface_size.height = (*height).max(1);
                            state_guard.scale_factor = self.scale_factor;
                        }
                        dispatch_event(
                            &window,
                            WindowEvent::Resize {
                                width_pixels: (*width).max(1),
                                height_pixels: (*height).max(1),
                                scale: self.scale_factor,
                            },
                        );
                    }
                }
                JniBridgeEvent::SurfaceDestroyed(ack_slot) => {
                    if !self.pending_native_window.is_null() {
                        unsafe { ndk::native_window_release(self.pending_native_window) };
                        self.pending_native_window = core::ptr::null_mut();
                    }
                    for window in self.live_windows() {
                        let previous_window = {
                            let mut state_guard = window.borrow_mut();
                            let previous_window =
                                state_guard.replace_native_window(core::ptr::null_mut());
                            state_guard.frame_scheduled = false;
                            previous_window
                        };
                        dispatch_event(&window, WindowEvent::RendererReset);
                        if !previous_window.is_null() {
                            unsafe { ndk::native_window_release(previous_window) };
                        }
                    }
                    if let Some(ack) = ack_slot.take() {
                        let mut completed =
                            ack.0.lock().unwrap_or_else(|poison| poison.into_inner());
                        *completed = true;
                        ack.1.notify_all();
                    }
                }
                JniBridgeEvent::Configuration {
                    dark,
                    font_scale,
                    multi_window,
                } => self.on_configuration_changed(*dark, *font_scale, *multi_window),
                JniBridgeEvent::Insets {
                    system_bars_pixels,
                    cutout_pixels,
                    ime_pixels,
                    ime_visible,
                } => {
                    let multi_window_mode = self.multi_window_mode;
                    for window in self.live_windows() {
                        let next_insets = {
                            let state_guard = window.borrow();
                            let scale_factor = state_guard.scale_factor;
                            WindowInsetsState {
                                system_bars: DisplayInsets::from_physical(
                                    system_bars_pixels[0],
                                    system_bars_pixels[1],
                                    system_bars_pixels[2],
                                    system_bars_pixels[3],
                                    scale_factor,
                                ),
                                display_cutout: DisplayInsets::from_physical(
                                    cutout_pixels[0],
                                    cutout_pixels[1],
                                    cutout_pixels[2],
                                    cutout_pixels[3],
                                    scale_factor,
                                ),
                                ime: DisplayInsets::from_physical(
                                    ime_pixels[0],
                                    ime_pixels[1],
                                    ime_pixels[2],
                                    ime_pixels[3],
                                    scale_factor,
                                ),
                                system_gestures: state_guard.insets.system_gestures,
                                ime_visible: *ime_visible,
                                window_mode: multi_window_mode,
                                fold_posture: state_guard.insets.fold_posture,
                            }
                        };
                        apply_insets_and_reposition_popups(&window, next_insets);
                    }
                }
                JniBridgeEvent::Key {
                    keycode,
                    meta_state,
                    is_down,
                    repeat_count,
                    unicode_char,
                } => {
                    let translated = crate::input::translate_android_key_event(
                        *keycode,
                        *meta_state,
                        *is_down,
                        *repeat_count,
                        *unicode_char,
                    );
                    if let Some(window) = self.live_windows().first() {
                        for window_event in translated {
                            dispatch_event(window, window_event);
                        }
                    }
                }
                JniBridgeEvent::Motion(motion) => {
                    if let Some(window) = self.live_windows().first() {
                        let events = {
                            let mut state_guard = window.borrow_mut();
                            let scale = state_guard.scale_factor;
                            state_guard.touch_tracker.process_motion(motion, scale)
                        };
                        for window_event in events {
                            dispatch_event(window, window_event);
                        }
                    }
                }
                JniBridgeEvent::ImePreedit {
                    text,
                    cursor_position,
                } => {
                    if let Some(window) = self.live_windows().first() {
                        let events = window
                            .borrow_mut()
                            .ime_state
                            .set_composing_text(text, *cursor_position);
                        for window_event in events {
                            dispatch_event(window, window_event);
                        }
                    }
                }
                JniBridgeEvent::ImeCommit { text } => {
                    if let Some(window) = self.live_windows().first() {
                        let events = window.borrow_mut().ime_state.commit_text(text);
                        for window_event in events {
                            dispatch_event(window, window_event);
                        }
                    }
                }
                JniBridgeEvent::ImeFinishComposing => {
                    if let Some(window) = self.live_windows().first() {
                        let events = window.borrow_mut().ime_state.finish_composing_text();
                        for window_event in events {
                            dispatch_event(window, window_event);
                        }
                    }
                }
                JniBridgeEvent::BackInvoked => {
                    if let Some(window) = self.live_windows().first() {
                        let top_popup = {
                            let mut state_guard = window.borrow_mut();
                            state_guard
                                .popups
                                .retain(|weak_popup| weak_popup.strong_count() > 0);
                            state_guard.popups.last().and_then(Weak::upgrade)
                        };
                        if let Some(popup_window) = top_popup {
                            dispatch_event(&popup_window, WindowEvent::CloseRequested);
                        } else {
                            let _ = window.borrow_mut().back_gesture.on_invoked(false);
                            dispatch_event(
                                window,
                                WindowEvent::KeyDown {
                                    key_code: vk::BROWSER_BACK,
                                    modifiers: KeyModifiers::empty(),
                                    repeat: false,
                                },
                            );
                            dispatch_event(window, WindowEvent::CloseRequested);
                        }
                    }
                }
            }
        }
    }

    fn live_windows(&mut self) -> Vec<Rc<RefCell<WindowInner>>> {
        self.windows
            .retain(|_, weak_window| weak_window.strong_count() > 0);
        self.windows.values().filter_map(Weak::upgrade).collect()
    }
}

impl Drop for AndroidPlatform {
    fn drop(&mut self) {
        self.frame_registry.clear();
        self.waker.shutdown();
        if !self.pending_native_window.is_null() {
            unsafe { ndk::native_window_release(self.pending_native_window) };
            self.pending_native_window = core::ptr::null_mut();
        }
        let drained = {
            let mut guard = jni_queue()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.1 = None;
            std::mem::take(&mut guard.0)
        };
        drop(drained);
    }
}

/// Opens an external HTTP/HTTPS/mailto URL via the currently attached Android Activity
/// (`Intent.ACTION_VIEW`), returning `PlatformError::Unsupported` when no Activity is attached.
pub fn open_url_via_active_activity(url: &str) -> Result<(), PlatformError> {
    let handle = active_jni_slot()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone();
    let Some(handle) = handle else {
        return Err(PlatformError::Unsupported(String::from(
            "no attached Android Activity for Intent.ACTION_VIEW",
        )));
    };
    open_url_with_handle(&handle, url)
}

fn open_url_with_handle(handle: &JniActivityHandle, url: &str) -> Result<(), PlatformError> {
    if url.contains('\0') {
        return Err(PlatformError::InvalidArgument(String::from(
            "URL must not contain NUL bytes",
        )));
    }
    let launched_successfully = handle
        .with_env(|env, activity| unsafe {
            let activity_class = jni::get_object_class(env, activity);
            if activity_class.is_null() {
                let _ = jni::exception_check_and_clear(env);
                return false;
            }
            let method_id = jni::get_method_id(
                env,
                activity_class,
                c"cujuOpenUrl",
                c"(Ljava/lang/String;)Z",
            );
            let launched = if !method_id.is_null() {
                let java_url = jni::new_string(env, url);
                if !java_url.is_null() {
                    let arguments = [jvalue { l: java_url }];
                    let opened = jni::call_boolean_method_a(env, activity, method_id, &arguments);
                    let had_exception = jni::exception_check_and_clear(env);
                    jni::delete_local_ref(env, java_url);
                    opened && !had_exception
                } else {
                    let _ = jni::exception_check_and_clear(env);
                    false
                }
            } else {
                let _ = jni::exception_check_and_clear(env);
                // Fallback: Uri.parse(url) -> new Intent(ACTION_VIEW, uri) -> activity.startActivity(intent)
                let intent_class = jni::find_class(env, c"android/content/Intent");
                let uri_class = jni::find_class(env, c"android/net/Uri");
                let start_activity_method = jni::get_method_id(
                    env,
                    activity_class,
                    c"startActivity",
                    c"(Landroid/content/Intent;)V",
                );
                let mut opened = false;
                if !intent_class.is_null()
                    && !uri_class.is_null()
                    && !start_activity_method.is_null()
                {
                    let parse_method = jni::get_static_method_id(
                        env,
                        uri_class,
                        c"parse",
                        c"(Ljava/lang/String;)Landroid/net/Uri;",
                    );
                    let constructor_method = jni::get_method_id(
                        env,
                        intent_class,
                        c"<init>",
                        c"(Ljava/lang/String;Landroid/net/Uri;)V",
                    );
                    if !parse_method.is_null() && !constructor_method.is_null() {
                        let java_url = jni::new_string(env, url);
                        let java_action = jni::new_string(env, "android.intent.action.VIEW");
                        if !java_url.is_null() && !java_action.is_null() {
                            let parse_arguments = [jvalue { l: java_url }];
                            let uri_object = jni::call_static_object_method_a(
                                env,
                                uri_class,
                                parse_method,
                                &parse_arguments,
                            );
                            let parse_exception = jni::exception_check_and_clear(env);
                            if !uri_object.is_null() && !parse_exception {
                                let constructor_arguments =
                                    [jvalue { l: java_action }, jvalue { l: uri_object }];
                                let intent_object = jni::new_object_a(
                                    env,
                                    intent_class,
                                    constructor_method,
                                    &constructor_arguments,
                                );
                                let constructor_exception = jni::exception_check_and_clear(env);
                                if !intent_object.is_null() && !constructor_exception {
                                    let start_arguments = [jvalue { l: intent_object }];
                                    jni::call_void_method_a(
                                        env,
                                        activity,
                                        start_activity_method,
                                        &start_arguments,
                                    );
                                    opened = !jni::exception_check_and_clear(env);
                                    jni::delete_local_ref(env, intent_object);
                                } else if !intent_object.is_null() {
                                    jni::delete_local_ref(env, intent_object);
                                }
                                jni::delete_local_ref(env, uri_object);
                            } else if !uri_object.is_null() {
                                jni::delete_local_ref(env, uri_object);
                            }
                        }
                        if !java_action.is_null() {
                            jni::delete_local_ref(env, java_action);
                        }
                        if !java_url.is_null() {
                            jni::delete_local_ref(env, java_url);
                        }
                    } else {
                        let _ = jni::exception_check_and_clear(env);
                    }
                } else {
                    let _ = jni::exception_check_and_clear(env);
                }
                if !intent_class.is_null() {
                    jni::delete_local_ref(env, intent_class);
                }
                if !uri_class.is_null() {
                    jni::delete_local_ref(env, uri_class);
                }
                opened
            };
            jni::delete_local_ref(env, activity_class);
            launched
        })
        .unwrap_or(false);

    if launched_successfully {
        Ok(())
    } else {
        Err(PlatformError::Backend(format!(
            "failed to launch Android Intent.ACTION_VIEW for {url}"
        )))
    }
}

impl Platform for AndroidPlatform {
    type Window = AndroidWindow;

    fn capabilities(&self) -> PlatformCaps {
        PlatformCaps::VULKAN_HEADLESS
            | PlatformCaps::ACCESSIBILITY
            | PlatformCaps::FRACTIONAL_SCALE
            | PlatformCaps::CLIPBOARD
    }

    fn create_window(
        &mut self,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
    ) -> Result<Self::Window, PlatformError> {
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.saturating_add(1);

        let initial_native_window = self.pending_native_window;
        let window = AndroidWindow::new(
            id,
            config,
            events,
            self.scale_factor,
            self.appearance,
            Rc::clone(&self.frame_registry),
            self.waker.clone(),
            initial_native_window,
        );
        if !initial_native_window.is_null() {
            self.pending_native_window = core::ptr::null_mut();
            unsafe { ndk::native_window_release(initial_native_window) };
        }

        self.windows.insert(id, Rc::downgrade(&window.inner));
        Ok(window)
    }

    fn appearance(&self) -> SystemAppearance {
        self.appearance
    }

    fn waker(&self) -> Arc<dyn PlatformWaker> {
        Arc::new(self.waker.clone())
    }

    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        self.waker.post(task)
    }

    fn run(&mut self) -> Result<(), PlatformError> {
        while self.poll_once(-1)? {}
        Ok(())
    }

    fn quit(&mut self) {
        self.quit_requested = true;
        let _ = self.waker.wake();
    }

    fn clipboard(&mut self) -> Option<&mut dyn Clipboard> {
        Some(&mut self.clipboard)
    }
}

// ---- JNI bridge entrypoints (`org.cuju.CujuActivity`) ----

/// Called from `CujuActivity.onCreate` / `onResume` / `onPause` / `onStop` / `onDestroy`.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv` and `Activity` reference.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnLifecycle(
    _env: JNIEnv,
    _activity: jobject,
    state_code: jint,
) {
    let state = match state_code {
        1 => ActivityLifecycleState::Created,
        2 => ActivityLifecycleState::Started,
        3 => ActivityLifecycleState::Resumed,
        4 => ActivityLifecycleState::Paused,
        5 => ActivityLifecycleState::Stopped,
        6 => ActivityLifecycleState::Destroyed,
        _ => return,
    };
    push_jni_event(JniBridgeEvent::Lifecycle(state));
}

/// Called from `CujuSurfaceView` when `SurfaceHolder.Callback.surfaceCreated` fires.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv` and `android.view.Surface` object.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnSurfaceCreated(
    env: JNIEnv,
    _activity: jobject,
    surface: jobject,
) {
    let native_window = unsafe { ndk::native_window_from_surface(env, surface) };
    if !native_window.is_null() {
        push_jni_event(JniBridgeEvent::SurfaceCreated(native_window));
    }
}

/// Called from `CujuSurfaceView` when `SurfaceHolder.Callback.surfaceChanged` fires.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnSurfaceChanged(
    _env: JNIEnv,
    _activity: jobject,
    width: jint,
    height: jint,
    density: jfloat,
) {
    push_jni_event(JniBridgeEvent::SurfaceChanged {
        width: width.max(1) as u32,
        height: height.max(1) as u32,
        scale: density,
    });
}

/// Called from `CujuSurfaceView` when `SurfaceHolder.Callback.surfaceDestroyed` fires.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnSurfaceDestroyed(
    _env: JNIEnv,
    _activity: jobject,
) {
    let ack = Arc::new((Mutex::new(false), Condvar::new()));
    let waker = {
        let mut queue_guard = jni_queue()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        queue_guard
            .0
            .push(JniBridgeEvent::SurfaceDestroyed(Some(Arc::clone(&ack))));
        queue_guard.1.clone()
    };
    if let Some(active_waker) = waker {
        let _ = active_waker.wake();
        let mut completed = ack.0.lock().unwrap_or_else(|poison| poison.into_inner());
        let deadline = std::time::Instant::now() + Duration::from_millis(500);
        while !*completed {
            let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            let (guard, timeout_result) = ack
                .1
                .wait_timeout(completed, remaining)
                .unwrap_or_else(|poison| poison.into_inner());
            completed = guard;
            if timeout_result.timed_out() {
                break;
            }
        }
    }
}

/// Called when Android configuration (dark mode, font scale, multi-window) changes.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnConfigurationChanged(
    _env: JNIEnv,
    _activity: jobject,
    dark_mode: jboolean,
    font_scale: jfloat,
    multi_window: jboolean,
) {
    push_jni_event(JniBridgeEvent::Configuration {
        dark: dark_mode != 0,
        font_scale,
        multi_window: multi_window != 0,
    });
}

/// Called when `OnApplyWindowInsetsListener` reports updated system bars, cutout, and IME insets.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv`.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnInsetsChanged(
    _env: JNIEnv,
    _activity: jobject,
    system_left: jint,
    system_top: jint,
    system_right: jint,
    system_bottom: jint,
    cutout_left: jint,
    cutout_top: jint,
    cutout_right: jint,
    cutout_bottom: jint,
    ime_bottom: jint,
    ime_visible: jboolean,
) {
    push_jni_event(JniBridgeEvent::Insets {
        system_bars_pixels: [system_left, system_top, system_right, system_bottom],
        cutout_pixels: [cutout_left, cutout_top, cutout_right, cutout_bottom],
        ime_pixels: [0, 0, 0, ime_bottom],
        ime_visible: ime_visible != 0,
    });
}

/// Called on single-pointer `MotionEvent` forwarding from Java/Kotlin.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv`.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnTouchEvent(
    _env: JNIEnv,
    _activity: jobject,
    raw_action: jint,
    pointer_id: jint,
    x_pixels: jfloat,
    y_pixels: jfloat,
    event_time_milliseconds: abi::jlong,
    meta_state: jint,
) {
    push_jni_event(JniBridgeEvent::Motion(AndroidMotionInput {
        raw_action: raw_action & abi::AMOTION_EVENT_ACTION_MASK,
        event_time_milliseconds: event_time_milliseconds.max(0) as u64,
        button_state: abi::AMOTION_EVENT_BUTTON_PRIMARY,
        meta_state,
        vertical_scroll: 0.0,
        horizontal_scroll: 0.0,
        pointers: vec![TouchPointerSample {
            pointer_id,
            x_pixels,
            y_pixels,
            tool_type: abi::AMOTION_EVENT_TOOL_TYPE_FINGER,
            pressure: 1.0,
        }],
    }));
}

/// Called on hardware/soft `KeyEvent` forwarding from Java/Kotlin.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnKeyEvent(
    _env: JNIEnv,
    _activity: jobject,
    keycode: jint,
    meta_state: jint,
    is_down: jboolean,
    repeat_count: jint,
    unicode_char: jint,
) {
    push_jni_event(JniBridgeEvent::Key {
        keycode,
        meta_state,
        is_down: is_down != 0,
        repeat_count: repeat_count.max(0) as u32,
        unicode_char: unicode_char.max(0) as u32,
    });
}

/// Called from `InputConnection.setComposingText`.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv` and `jstring`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnImePreedit(
    env: JNIEnv,
    _activity: jobject,
    text: jstring,
    new_cursor_position: jint,
) {
    let rust_text = unsafe { jni::jstring_to_rust(env, text) }.unwrap_or_default();
    push_jni_event(JniBridgeEvent::ImePreedit {
        text: rust_text,
        cursor_position: new_cursor_position,
    });
}

/// Called from `InputConnection.commitText`.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv` and `jstring`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnImeCommit(
    env: JNIEnv,
    _activity: jobject,
    text: jstring,
) {
    let rust_text = unsafe { jni::jstring_to_rust(env, text) }.unwrap_or_default();
    push_jni_event(JniBridgeEvent::ImeCommit { text: rust_text });
}

/// Called from `InputConnection.finishComposingText`; commits the native pending preedit once.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnImeFinishComposing(
    _env: JNIEnv,
    _activity: jobject,
) {
    push_jni_event(JniBridgeEvent::ImeFinishComposing);
}

/// Called from Android 14+ `OnBackInvokedCallback.onBackInvoked`.
///
/// # Safety
/// Must be called from the JVM with a valid `JNIEnv`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_cuju_CujuActivity_nativeOnBackInvoked(
    _env: JNIEnv,
    _activity: jobject,
) {
    let _ = BackGestureEdge::Left;
    push_jni_event(JniBridgeEvent::BackInvoked);
}

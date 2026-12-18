//! Native Android [`AndroidWindow`] (`PlatformWindow`) and [`AndroidPopup`] (`PlatformPopup`)
//! implementations with `ANativeWindow` lifecycle, `WindowInsetsState` IME-avoidance,
//! `InputConnection` preedit/commit, and re-entrancy-safe `WindowEvents` dispatch.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::time::Duration;

use cuju_platform::{
    CursorShape, MaterialSupport, PlatformError, PlatformPopup, PlatformWaker, PlatformWindow,
    PopupPlacement, PopupRequest, SurfaceHandle, SurfaceSize, SystemAppearance, TextInputRect,
    WindowActionKind, WindowConfig, WindowEvent, WindowEvents, WindowMaterial, WindowState,
};

use crate::abi::{ANativeWindow, ndk};
use crate::input::{
    AndroidImeState, AndroidMotionInput, BackGestureAction, BackGestureEdge, BackGestureState,
    TouchPointerTracker, translate_android_key_event, vk,
};
use crate::insets::{
    AndroidPopupGeometry, DisplayInsets, FoldPosture, MultiWindowMode, WindowInsetsState,
    compute_android_popup_placement,
};
use crate::looper::{
    AndroidWaker, FrameTarget, FrameTargetRegistry, monotonic_ms, post_choreographer_frame,
};

/// Shared mutable inner state for a top-level [`AndroidWindow`] or child [`AndroidPopup`].
pub(crate) struct WindowInner {
    pub id: u64,
    pub popup_id: Option<u64>,
    pub title: String,
    pub native_window: *mut ANativeWindow,
    pub surface_size: SurfaceSize,
    pub scale_factor: f32,
    pub focused: bool,
    pub state: WindowState,
    pub closed: bool,
    pub frame_scheduled: bool,
    pub cursor: CursorShape,
    pub ime_rect: TextInputRect,
    pub ime_state: AndroidImeState,
    pub insets: WindowInsetsState,
    pub touch_tracker: TouchPointerTracker,
    pub back_gesture: BackGestureState,
    pub appearance: SystemAppearance,
    pub material: WindowMaterial,
    /// Taken out of `RefCell` BEFORE invoking `on_event` so callbacks can re-entrantly call
    /// any `AndroidWindow` / `AndroidPopup` method without triggering `BorrowMutError`!
    pub events: Option<Box<dyn WindowEvents>>,
    pub pending_events: Vec<WindowEvent>,
    /// Active popups owned by this window (ordered oldest -> newest).
    pub popups: Vec<Weak<RefCell<WindowInner>>>,
    /// Popup geometry state when this `WindowInner` represents an [`AndroidPopup`].
    pub popup_request: Option<PopupRequest>,
    pub popup_geometry: AndroidPopupGeometry,
    pub popup_owner: Option<Weak<RefCell<WindowInner>>>,
    pub frame_registry: Rc<FrameTargetRegistry>,
    pub waker: AndroidWaker,
}

impl WindowInner {
    /// Replaces the attached `ANativeWindow*`, acquiring `new_window` (if non-null) and returning
    /// the previous handle WITHOUT releasing it so the caller can synchronously dispatch
    /// [`WindowEvent::RendererReset`] (allowing the renderer to tear down its Vulkan surface first)
    /// and release the old `ANativeWindow*` only afterward.
    #[must_use]
    pub fn replace_native_window(&mut self, new_window: *mut ANativeWindow) -> *mut ANativeWindow {
        if self.native_window == new_window {
            return core::ptr::null_mut();
        }
        let previous_window = self.native_window;
        if !new_window.is_null() {
            unsafe { ndk::native_window_acquire(new_window) };
            if let Some((width, height)) = unsafe { ndk::native_window_size(new_window) } {
                self.surface_size = SurfaceSize { width, height };
            }
        }
        self.native_window = new_window;
        previous_window
    }

    pub fn logical_size(&self) -> [f32; 2] {
        let scale = if self.scale_factor > 0.0 {
            self.scale_factor
        } else {
            1.0
        };
        [
            self.surface_size.width as f32 / scale,
            self.surface_size.height as f32 / scale,
        ]
    }
}

impl Drop for WindowInner {
    fn drop(&mut self) {
        self.frame_registry.unregister(self.id);
        let previous_window = self.native_window;
        self.native_window = core::ptr::null_mut();
        if !previous_window.is_null() {
            unsafe { ndk::native_window_release(previous_window) };
        }
    }
}

/// Wrapper implementing [`FrameTarget`] for `AChoreographer` dispatch without leaking strong cycles.
pub(crate) struct WindowFrameTarget {
    inner: Weak<RefCell<WindowInner>>,
}

impl WindowFrameTarget {
    pub fn new(inner: &Rc<RefCell<WindowInner>>) -> Rc<Self> {
        Rc::new(Self {
            inner: Rc::downgrade(inner),
        })
    }
}

impl FrameTarget for WindowFrameTarget {
    fn on_choreographer_frame(&self, timestamp_milliseconds: u64) {
        let Some(window_rc) = self.inner.upgrade() else {
            return;
        };
        {
            let mut state_guard = window_rc.borrow_mut();
            if state_guard.closed {
                return;
            }
            state_guard.frame_scheduled = false;
        }
        dispatch_event(
            &window_rc,
            WindowEvent::Frame {
                timestamp_milliseconds,
            },
        );
    }
}

/// Dispatches `event` to `WindowInner::events` after dropping the `RefCell` borrow!
///
/// If a re-entrant event arrives while `events` is currently taken out on the stack, it is queued
/// into `pending_events` and drained immediately once the outer `on_event` returns.
pub(crate) fn dispatch_event(inner_rc: &Rc<RefCell<WindowInner>>, event: WindowEvent) {
    let (window_id, mut handler) = {
        let mut state_guard = inner_rc.borrow_mut();
        if state_guard.closed && !matches!(event, WindowEvent::Closed) {
            return;
        }
        match state_guard.events.take() {
            Some(event_handler) => (state_guard.id, event_handler),
            None => {
                state_guard.pending_events.push(event);
                return;
            }
        }
    };

    handler.on_event(window_id, event);

    // Drain any events queued re-entrantly while `handler` was executing.
    loop {
        let next = {
            let mut state_guard = inner_rc.borrow_mut();
            let next_event = loop {
                if state_guard.pending_events.is_empty() {
                    break None;
                }
                let queued_event = state_guard.pending_events.remove(0);
                if !state_guard.closed || matches!(queued_event, WindowEvent::Closed) {
                    break Some(queued_event);
                }
            };
            match next_event {
                Some(queued_event) => queued_event,
                None => {
                    if !state_guard.closed {
                        state_guard.events = Some(handler);
                    }
                    break;
                }
            }
        };
        handler.on_event(window_id, next);
    }
}

/// Schedules a frame callback for `inner` via `AChoreographer`, falling back cleanly to a
/// weak-lookup UI-thread tick on `AndroidWaker` when `AChoreographer` is unavailable so
/// `frame_scheduled` can never stay permanently latched.
fn schedule_window_frame(inner: &Rc<RefCell<WindowInner>>, delay: Option<Duration>) {
    let (id, registry, waker) = {
        let mut state_guard = inner.borrow_mut();
        if state_guard.closed || state_guard.frame_scheduled {
            return;
        }
        state_guard.frame_scheduled = true;
        (
            state_guard.id,
            Rc::clone(&state_guard.frame_registry),
            state_guard.waker.clone(),
        )
    };

    if !post_choreographer_frame(&registry, id, delay) {
        inner.borrow_mut().frame_scheduled = false;
        let registry_id = registry.id();
        if waker
            .post(Box::new(move || {
                FrameTargetRegistry::dispatch_on_current_thread(registry_id, id, monotonic_ms());
            }))
            .is_err()
        {
            let _ = waker.wake();
        }
    }
}

/// Native Android top-level window backed by an `ANativeWindow` (`SurfaceView`) and `AChoreographer`.
pub struct AndroidWindow {
    pub(crate) inner: Rc<RefCell<WindowInner>>,
    /// Keeps the `FrameTarget` alive while the window exists; `FrameTargetRegistry` holds a `Weak`.
    _frame_target: Rc<WindowFrameTarget>,
    next_popup_window_id: u64,
}

impl AndroidWindow {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        id: u64,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
        scale_factor: f32,
        appearance: SystemAppearance,
        frame_registry: Rc<FrameTargetRegistry>,
        waker: AndroidWaker,
        initial_native_window: *mut ANativeWindow,
    ) -> Self {
        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let physical_width = ((config.size.width as f32) * scale).round().max(1.0) as u32;
        let physical_height = ((config.size.height as f32) * scale).round().max(1.0) as u32;

        let mut inner_state = WindowInner {
            id,
            popup_id: None,
            title: config.title.clone(),
            native_window: core::ptr::null_mut(),
            surface_size: SurfaceSize {
                width: physical_width,
                height: physical_height,
            },
            scale_factor: scale,
            focused: true,
            state: config.state,
            closed: false,
            frame_scheduled: false,
            cursor: CursorShape::Default,
            ime_rect: TextInputRect::default(),
            ime_state: AndroidImeState::new(),
            insets: WindowInsetsState::default(),
            touch_tracker: TouchPointerTracker::new(),
            back_gesture: BackGestureState::new(),
            appearance,
            material: config.material,
            events: Some(events),
            pending_events: Vec::new(),
            popups: Vec::new(),
            popup_request: None,
            popup_geometry: AndroidPopupGeometry::default(),
            popup_owner: None,
            frame_registry: Rc::clone(&frame_registry),
            waker,
        };
        if !initial_native_window.is_null() {
            let previous_window = inner_state.replace_native_window(initial_native_window);
            if !previous_window.is_null() {
                unsafe { ndk::native_window_release(previous_window) };
            }
        }

        let inner = Rc::new(RefCell::new(inner_state));
        let frame_target = WindowFrameTarget::new(&inner);
        let weak_target: Weak<dyn FrameTarget> =
            Rc::downgrade(&frame_target) as Weak<dyn FrameTarget>;
        frame_registry.register(id, weak_target);

        Self {
            inner,
            _frame_target: frame_target,
            next_popup_window_id: id.saturating_mul(1024).saturating_add(1),
        }
    }

    /// Attaches a newly created `ANativeWindow*` from `SurfaceHolder.Callback.surfaceCreated`.
    pub fn on_surface_created(&self, native_window: *mut ANativeWindow) {
        let (previous_window, width_pixels, height_pixels, scale) = {
            let mut guard = self.inner.borrow_mut();
            let previous_window = guard.replace_native_window(native_window);
            (
                previous_window,
                guard.surface_size.width,
                guard.surface_size.height,
                guard.scale_factor,
            )
        };
        dispatch_event(&self.inner, WindowEvent::RendererReset);
        if !previous_window.is_null() {
            unsafe { ndk::native_window_release(previous_window) };
        }
        dispatch_event(
            &self.inner,
            WindowEvent::Resize {
                width_pixels,
                height_pixels,
                scale,
            },
        );
    }

    /// Updates surface dimensions from `SurfaceHolder.Callback.surfaceChanged`.
    pub fn on_surface_changed(&self, width_pixels: u32, height_pixels: u32, scale: f32) {
        let new_scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            self.inner.borrow().scale_factor
        };
        let (changed, popups) = {
            let mut guard = self.inner.borrow_mut();
            let previous_size = guard.surface_size;
            let previous_scale = guard.scale_factor;
            guard.surface_size = SurfaceSize {
                width: width_pixels.max(1),
                height: height_pixels.max(1),
            };
            guard.scale_factor = new_scale;
            guard
                .popups
                .retain(|weak_popup| weak_popup.strong_count() > 0);
            let changed =
                previous_size != guard.surface_size || (previous_scale - new_scale).abs() > 1e-4;
            (changed, guard.popups.clone())
        };
        if changed {
            dispatch_event(
                &self.inner,
                WindowEvent::Resize {
                    width_pixels: width_pixels.max(1),
                    height_pixels: height_pixels.max(1),
                    scale: new_scale,
                },
            );
            reposition_child_popups(&self.inner, &popups);
        }
    }

    /// Releases the `ANativeWindow*` on `SurfaceHolder.Callback.surfaceDestroyed`.
    pub fn on_surface_destroyed(&self) {
        let previous_window = {
            let mut state_guard = self.inner.borrow_mut();
            let previous_window = state_guard.replace_native_window(core::ptr::null_mut());
            state_guard.frame_scheduled = false;
            previous_window
        };
        dispatch_event(&self.inner, WindowEvent::RendererReset);
        if !previous_window.is_null() {
            unsafe { ndk::native_window_release(previous_window) };
        }
    }

    /// Updates safe-area, display cutout, IME soft-keyboard, multi-window, and fold posture
    /// insets, automatically repositioning all open popups so they stay above the IME.
    pub fn on_insets_changed(&self, insets: WindowInsetsState) {
        apply_insets_and_reposition_popups(&self.inner, insets);
    }

    /// Convenience helper updating just safe-area & IME insets from physical pixel values.
    pub fn update_system_and_ime_insets(
        &self,
        system_bars_pixels: [i32; 4],
        cutout_pixels: [i32; 4],
        ime_pixels: [i32; 4],
        ime_visible: bool,
        window_mode: MultiWindowMode,
        fold_posture: FoldPosture,
    ) {
        let scale = self.scale_factor();
        let next_insets = WindowInsetsState {
            system_bars: DisplayInsets::from_physical(
                system_bars_pixels[0],
                system_bars_pixels[1],
                system_bars_pixels[2],
                system_bars_pixels[3],
                scale,
            ),
            display_cutout: DisplayInsets::from_physical(
                cutout_pixels[0],
                cutout_pixels[1],
                cutout_pixels[2],
                cutout_pixels[3],
                scale,
            ),
            ime: DisplayInsets::from_physical(
                ime_pixels[0],
                ime_pixels[1],
                ime_pixels[2],
                ime_pixels[3],
                scale,
            ),
            system_gestures: self.inner.borrow().insets.system_gestures,
            ime_visible,
            window_mode,
            fold_posture,
        };
        self.on_insets_changed(next_insets);
    }

    /// Returns a snapshot of the window's active [`WindowInsetsState`].
    pub fn insets(&self) -> WindowInsetsState {
        self.inner.borrow().insets
    }

    /// Processes an Android `MotionEvent` batch and dispatches translated Cuju pointer events.
    pub fn on_motion_event(&self, input: &AndroidMotionInput) {
        let events = {
            let mut state_guard = self.inner.borrow_mut();
            let scale = state_guard.scale_factor;
            state_guard.touch_tracker.process_motion(input, scale)
        };
        for event in events {
            dispatch_event(&self.inner, event);
        }
    }

    /// Processes an Android `KeyEvent` and dispatches Cuju `KeyDown`/`KeyUp`/`TextInput` events.
    pub fn on_key_event(
        &self,
        keycode: i32,
        meta_state: i32,
        is_down: bool,
        repeat_count: u32,
        unicode_char: u32,
    ) {
        let events =
            translate_android_key_event(keycode, meta_state, is_down, repeat_count, unicode_char);
        for event in events {
            dispatch_event(&self.inner, event);
        }
    }

    /// Handles `InputConnection.setComposingText(text, newCursorPosition)`.
    pub fn on_ime_set_composing(&self, text: &str, new_cursor_position: i32) {
        let events = {
            let mut state_guard = self.inner.borrow_mut();
            state_guard
                .ime_state
                .set_composing_text(text, new_cursor_position)
        };
        for event in events {
            dispatch_event(&self.inner, event);
        }
    }

    /// Handles `InputConnection.commitText(text, newCursorPosition)`.
    pub fn on_ime_commit(&self, text: &str) {
        let events = {
            let mut state_guard = self.inner.borrow_mut();
            state_guard.ime_state.commit_text(text)
        };
        for event in events {
            dispatch_event(&self.inner, event);
        }
    }

    /// Handles `InputConnection.finishComposingText()`.
    pub fn on_ime_finish_composing(&self) {
        let events = {
            let mut state_guard = self.inner.borrow_mut();
            state_guard.ime_state.finish_composing_text()
        };
        for event in events {
            dispatch_event(&self.inner, event);
        }
    }

    /// Updates focus state and cancels any active touch/composition on focus loss.
    pub fn on_focus_changed(&self, focused: bool) {
        let cancel_event = {
            let mut state_guard = self.inner.borrow_mut();
            state_guard.focused = focused;
            if !focused {
                state_guard.touch_tracker.reset();
                state_guard.ime_state.cancel_composing()
            } else {
                None
            }
        };
        if let Some(event) = cancel_event {
            dispatch_event(&self.inner, event);
        }
        dispatch_event(&self.inner, WindowEvent::Focus { focused });
    }

    /// Handles an Android 14+ predictive back gesture event (`onBackStarted`/`Progressed`/`Cancelled`/`Invoked`).
    pub fn on_back_gesture_invoked(&self) -> BackGestureAction {
        let (action, top_popup) = {
            let mut state_guard = self.inner.borrow_mut();
            state_guard
                .popups
                .retain(|weak_popup| weak_popup.strong_count() > 0);
            let has_popups = !state_guard.popups.is_empty();
            let action = state_guard.back_gesture.on_invoked(has_popups);
            let top = if matches!(action, BackGestureAction::DismissTopPopup) {
                state_guard.popups.last().and_then(Weak::upgrade)
            } else {
                None
            };
            (action, top)
        };

        match action {
            BackGestureAction::DismissTopPopup => {
                if let Some(popup_rc) = top_popup {
                    dispatch_event(&popup_rc, WindowEvent::CloseRequested);
                }
            }
            BackGestureAction::DispatchAppBack => {
                dispatch_event(
                    &self.inner,
                    WindowEvent::KeyDown {
                        key_code: vk::BROWSER_BACK,
                        modifiers: cuju_platform::KeyModifiers::empty(),
                        repeat: false,
                    },
                );
                dispatch_event(&self.inner, WindowEvent::CloseRequested);
            }
            BackGestureAction::Progress { .. } | BackGestureAction::Cancelled => {}
        }
        action
    }

    pub fn on_back_gesture_started(&self, edge: BackGestureEdge) -> BackGestureAction {
        self.inner.borrow_mut().back_gesture.on_started(edge)
    }

    pub fn on_back_gesture_progressed(
        &self,
        progress: f32,
        edge: BackGestureEdge,
    ) -> BackGestureAction {
        self.inner
            .borrow_mut()
            .back_gesture
            .on_progressed(progress, edge)
    }

    pub fn on_back_gesture_cancelled(&self) -> BackGestureAction {
        self.inner.borrow_mut().back_gesture.on_cancelled()
    }

    /// Notifies the window that a Vulkan swapchain frame was presented.
    pub fn notify_frame_presented(&mut self) {
        self.inner.borrow_mut().frame_scheduled = false;
    }

    /// Creates a [`cuju_vulkan::VulkanRenderer`] bound to this window's active `ANativeWindow*`.
    ///
    /// Returns [`PlatformError::SurfaceLost`] if no `ANativeWindow*` is currently attached
    /// (for example before `surfaceCreated` or after `surfaceDestroyed`).
    ///
    /// # Safety
    /// The returned [`cuju_vulkan::VulkanRenderer`] holds a Vulkan `VkSurfaceKHR` and swapchain
    /// backed by the currently attached `ANativeWindow*`, which is released via
    /// `ANativeWindow_release` when [`AndroidWindow::on_surface_destroyed`] or
    /// [`AndroidWindow::on_surface_created`] runs (or when this [`AndroidWindow`] is dropped).
    ///
    /// The caller MUST uphold all of the following lifetime invariants:
    /// - Drop the returned [`cuju_vulkan::VulkanRenderer`] BEFORE [`AndroidWindow::on_surface_destroyed`]
    ///   releases the underlying `ANativeWindow*`, before [`AndroidWindow::on_surface_created`]
    ///   replaces the window surface, and before dropping this [`AndroidWindow`].
    /// - Handle [`WindowEvent::RendererReset`] synchronously by dropping the active
    ///   [`cuju_vulkan::VulkanRenderer`] before returning from the event handler and before
    ///   acknowledging `SurfaceHolder.Callback.surfaceDestroyed` to Android.
    pub unsafe fn create_vulkan_renderer(
        &self,
    ) -> Result<cuju_vulkan::VulkanRenderer, PlatformError> {
        let (handle, size) = {
            let state_guard = self.inner.borrow();
            if state_guard.native_window.is_null() {
                return Err(PlatformError::SurfaceLost(String::from(
                    "AndroidWindow has no attached ANativeWindow",
                )));
            }
            (
                SurfaceHandle::AndroidNativeWindow {
                    native_window: state_guard.native_window.cast::<c_void>(),
                },
                state_guard.surface_size,
            )
        };
        // SAFETY: `native_window` is non-null and retained via `ANativeWindow_acquire`; caller
        // guarantees per the `# Safety` contract to drop the returned `VulkanRenderer` before
        // `on_surface_destroyed`, surface replacement, or window drop releases `ANativeWindow*`.
        unsafe { cuju_vulkan::VulkanRenderer::new_for_surface_handle(handle, size) }
    }

    fn schedule_frame(&self, delay: Option<Duration>) {
        schedule_window_frame(&self.inner, delay);
    }
}

impl PlatformWindow for AndroidWindow {
    fn id(&self) -> u64 {
        self.inner.borrow().id
    }

    fn surface_handle(&self) -> SurfaceHandle {
        SurfaceHandle::AndroidNativeWindow {
            native_window: self.inner.borrow().native_window.cast::<c_void>(),
        }
    }

    fn surface_size(&self) -> SurfaceSize {
        self.inner.borrow().surface_size
    }

    fn scale_factor(&self) -> f32 {
        self.inner.borrow().scale_factor
    }

    fn is_focused(&self) -> bool {
        self.inner.borrow().focused
    }

    fn state(&self) -> WindowState {
        self.inner.borrow().state
    }

    fn request_frame(&mut self) {
        self.schedule_frame(None);
    }

    fn request_frame_after(&mut self, delay: Duration) {
        self.schedule_frame(Some(delay));
    }

    fn close(&mut self) {
        let already_closed = {
            let mut state_guard = self.inner.borrow_mut();
            let previous_closed = state_guard.closed;
            state_guard.closed = true;
            state_guard.frame_scheduled = false;
            previous_closed
        };
        if !already_closed {
            dispatch_event(&self.inner, WindowEvent::Closed);
            self.inner.borrow_mut().events = None;
        }
    }

    fn set_title(&mut self, title: &str) {
        self.inner.borrow_mut().title = title.to_owned();
    }

    fn set_cursor(&mut self, shape: CursorShape) {
        self.inner.borrow_mut().cursor = shape;
    }

    fn set_ime_state(&mut self, rectangle: TextInputRect) {
        let mut state_guard = self.inner.borrow_mut();
        let was_enabled = state_guard.ime_rect.enabled;
        state_guard.ime_rect = rectangle;
        if was_enabled && !rectangle.enabled {
            let _ = state_guard.ime_state.cancel_composing();
        }
    }

    fn set_state(&mut self, state: WindowState) {
        let changed = {
            let mut state_guard = self.inner.borrow_mut();
            if state_guard.state != state {
                state_guard.state = state;
                true
            } else {
                false
            }
        };
        if changed {
            dispatch_event(&self.inner, WindowEvent::StateChanged(state));
        }
    }

    fn set_appearance(&mut self, dark: bool) {
        self.inner.borrow_mut().appearance.dark = dark;
    }

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        match material {
            WindowMaterial::None => MaterialSupport::Full,
            // Android 12+ (API 31) supports RenderEffect / Window.setBackgroundBlurRadius
            WindowMaterial::Blur => MaterialSupport::Blur,
            _ => MaterialSupport::None,
        }
    }

    fn set_window_material(&mut self, material: WindowMaterial, _blur_radius: f32) {
        self.inner.borrow_mut().material = material;
    }

    fn perform_window_action(&mut self, action: WindowActionKind, _edge_flags: u8) {
        match action {
            WindowActionKind::Close => self.close(),
            WindowActionKind::SetFullscreen => self.set_state(WindowState::Fullscreen),
            WindowActionKind::UnsetFullscreen | WindowActionKind::Restore => {
                self.set_state(WindowState::Normal);
            }
            WindowActionKind::Minimize => self.set_state(WindowState::Minimized),
            WindowActionKind::Maximize => self.set_state(WindowState::Maximized),
            WindowActionKind::BeginDrag | WindowActionKind::BeginResize => {}
        }
    }

    fn create_popup(
        &mut self,
        popup_id: u64,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
    ) -> Result<Box<dyn PlatformPopup>, PlatformError> {
        if self.inner.borrow().closed {
            return Err(PlatformError::SurfaceLost(String::from(
                "cannot create popup on a closed AndroidWindow",
            )));
        }

        let (root_logical, scale, insets, frame_registry, waker, appearance) = {
            let state_guard = self.inner.borrow();
            (
                state_guard.logical_size(),
                state_guard.scale_factor,
                state_guard.insets,
                Rc::clone(&state_guard.frame_registry),
                state_guard.waker.clone(),
                state_guard.appearance,
            )
        };

        let popup_geometry =
            compute_android_popup_placement(request, [0.0, 0.0], root_logical, scale, &insets);
        let window_id = self.next_popup_window_id;
        self.next_popup_window_id = self.next_popup_window_id.saturating_add(1);

        let popup_inner = Rc::new(RefCell::new(WindowInner {
            id: window_id,
            popup_id: Some(popup_id),
            title: String::new(),
            native_window: core::ptr::null_mut(),
            surface_size: SurfaceSize {
                width: popup_geometry.surface_frame_pixels[2].max(1) as u32,
                height: popup_geometry.surface_frame_pixels[3].max(1) as u32,
            },
            scale_factor: scale,
            focused: false,
            state: WindowState::Normal,
            closed: false,
            frame_scheduled: false,
            cursor: CursorShape::Default,
            ime_rect: TextInputRect::default(),
            ime_state: AndroidImeState::new(),
            insets,
            touch_tracker: TouchPointerTracker::new(),
            back_gesture: BackGestureState::new(),
            appearance,
            material: WindowMaterial::None,
            events: Some(events),
            pending_events: Vec::new(),
            popups: Vec::new(),
            popup_request: Some(*request),
            popup_geometry,
            popup_owner: Some(Rc::downgrade(&self.inner)),
            frame_registry: Rc::clone(&frame_registry),
            waker,
        }));

        let frame_target = WindowFrameTarget::new(&popup_inner);
        frame_registry.register(
            window_id,
            Rc::downgrade(&frame_target) as Weak<dyn FrameTarget>,
        );

        self.inner
            .borrow_mut()
            .popups
            .push(Rc::downgrade(&popup_inner));

        Ok(Box::new(AndroidPopup {
            inner: popup_inner,
            _frame_target: frame_target,
        }))
    }
}

/// Owned Android popup surface anchored to an [`AndroidWindow`] that automatically stays inside
/// safe-area insets and strictly above the active IME soft keyboard.
pub struct AndroidPopup {
    pub(crate) inner: Rc<RefCell<WindowInner>>,
    _frame_target: Rc<WindowFrameTarget>,
}

impl AndroidPopup {
    /// Returns the resolved physical surface frame `[x_pixels, y_pixels, width_pixels, height_pixels]` in root window pixels.
    pub fn surface_frame_pixels(&self) -> [i32; 4] {
        self.inner.borrow().popup_geometry.surface_frame_pixels
    }

    /// Attaches a native `ANativeWindow*` for the popup's dedicated `SurfaceView`.
    pub fn on_surface_created(&self, native_window: *mut ANativeWindow) {
        let previous_window = self.inner.borrow_mut().replace_native_window(native_window);
        dispatch_event(&self.inner, WindowEvent::RendererReset);
        if !previous_window.is_null() {
            unsafe { ndk::native_window_release(previous_window) };
        }
    }
}

impl PlatformWindow for AndroidPopup {
    fn id(&self) -> u64 {
        self.inner.borrow().id
    }

    fn surface_handle(&self) -> SurfaceHandle {
        SurfaceHandle::AndroidNativeWindow {
            native_window: self.inner.borrow().native_window.cast::<c_void>(),
        }
    }

    fn surface_size(&self) -> SurfaceSize {
        self.inner.borrow().surface_size
    }

    fn scale_factor(&self) -> f32 {
        self.inner.borrow().scale_factor
    }

    fn is_focused(&self) -> bool {
        false
    }

    fn request_frame(&mut self) {
        schedule_window_frame(&self.inner, None);
    }

    fn request_frame_after(&mut self, delay: Duration) {
        schedule_window_frame(&self.inner, Some(delay));
    }

    fn close(&mut self) {
        let (already_closed, owner_weak) = {
            let mut state_guard = self.inner.borrow_mut();
            let previous_closed = state_guard.closed;
            state_guard.closed = true;
            state_guard.frame_scheduled = false;
            (previous_closed, state_guard.popup_owner.clone())
        };
        if let Some(owner) = owner_weak.and_then(|weak_owner| weak_owner.upgrade()) {
            let my_id = self.inner.borrow().id;
            owner.borrow_mut().popups.retain(|weak_popup| {
                weak_popup
                    .upgrade()
                    .is_some_and(|popup_state| popup_state.borrow().id != my_id)
            });
        }
        if !already_closed {
            dispatch_event(&self.inner, WindowEvent::Closed);
            self.inner.borrow_mut().events = None;
        }
    }

    fn set_title(&mut self, title: &str) {
        self.inner.borrow_mut().title = title.to_owned();
    }

    fn set_cursor(&mut self, shape: CursorShape) {
        self.inner.borrow_mut().cursor = shape;
    }

    fn set_ime_state(&mut self, rectangle: TextInputRect) {
        // Popups never take focus on Android: forward IME rect to the root owner window.
        let owner_option = self
            .inner
            .borrow()
            .popup_owner
            .as_ref()
            .and_then(Weak::upgrade);
        if let Some(owner) = owner_option {
            owner.borrow_mut().ime_rect = rectangle;
        }
        self.inner.borrow_mut().ime_rect = rectangle;
    }
}

impl PlatformPopup for AndroidPopup {
    fn popup_id(&self) -> u64 {
        self.inner.borrow().popup_id.unwrap_or(0)
    }

    fn placement(&self) -> PopupPlacement {
        self.inner.borrow().popup_geometry.placement
    }

    fn reposition(&mut self, request: &PopupRequest) -> Result<(), PlatformError> {
        let (owner_rc, previous_size) = {
            let state_guard = self.inner.borrow();
            if state_guard.closed {
                return Err(PlatformError::SurfaceLost(String::from(
                    "cannot reposition a closed AndroidPopup",
                )));
            }
            let owner = state_guard
                .popup_owner
                .as_ref()
                .and_then(Weak::upgrade)
                .ok_or_else(|| {
                    PlatformError::SurfaceLost(String::from("AndroidPopup owner window dropped"))
                })?;
            (owner, state_guard.surface_size)
        };

        let (root_logical, scale, insets) = {
            let owner_guard = owner_rc.borrow();
            (
                owner_guard.logical_size(),
                owner_guard.scale_factor,
                owner_guard.insets,
            )
        };

        let popup_geometry =
            compute_android_popup_placement(request, [0.0, 0.0], root_logical, scale, &insets);
        let new_size = SurfaceSize {
            width: popup_geometry.surface_frame_pixels[2].max(1) as u32,
            height: popup_geometry.surface_frame_pixels[3].max(1) as u32,
        };

        {
            let mut state_guard = self.inner.borrow_mut();
            state_guard.popup_request = Some(*request);
            state_guard.popup_geometry = popup_geometry;
            state_guard.surface_size = new_size;
            state_guard.scale_factor = scale;
            state_guard.insets = insets;
        }

        if new_size != previous_size {
            dispatch_event(
                &self.inner,
                WindowEvent::Resize {
                    width_pixels: new_size.width,
                    height_pixels: new_size.height,
                    scale,
                },
            );
        }
        let _ = monotonic_ms();
        Ok(())
    }
}

/// Applies updated insets to `inner_rc` and repositions all live child popups so they remain
/// inside safe-area bounds and strictly above the active IME soft keyboard.
pub(crate) fn apply_insets_and_reposition_popups(
    inner_rc: &Rc<RefCell<WindowInner>>,
    insets: WindowInsetsState,
) {
    let popups = {
        let mut state_guard = inner_rc.borrow_mut();
        state_guard.insets = insets;
        state_guard
            .popups
            .retain(|weak_popup| weak_popup.strong_count() > 0);
        state_guard.popups.clone()
    };
    reposition_child_popups(inner_rc, &popups);
}

/// Re-computes geometry for all live child popups when root insets (e.g. IME keyboard) or size change.
fn reposition_child_popups(
    owner: &Rc<RefCell<WindowInner>>,
    popups: &[Weak<RefCell<WindowInner>>],
) {
    let (root_logical, scale, insets) = {
        let owner_guard = owner.borrow();
        (
            owner_guard.logical_size(),
            owner_guard.scale_factor,
            owner_guard.insets,
        )
    };

    for weak in popups {
        let Some(popup_rc) = weak.upgrade() else {
            continue;
        };
        let resize_event = {
            let mut popup_guard = popup_rc.borrow_mut();
            if popup_guard.closed {
                continue;
            }
            let Some(request) = popup_guard.popup_request else {
                continue;
            };
            let popup_geometry =
                compute_android_popup_placement(&request, [0.0, 0.0], root_logical, scale, &insets);
            let new_size = SurfaceSize {
                width: popup_geometry.surface_frame_pixels[2].max(1) as u32,
                height: popup_geometry.surface_frame_pixels[3].max(1) as u32,
            };
            let size_changed = new_size != popup_guard.surface_size;
            popup_guard.popup_geometry = popup_geometry;
            popup_guard.surface_size = new_size;
            popup_guard.scale_factor = scale;
            popup_guard.insets = insets;
            size_changed.then_some(WindowEvent::Resize {
                width_pixels: new_size.width,
                height_pixels: new_size.height,
                scale,
            })
        };
        if let Some(event) = resize_event {
            dispatch_event(&popup_rc, event);
        }
    }
}

//! Public `AppHost` handle: construction, controls and queries, headless pumping, and teardown.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cuju_abi::{AbiError, CleverApp};
use cuju_platform::{
    ChildWindowSpec, CodecError, CursorShape, EffectCmd, EffectEvent, FrameHeader, FrameHit,
    InputEvent, Platform, PlatformWaker, PlatformWindow, RenderMode, Renderer, SurfaceSize,
    SystemAppearance, WindowActionKind, WindowConfig, encode_effect_event_batch,
};
use cuju_testing::{HeadlessPlatform, HeadlessWindow, PaintSinkRecorder};

use crate::host::engine::{HostAsyncInbox, HostEngine, HostEngineConfig};
use crate::host::error::RunnerError;
use crate::host::events::HostEventBridge;
use crate::host::trapped_answers::TrappedAnswers;
use crate::host::waker::RewakeOnDrainWaker;
use crate::host::window::HostWindow;
use crate::host::{AppHostOptions, HostCore, RendererFactory, execute_deferred_platform_ops};
use crate::hot_reload::HotReloadEvent;
use crate::overlay::{ErrorOverlayState, PerfHudState};
use crate::services_bridge::ServicesBridge;

/// Unified native/headless application host coordinating `Platform`, `CleverApp`, `Renderer`,
/// `PaintSinkRecorder`, and `ServicesBridge`.
///
/// Field declaration order ensures `inner` (popups -> renderer -> window -> services) drops
/// strictly BEFORE `platform`.
pub struct AppHost<P: Platform, R: Renderer>
where
    P::Window: HostWindow,
{
    inner: Rc<RefCell<HostCore<P::Window, R>>>,
    platform: P,
    window_id: u64,
}

impl<P: Platform, R: Renderer> AppHost<P, R>
where
    P::Window: HostWindow + 'static,
    R: 'static,
{
    /// Creates a new [`AppHost`] with an already-constructed renderer (typically headless).
    pub fn new(
        platform: P,
        window_config: &WindowConfig,
        app: CleverApp,
        renderer: R,
        services: ServicesBridge,
        options: AppHostOptions,
    ) -> Result<Self, RunnerError> {
        Self::build(
            platform,
            window_config,
            app,
            Some(renderer),
            None,
            services,
            options,
        )
    }

    /// Creates a new [`AppHost`] with a lazy renderer factory (used by Wayland so Vulkan
    /// swapchain creation waits until after initial configure / non-zero surface size).
    pub fn new_lazy_renderer(
        platform: P,
        window_config: &WindowConfig,
        app: CleverApp,
        renderer_factory: RendererFactory<R>,
        services: ServicesBridge,
        options: AppHostOptions,
    ) -> Result<Self, RunnerError> {
        Self::build(
            platform,
            window_config,
            app,
            None,
            Some(renderer_factory),
            services,
            options,
        )
    }

    fn build(
        mut platform: P,
        window_config: &WindowConfig,
        app: CleverApp,
        renderer: Option<R>,
        renderer_factory: Option<RendererFactory<R>>,
        services: ServicesBridge,
        options: AppHostOptions,
    ) -> Result<Self, RunnerError> {
        let waker: Arc<dyn PlatformWaker> = Arc::new(RewakeOnDrainWaker::new(platform.waker()));
        let async_inbox = Arc::new(Mutex::new(VecDeque::new()));
        let reentrant_events = Arc::new(Mutex::new(VecDeque::new()));
        let engine = HostEngine::new(
            HostEngineConfig {
                base_render_mode: options.base_render_mode,
                disable_memo: options.disable_memo,
                disable_patch: options.disable_patch,
                offscreen_render: options.offscreen_render,
                performance_hud: options.performance_hud,
                initial_title: options.initial_title,
                surface_size: window_config.size,
                scale_factor: 1.0,
                title_bar: window_config.title_bar,
                resizable: window_config.resizable,
                window_state: window_config.state,
                initial_appearance: SystemAppearance::default(),
                forced_dark: None,
                log_prefix: "cuju-runner",
            },
            renderer,
            renderer_factory,
            services,
            Arc::clone(&waker),
            async_inbox,
            Arc::clone(&reentrant_events),
        );
        let core = Rc::new(RefCell::new(HostCore {
            engine,
            app,
            trapped_answers: TrappedAnswers::default(),
            strict_render_mode_flags: options.strict_render_mode_flags,
            high_flags_accepted: false,
            legacy_render_mode_only: false,
            last_render_mode_bits_sent: None,
            trap_recoveries: 0,
            last_header: None,
        }));

        let bridge = Box::new(HostEventBridge::new(
            Rc::downgrade(&core),
            reentrant_events,
            waker,
        ));
        let window = platform.create_window(window_config, bridge)?;
        let window_id = window.id();
        core.borrow_mut().engine.attach_window(window);

        Ok(Self {
            inner: core,
            platform,
            window_id,
        })
    }

    /// Returns the managed top-level window ID.
    pub const fn window_id(&self) -> u64 {
        self.window_id
    }

    /// Returns an immutable reference to the underlying [`Platform`].
    pub fn platform(&self) -> &P {
        &self.platform
    }

    /// Returns a mutable reference to the underlying [`Platform`].
    pub fn platform_mut(&mut self) -> &mut P {
        &mut self.platform
    }

    /// Requests a new frame on the managed window.
    pub fn request_frame(&mut self) {
        self.inner.borrow_mut().engine.request_frame_if_alive();
    }

    /// Enqueues an explicit [`InputEvent`] to be sent on the next stepped frame and requests a frame.
    pub fn enqueue_input(&mut self, event: InputEvent) {
        self.inner.borrow_mut().engine.enqueue_input(event);
    }

    /// Hot-reloads a dynamic [`CleverApp`] to `shared_library_path`, resetting legacy flag
    /// fallback, clearing any active Error Overlay, and arming `FORCE_FULL_REBUILD` (`0x400`)
    /// for the next frame.
    pub fn reload_dynamic(&mut self, shared_library_path: &Path) -> Result<(), AbiError> {
        self.inner
            .borrow_mut()
            .apply_hot_reload(shared_library_path)
    }

    /// Processes a [`HotReloadEvent`] immediately (activating Error Overlay on `CompileFailed` or
    /// loading & auto-clearing on `Compiled`).
    pub fn on_hot_reload_event(&mut self, event: HotReloadEvent) {
        self.inner.borrow_mut().handle_hot_reload_event(event);
    }

    /// Returns a snapshot of the current development [`ErrorOverlayState`].
    pub fn error_overlay(&self) -> ErrorOverlayState {
        self.inner.borrow().engine.error_overlay().clone()
    }

    /// Clears any active development Error Overlay and requests a redraw.
    pub fn clear_error_overlay(&mut self) {
        let mut core = self.inner.borrow_mut();
        if core.engine.error_overlay().is_active() {
            core.engine.error_overlay_mut().clear();
            core.engine.invalidate_for_overlay_change();
        }
        core.engine.request_frame_if_alive();
    }

    /// Returns a snapshot of the current [`PerfHudState`].
    pub fn perf_hud(&self) -> PerfHudState {
        self.inner.borrow().engine.perf_hud().clone()
    }

    /// Toggles the Performance HUD overlay and returns its new `enabled` state.
    pub fn toggle_perf_hud(&mut self) -> bool {
        let mut core = self.inner.borrow_mut();
        let enabled = core.engine.perf_hud_mut().toggle();
        core.engine.invalidate_for_overlay_change();
        core.engine.request_frame_if_alive();
        enabled
    }

    /// Explicitly sets whether the Performance HUD overlay is enabled.
    pub fn set_perf_hud_enabled(&mut self, enabled: bool) {
        let mut core = self.inner.borrow_mut();
        if core.engine.perf_hud().is_enabled() != enabled {
            core.engine.perf_hud_mut().set_enabled(enabled);
            core.engine.invalidate_for_overlay_change();
        }
        core.engine.request_frame_if_alive();
    }

    /// Submits a single [`EffectCmd`] through `ServicesBridge` (handling KV storage, timers, I/O,
    /// `OpenUrl`, and multi-window child tracking).
    pub fn submit_effect_cmd(&mut self, command: EffectCmd) {
        self.inner
            .borrow_mut()
            .engine
            .services_mut()
            .submit_effect(command);
    }

    /// Decodes a `CJEF` binary effect command batch and submits every command.
    pub fn submit_effect_batch_wire(&mut self, wire_bytes: &[u8]) -> Result<usize, CodecError> {
        self.inner
            .borrow_mut()
            .engine
            .services_mut()
            .submit_effect_wire(wire_bytes)
    }

    /// Drains all completed [`EffectEvent`]s accumulated from background executors and frame polls.
    pub fn drain_effect_events(&mut self) -> Vec<EffectEvent> {
        self.inner.borrow_mut().engine.drain_effect_events()
    }

    /// Drains all completed [`EffectEvent`]s encoded as a `CJEF` wire event batch.
    pub fn drain_effect_events_wire(&mut self) -> Vec<u8> {
        let events = self.drain_effect_events();
        encode_effect_event_batch(&events)
    }

    /// Forwards external OS dropped file paths into the effect event channel.
    pub fn inject_files_dropped<S: AsRef<str>>(&mut self, paths: &[S]) {
        let mut core = self.inner.borrow_mut();
        core.engine.services_mut().inject_files_dropped(paths);
        core.engine.request_frame_if_alive();
    }

    /// Returns all currently open child windows tracked from `EffectCmd::OpenWindow`.
    pub fn open_child_windows(&self) -> Vec<ChildWindowSpec> {
        self.inner.borrow().engine.services().open_child_windows()
    }

    /// Returns `true` when any open modal child window targets `parent_window_id`.
    pub fn has_modal_child(&self, parent_window_id: u64) -> bool {
        self.inner
            .borrow()
            .engine
            .services()
            .has_modal_child_for(parent_window_id)
    }

    /// Runs `callback` with mutable access to the host's [`ServicesBridge`] (for assets, KV
    /// storage, mock effect scripting, or shortcut platform configuration).
    pub fn with_services_mut<T>(&mut self, callback: impl FnOnce(&mut ServicesBridge) -> T) -> T {
        let mut core = self.inner.borrow_mut();
        callback(core.engine.services_mut())
    }

    /// Returns the number of frames rendered so far.
    pub fn frames_rendered(&self) -> u64 {
        self.inner.borrow().engine.frames_rendered()
    }

    /// Returns the number of recoverable Clever traps handled so far.
    pub fn trap_recoveries(&self) -> u64 {
        self.inner.borrow().trap_recoveries
    }

    /// Returns the exact `renderMode` bitfield sent in the most recent successful `cuju_step`.
    pub fn last_render_mode_bits_sent(&self) -> Option<u32> {
        self.inner.borrow().last_render_mode_bits_sent
    }

    /// Returns `true` if the host fell back to stripping high `renderMode` flags for a legacy stub.
    pub fn legacy_render_mode_only(&self) -> bool {
        self.inner.borrow().legacy_render_mode_only
    }

    /// Returns the most recent [`FrameHeader`], if at least one frame has completed.
    pub fn last_header(&self) -> Option<FrameHeader> {
        self.inner.borrow().last_header
    }

    /// Returns the most recent window title set by the application.
    pub fn last_title(&self) -> String {
        self.inner.borrow().engine.last_title().to_owned()
    }

    /// Returns the current surface dimensions in physical pixels.
    pub fn surface_size(&self) -> SurfaceSize {
        self.inner.borrow().engine.surface_size()
    }

    /// Returns the most recent offscreen RGBA8 premultiplied framebuffer, if rendered.
    pub fn last_pixels(&self) -> Option<(SurfaceSize, Vec<u8>)> {
        self.inner
            .borrow()
            .engine
            .last_pixels()
            .map(|(size, pixels)| (size, pixels.to_vec()))
    }

    /// Returns a clone of the current [`PaintSinkRecorder`] state.
    pub fn paint_sink_snapshot(&self) -> PaintSinkRecorder {
        self.inner.borrow().engine.paint_sink().clone()
    }

    /// Returns the number of currently open popups tracked by the host.
    pub fn open_popup_count(&self) -> usize {
        self.inner.borrow().engine.open_popup_count()
    }

    /// Returns a clone of the application's latest validated state snapshot.
    pub fn last_good_state(&self) -> Vec<u8> {
        self.inner.borrow().app.last_good_state().to_vec()
    }

    /// Returns `true` when quit has been requested or the window has closed.
    pub fn should_quit(&self) -> bool {
        self.inner.borrow().engine.quit_requested()
    }

    /// Runs a single direct frame step using `base_mode` without requiring a window frame tick
    /// (useful for deterministic headless verification or dual-mode rendering).
    pub fn step_direct(
        &mut self,
        timestamp_milliseconds: u64,
        base_mode: RenderMode,
    ) -> Result<(), RunnerError> {
        self.drain_async_and_deferred()?;
        self.inner
            .borrow_mut()
            .step_and_render(timestamp_milliseconds, base_mode)?;
        self.drain_async_and_deferred()?;
        Ok(())
    }

    /// Drains background async messages, buffered re-entrant window events, accessibility actions,
    /// deferred popup teardown, and deferred platform commands (`SetClipboard`, `RequestClipboard`,
    /// `Quit`).
    pub fn drain_async_and_deferred(&mut self) -> Result<(), RunnerError> {
        let (popups_to_close, operations, log_prefix) = {
            let mut core = self.inner.borrow_mut();
            core.drain_reentrant_events();
            core.drain_async_messages();
            let (popups, operations) = core.engine.take_deferred_work();
            (popups, operations, core.engine.log_prefix())
        };

        let clipboard_inputs = execute_deferred_platform_ops(
            &mut self.platform,
            popups_to_close,
            operations,
            log_prefix,
        );
        if !clipboard_inputs.is_empty() {
            self.inner
                .borrow_mut()
                .engine
                .enqueue_inputs(clipboard_inputs);
        }

        if let Some(error) = self.inner.borrow_mut().engine.take_fatal_error() {
            return Err(RunnerError::Message(error));
        }

        Ok(())
    }

    pub(super) fn async_inbox(&self) -> HostAsyncInbox {
        self.inner.borrow().engine.async_inbox()
    }

    /// Cleanly tears down popups, renderer, window, and background service watchers in safe drop
    /// order (never holding a `RefCell` borrow across `window.close()` or `popup.close()`).
    pub fn shutdown(&mut self) {
        let resources = self.inner.borrow_mut().engine.begin_shutdown();
        resources.finish();
        self.platform.quit();
    }
}

impl<P: Platform, R: Renderer> Drop for AppHost<P, R>
where
    P::Window: HostWindow,
{
    fn drop(&mut self) {
        let resources = self.inner.borrow_mut().engine.begin_shutdown();
        resources.finish();
    }
}

impl<R: Renderer + 'static> AppHost<HeadlessPlatform, R> {
    /// Pumps one headless frame cycle (draining posted tasks, async messages, frame callbacks,
    /// and deferred platform commands).
    pub fn pump_headless_frame(&mut self) -> Result<usize, RunnerError> {
        self.platform.drain_posted();
        self.drain_async_and_deferred()?;
        let dispatched = self.platform.pump_frame();
        self.platform.drain_posted();
        self.drain_async_and_deferred()?;
        Ok(dispatched)
    }

    /// Advances the headless [`cuju_testing::ManualClock`] by `delta` and pumps due frames.
    pub fn advance_and_pump_headless(&mut self, delta: Duration) -> Result<usize, RunnerError> {
        self.platform.drain_posted();
        self.drain_async_and_deferred()?;
        let dispatched = self.platform.advance_and_pump(delta);
        self.platform.drain_posted();
        self.drain_async_and_deferred()?;
        Ok(dispatched)
    }

    /// Exposes a copy of the headless window's recorded title.
    pub fn headless_window_title(&self) -> Option<String> {
        self.inner
            .borrow()
            .engine
            .window()
            .map(HeadlessWindow::title)
    }

    /// Exposes the headless window's recorded cursor shape.
    pub fn headless_window_cursor(&self) -> Option<CursorShape> {
        self.inner
            .borrow()
            .engine
            .window()
            .map(HeadlessWindow::cursor)
    }

    /// Exposes the headless window's recorded [`PlatformWindow::perform_window_action`] calls.
    pub fn headless_window_actions(&self) -> Vec<(WindowActionKind, u8)> {
        self.inner
            .borrow()
            .engine
            .window()
            .map_or_else(Vec::new, HeadlessWindow::window_actions)
    }

    /// Invokes [`WindowEvents::hit_test_frame`] on the headless window for testing CSD hit-testing.
    ///
    /// [`WindowEvents::hit_test_frame`]: cuju_platform::WindowEvents::hit_test_frame
    pub fn headless_hit_test_frame(&self, x: f32, y: f32) -> FrameHit {
        self.inner
            .borrow()
            .engine
            .window()
            .map_or(FrameHit::Client, |window| window.hit_test_frame(x, y))
    }
}

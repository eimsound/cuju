//! Shared host state machine (`HostEngine`) for push-driven (`cuju-runner`) and pull-driven
//! (`cuju-host`) native/headless Cuju hosts.

mod events;
mod render;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cuju_platform::{
    A11yDiffOp, DecodedImage, EffectEvent, FRAME_DELAY_NONE, FrameFlags, FrameHeader, GlyphAtlas,
    InputEvent, PlatformCmd, PlatformError, PlatformPopup, PlatformWaker, RenderMode, Renderer,
    SurfaceSize, SystemAppearance, TitleBarStyle, WindowEvent, WindowState,
    encode_effect_event_batch, encode_input_events_into,
};
use cuju_testing::PaintSinkRecorder;

pub use render::SceneStepOutput;

use crate::host::commands::{PlatformCmdState, execute_platform_cmds_shared};
use crate::host::window::HostWindow;
use crate::host::{
    DeferredPlatformOp, RENDER_FLAG_DISABLE_MEMO, RENDER_FLAG_DISABLE_PATCH,
    RENDER_FLAG_FORCE_FULL_REBUILD, RENDER_MODE_MASK, RendererFactory, SceneFingerprint,
    with_forced_dark,
};
use crate::hot_reload::HotReloadEvent;
use crate::overlay::{ErrorOverlayState, PerfHudState};
use crate::services_bridge::ServicesBridge;

/// Asynchronous messages posted from background threads (portal, image decode, hot reload, timers).
pub enum HostAsyncMessage {
    AppearanceChanged(SystemAppearance),
    DesktopFontsChanged,
    FileDialogResult(InputEvent),
    ImageDecoded {
        request_id: u32,
        result: Result<DecodedImage, PlatformError>,
    },
    HotReload(HotReloadEvent),
    PopupClosed(u64),
    AutoQuit,
}

/// Thread-safe FIFO queue delivering [`HostAsyncMessage`]s into [`HostEngine`].
pub type HostAsyncInbox = Arc<Mutex<VecDeque<HostAsyncMessage>>>;

/// Configuration used to initialize a [`HostEngine`].
#[derive(Clone, Debug)]
pub struct HostEngineConfig {
    pub base_render_mode: RenderMode,
    pub disable_memo: bool,
    pub disable_patch: bool,
    pub offscreen_render: bool,
    pub performance_hud: bool,
    pub initial_title: String,
    pub surface_size: SurfaceSize,
    pub scale_factor: f32,
    pub title_bar: TitleBarStyle,
    pub resizable: bool,
    pub window_state: WindowState,
    pub initial_appearance: SystemAppearance,
    pub forced_dark: Option<bool>,
    pub log_prefix: &'static str,
}

/// Platform resources extracted during shutdown so they can be closed and dropped strictly
/// after any `RefCell` borrow of [`HostEngine`] has been released.
///
/// Field declaration order guarantees safe teardown:
/// `popups` -> `renderer` -> `window`.
pub struct ShutdownResources<W: HostWindow, R: Renderer> {
    popups: Vec<Box<dyn PlatformPopup>>,
    renderer: Option<R>,
    window: Option<W>,
}

impl<W: HostWindow, R: Renderer> ShutdownResources<W, R> {
    /// Closes and drops popups, drops the renderer, then closes and drops the window.
    pub fn finish(mut self) {
        self.close_all();
    }

    fn close_all(&mut self) {
        for mut popup in self.popups.drain(..) {
            popup.close();
            drop(popup);
        }
        drop(self.renderer.take());
        if let Some(mut window) = self.window.take() {
            window.close();
            drop(window);
        }
    }
}

impl<W: HostWindow, R: Renderer> Drop for ShutdownResources<W, R> {
    fn drop(&mut self) {
        self.close_all();
    }
}

/// Shared host state machine coordinating window/async event folding, font metrics syncing,
/// popup lifecycle, `ServicesBridge` a11y/effect channels, `PlatformCmd` execution, scene
/// fingerprinting/skip-present, damage rects, dev overlays, glyph resolution, and surface-lost
/// recovery.
///
/// Field declaration order guarantees safe teardown:
/// 1. `popups` and `popups_to_close` drop before `renderer` and `window`.
/// 2. `renderer` drops before `window` (Vulkan swapchain/surface destroyed while `wl_surface*` is live).
/// 3. `window` drops before `Platform` in the owning host (`wl_surface` destroyed while `wl_display*` is live).
pub struct HostEngine<W: HostWindow, R: Renderer> {
    popups: HashMap<u64, Box<dyn PlatformPopup>>,
    popups_to_close: Vec<Box<dyn PlatformPopup>>,
    renderer: Option<R>,
    renderer_factory: Option<RendererFactory<R>>,
    window: Option<W>,
    services: ServicesBridge,
    glyph_atlas: GlyphAtlas,
    /// Decoded images the app still uses, as textures of `renderer`.
    image_textures: HashSet<u32>,
    paint_sink: PaintSinkRecorder,

    waker: Arc<dyn PlatformWaker>,
    async_inbox: HostAsyncInbox,
    reentrant_events: Arc<Mutex<VecDeque<(u64, WindowEvent)>>>,
    deferred_platform_operations: VecDeque<DeferredPlatformOp>,

    pending_inputs: Vec<InputEvent>,
    pending_effect_events: Vec<EffectEvent>,
    input_scratch: Vec<u8>,

    error_overlay: ErrorOverlayState,
    performance_hud: PerfHudState,
    last_good_scene_bytes: Vec<u8>,
    last_good_clear_rgba: Option<[f32; 4]>,
    last_rendered_fingerprint: Option<SceneFingerprint>,
    pending_renderer_resize: bool,

    base_render_mode: RenderMode,
    disable_memo: bool,
    disable_patch: bool,
    force_full_rebuild_next_frame: bool,
    force_full_damage_next_frame: bool,
    offscreen_render: bool,

    current_appearance: SystemAppearance,
    /// Dark (`true`) or light (`false`) regardless of desktop changes; `None` follows the desktop.
    forced_dark: Option<bool>,
    frames_rendered: u64,
    consecutive_surface_lost: u32,
    last_title: String,
    surface_size: SurfaceSize,
    scale_factor: f32,
    title_bar: TitleBarStyle,
    resizable: bool,
    window_state: WindowState,
    last_pixels: Vec<u8>,
    last_pixel_size: SurfaceSize,
    quit_requested: bool,
    fatal_error: Option<String>,
    log_prefix: &'static str,
}

impl<W: HostWindow, R: Renderer> HostEngine<W, R> {
    /// Constructs a new [`HostEngine`] before attaching the created top-level window.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: HostEngineConfig,
        renderer: Option<R>,
        renderer_factory: Option<RendererFactory<R>>,
        services: ServicesBridge,
        waker: Arc<dyn PlatformWaker>,
        async_inbox: HostAsyncInbox,
        reentrant_events: Arc<Mutex<VecDeque<(u64, WindowEvent)>>>,
    ) -> Self {
        let initial_appearance = with_forced_dark(config.initial_appearance, config.forced_dark);
        Self {
            popups: HashMap::new(),
            popups_to_close: Vec::new(),
            renderer,
            renderer_factory,
            window: None,
            services,
            glyph_atlas: GlyphAtlas::new(),
            image_textures: HashSet::new(),
            paint_sink: PaintSinkRecorder::default(),
            waker,
            async_inbox,
            reentrant_events,
            deferred_platform_operations: VecDeque::new(),
            pending_inputs: Vec::new(),
            pending_effect_events: Vec::new(),
            input_scratch: Vec::new(),
            error_overlay: ErrorOverlayState::new(),
            performance_hud: PerfHudState::new(config.performance_hud),
            last_good_scene_bytes: Vec::new(),
            last_good_clear_rgba: None,
            last_rendered_fingerprint: None,
            pending_renderer_resize: false,
            base_render_mode: config.base_render_mode,
            disable_memo: config.disable_memo,
            disable_patch: config.disable_patch,
            force_full_rebuild_next_frame: true,
            force_full_damage_next_frame: false,
            offscreen_render: config.offscreen_render,
            current_appearance: initial_appearance,
            forced_dark: config.forced_dark,
            frames_rendered: 0,
            consecutive_surface_lost: 0,
            last_title: config.initial_title,
            surface_size: config.surface_size,
            scale_factor: config.scale_factor,
            title_bar: config.title_bar,
            resizable: config.resizable,
            window_state: config.window_state,
            last_pixels: Vec::new(),
            last_pixel_size: SurfaceSize::default(),
            quit_requested: false,
            fatal_error: None,
            log_prefix: config.log_prefix,
        }
    }

    /// Attaches the newly created top-level window and syncs initial desktop fonts and geometry.
    pub fn attach_window(&mut self, window: W) {
        self.apply_desktop_fonts();
        self.surface_size = window.surface_size();
        self.scale_factor = window.scale_factor();
        self.window_state = window.state();
        self.window = Some(window);
    }

    /// Begins safe teardown by marking quit, shutting down background services, invalidating
    /// glyph atlas textures, and extracting popups/renderer/window for closing outside any borrow.
    pub fn begin_shutdown(&mut self) -> ShutdownResources<W, R> {
        self.quit_requested = true;
        self.services.shutdown();
        let mut popups: Vec<Box<dyn PlatformPopup>> =
            self.popups.drain().map(|(_, popup)| popup).collect();
        popups.append(&mut self.popups_to_close);
        self.glyph_atlas.invalidate_textures();
        let renderer = self.renderer.take();
        let window = self.window.take();
        ShutdownResources {
            popups,
            renderer,
            window,
        }
    }

    /// Computes the `renderMode` wire bitfield from `base_mode` and retained-update flags.
    pub fn compute_render_mode_bits(&self, base_mode: RenderMode, strip_high_flags: bool) -> u32 {
        let mut bits = base_mode.as_u32() & RENDER_MODE_MASK;
        if self.disable_memo {
            bits |= RENDER_FLAG_DISABLE_MEMO;
        }
        if self.disable_patch {
            bits |= RENDER_FLAG_DISABLE_PATCH;
        }
        if self.force_full_rebuild_next_frame {
            bits |= RENDER_FLAG_FORCE_FULL_REBUILD;
        }
        if strip_high_flags {
            bits &= RENDER_MODE_MASK;
        }
        bits
    }

    /// Requests a new frame on the managed window if quit has not been requested.
    pub fn request_frame_if_alive(&mut self) {
        if !self.quit_requested
            && let Some(window) = self.window.as_mut()
        {
            window.request_frame();
        }
    }

    /// Requests a clean host quit and wakes the platform event loop.
    pub fn request_quit(&mut self) {
        self.quit_requested = true;
        self.deferred_platform_operations
            .push_back(DeferredPlatformOp::Quit);
        let _ = self.waker.wake();
    }

    /// Latches a fatal error message, requests quit, and wakes the platform event loop.
    pub fn record_fatal_error(&mut self, error: String) {
        self.fatal_error = Some(error);
        self.request_quit();
    }

    /// Polls background a11y actions, effect events, and window activation tokens during host
    /// drain, requesting a redraw when new inputs or effects arrive.
    pub fn poll_services_for_drain(&mut self) {
        let a11y_actions = self.services.poll_a11y_actions();
        if !a11y_actions.is_empty() {
            self.pending_inputs.extend(a11y_actions);
            self.request_frame_if_alive();
        }
        let effect_events = self.services.poll_effect_events();
        if !effect_events.is_empty() {
            self.pending_effect_events.extend(effect_events);
            self.request_frame_if_alive();
        }
        if let Some(token) = self.services.take_activation_token()
            && let Some(window) = self.window.as_mut()
        {
            window.activate(&token);
        }
    }

    /// Polls services and extracts deferred popup teardown and platform operations to execute
    /// after releasing any `RefCell` borrow.
    pub fn take_deferred_work(&mut self) -> (Vec<Box<dyn PlatformPopup>>, Vec<DeferredPlatformOp>) {
        self.poll_services_for_drain();
        let popups_to_close = std::mem::take(&mut self.popups_to_close);
        let operations = self.deferred_platform_operations.drain(..).collect();
        (popups_to_close, operations)
    }

    /// Polls accessibility actions and effect events at the beginning of a frame step or poll.
    pub fn poll_services_for_frame(&mut self) {
        let a11y_actions = self.services.poll_a11y_actions();
        if !a11y_actions.is_empty() {
            self.pending_inputs.extend(a11y_actions);
        }
        let effect_events = self.services.poll_effect_events();
        if !effect_events.is_empty() {
            self.pending_effect_events.extend(effect_events);
        }
    }

    /// Prepends initial `Resize` and `Appearance` events ahead of any queued inputs (used by
    /// pull-driven hosts on their first poll).
    pub fn prepend_initial_sync_inputs(&mut self) {
        let appearance = self.current_appearance;
        let mut prefix = Vec::with_capacity(self.pending_inputs.len() + 3);
        prefix.push(InputEvent::Resize {
            width_pixels: self.surface_size.width.max(1),
            height_pixels: self.surface_size.height.max(1),
            scale: self.scale_factor,
        });
        prefix.push(InputEvent::Appearance {
            dark: appearance.dark,
            high_contrast: appearance.high_contrast,
            reduced_motion: appearance.reduced_motion,
            accent_rgba8: appearance.accent_rgba8,
        });
        prefix.append(&mut self.pending_inputs);
        self.pending_inputs = prefix;
    }

    /// Reports the font metrics into `pending_inputs`; the app ignores those it already has.
    pub fn push_font_metrics(&mut self) {
        match self.glyph_atlas.font_metric_events(&mut self.services) {
            Ok(events) => self.pending_inputs.extend(events),
            Err(error) => eprintln!("{}: font measurement failed: {error}", self.log_prefix),
        }
    }

    /// Appends `Tick`, conditionally appends font metrics on boundary rebuild frames, and
    /// encodes `pending_inputs` into `input_scratch`.
    pub fn encode_frame_inputs(&mut self, timestamp_milliseconds: u64) {
        self.pending_inputs.push(InputEvent::Tick {
            timestamp_milliseconds,
        });
        if self.force_full_rebuild_next_frame {
            self.push_font_metrics();
        }
        encode_input_events_into(&self.pending_inputs, &mut self.input_scratch);
    }

    /// Enqueues an explicit [`InputEvent`] and requests a frame.
    pub fn enqueue_input(&mut self, event: InputEvent) {
        self.pending_inputs.push(event);
        self.request_frame_if_alive();
    }

    /// Enqueues a batch of deferred [`InputEvent`]s (e.g. clipboard responses) and requests a frame
    /// if the batch is non-empty.
    pub fn enqueue_inputs(&mut self, events: impl IntoIterator<Item = InputEvent>) {
        let before = self.pending_inputs.len();
        self.pending_inputs.extend(events);
        if self.pending_inputs.len() > before {
            self.request_frame_if_alive();
        }
    }

    /// Applies an accessibility tree diff batch via `ServicesBridge`, logging warnings on failure.
    pub fn apply_a11y_ops(&mut self, operations: &[A11yDiffOp]) {
        if !operations.is_empty()
            && let Err(error) = self.services.apply_a11y_diff(operations)
        {
            eprintln!("{}: accessibility diff warning: {error}", self.log_prefix);
        }
    }

    /// Submits a `CJEF` wire effect command batch via `ServicesBridge`, logging warnings on failure.
    pub fn submit_effect_wire(&mut self, wire_bytes: &[u8]) {
        if !wire_bytes.is_empty()
            && let Err(error) = self.services.submit_effect_wire(wire_bytes)
        {
            eprintln!("{}: effect command batch warning: {error}", self.log_prefix);
        }
    }

    /// Executes a batch of [`PlatformCmd`]s against this engine, wiring async popup-close,
    /// file-dialog, and image-decode completions back into `self.async_inbox`.
    pub fn execute_platform_cmds(&mut self, commands: Vec<PlatformCmd>) {
        if commands.is_empty() {
            return;
        }
        let inbox_popup = Arc::clone(&self.async_inbox);
        let inbox_dialog = Arc::clone(&self.async_inbox);
        let inbox_image = Arc::clone(&self.async_inbox);
        let mut state = PlatformCmdState {
            window: &mut self.window,
            renderer: &mut self.renderer,
            popups: &mut self.popups,
            popups_to_close: &mut self.popups_to_close,
            services: &self.services,
            glyph_atlas: &mut self.glyph_atlas,
            image_textures: &mut self.image_textures,
            waker: &self.waker,
            deferred_platform_operations: &mut self.deferred_platform_operations,
            pending_inputs: &mut self.pending_inputs,
            last_title: &mut self.last_title,
            force_full_damage_next_frame: &mut self.force_full_damage_next_frame,
            force_full_rebuild_next_frame: &mut self.force_full_rebuild_next_frame,
            quit_requested: &mut self.quit_requested,
            log_prefix: self.log_prefix,
        };
        execute_platform_cmds_shared(
            &mut state,
            commands,
            move |popup_id| {
                if let Ok(mut queue) = inbox_popup.lock() {
                    queue.push_back(HostAsyncMessage::PopupClosed(popup_id));
                }
            },
            move |event| {
                if let Ok(mut queue) = inbox_dialog.lock() {
                    queue.push_back(HostAsyncMessage::FileDialogResult(event));
                }
            },
            move |request_id, result| {
                if let Ok(mut queue) = inbox_image.lock() {
                    queue.push_back(HostAsyncMessage::ImageDecoded { request_id, result });
                }
            },
        );
    }

    /// Quits when `header` requests quit, else schedules the next frame per `next_frame_delay_ms`.
    pub fn schedule_next_frame(&mut self, header: FrameHeader) {
        let flags = header.frame_flags();
        if flags.contains(FrameFlags::QUIT_REQUESTED) {
            self.request_quit();
            return;
        }

        if header.next_frame_delay_ms == 0 {
            self.request_frame_if_alive();
        } else if header.next_frame_delay_ms < FRAME_DELAY_NONE
            && let Some(window) = self.window.as_mut()
        {
            window.request_frame_after(Duration::from_millis(header.next_frame_delay_ms));
        }
    }

    /// Polls any newly completed effect events and drains the accumulated effect event queue.
    pub fn drain_effect_events(&mut self) -> Vec<EffectEvent> {
        let polled = self.services.poll_effect_events();
        self.pending_effect_events.extend(polled);
        std::mem::take(&mut self.pending_effect_events)
    }

    /// Encodes and drains already-polled `pending_effect_events` into a `CJEF` wire batch.
    pub fn take_effect_events_wire(&mut self) -> Vec<u8> {
        if self.pending_effect_events.is_empty() {
            Vec::new()
        } else {
            let drained = std::mem::take(&mut self.pending_effect_events);
            encode_effect_event_batch(&drained)
        }
    }

    pub fn record_frame_completed(&mut self) {
        self.frames_rendered = self.frames_rendered.saturating_add(1);
    }

    pub fn clear_force_full_rebuild(&mut self) {
        self.force_full_rebuild_next_frame = false;
    }

    pub fn arm_force_full_rebuild(&mut self) {
        self.force_full_rebuild_next_frame = true;
    }

    pub fn arm_force_full_damage(&mut self) {
        self.force_full_damage_next_frame = true;
    }

    pub fn invalidate_for_overlay_change(&mut self) {
        self.force_full_damage_next_frame = true;
        self.last_rendered_fingerprint = None;
    }

    pub fn invalidate_for_full_rebuild(&mut self) {
        self.force_full_rebuild_next_frame = true;
        self.force_full_damage_next_frame = true;
        self.last_rendered_fingerprint = None;
    }

    pub fn clear_pending_inputs(&mut self) {
        self.pending_inputs.clear();
    }

    pub fn pending_inputs(&self) -> &[InputEvent] {
        &self.pending_inputs
    }

    pub fn pending_inputs_mut(&mut self) -> &mut Vec<InputEvent> {
        &mut self.pending_inputs
    }

    pub fn input_scratch(&self) -> &[u8] {
        &self.input_scratch
    }

    pub fn async_inbox(&self) -> HostAsyncInbox {
        Arc::clone(&self.async_inbox)
    }

    pub fn reentrant_events(&self) -> Arc<Mutex<VecDeque<(u64, WindowEvent)>>> {
        Arc::clone(&self.reentrant_events)
    }

    pub fn waker(&self) -> &Arc<dyn PlatformWaker> {
        &self.waker
    }

    pub fn window(&self) -> Option<&W> {
        self.window.as_ref()
    }

    pub fn services(&self) -> &ServicesBridge {
        &self.services
    }

    pub fn services_mut(&mut self) -> &mut ServicesBridge {
        &mut self.services
    }

    pub fn error_overlay(&self) -> &ErrorOverlayState {
        &self.error_overlay
    }

    pub fn error_overlay_mut(&mut self) -> &mut ErrorOverlayState {
        &mut self.error_overlay
    }

    pub fn perf_hud(&self) -> &PerfHudState {
        &self.performance_hud
    }

    pub fn perf_hud_mut(&mut self) -> &mut PerfHudState {
        &mut self.performance_hud
    }

    pub fn paint_sink(&self) -> &PaintSinkRecorder {
        &self.paint_sink
    }

    pub fn base_render_mode(&self) -> RenderMode {
        self.base_render_mode
    }

    pub fn frames_rendered(&self) -> u64 {
        self.frames_rendered
    }

    pub fn last_title(&self) -> &str {
        &self.last_title
    }

    pub fn surface_size(&self) -> SurfaceSize {
        self.surface_size
    }

    pub fn last_pixels(&self) -> Option<(SurfaceSize, &[u8])> {
        if self.last_pixels.is_empty() {
            None
        } else {
            Some((self.last_pixel_size, &self.last_pixels))
        }
    }

    pub fn open_popup_count(&self) -> usize {
        self.popups.len()
    }

    pub fn quit_requested(&self) -> bool {
        self.quit_requested
    }

    pub fn set_quit_requested(&mut self, quit: bool) {
        self.quit_requested = quit;
    }

    pub fn fatal_error(&self) -> Option<&str> {
        self.fatal_error.as_deref()
    }

    pub fn take_fatal_error(&mut self) -> Option<String> {
        self.fatal_error.take()
    }

    pub fn log_prefix(&self) -> &'static str {
        self.log_prefix
    }
}

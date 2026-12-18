//! `UiTestHarness` state, construction, configuration, and accessors.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cuju_abi::{AbiError, CleverApp};
use cuju_platform::{
    A11yDiffOp, EffectExecutor, FrameHeader, GlyphAtlas, InputEvent, PaintOp,
    PlatformCmd, SceneData, SurfaceSize, TextSystem,
};

use crate::headless::MonospaceTextSystem;
use crate::paint_sink_recorder::PaintSinkRecorder;
use crate::software_renderer::SoftwareRenderer;
use crate::ui_dsl::a11y::{A11yNodeSnapshot, A11yTreeState};
use crate::ui_dsl::assertions::checked_rgba_len;
use crate::ui_dsl::error::TestDslError;

#[derive(Clone, Debug)]
pub(super) enum AppSource {
    #[cfg(feature = "static-app")]
    Static,
    Dynamic(PathBuf),
}

impl AppSource {
    pub(super) fn create(
        &self,
        width: u32,
        height: u32,
        scale: f32,
        dark_mode: bool,
    ) -> Result<CleverApp, AbiError> {
        match self {
            #[cfg(feature = "static-app")]
            Self::Static => CleverApp::new_static(width, height, scale, dark_mode),
            Self::Dynamic(path) => CleverApp::new_dynamic(path, width, height, scale, dark_mode),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum ReplayOp {
    Step {
        events: Vec<InputEvent>,
        force_full_rebuild: bool,
        surface_size: SurfaceSize,
    },
    StateRoundtrip,
}

pub(super) const MAX_REPLAY_HISTORY: usize = 512;

/// High-level declarative UI test harness over [`CleverApp`], [`SoftwareRenderer`],
/// [`PaintSinkRecorder`], and incremental [`A11yDiffOp`] trees.
pub struct UiTestHarness {
    pub(super) source: AppSource,
    pub(super) initial_size: SurfaceSize,
    pub(super) initial_scale: f32,
    pub(super) initial_dark_mode: bool,

    pub(super) application: CleverApp,
    pub(super) paint_application: CleverApp,
    pub(super) naive_application: Option<CleverApp>,

    pub(super) renderer: SoftwareRenderer,
    pub(super) naive_renderer: SoftwareRenderer,
    pub(super) text_system: Box<dyn TextSystem>,
    pub(super) glyph_atlas: GlyphAtlas,
    /// Font metrics the apps were last told about.
    pub(super) sent_font_metrics: Option<[InputEvent; 3]>,
    pub(super) naive_glyph_atlas: GlyphAtlas,
    pub(super) paint_recorder: PaintSinkRecorder,
    pub(super) a11y_tree: A11yTreeState,
    effect_executor: Option<Box<dyn EffectExecutor>>,

    pub(super) parity_enabled: bool,
    pub(super) force_full_rebuild_next: bool,
    pub(super) naive_force_full_rebuild: bool,
    pub(super) replay_history: Vec<ReplayOp>,
    pub(super) replay_overflowed: bool,

    pub(super) surface_size: SurfaceSize,
    pub(super) scale: f32,
    pub(super) dark_mode: bool,
    pub(super) window_title: String,
    pub(super) frame_count: u64,

    pub(super) framebuffer: Vec<u8>,
    pub(super) naive_framebuffer: Vec<u8>,
    pub(super) input_scratch: Vec<u8>,

    pub(super) last_header: Option<FrameHeader>,
    pub(super) last_scene: Option<SceneData>,
    pub(super) last_paint_operations: Vec<PaintOp>,
    pub(super) last_a11y_operations: Vec<A11yDiffOp>,
    pub(super) last_platform_commands: Vec<PlatformCmd>,
}

impl UiTestHarness {
    /// Creates a test harness backed by the statically linked Clever application (`CleverApp::new_static`).
    #[cfg(feature = "static-app")]
    pub fn new_static(
        width: u32,
        height: u32,
        scale: f32,
        dark_mode: bool,
    ) -> Result<Self, TestDslError> {
        Self::new_with_source(AppSource::Static, width, height, scale, dark_mode)
    }

    /// Creates a test harness backed by a dynamically loaded Clever `.so` module (`CleverApp::new_dynamic`).
    pub fn new_dynamic(
        shared_object_path: &Path,
        width: u32,
        height: u32,
        scale: f32,
        dark_mode: bool,
    ) -> Result<Self, TestDslError> {
        Self::new_with_source(
            AppSource::Dynamic(shared_object_path.to_path_buf()),
            width,
            height,
            scale,
            dark_mode,
        )
    }

    fn new_with_source(
        source: AppSource,
        width: u32,
        height: u32,
        scale: f32,
        dark_mode: bool,
    ) -> Result<Self, TestDslError> {
        if width == 0 || height == 0 {
            return Err(TestDslError::InvalidDimensions { width, height });
        }
        let byte_length = checked_rgba_len(width, height)?;
        let safe_scale = sanitize_scale(scale);

        let application = source.create(width, height, safe_scale, dark_mode)?;
        let paint_application = source.create(width, height, safe_scale, dark_mode)?;
        let size = SurfaceSize { width, height };

        Ok(Self {
            source,
            initial_size: size,
            initial_scale: safe_scale,
            initial_dark_mode: dark_mode,
            application,
            paint_application,
            naive_application: None,
            renderer: SoftwareRenderer::default(),
            naive_renderer: SoftwareRenderer::default(),
            text_system: Box::new(MonospaceTextSystem::new()),
            glyph_atlas: GlyphAtlas::new(),
            sent_font_metrics: None,
            naive_glyph_atlas: GlyphAtlas::new(),
            paint_recorder: PaintSinkRecorder::default(),
            a11y_tree: A11yTreeState::default(),
            effect_executor: None,
            parity_enabled: false,
            force_full_rebuild_next: false,
            naive_force_full_rebuild: false,
            replay_history: Vec::new(),
            replay_overflowed: false,
            surface_size: size,
            scale: safe_scale,
            dark_mode,
            window_title: String::new(),
            frame_count: 0,
            framebuffer: vec![0u8; byte_length],
            naive_framebuffer: Vec::new(),
            input_scratch: Vec::new(),
            last_header: None,
            last_scene: None,
            last_paint_operations: Vec::new(),
            last_a11y_operations: Vec::new(),
            last_platform_commands: Vec::new(),
        })
    }

    /// Enables or disables built-in `stepFast == stepNaive` exact 0-tolerance pixel parity checking.
    ///
    /// When enabled, every subsequent step executes a shadow naive `CleverApp` with
    /// `RENDER_FLAG_DISABLE_MEMO | RENDER_FLAG_DISABLE_PATCH` and verifies exact RGBA8 pixel parity.
    pub fn with_parity_check(mut self, enabled: bool) -> Self {
        self.parity_enabled = enabled;
        if !enabled {
            if self.naive_application.is_some() {
                self.replay_overflowed = true;
                self.replay_history.clear();
            }
            self.naive_application = None;
            self.naive_framebuffer.clear();
        }
        self
    }

    /// Enables built-in `stepFast == stepNaive` parity checking on this harness.
    pub fn enable_parity_check(&mut self) {
        self.parity_enabled = true;
    }

    /// Wires an optional [`EffectExecutor`] (such as `MockEffectExecutor`) onto this harness.
    pub fn with_effect_executor(mut self, executor: Box<dyn EffectExecutor>) -> Self {
        self.effect_executor = Some(executor);
        self
    }

    /// Returns a mutable reference to the wired [`EffectExecutor`], if any.
    pub fn effect_executor_mut(&mut self) -> Option<&mut (dyn EffectExecutor + 'static)> {
        self.effect_executor.as_deref_mut()
    }

    /// Returns `true` if `stepFast == stepNaive` parity checking is currently enabled.
    pub const fn parity_check_enabled(&self) -> bool {
        self.parity_enabled
    }

    /// Returns the number of frames stepped so far.
    pub const fn frame_count(&self) -> u64 {
        self.frame_count
    }

    /// Returns the current physical viewport size.
    pub const fn surface_size(&self) -> SurfaceSize {
        self.surface_size
    }

    /// Returns the current display scale factor.
    pub const fn scale(&self) -> f32 {
        self.scale
    }

    /// Returns whether dark mode is currently active.
    pub const fn dark_mode(&self) -> bool {
        self.dark_mode
    }

    /// Returns the latest window title emitted via `PlatformCmd::SetTitle`.
    pub fn window_title(&self) -> &str {
        &self.window_title
    }

    /// Returns the live retained [`PaintSinkRecorder`].
    pub const fn paint_sink(&self) -> &PaintSinkRecorder {
        &self.paint_recorder
    }

    /// Returns the persistent accessibility tree map keyed by `node_id`.
    pub const fn a11y_nodes(&self) -> &BTreeMap<u64, A11yNodeSnapshot> {
        &self.a11y_tree.nodes
    }

    /// Returns the current accessibility root node ID, if set.
    pub const fn a11y_root_id(&self) -> Option<u64> {
        self.a11y_tree.root_id
    }

    /// Returns the decoded [`FrameHeader`] from the most recent frame.
    pub const fn last_header(&self) -> Option<FrameHeader> {
        self.last_header
    }

    /// Returns the decoded [`SceneData`] from the most recent frame.
    pub const fn last_scene(&self) -> Option<&SceneData> {
        self.last_scene.as_ref()
    }

    /// Returns the [`PaintOp`] stream decoded from the most recent frame.
    pub fn last_paint_ops(&self) -> &[PaintOp] {
        &self.last_paint_operations
    }

    /// Returns the [`A11yDiffOp`] stream decoded from the most recent frame.
    pub fn last_a11y_ops(&self) -> &[A11yDiffOp] {
        &self.last_a11y_operations
    }

    /// Returns the [`PlatformCmd`] records emitted on the most recent frame.
    pub fn last_platform_cmds(&self) -> &[PlatformCmd] {
        &self.last_platform_commands
    }
}

pub(super) fn sanitize_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

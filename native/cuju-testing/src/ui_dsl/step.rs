//! One app step: event encoding, output application, and `stepFast == stepNaive` parity.

use cuju_platform::{
    encode_input_events_into, A11yDiffOp, FrameHeader, GlyphAtlas, InputEvent, PaintOp, PaintSink,
    PlatformCmd, RenderMode, Renderer, SceneData, SurfaceSize,
};

use crate::imaging::compare_images;
use crate::software_renderer::SoftwareRenderer;
use crate::ui_dsl::{
    RENDER_FLAG_DISABLE_MEMO, RENDER_FLAG_DISABLE_PATCH, RENDER_FLAG_FORCE_FULL_REBUILD,
};
use crate::ui_dsl::assertions::checked_rgba_len;
use crate::ui_dsl::error::TestDslError;
use crate::ui_dsl::harness::{sanitize_scale, ReplayOp, UiTestHarness, MAX_REPLAY_HISTORY};
use crate::ui_dsl::node::FrameSummary;

/// Surface size, scale, and framebuffer length requested by a `Resize` event.
type PendingResize = Option<(SurfaceSize, f32, usize)>;

/// Pre-validates any Resize / Appearance events so invalid dimensions fail without mutating
/// harness state; the result also synchronizes size/scale/dark_mode for raw `send_events`.
fn scan_surface_events(events: &[InputEvent]) -> Result<(PendingResize, Option<bool>), TestDslError> {
    let mut pending_resize: PendingResize = None;
    let mut pending_dark_mode: Option<bool> = None;
    for event in events {
        match *event {
            InputEvent::Resize {
                width_pixels,
                height_pixels,
                scale,
            } => {
                if width_pixels == 0 || height_pixels == 0 {
                    return Err(TestDslError::InvalidDimensions {
                        width: width_pixels,
                        height: height_pixels,
                    });
                }
                let byte_length = checked_rgba_len(width_pixels, height_pixels)?;
                pending_resize = Some((
                    SurfaceSize {
                        width: width_pixels,
                        height: height_pixels,
                    },
                    sanitize_scale(scale),
                    byte_length,
                ));
            }
            InputEvent::Appearance { dark, .. } => {
                pending_dark_mode = Some(dark);
            }
            _ => {}
        }
    }
    Ok((pending_resize, pending_dark_mode))
}

/// Applies any `PlatformCmd::SetFontConfig` records to `atlas` before resolving scene glyphs.
fn apply_font_config_cmds(atlas: &mut GlyphAtlas, commands: &[PlatformCmd]) {
    for command in commands {
        if let PlatformCmd::SetFontConfig {
            family,
            monospace_family,
        } = command
        {
            atlas.set_font_config(family, monospace_family);
        }
    }
}

/// Decoded outputs of the primary GPU-scene step.
struct FastFrame {
    header: FrameHeader,
    scene: SceneData,
    a11y_operations: Vec<A11yDiffOp>,
    platform_commands: Vec<PlatformCmd>,
    byte_length: usize,
}

impl UiTestHarness {
    fn ensure_naive_app(&mut self) -> Result<(), TestDslError> {
        if !self.parity_enabled || self.naive_application.is_some() {
            return Ok(());
        }
        let mut naive = self.source.create(
            self.initial_size.width,
            self.initial_size.height,
            self.initial_scale,
            self.initial_dark_mode,
        )?;
        let mut naive_renderer = SoftwareRenderer::default();
        let mut naive_glyph_atlas = GlyphAtlas::new();
        let mut naive_framebuffer =
            vec![0u8; checked_rgba_len(self.initial_size.width, self.initial_size.height)?];

        if !self.replay_overflowed && !self.replay_history.is_empty() {
            // Replay prior steps transactionally so naive_app has identical focus order,
            // memo history, and pixels (even for frame-0 state roundtrips).
            let mut scratch = Vec::new();
            for operation in &self.replay_history {
                match operation {
                    ReplayOp::Step {
                        events,
                        force_full_rebuild,
                        surface_size,
                    } => {
                        encode_input_events_into(events, &mut scratch);
                        let mut bits = RenderMode::GpuScene.as_u32()
                            | RENDER_FLAG_DISABLE_MEMO
                            | RENDER_FLAG_DISABLE_PATCH;
                        if *force_full_rebuild {
                            bits |= RENDER_FLAG_FORCE_FULL_REBUILD;
                        }
                        let output = naive.step_raw(&scratch, bits)?;
                        let clear = output.header.clear_color_f32();
                        let mut scene = output.decode_scene()?;
                        let naive_commands = output.decode_platform_cmds()?;
                        apply_font_config_cmds(&mut naive_glyph_atlas, &naive_commands);
                        naive_glyph_atlas.resolve_scene_glyphs(
                            &mut scene,
                            self.text_system.as_mut(),
                            &mut naive_renderer,
                        )?;
                        let required_length =
                            checked_rgba_len(surface_size.width, surface_size.height)?;
                        if naive_framebuffer.len() != required_length {
                            naive_framebuffer.resize(required_length, 0);
                        }
                        naive_renderer.render_to_pixels(
                            &scene,
                            *surface_size,
                            clear,
                            &mut naive_framebuffer,
                        )?;
                    }
                    ReplayOp::StateRoundtrip => {
                        let saved = naive.save_state()?;
                        naive.load_state(&saved)?;
                    }
                }
            }
        } else if self.frame_count > 0 || self.replay_overflowed {
            // Fallback when replay history exceeded cap or parity was previously toggled off:
            // sync from serialized snapshot.
            let saved = self.application.save_state()?;
            naive.load_state(&saved)?;
            self.naive_force_full_rebuild = true;
        }

        let byte_length = checked_rgba_len(self.surface_size.width, self.surface_size.height)?;
        if naive_framebuffer.len() != byte_length {
            naive_framebuffer.resize(byte_length, 0);
        }
        self.replay_history.clear();
        self.naive_framebuffer = naive_framebuffer;
        self.naive_renderer = naive_renderer;
        self.naive_glyph_atlas = naive_glyph_atlas;
        self.naive_application = Some(naive);
        Ok(())
    }

    pub(super) fn step_internal(&mut self, events: &[InputEvent]) -> Result<FrameSummary, TestDslError> {
        let (pending_resize, pending_dark_mode) = scan_surface_events(events)?;

        if self.parity_enabled {
            self.ensure_naive_app()?;
        }

        self.apply_surface_changes(pending_resize, pending_dark_mode);

        let events = self.with_font_metrics(events)?;
        encode_input_events_into(&events, &mut self.input_scratch);

        let mut fast_bits = RenderMode::GpuScene.as_u32();
        let mut paint_bits = RenderMode::PaintSink.as_u32();
        if self.force_full_rebuild_next {
            fast_bits |= RENDER_FLAG_FORCE_FULL_REBUILD;
            paint_bits |= RENDER_FLAG_FORCE_FULL_REBUILD;
        }

        // 1. Primary fast GPU step
        let fast = self.step_fast_frame(fast_bits)?;
        let header = fast.header;
        let byte_length = fast.byte_length;

        // 2. Shadow PaintSink step (keeps live testId, DrawGlyphSpan text & RetainNode geometry)
        let paint_output = self
            .paint_application
            .step_raw(&self.input_scratch, paint_bits)?;
        let paint_operations = paint_output.decode_paint_ops()?;
        self.paint_recorder.apply_ops(&paint_operations)?;

        // 3. Optional shadow naive step (`stepFast == stepNaive` 0-tolerance pixel parity)
        let parity_checked = self.parity_enabled;
        let parity_mismatch = if parity_checked {
            self.step_naive_parity(header.frame_id, byte_length)?
        } else {
            None
        };

        // 4. Commit updated trees, title, and frame snapshots consistently with stepped apps
        let summary = self.commit_frame(events, fast, paint_operations, parity_checked);

        if let Some(error) = parity_mismatch {
            return Err(error);
        }

        Ok(summary)
    }

    /// `events` plus the text system's font metrics when the apps have not seen them yet.
    fn with_font_metrics(
        &mut self,
        events: &[InputEvent],
    ) -> Result<Vec<InputEvent>, TestDslError> {
        let mut events = events.to_vec();
        let metrics = self.glyph_atlas.font_metric_events(self.text_system.as_mut())?;
        if self.sent_font_metrics.as_ref() != Some(&metrics) {
            events.extend(metrics.clone());
            self.sent_font_metrics = Some(metrics);
        }
        Ok(events)
    }

    fn apply_surface_changes(
        &mut self,
        pending_resize: PendingResize,
        pending_dark_mode: Option<bool>,
    ) {
        if let Some((new_size, new_scale, byte_length)) = pending_resize {
            self.surface_size = new_size;
            self.scale = new_scale;
            self.framebuffer.resize(byte_length, 0);
            if self.parity_enabled {
                self.naive_framebuffer.resize(byte_length, 0);
            }
            self.force_full_rebuild_next = true;
        }
        if let Some(dark) = pending_dark_mode {
            self.dark_mode = dark;
        }
    }

    /// Steps the GPU-scene app and rasterizes its scene into `framebuffer`.
    fn step_fast_frame(&mut self, fast_bits: u32) -> Result<FastFrame, TestDslError> {
        let fast_output = self.application.step_raw(&self.input_scratch, fast_bits)?;
        let header = fast_output.header;
        let mut scene = fast_output.decode_scene()?;
        let a11y_operations = fast_output.decode_a11y_diff()?;
        let platform_commands = fast_output.decode_platform_cmds()?;

        apply_font_config_cmds(&mut self.glyph_atlas, &platform_commands);
        self.glyph_atlas.resolve_scene_glyphs(
            &mut scene,
            self.text_system.as_mut(),
            &mut self.renderer,
        )?;

        let clear_rgba = header.clear_color_f32();
        let byte_length = checked_rgba_len(self.surface_size.width, self.surface_size.height)?;
        if self.framebuffer.len() != byte_length {
            self.framebuffer.resize(byte_length, 0);
        }
        self.renderer.render_to_pixels(
            &scene,
            self.surface_size,
            clear_rgba,
            &mut self.framebuffer,
        )?;
        Ok(FastFrame {
            header,
            scene,
            a11y_operations,
            platform_commands,
            byte_length,
        })
    }

    /// Steps the shadow naive app and compares framebuffers with zero tolerance.
    fn step_naive_parity(
        &mut self,
        frame_id: u64,
        byte_length: usize,
    ) -> Result<Option<TestDslError>, TestDslError> {
        let mut parity_mismatch: Option<TestDslError> = None;
        let mut naive_bits = RenderMode::GpuScene.as_u32()
            | RENDER_FLAG_DISABLE_MEMO
            | RENDER_FLAG_DISABLE_PATCH;
        if self.force_full_rebuild_next || self.naive_force_full_rebuild {
            naive_bits |= RENDER_FLAG_FORCE_FULL_REBUILD;
        }
        let naive_application = self
            .naive_application
            .as_mut()
            .expect("naive_application initialized by ensure_naive_app");
        let naive_output = naive_application.step_raw(&self.input_scratch, naive_bits)?;
        let naive_clear = naive_output.header.clear_color_f32();
        let mut naive_scene = naive_output.decode_scene()?;
        let naive_commands = naive_output.decode_platform_cmds()?;
        apply_font_config_cmds(&mut self.naive_glyph_atlas, &naive_commands);
        self.naive_glyph_atlas.resolve_scene_glyphs(
            &mut naive_scene,
            self.text_system.as_mut(),
            &mut self.naive_renderer,
        )?;
        if self.naive_framebuffer.len() != byte_length {
            self.naive_framebuffer.resize(byte_length, 0);
        }
        self.naive_renderer.render_to_pixels(
            &naive_scene,
            self.surface_size,
            naive_clear,
            &mut self.naive_framebuffer,
        )?;
        self.naive_force_full_rebuild = false;

        let report = compare_images(
            &self.naive_framebuffer,
            &self.framebuffer,
            self.surface_size.width,
            self.surface_size.height,
            0,
        );
        if !report.is_match() {
            parity_mismatch = Some(TestDslError::ParityMismatch {
                frame_id,
                max_channel_difference: report.max_channel_difference,
                mismatch_pixels: report.mismatched_pixels,
            });
        }
        Ok(parity_mismatch)
    }

    /// Publishes the stepped frame into the harness snapshots and summarizes it.
    fn commit_frame(
        &mut self,
        events: Vec<InputEvent>,
        fast: FastFrame,
        paint_operations: Vec<PaintOp>,
        parity_checked: bool,
    ) -> FrameSummary {
        let FastFrame {
            header,
            scene,
            a11y_operations,
            platform_commands,
            ..
        } = fast;
        self.a11y_tree.apply_diff(&a11y_operations);
        for command in &platform_commands {
            if let PlatformCmd::SetTitle { title } = command {
                self.window_title.clone_from(title);
            }
        }

        let had_force_full_rebuild = self.force_full_rebuild_next;
        self.force_full_rebuild_next = false;
        self.frame_count = self.frame_count.saturating_add(1);

        if !self.parity_enabled && !self.replay_overflowed {
            if self.replay_history.len() < MAX_REPLAY_HISTORY {
                self.replay_history.push(ReplayOp::Step {
                    events,
                    force_full_rebuild: had_force_full_rebuild,
                    surface_size: self.surface_size,
                });
            } else {
                self.replay_overflowed = true;
                self.replay_history.clear();
            }
        }

        let quad_count = scene.quads.len();
        let damage_rectangle_count = scene.damage_rectangles.len();
        let a11y_difference_count = a11y_operations.len();
        let paint_operation_count = paint_operations.len();
        let paint_retained_count = self.paint_recorder.retain_node_count();

        self.last_header = Some(header);
        self.last_scene = Some(scene);
        self.last_paint_operations = paint_operations;
        self.last_a11y_operations = a11y_operations;
        self.last_platform_commands = platform_commands.clone();

        FrameSummary {
            frame_id: header.frame_id,
            header,
            surface_size: self.surface_size,
            scale: self.scale,
            window_title: self.window_title.clone(),
            quad_count,
            damage_rectangle_count,
            a11y_difference_count,
            paint_operation_count,
            paint_retained_count,
            platform_commands,
            parity_checked,
        }
    }
}

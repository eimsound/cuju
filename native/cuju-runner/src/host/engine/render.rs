//! Scene fingerprinting/skip-present, dev overlays, glyph resolution, rendering, and surface-lost
//! recovery shared by `cuju-runner` and `cuju-host`.

use cuju_platform::{
    CodecError, PaintOp, PaintSink, PlatformError, PlatformWindow, Renderer, SceneData,
    SurfaceSize, decode_scene,
};

use crate::host::engine::HostEngine;
use crate::host::error::RunnerError;
use crate::host::window::HostWindow;
use crate::host::{
    MAX_SURFACE_LOST_RETRIES, SceneFingerprint, ensure_renderer_for, scene_bytes_damage_count,
};
use crate::overlay::{PerfHudState, compose_error_overlay, compose_perf_hud};

/// Result of checking a serialized GPU scene against the last rendered frame.
pub struct SceneStepOutput {
    pub fingerprint: SceneFingerprint,
    /// `None` when the serialized scene is visually unchanged and rendering should be skipped.
    pub scene: Option<SceneData>,
}

impl<W: HostWindow, R: Renderer> HostEngine<W, R> {
    /// Returns `true` when either the performance HUD or error overlay is currently visible.
    pub fn overlays_active(&self) -> bool {
        self.performance_hud.is_enabled() || self.error_overlay.is_active()
    }

    /// Fingerprints `scene_bytes`, skips decoding when the frame is visually unchanged, or decodes
    /// and caches the clean raw bytes for future skip checks and error-overlay recovery.
    pub fn prepare_scene_step(
        &mut self,
        scene_bytes: &[u8],
        clear_rgba: [f32; 4],
        full_redraw: bool,
    ) -> Result<SceneStepOutput, CodecError> {
        let fingerprint = SceneFingerprint::new(scene_bytes, clear_rgba, self.surface_size);
        let damage_count = scene_bytes_damage_count(scene_bytes);
        let offscreen_up_to_date =
            !self.offscreen_render || self.last_pixel_size == self.surface_size;
        let can_skip = self.last_rendered_fingerprint == Some(fingerprint)
            && self.last_good_scene_bytes.as_slice() == scene_bytes
            && !full_redraw
            && !self.force_full_damage_next_frame
            && !self.pending_renderer_resize
            && damage_count == Some(0)
            && !self.overlays_active()
            && offscreen_up_to_date;

        if can_skip {
            return Ok(SceneStepOutput {
                fingerprint,
                scene: None,
            });
        }

        let decoded = decode_scene(scene_bytes)?;
        // Save clean raw bytes (reusing allocation) instead of cloning `SceneData` every frame.
        self.last_good_scene_bytes.clear();
        self.last_good_scene_bytes.extend_from_slice(scene_bytes);
        self.last_good_clear_rgba = Some(clear_rgba);
        Ok(SceneStepOutput {
            fingerprint,
            scene: Some(decoded),
        })
    }

    /// Presents a prepared [`SceneStepOutput`], recording perf HUD stats, clearing damage rects
    /// on forced full damage, composing active dev overlays, and updating the skip fingerprint.
    pub fn present_scene_step(
        &mut self,
        scene_output: SceneStepOutput,
        clear_rgba: [f32; 4],
        full_redraw: bool,
        elapsed_milliseconds: f32,
    ) -> Result<(), PlatformError> {
        let force_full_damage = self.force_full_damage_next_frame;
        let memo_hits = u32::from(!self.disable_memo && !full_redraw);
        let patch_hits = u32::from(!self.disable_patch && !full_redraw);
        let full_rebuilds = u32::from(full_redraw);

        let SceneStepOutput {
            fingerprint,
            mut scene,
        } = scene_output;

        let Some(mut scene) = scene.take() else {
            // Visually unchanged frame: skipped decode, glyph resolution, and GPU render/present.
            self.performance_hud.record_frame(
                elapsed_milliseconds,
                memo_hits,
                patch_hits,
                full_rebuilds,
                0.0,
            );
            return Ok(());
        };

        let damage_ratio = PerfHudState::compute_damage_ratio(
            &scene,
            self.surface_size.width,
            self.surface_size.height,
            full_redraw || force_full_damage,
        );
        self.performance_hud.record_frame(
            elapsed_milliseconds,
            memo_hits,
            patch_hits,
            full_rebuilds,
            damage_ratio,
        );

        if force_full_damage {
            scene.damage_rectangles.clear();
        }
        let overlays_active = self.overlays_active();
        self.compose_dev_overlays(&mut scene);
        // Clear fingerprint before rendering so any render failure cannot leave a stale match.
        self.last_rendered_fingerprint = None;
        if self.render_scene(&mut scene, clear_rgba)? {
            if force_full_damage {
                self.force_full_damage_next_frame = false;
            }
            if !overlays_active {
                self.last_rendered_fingerprint = Some(fingerprint);
            }
        }
        Ok(())
    }

    /// Convenience path for pull-driven hosts: checks skip/decodes `scene_bytes` and presents it.
    pub fn present_scene_bytes(
        &mut self,
        scene_bytes: &[u8],
        clear_rgba: [f32; 4],
        full_redraw: bool,
        elapsed_milliseconds: f32,
    ) -> Result<(), RunnerError> {
        if scene_bytes.is_empty() {
            return Ok(());
        }
        let scene_output = self.prepare_scene_step(scene_bytes, clear_rgba, full_redraw)?;
        self.present_scene_step(scene_output, clear_rgba, full_redraw, elapsed_milliseconds)?;
        Ok(())
    }

    /// Applies decoded [`PaintOp`]s to the paint-sink recorder and records perf HUD stats.
    pub fn present_paint_ops(
        &mut self,
        paint_operations: Option<&[PaintOp]>,
        full_redraw: bool,
        elapsed_milliseconds: f32,
    ) -> Result<(), PlatformError> {
        if let Some(operations) = paint_operations {
            self.paint_sink.apply_ops(operations)?;
        }
        self.performance_hud.record_frame(
            elapsed_milliseconds,
            u32::from(!self.disable_memo && !full_redraw),
            u32::from(!self.disable_patch && !full_redraw),
            u32::from(full_redraw),
            if full_redraw { 1.0 } else { 0.0 },
        );
        Ok(())
    }

    /// Composes active development overlays (performance HUD and error overlay) onto `scene`.
    pub fn compose_dev_overlays(&self, scene: &mut SceneData) {
        let width = self.surface_size.width;
        let height = self.surface_size.height;
        let scale = self.scale_factor;
        let _ = compose_perf_hud(scene, width, height, scale, &self.performance_hud);
        let _ = compose_error_overlay(scene, width, height, scale, &self.error_overlay);
    }

    /// Renders active development overlays over the last known good scene (or a fallback backdrop).
    pub fn render_overlay_frame(&mut self) -> Result<(), PlatformError> {
        let (mut scene, clear_rgba) = if let Some(clear) = self.last_good_clear_rgba
            && !self.last_good_scene_bytes.is_empty()
            && let Ok(decoded) = decode_scene(&self.last_good_scene_bytes)
        {
            (decoded, clear)
        } else {
            (SceneData::default(), [0.08, 0.08, 0.10, 1.0])
        };
        let force_full_damage = self.force_full_damage_next_frame;
        if force_full_damage {
            scene.damage_rectangles.clear();
        }
        self.compose_dev_overlays(&mut scene);
        self.last_rendered_fingerprint = None;
        if self.render_scene(&mut scene, clear_rgba)? && force_full_damage {
            self.force_full_damage_next_frame = false;
        }
        Ok(())
    }

    /// Lazily initializes the renderer, applies any deferred resize, resolves scene glyphs, and
    /// presents either offscreen pixels or the live surface with `SurfaceLost` recovery.
    pub fn render_scene(
        &mut self,
        scene: &mut SceneData,
        clear_rgba: [f32; 4],
    ) -> Result<bool, PlatformError> {
        let size = self.surface_size;
        if size.width == 0 || size.height == 0 {
            return Ok(false);
        }
        match self.ensure_renderer() {
            Ok(true) => {}
            Ok(false) => return Ok(false),
            Err(PlatformError::SurfaceLost(_)) => {
                // Transient surface loss during initial or post-background renderer creation
                // (e.g., Android `surfaceDestroyed` abandoning an `ANativeWindow` BufferQueue).
                // Drop the stale renderer and wait for the next live surface without aborting.
                self.glyph_atlas.invalidate_textures();
                self.image_textures.clear();
                self.renderer = None;
                self.invalidate_for_full_rebuild();
                return Ok(false);
            }
            Err(error) => return Err(error),
        }
        if self.pending_renderer_resize {
            if let Some(renderer) = self.renderer.as_mut()
                && let Err(error) = renderer.resize(size)
            {
                eprintln!(
                    "{}: renderer.resize({size:?}) warning: {error}",
                    self.log_prefix
                );
            }
            self.pending_renderer_resize = false;
        }

        {
            let Some(renderer) = self.renderer.as_mut() else {
                return Ok(false);
            };
            self.glyph_atlas
                .resolve_scene_glyphs(scene, &mut self.services, renderer)?;
        }

        if self.offscreen_render {
            self.render_offscreen(scene, size, clear_rgba)
        } else {
            let render_result = {
                let Some(renderer) = self.renderer.as_mut() else {
                    return Ok(false);
                };
                renderer.render(scene, clear_rgba)
            };
            match render_result {
                Ok(()) => {
                    self.consecutive_surface_lost = 0;
                    if let Some(window) = self.window.as_mut() {
                        window.notify_frame_presented();
                    }
                    Ok(true)
                }
                Err(PlatformError::SurfaceLost(message)) => {
                    self.recover_lost_surface(message, size)?;
                    Ok(false)
                }
                Err(error) => Err(error),
            }
        }
    }

    fn ensure_renderer(&mut self) -> Result<bool, PlatformError> {
        ensure_renderer_for(
            &mut self.renderer,
            self.window.as_ref(),
            self.surface_size,
            &mut self.renderer_factory,
            &mut self.pending_renderer_resize,
        )
    }

    fn render_offscreen(
        &mut self,
        scene: &mut SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
    ) -> Result<bool, PlatformError> {
        let needed = (size.width as usize)
            .checked_mul(size.height as usize)
            .and_then(|pixel_count| pixel_count.checked_mul(4))
            .ok_or_else(|| {
                PlatformError::InvalidArgument(String::from("framebuffer size overflow"))
            })?;
        if self.last_pixels.len() != needed {
            self.last_pixels.resize(needed, 0);
        }
        let Some(renderer) = self.renderer.as_mut() else {
            return Ok(false);
        };
        renderer.render_to_pixels(scene, size, clear_rgba, &mut self.last_pixels)?;
        self.last_pixel_size = size;
        self.consecutive_surface_lost = 0;
        Ok(true)
    }

    /// Resizes or recreates the renderer after a lost surface and requests a full redraw; gives
    /// up after `MAX_SURFACE_LOST_RETRIES` consecutive losses.
    fn recover_lost_surface(
        &mut self,
        message: String,
        size: SurfaceSize,
    ) -> Result<(), PlatformError> {
        self.consecutive_surface_lost = self.consecutive_surface_lost.saturating_add(1);
        if self.consecutive_surface_lost > MAX_SURFACE_LOST_RETRIES {
            return Err(PlatformError::SurfaceLost(message));
        }
        eprintln!(
            "{}: surface out-of-date/lost ({message}) [attempt {}/{}]; recovering swapchain and requesting redraw",
            self.log_prefix, self.consecutive_surface_lost, MAX_SURFACE_LOST_RETRIES
        );
        let current_size = self
            .window
            .as_ref()
            .map_or(size, PlatformWindow::surface_size);
        if current_size.width > 0 && current_size.height > 0 {
            let same_size = current_size == self.surface_size;
            self.surface_size = current_size;
            let need_recreate = if same_size && self.renderer_factory.is_some() {
                true
            } else if let Some(renderer) = self.renderer.as_mut() {
                match renderer.resize(current_size) {
                    Ok(()) => false,
                    Err(resize_error) => {
                        if self.renderer_factory.is_some() {
                            eprintln!(
                                "{}: renderer.resize({current_size:?}) failed during surface recovery ({resize_error}); recreating renderer",
                                self.log_prefix
                            );
                            true
                        } else {
                            return Err(resize_error);
                        }
                    }
                }
            } else {
                self.renderer_factory.is_some()
            };

            if need_recreate {
                // Drop existing renderer first so Vulkan swapchain/surface teardown
                // happens before constructing the replacement on the live Wayland surface.
                self.glyph_atlas.invalidate_textures();
                self.image_textures.clear();
                self.renderer = None;
                self.ensure_renderer()?;
            }
        }
        self.invalidate_for_full_rebuild();
        self.pending_renderer_resize = false;
        self.request_frame_if_alive();
        Ok(())
    }
}

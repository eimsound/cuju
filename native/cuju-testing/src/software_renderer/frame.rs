// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `draw_prepared` ports the frame execution structure (path rasterization first,
// bottom-up offscreen layer loop `(1..layer_count).rev()`, layer-0 full or per-damage-rect
// surface-clipped clear and scissored batch dispatch, and end-of-frame `release_pooled_targets`)
// from `SoftwareRenderer.DrawScene` and `SoftwareRenderer.DrawLayerZero` in
// `src/Fuju.Testing/Rendering/SoftwareRenderer.cs` of Fuju (https://github.com/eimsound/Fuju;
// Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"), modified (translated from C# to Rust +
// Clever FFI by the Cuju contributors) and remaining under the Apache License, Version 2.0
// (`LICENSES/Apache-2.0.txt`). Other code in this file is offered under the MIT License. See
// `NOTICE` and section 1.5 of `THIRD-PARTY-NOTICES.md`.

//! Frame orchestration: incremental redraw, prepared-scene passes, and Clever batch dispatch.

use cuju_platform::{PlatformError, SceneData, SurfaceSize};

use crate::clever_ffi;
use crate::software_renderer::geometry::PxRect;
use crate::software_renderer::scene::{
    KIND_LAYER, KIND_MONO_SPRITE, KIND_PATH, KIND_POLY_SPRITE, KIND_QUAD, KIND_SHADOW,
    KIND_UNDERLINE,
};
use crate::software_renderer::target::Target;
use crate::software_renderer::{PassInfo, SoftwareRenderer};

#[inline]
pub(super) fn premultiply_rgba(color: [f32; 4]) -> [f32; 4] {
    [
        color[0] * color[3],
        color[1] * color[3],
        color[2] * color[3],
        color[3],
    ]
}

impl SoftwareRenderer {
    /// Renders `scene` onto the persistent surface buffer using `scene.damage_rects` for partial
    /// redraw when prior frame history is valid and merged damage <= 85% of the viewport.
    ///
    /// Returns `Ok(true)` if partial damage-rect redraw was performed, or `Ok(false)` if a full
    /// frame redraw was performed.
    pub fn render_incremental(
        &mut self,
        scene: &SceneData,
        clear_rgba: [f32; 4],
    ) -> Result<bool, PlatformError> {
        let size = self.surface_size;
        if size.width == 0 || size.height == 0 {
            return Ok(false);
        }

        self.surface.ensure(size.width, size.height);
        self.prepared.prepare(scene, size, self.max_texture_size);

        let can_partial = self.has_frame
            && self.last_rendered_size == size
            && self.last_clear_rgba == Some(clear_rgba)
            && !scene.damage_rectangles.is_empty();

        let is_partial = if can_partial {
            let capacity = scene.damage_rectangles.len() + self.prepared.layers.len() + 32;
            self.scratch_damage.resize(capacity, PxRect::default());
            let plan = clever_ffi::sw_plan_damage_rects(
                &scene.damage_rectangles,
                size.width,
                size.height,
                &self.prepared.layers,
                &mut self.scratch_damage,
            );
            if plan.isPartial != 0 {
                self.scratch_damage.truncate(plan.rectangleCount as usize);
                true
            } else {
                self.scratch_damage.clear();
                false
            }
        } else {
            self.scratch_damage.clear();
            false
        };

        let clear = premultiply_rgba(clear_rgba);
        let mut target = std::mem::take(&mut self.surface);
        if is_partial {
            let rectangles = std::mem::take(&mut self.scratch_damage);
            self.draw_prepared(&mut target, size, clear, Some(&rectangles));
            self.scratch_damage = rectangles;
            self.partial_render_count += 1;
        } else {
            self.draw_prepared(&mut target, size, clear, None);
        }
        self.surface = target;

        self.has_frame = true;
        self.last_rendered_size = size;
        self.last_clear_rgba = Some(clear_rgba);
        self.render_count += 1;
        Ok(is_partial)
    }

    pub(super) fn draw_prepared(
        &mut self,
        target: &mut Target,
        size: SurfaceSize,
        clear: [f32; 4],
        damage: Option<&[PxRect]>,
    ) {
        self.rasterize_paths();
        let layer_count = self.prepared.layer_plans.len();

        self.layer_targets.clear();
        self.layer_targets.resize(layer_count, None);

        // Render offscreen layers bottom-up (highest index down to 1).
        for layer_index in (1..layer_count).rev() {
            let plan = self.prepared.layer_plans[layer_index];
            if plan.bounds.is_empty() || plan.batch_count == 0 {
                continue;
            }
            let pool_index =
                self.acquire_pooled_target(plan.bounds.width as u32, plan.bounds.height as u32);
            self.layer_targets[layer_index] = Some(pool_index);

            let mut layer_target = std::mem::take(&mut self.pool[pool_index]);
            let layer_width = layer_target.width;
            let layer_height = layer_target.height;
            layer_target.clear_all([0.0; 4]);
            let pass = PassInfo {
                origin_x: plan.bounds.x as f32,
                origin_y: plan.bounds.y as f32,
                width: layer_width,
                height: layer_height,
                bounds: plan.bounds,
                scissor: PxRect::new(0, 0, layer_width as i32, layer_height as i32),
            };
            self.draw_batches(
                &mut layer_target,
                pass,
                plan.batch_start as usize,
                plan.batch_count as usize,
            );
            self.pool[pool_index] = layer_target;
        }

        // Render layer 0 (full or scissored by damage rects).
        let surface_bounds = PxRect::from_surface(size);
        let root_plan = self.prepared.layer_plans[0];
        if let Some(rectangles) = damage {
            for &raw_rectangle in rectangles {
                let bounds = raw_rectangle.intersect(surface_bounds);
                if bounds.is_empty() {
                    continue;
                }
                target.clear_rect(bounds, clear);
                let pass = PassInfo {
                    origin_x: 0.0,
                    origin_y: 0.0,
                    width: size.width,
                    height: size.height,
                    bounds: surface_bounds,
                    scissor: bounds,
                };
                self.draw_batches(
                    target,
                    pass,
                    root_plan.batch_start as usize,
                    root_plan.batch_count as usize,
                );
            }
        } else {
            target.clear_all(clear);
            let pass = PassInfo {
                origin_x: 0.0,
                origin_y: 0.0,
                width: size.width,
                height: size.height,
                bounds: surface_bounds,
                scissor: surface_bounds,
            };
            self.draw_batches(
                target,
                pass,
                root_plan.batch_start as usize,
                root_plan.batch_count as usize,
            );
        }

        self.release_pooled_targets();
    }

    fn rasterize_paths(&mut self) {
        let width = self.prepared.path_texture_width as usize;
        let height = self.prepared.path_texture_height as usize;
        let layers = self.prepared.path_texture_layers as usize;
        if width == 0 || height == 0 || layers == 0 || self.prepared.path_draws.is_empty() {
            return;
        }

        let total = width * height * layers;
        if self.path_coverage.len() < total {
            self.path_coverage.resize(total, 0);
        }
        self.path_coverage[..total].fill(0);

        for &draw in &self.prepared.path_draws {
            let region_width = draw.scissor.width as usize;
            let region_height = draw.scissor.height as usize;
            if region_width == 0 || region_height == 0 {
                continue;
            }
            let sample_count = region_width * region_height * 4;
            if self.path_winding.len() < sample_count {
                self.path_winding.resize(sample_count, 0);
            }
            clever_ffi::sw_rasterize_path_draw(
                &mut self.path_coverage[..total],
                self.prepared.path_texture_width,
                self.prepared.path_texture_height,
                self.prepared.path_texture_layers,
                &mut self.path_winding[..sample_count],
                &self.prepared.path_vertices,
                draw,
            );
        }
    }

    fn draw_batches(
        &mut self,
        target: &mut Target,
        pass: PassInfo,
        batch_start: usize,
        batch_count: usize,
    ) {
        let ffi_pass = pass.to_ffi();
        for batch_index in batch_start..batch_start + batch_count {
            let batch = self.prepared.batches[batch_index];
            if batch.count == 0 {
                continue;
            }
            match batch.kind {
                KIND_QUAD => {
                    clever_ffi::sw_draw_quad_batch(
                        target.active_slice_mut(),
                        ffi_pass,
                        &self.prepared.quads,
                        batch.first_instance,
                        batch.count,
                        &self.prepared.clips,
                    );
                }
                KIND_SHADOW => {
                    clever_ffi::sw_draw_shadow_batch(
                        target.active_slice_mut(),
                        ffi_pass,
                        &self.prepared.shadows,
                        batch.first_instance,
                        batch.count,
                        &self.prepared.clips,
                    );
                }
                KIND_UNDERLINE => {
                    clever_ffi::sw_draw_underline_batch(
                        target.active_slice_mut(),
                        ffi_pass,
                        &self.prepared.underlines,
                        batch.first_instance,
                        batch.count,
                        &self.prepared.clips,
                    );
                }
                KIND_MONO_SPRITE => {
                    if let Some(texture) = self
                        .textures
                        .get(batch.texture_id as usize)
                        .and_then(|slot| slot.as_ref())
                    {
                        clever_ffi::sw_draw_mono_sprite_batch(
                            target.active_slice_mut(),
                            ffi_pass,
                            &self.prepared.monochrome_sprites,
                            batch.first_instance,
                            batch.count,
                            &self.prepared.clips,
                            &texture.data,
                            texture.width,
                            texture.height,
                            texture.bytes_per_pixel,
                        );
                    }
                }
                KIND_POLY_SPRITE => {
                    if let Some(texture) = self
                        .textures
                        .get(batch.texture_id as usize)
                        .and_then(|slot| slot.as_ref())
                    {
                        clever_ffi::sw_draw_poly_sprite_batch(
                            target.active_slice_mut(),
                            ffi_pass,
                            &self.prepared.polychrome_sprites,
                            batch.first_instance,
                            batch.count,
                            &self.prepared.clips,
                            &texture.data,
                            texture.width,
                            texture.height,
                            texture.bytes_per_pixel,
                        );
                    }
                }
                KIND_PATH => {
                    let coverage_width = self.prepared.path_texture_width;
                    let coverage_height = self.prepared.path_texture_height;
                    let coverage_layers = self.prepared.path_texture_layers;
                    if coverage_width > 0 && coverage_height > 0 && coverage_layers > 0 {
                        let coverage_length = (coverage_width as usize)
                            * (coverage_height as usize)
                            * (coverage_layers as usize);
                        clever_ffi::sw_draw_path_batch(
                            target.active_slice_mut(),
                            ffi_pass,
                            &self.prepared.gpu_path_fills,
                            batch.first_instance,
                            batch.count,
                            &self.prepared.clips,
                            &self.path_coverage[..coverage_length.min(self.path_coverage.len())],
                            coverage_width,
                            coverage_height,
                            coverage_layers,
                        );
                    }
                }
                KIND_LAYER => {
                    self.draw_layer_composite(target, pass, batch.first_instance as usize);
                }
                _ => {}
            }
        }
    }
}

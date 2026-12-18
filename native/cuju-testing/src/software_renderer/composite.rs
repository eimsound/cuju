// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `draw_layer_composite` (backdrop-blur dispatch) and `execute_backdrop_blur`
// (optional `factor > 1` downsample pass with `factor / 2` taps, blur-tap computation, and
// horizontal/vertical pooled blur passes) port the backdrop blur pass orchestration from
// `SoftwareRenderer.BlurBackdrop` / `BlurRegion` in
// `src/Fuju.Testing/Rendering/SoftwareRenderer.cs` of Fuju (https://github.com/eimsound/Fuju;
// Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"), modified (translated from C# to Rust +
// Clever FFI by the Cuju contributors) and remaining under the Apache License, Version 2.0
// (`LICENSES/Apache-2.0.txt`). Other code in this file is offered under the MIT License. See
// `NOTICE` and section 1.5 of `THIRD-PARTY-NOTICES.md`.

//! Pooled target orchestration for offscreen layer compositing and separable Gaussian backdrop
//! blur, delegating all planning, tap computation, downsampling, blur passes, and compositing
//! to CleverLang zero-copy over host-owned buffers.

use cuju_platform::LayerComposite;

use crate::clever_ffi;
use crate::software_renderer::geometry::PxRect;
use crate::software_renderer::target::Target;
use crate::software_renderer::{PassInfo, SoftwareRenderer};

impl SoftwareRenderer {
    pub(super) fn draw_layer_composite(
        &mut self,
        target: &mut Target,
        pass: PassInfo,
        composite_index: usize,
    ) {
        let composite = self.prepared.layers[composite_index];
        let source_layer = composite.source as usize;
        let front_index = self.layer_targets.get(source_layer).copied().flatten();
        let content_bounds = self
            .prepared
            .layer_plans
            .get(source_layer)
            .map_or(PxRect::default(), |plan| plan.bounds);

        let clip_index = if (composite.clip as usize) < self.prepared.clips.len() {
            composite.clip as usize
        } else {
            0
        };
        let clip = self.prepared.clips[clip_index];
        if !clip.bounds.iter().all(|component| component.is_finite())
            || !clip.transform.iter().all(|component| component.is_finite())
            || !composite
                .bounds
                .iter()
                .all(|component| component.is_finite())
            || composite.bounds[2] <= 0.0
            || composite.bounds[3] <= 0.0
        {
            return;
        }

        let mut backdrop_parameters: Option<(usize, f32, f32, f32)> = None;
        if (composite.flags & LayerComposite::BACKDROP_FLAG) != 0 {
            let plan = clever_ffi::sw_plan_backdrop_blur(
                composite.bounds,
                composite.flags,
                clip.bounds,
                pass.to_ffi(),
                composite.backdrop_sigma,
                self.max_texture_size,
            );
            if plan.visible == 0 {
                return;
            }
            if plan.valid != 0 {
                backdrop_parameters = Some(self.execute_backdrop_blur(target, plan));
            }
        }

        if front_index.is_none() && backdrop_parameters.is_none() {
            return;
        }

        let front = front_index.map(|target_index| {
            let pooled_target = &self.pool[target_index];
            clever_ffi::FrontLayerBuf {
                pixels: pooled_target.active_slice(),
                width: pooled_target.width,
                height: pooled_target.height,
            }
        });
        let back = backdrop_parameters.map(|(target_index, origin_x, origin_y, scale)| {
            let pooled_target = &self.pool[target_index];
            clever_ffi::BackLayerBuf {
                pixels: pooled_target.active_slice(),
                width: pooled_target.width,
                height: pooled_target.height,
                origin_x,
                origin_y,
                scale,
            }
        });

        clever_ffi::sw_composite_layer(
            target.active_slice_mut(),
            pass.to_ffi(),
            &self.prepared.layers,
            composite_index as u32,
            &self.prepared.clips,
            front,
            content_bounds,
            back,
        );
    }

    fn execute_backdrop_blur(
        &mut self,
        source_target: &Target,
        plan: clever_ffi::SwBackdropBlurPlan,
    ) -> (usize, f32, f32, f32) {
        #[cfg(test)]
        {
            self.backdrop_blur_count += 1;
        }

        let mut offset_x_bits = plan.offsetXBits;
        let mut offset_y_bits = plan.offsetYBits;
        let mut downsampled_index: Option<usize> = None;

        if plan.factor > 1 {
            let target_index = self.acquire_pooled_target(plan.width, plan.height);
            let mut destination = std::mem::take(&mut self.pool[target_index]);
            let destination_width = destination.width;
            let destination_height = destination.height;
            clever_ffi::sw_downsample_target(
                destination.active_slice_mut(),
                destination_width,
                destination_height,
                source_target.active_slice(),
                source_target.width,
                source_target.height,
                offset_x_bits,
                offset_y_bits,
                (plan.factor as f32).to_bits(),
                (plan.factor / 2) as u32,
            );
            self.pool[target_index] = destination;
            downsampled_index = Some(target_index);
            offset_x_bits = 0.0f32.to_bits();
            offset_y_bits = 0.0f32.to_bits();
        }

        let mut taps = [0u32; 64];
        let tap_count = clever_ffi::sw_compute_blur_taps(plan.reducedSigmaBits, &mut taps);

        // Horizontal blur pass
        let horizontal_index = self.acquire_pooled_target(plan.width, plan.height);
        let mut horizontal = std::mem::take(&mut self.pool[horizontal_index]);
        let horizontal_width = horizontal.width;
        let horizontal_height = horizontal.height;
        {
            let input_reference = match downsampled_index {
                Some(target_index) => &self.pool[target_index],
                None => source_target,
            };
            clever_ffi::sw_blur_target(
                horizontal.active_slice_mut(),
                horizontal_width,
                horizontal_height,
                input_reference.active_slice(),
                input_reference.width,
                input_reference.height,
                offset_x_bits,
                offset_y_bits,
                1.0,
                0.0,
                &taps,
                tap_count,
            );
        }
        self.pool[horizontal_index] = horizontal;

        // Vertical blur pass
        let vertical_index = self.acquire_pooled_target(plan.width, plan.height);
        let mut vertical = std::mem::take(&mut self.pool[vertical_index]);
        let vertical_width = vertical.width;
        let vertical_height = vertical.height;
        {
            let horizontal_reference = &self.pool[horizontal_index];
            clever_ffi::sw_blur_target(
                vertical.active_slice_mut(),
                vertical_width,
                vertical_height,
                horizontal_reference.active_slice(),
                horizontal_reference.width,
                horizontal_reference.height,
                0.0f32.to_bits(),
                0.0f32.to_bits(),
                0.0,
                1.0,
                &taps,
                tap_count,
            );
        }
        self.pool[vertical_index] = vertical;

        (
            vertical_index,
            plan.extentX as f32,
            plan.extentY as f32,
            plan.factor as f32,
        )
    }
}

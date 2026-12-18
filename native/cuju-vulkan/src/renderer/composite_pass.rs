// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `BlurPlan::new`, `encode_backdrop_blur` and `encode_blur_downsample` port the
// backdrop blur downsample schedule, variance-adjusted sigma calculation, and pass setup from
// `WgpuRenderer.EncodeBackdrop` / `EncodeBlurredRegion` in `src/Shared/Wgpu/WgpuRenderer.cs` of
// Fuju (https://github.com/eimsound/Fuju; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"),
// modified (translated from C# to Rust/Vulkan by the Cuju contributors) and remaining under the
// Apache License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other code in this file is offered
// under the MIT License. See `NOTICE` and section 1.5 of `THIRD-PARTY-NOTICES.md`.

//! Layer compositing and backdrop blur passes.

use ash::vk;
use cuju_platform::{LayerComposite, PlatformError};

use super::VulkanRenderer;
use super::scene_pass::PassTarget;
use crate::batch::{PxRect, compute_blur_taps};
use crate::pipelines::{BlurUniforms, CompositeUniforms, PrimitiveKind};

/// Downsample factor, remaining blur sigma, and source extent of one backdrop blur.
struct BlurPlan {
    factor: i32,
    reduced_sigma: f32,
    extent: PxRect,
    width: u32,
    height: u32,
}

impl BlurPlan {
    fn new(region: PxRect, sigma: f32) -> Self {
        let factor: i32 = if sigma <= 8.0 {
            1
        } else if sigma <= 16.0 {
            2
        } else if sigma <= 32.0 {
            4
        } else {
            8
        };
        let reduced_sigma = if factor == 1 {
            sigma
        } else {
            (sigma * sigma - (factor * factor) as f32 * 0.25)
                .max(0.25)
                .sqrt()
                / factor as f32
        };
        let margin = (3.0 * sigma).ceil() as i32 + factor;
        let extent = region.inflate(margin);
        let width = ((extent.width + factor - 1) / factor).max(1) as u32;
        let height = ((extent.height + factor - 1) / factor).max(1) as u32;
        Self {
            factor,
            reduced_sigma,
            extent,
            width,
            height,
        }
    }
}

/// Texture sampled by the next blur pass.
struct BlurInput {
    set1: vk::DescriptorSet,
    offset: [f32; 2],
    inverse_size: [f32; 2],
}

impl VulkanRenderer {
    pub(super) fn encode_layer_composite(
        &mut self,
        target: &PassTarget,
        uniform_offset: u32,
        composite_index: u32,
        scissor_override: Option<PxRect>,
    ) -> Result<(), PlatformError> {
        let composite = self.prepared.layers[composite_index as usize];
        let source_layer = composite.source as usize;
        let layer_target = self
            .layer_target_indices
            .get(source_layer)
            .copied()
            .flatten();
        let content_rectangle = self
            .prepared
            .layer_plans
            .get(source_layer)
            .map_or(PxRect::default(), |plan| plan.rectangle);

        let mut composite_uniforms = CompositeUniforms {
            content_rect: if layer_target.is_some() {
                [
                    content_rectangle.x as f32,
                    content_rectangle.y as f32,
                    content_rectangle.width as f32,
                    content_rectangle.height as f32,
                ]
            } else {
                [0.0; 4]
            },
            backdrop_rect: [0.0, 0.0, 1.0, 0.0],
            backdrop_size: [1.0, 1.0],
            reserved: [0.0, 0.0],
        };

        let mut backdrop_target: Option<usize> = None;
        if (composite.flags & LayerComposite::BACKDROP_FLAG) != 0
            && target.set1 != vk::DescriptorSet::null()
        {
            backdrop_target = self.encode_backdrop(
                target,
                &composite,
                scissor_override,
                &mut composite_uniforms,
            )?;
        }

        if layer_target.is_none() && backdrop_target.is_none() {
            return Ok(());
        }

        let composite_offset = self.push_uniform(&composite_uniforms);
        let front_set1 =
            layer_target.map_or(self.dummy_2d_set1, |index| self.pool_targets[index].set1);
        let back_set2 =
            backdrop_target.map_or(self.dummy_2d_set2, |index| self.pool_targets[index].set2);
        self.draw_composite(
            target.format,
            [front_set1, back_set2],
            [uniform_offset, composite_offset],
            composite_index,
        );
        Ok(())
    }

    fn draw_composite(
        &self,
        format: vk::Format,
        [front_set1, back_set2]: [vk::DescriptorSet; 2],
        uniform_offsets: [u32; 2],
        composite_index: u32,
    ) {
        let pipeline = self.pipelines.pipelines_for_format(format).composite;
        let layout = self.pipelines.kind_pipeline_layouts[PrimitiveKind::Layer as usize];
        let set0 = self.kind_set0[PrimitiveKind::Layer as usize];

        unsafe {
            self.context.device.cmd_bind_pipeline(
                self.command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                pipeline,
            );
            self.context.device.cmd_bind_descriptor_sets(
                self.command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                layout,
                0,
                &[set0],
                &uniform_offsets,
            );
            self.context.device.cmd_bind_descriptor_sets(
                self.command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                layout,
                1,
                &[front_set1],
                &[],
            );
            self.context.device.cmd_bind_descriptor_sets(
                self.command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                layout,
                2,
                &[back_set2],
                &[],
            );
            self.context
                .device
                .cmd_draw(self.command_buffer, 4, 1, 0, composite_index);
        }
    }

    /// Suspends the current render pass, transitions the target to SHADER_READ_ONLY_OPTIMAL,
    /// runs the separable Gaussian blur (or copy if sigma == 0), then resumes with LOAD_OP_LOAD.
    /// Returns the pooled target holding the blurred backdrop, if any of it is visible.
    fn encode_backdrop(
        &mut self,
        target: &PassTarget,
        composite: &LayerComposite,
        scissor_override: Option<PxRect>,
        composite_uniforms: &mut CompositeUniforms,
    ) -> Result<Option<usize>, PlatformError> {
        let clip_index = if (composite.clip as usize) < self.prepared.clips.len() {
            composite.clip as usize
        } else {
            0
        };
        let clip_bounds = self.prepared.clips[clip_index].bounds;

        unsafe {
            self.context.device.cmd_end_render_pass(self.command_buffer);
        }
        self.context.transition_image(
            self.command_buffer,
            target.image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );

        let backdrop_target =
            self.encode_backdrop_blur(target, composite, clip_bounds, composite_uniforms)?;

        self.context.transition_image(
            self.command_buffer,
            target.image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        );
        self.begin_color_pass(
            target.format,
            target.framebuffer,
            target.width,
            target.height,
            None,
        );
        if let Some(scissor) = scissor_override {
            let vulkan_scissor = vk::Rect2D {
                offset: vk::Offset2D {
                    x: scissor.x,
                    y: scissor.y,
                },
                extent: vk::Extent2D {
                    width: scissor.width as u32,
                    height: scissor.height as u32,
                },
            };
            unsafe {
                self.context
                    .device
                    .cmd_set_scissor(self.command_buffer, 0, &[vulkan_scissor]);
            }
        }
        Ok(backdrop_target)
    }

    fn encode_backdrop_blur(
        &mut self,
        source: &PassTarget,
        composite: &LayerComposite,
        clip_bounds: [f32; 4],
        output_composite: &mut CompositeUniforms,
    ) -> Result<Option<usize>, PlatformError> {
        let region = PxRect::cover(composite.bounds)
            .inflate(1)
            .intersect(source.rectangle)
            .intersect(PxRect::cover(clip_bounds));
        if region.is_empty() {
            return Ok(None);
        }

        let plan = BlurPlan::new(region, composite.backdrop_sigma.max(0.0));
        let mut input = BlurInput {
            set1: source.set1,
            offset: [
                (plan.extent.x - source.rectangle.x) as f32,
                (plan.extent.y - source.rectangle.y) as f32,
            ],
            inverse_size: [1.0 / source.width as f32, 1.0 / source.height as f32],
        };
        if plan.factor > 1 {
            input = self.encode_blur_downsample(&plan, &input)?;
        }

        // Horizontal blur pass
        let horizontal_index = self.acquire_pooled_target(plan.width, plan.height)?;
        let mut pass_uniforms = BlurUniforms {
            source_offset: input.offset,
            source_scale: [1.0, 1.0],
            inverse_source_size: input.inverse_size,
            direction: [1.0, 0.0],
            tap_count: 1,
            ..Default::default()
        };
        pass_uniforms.tap_count = compute_blur_taps(plan.reduced_sigma, &mut pass_uniforms);
        self.encode_fullscreen_to_pooled(
            horizontal_index,
            self.pipelines.rgba8_pipelines.blur,
            &pass_uniforms,
            input.set1,
        );

        // Vertical blur pass
        let vertical_index = self.acquire_pooled_target(plan.width, plan.height)?;
        let (horizontal_set1, horizontal_width, horizontal_height) = {
            let horizontal_target = &self.pool_targets[horizontal_index];
            (
                horizontal_target.set1,
                horizontal_target.image.width,
                horizontal_target.image.height,
            )
        };
        pass_uniforms.source_offset = [0.0, 0.0];
        pass_uniforms.inverse_source_size =
            [1.0 / horizontal_width as f32, 1.0 / horizontal_height as f32];
        pass_uniforms.direction = [0.0, 1.0];
        self.encode_fullscreen_to_pooled(
            vertical_index,
            self.pipelines.rgba8_pipelines.blur,
            &pass_uniforms,
            horizontal_set1,
        );

        let vertical_target = &self.pool_targets[vertical_index];
        output_composite.backdrop_rect = [
            plan.extent.x as f32,
            plan.extent.y as f32,
            plan.factor as f32,
            0.0,
        ];
        output_composite.backdrop_size = [
            vertical_target.image.width as f32,
            vertical_target.image.height as f32,
        ];
        Ok(Some(vertical_index))
    }

    /// Shrinks the blur input by the plan's factor into a pooled target.
    fn encode_blur_downsample(
        &mut self,
        plan: &BlurPlan,
        input: &BlurInput,
    ) -> Result<BlurInput, PlatformError> {
        let downsample_index = self.acquire_pooled_target(plan.width, plan.height)?;
        let downsample_uniforms = BlurUniforms {
            source_offset: input.offset,
            source_scale: [plan.factor as f32, plan.factor as f32],
            inverse_source_size: input.inverse_size,
            direction: [0.0, 0.0],
            tap_count: (plan.factor / 2) as u32,
            ..Default::default()
        };
        self.encode_fullscreen_to_pooled(
            downsample_index,
            self.pipelines.rgba8_pipelines.downsample,
            &downsample_uniforms,
            input.set1,
        );
        let downsample_target = &self.pool_targets[downsample_index];
        Ok(BlurInput {
            set1: downsample_target.set1,
            offset: [0.0, 0.0],
            inverse_size: [
                1.0 / downsample_target.image.width as f32,
                1.0 / downsample_target.image.height as f32,
            ],
        })
    }

    fn encode_fullscreen_to_pooled(
        &mut self,
        target_index: usize,
        pipeline: vk::Pipeline,
        uniforms: &BlurUniforms,
        source_set1: vk::DescriptorSet,
    ) {
        let blur_offset = self.push_uniform(uniforms);
        let (image, framebuffer, width, height) = {
            let target = &self.pool_targets[target_index];
            (
                target.image.image,
                target.framebuffer,
                target.image.width,
                target.image.height,
            )
        };

        self.begin_color_pass(
            vk::Format::R8G8B8A8_UNORM,
            framebuffer,
            width,
            height,
            Some([0.0, 0.0, 0.0, 0.0]),
        );
        unsafe {
            self.context.device.cmd_bind_pipeline(
                self.command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                pipeline,
            );
            self.context.device.cmd_bind_descriptor_sets(
                self.command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipelines.blur_pipeline_layout,
                0,
                &[self.blur_set0],
                &[blur_offset],
            );
            self.context.device.cmd_bind_descriptor_sets(
                self.command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipelines.blur_pipeline_layout,
                1,
                &[source_set1],
                &[],
            );
            self.context.device.cmd_draw(self.command_buffer, 4, 1, 0, 0);
            self.context.device.cmd_end_render_pass(self.command_buffer);
        }
        self.context.transition_image(
            self.command_buffer,
            image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );
    }
}

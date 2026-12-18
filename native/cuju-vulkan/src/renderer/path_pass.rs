//! 4x MSAA stencil-and-cover path coverage targets and pass.

use ash::vk;
use cuju_platform::PlatformError;

use super::VulkanRenderer;
use super::descriptors::write_path_coverage_set1;
use super::targets::{TARGET_GRANULARITY, round_up_granularity};
use crate::batch::PathCoverageDraw;
use crate::context::{AllocatedImage, stencil_aspect_for_format};
use crate::pipelines::Uniforms;

#[derive(Default)]
pub(super) struct PathTargets {
    coverage_image: AllocatedImage,
    coverage_array_view: vk::ImageView,
    coverage_layer_views: Vec<vk::ImageView>,
    /// Null when coverage is rendered without MSAA.
    msaa_image: AllocatedImage,
    msaa_view: vk::ImageView,
    stencil_image: AllocatedImage,
    stencil_view: vk::ImageView,
    framebuffers: Vec<vk::Framebuffer>,
    width: u32,
    height: u32,
    layers: u32,
    /// A submitted frame moved all coverage layers out of their undefined layout.
    sampleable: bool,
    /// Cached path draws & transformed vertices of the last submitted coverage pass.
    cached_draws: Vec<PathCoverageDraw>,
    cached_vertices: Vec<[f32; 2]>,
    /// True when the coverage layers hold the exact result of `cached_draws` & `cached_vertices`.
    cache_valid: bool,
}

fn vertices_bit_eq(first: &[[f32; 2]], second: &[[f32; 2]]) -> bool {
    if first.len() != second.len() {
        return false;
    }
    first.iter().zip(second.iter()).all(|(first_vertex, second_vertex)| {
        first_vertex[0].to_bits() == second_vertex[0].to_bits()
            && first_vertex[1].to_bits() == second_vertex[1].to_bits()
    })
}

impl VulkanRenderer {
    fn ensure_path_targets(
        &mut self,
        width: u32,
        height: u32,
        layers: u32,
    ) -> Result<(), PlatformError> {
        let required_width = width.max(256).min(self.context.max_texture_size);
        let required_height = round_up_granularity(height.max(64), TARGET_GRANULARITY)
            .min(self.context.max_texture_size);
        let required_layers = layers.max(2);

        if let Some(ref path_targets) = self.path_targets
            && path_targets.width >= required_width
            && path_targets.height >= required_height
            && path_targets.layers >= required_layers
        {
            return Ok(());
        }

        if let Some(old) = self.path_targets.take() {
            unsafe { self.destroy_path_targets(old) };
            // Creating the replacement may fail; the set must not keep the destroyed view.
            write_path_coverage_set1(
                &self.context.device,
                self.path_coverage_set1,
                self.dummy_r8_array_view,
                self.dummy_rgba_array_view,
            );
        }

        let targets =
            self.create_path_targets(required_width, required_height, required_layers)?;
        write_path_coverage_set1(
            &self.context.device,
            self.path_coverage_set1,
            targets.coverage_array_view,
            self.dummy_rgba_array_view,
        );
        self.path_targets = Some(targets);
        Ok(())
    }

    /// Transitions all layers of new targets to SHADER_READ_ONLY_OPTIMAL so unused layers are never
    /// sampled in UNDEFINED layout. Repeated every frame until one is submitted.
    fn encode_path_target_layout(&self) {
        let path_targets = self.path_targets.as_ref().unwrap();
        if path_targets.sampleable {
            return;
        }
        self.context.transition_image(
            self.command_buffer,
            path_targets.coverage_image.image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            path_targets.layers,
            vk::ImageLayout::UNDEFINED,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );
    }

    /// Returns true when the existing 4x MSAA coverage texture array already holds the exact
    /// rasterized coverage for the current frame's paths (so `encode_paths` and vertex uploads
    /// can be skipped).
    pub(super) fn can_reuse_path_coverage(&self) -> bool {
        if self.prepared.path_draws.is_empty() {
            return false;
        }
        let Some(ref path_targets) = self.path_targets else {
            return false;
        };
        let required_width = self
            .prepared
            .path_texture_width
            .max(256)
            .min(self.context.max_texture_size);
        let required_height =
            round_up_granularity(self.prepared.path_texture_height.max(64), TARGET_GRANULARITY)
                .min(self.context.max_texture_size);
        let required_layers = self.prepared.path_texture_layers.max(2);
        path_targets.sampleable
            && path_targets.cache_valid
            && path_targets.width >= required_width
            && path_targets.height >= required_height
            && path_targets.layers >= required_layers
            && path_targets.cached_draws == self.prepared.path_draws
            && vertices_bit_eq(&path_targets.cached_vertices, &self.prepared.path_vertices_xy)
    }

    /// Records that the commands of [`Self::encode_paths`] were submitted.
    pub(super) fn mark_paths_submitted(&mut self) {
        // Without path draws the frame did not touch the targets.
        if !self.prepared.path_draws.is_empty()
            && let Some(ref mut path_targets) = self.path_targets
        {
            path_targets.sampleable = true;
            if !path_targets.cache_valid {
                path_targets.cached_draws.clear();
                path_targets
                    .cached_draws
                    .extend_from_slice(&self.prepared.path_draws);
                path_targets.cached_vertices.clear();
                path_targets
                    .cached_vertices
                    .extend_from_slice(&self.prepared.path_vertices_xy);
                path_targets.cache_valid = true;
            }
        }
    }

    fn create_path_targets(
        &self,
        width: u32,
        height: u32,
        layers: u32,
    ) -> Result<PathTargets, PlatformError> {
        let mut targets = PathTargets {
            width,
            height,
            layers,
            ..PathTargets::default()
        };
        if let Err(error) = self.build_path_targets(&mut targets) {
            unsafe { self.destroy_path_targets(targets) };
            return Err(error);
        }
        Ok(targets)
    }

    /// Stores each object as soon as it exists so the caller can destroy a partial set.
    fn build_path_targets(&self, path_targets: &mut PathTargets) -> Result<(), PlatformError> {
        let (width, height, layers) = (path_targets.width, path_targets.height, path_targets.layers);
        path_targets.coverage_image = self.context.create_image(
            width,
            height,
            1,
            layers,
            vk::SampleCountFlags::TYPE_1,
            vk::Format::R8_UNORM,
            vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
        )?;
        path_targets.coverage_array_view = self.context.create_image_view(
            path_targets.coverage_image.image,
            vk::ImageViewType::TYPE_2D_ARRAY,
            vk::Format::R8_UNORM,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            layers,
        )?;

        if self.context.msaa_samples != vk::SampleCountFlags::TYPE_1 {
            self.create_msaa_color(path_targets)?;
        }
        self.create_path_stencil(path_targets)?;

        for layer in 0..layers {
            let layer_view = self.context.create_image_view(
                path_targets.coverage_image.image,
                vk::ImageViewType::TYPE_2D,
                vk::Format::R8_UNORM,
                vk::ImageAspectFlags::COLOR,
                0,
                1,
                layer,
                1,
            )?;
            path_targets.coverage_layer_views.push(layer_view);
            let framebuffer = self.create_path_framebuffer(path_targets, layer_view)?;
            path_targets.framebuffers.push(framebuffer);
        }
        Ok(())
    }

    fn create_msaa_color(&self, path_targets: &mut PathTargets) -> Result<(), PlatformError> {
        path_targets.msaa_image = self.context.create_image(
            path_targets.width,
            path_targets.height,
            1,
            1,
            self.context.msaa_samples,
            vk::Format::R8_UNORM,
            vk::ImageUsageFlags::COLOR_ATTACHMENT,
        )?;
        path_targets.msaa_view = self.context.create_image_view(
            path_targets.msaa_image.image,
            vk::ImageViewType::TYPE_2D,
            vk::Format::R8_UNORM,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
        )?;
        Ok(())
    }

    fn create_path_stencil(&self, path_targets: &mut PathTargets) -> Result<(), PlatformError> {
        path_targets.stencil_image = self.context.create_image(
            path_targets.width,
            path_targets.height,
            1,
            1,
            self.context.msaa_samples,
            self.context.stencil_format,
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
        )?;
        path_targets.stencil_view = self.context.create_image_view(
            path_targets.stencil_image.image,
            vk::ImageViewType::TYPE_2D,
            self.context.stencil_format,
            stencil_aspect_for_format(self.context.stencil_format),
            0,
            1,
            0,
            1,
        )?;
        Ok(())
    }

    /// Framebuffer of one coverage layer: the layer is the resolve target when MSAA is in use.
    fn create_path_framebuffer(
        &self,
        path_targets: &PathTargets,
        layer_view: vk::ImageView,
    ) -> Result<vk::Framebuffer, PlatformError> {
        let msaa = [path_targets.msaa_view, layer_view, path_targets.stencil_view];
        let attachments = if path_targets.msaa_view == vk::ImageView::null() {
            &msaa[1..]
        } else {
            &msaa[..]
        };
        let framebuffer_create_information = vk::FramebufferCreateInfo::default()
            .render_pass(self.pipelines.path_coverage_render_pass)
            .attachments(attachments)
            .width(path_targets.width)
            .height(path_targets.height)
            .layers(1);
        unsafe {
            self.context
                .device
                .create_framebuffer(&framebuffer_create_information, None)
        }
        .map_err(|error| {
            PlatformError::Backend(format!("vkCreateFramebuffer (path) failed: {error}"))
        })
    }

    pub(super) unsafe fn destroy_path_targets(&self, mut path_targets: PathTargets) {
        unsafe {
            for framebuffer in path_targets.framebuffers.drain(..) {
                self.context.device.destroy_framebuffer(framebuffer, None);
            }
            for layer_view in path_targets.coverage_layer_views.drain(..) {
                self.context.device.destroy_image_view(layer_view, None);
            }
            self.context
                .device
                .destroy_image_view(path_targets.stencil_view, None);
            path_targets.stencil_image.destroy(&self.context.device);
            self.context
                .device
                .destroy_image_view(path_targets.msaa_view, None);
            path_targets.msaa_image.destroy(&self.context.device);
            self.context
                .device
                .destroy_image_view(path_targets.coverage_array_view, None);
            path_targets.coverage_image.destroy(&self.context.device);
        }
    }

    pub(super) fn encode_paths(&mut self) -> Result<(), PlatformError> {
        if self.prepared.path_draws.is_empty() {
            return Ok(());
        }
        if self.can_reuse_path_coverage() {
            return Ok(());
        }

        let required_width = self.prepared.path_texture_width;
        let required_height = self.prepared.path_texture_height;
        let required_layers = self.prepared.path_texture_layers;
        self.ensure_path_targets(required_width, required_height, required_layers)?;
        if let Some(ref mut path_targets) = self.path_targets {
            path_targets.cache_valid = false;
        }
        self.encode_path_target_layout();

        let (target_width, target_height) = {
            let path_targets = self.path_targets.as_ref().unwrap();
            (path_targets.width, path_targets.height)
        };

        let uniforms = Uniforms {
            viewport: [target_width as f32, target_height as f32],
            clip_count: 0,
            reserved: 0,
            origin: [0.0, 0.0],
            reserved1: [0.0, 0.0],
        };
        let uniform_offset = self.push_uniform(&uniforms);

        let command_buffer = self.command_buffer;
        let draw_count = self.prepared.path_draws.len();

        let mut first = 0;
        while first < draw_count {
            let layer = self.prepared.path_draws[first].layer;
            let mut end = first + 1;
            while end < draw_count && self.prepared.path_draws[end].layer == layer {
                end += 1;
            }

            self.begin_coverage_pass(layer, uniform_offset);
            for index in first..end {
                self.encode_path_draw(self.prepared.path_draws[index]);
            }

            unsafe {
                self.context.device.cmd_end_render_pass(command_buffer);
            }

            first = end;
        }
        Ok(())
    }

    /// Begins the cleared coverage pass of array layer `layer` and binds the shared path inputs.
    fn begin_coverage_pass(&self, layer: u32, uniform_offset: u32) {
        let command_buffer = self.command_buffer;
        let use_msaa = self.context.msaa_samples != vk::SampleCountFlags::TYPE_1;
        let path_targets = self.path_targets.as_ref().unwrap();
        let (target_width, target_height) = (path_targets.width, path_targets.height);
        let framebuffer = path_targets.framebuffers[layer as usize];
        let clear_msaa = [
            vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.0, 0.0, 0.0, 0.0],
                },
            },
            vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.0, 0.0, 0.0, 0.0],
                },
            },
            vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: 0.0,
                    stencil: 0,
                },
            },
        ];
        let clear_single_sample = [clear_msaa[0], clear_msaa[2]];
        let clears: &[vk::ClearValue] = if use_msaa {
            &clear_msaa
        } else {
            &clear_single_sample
        };

        let render_pass_begin = vk::RenderPassBeginInfo::default()
            .render_pass(self.pipelines.path_coverage_render_pass)
            .framebuffer(framebuffer)
            .render_area(vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: vk::Extent2D {
                    width: target_width,
                    height: target_height,
                },
            })
            .clear_values(clears);

        let viewport = vk::Viewport {
            x: 0.0,
            y: 0.0,
            width: target_width as f32,
            height: target_height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };

        unsafe {
            self.context.device.cmd_begin_render_pass(
                command_buffer,
                &render_pass_begin,
                vk::SubpassContents::INLINE,
            );
            self.context
                .device
                .cmd_set_viewport(command_buffer, 0, &[viewport]);
            self.context.device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipelines.path_pass_pipeline_layout,
                0,
                &[self.path_pass_set0],
                &[uniform_offset],
            );
            self.context.device.cmd_bind_vertex_buffers(
                command_buffer,
                0,
                &[self.path_vertex_buffer.buffer],
                &[0],
            );
        }
    }

    /// Accumulates the path in the stencil buffer, then covers its rectangle.
    fn encode_path_draw(&self, draw: PathCoverageDraw) {
        let command_buffer = self.command_buffer;
        let scissor = vk::Rect2D {
            offset: vk::Offset2D {
                x: draw.scissor.x.max(0),
                y: draw.scissor.y.max(0),
            },
            extent: vk::Extent2D {
                width: draw.scissor.width.max(0) as u32,
                height: draw.scissor.height.max(0) as u32,
            },
        };
        let stencil_pipeline = if draw.even_odd {
            self.pipelines.path_even_odd_pipeline
        } else {
            self.pipelines.path_non_zero_pipeline
        };
        unsafe {
            self.context
                .device
                .cmd_set_scissor(command_buffer, 0, &[scissor]);
            self.context.device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                stencil_pipeline,
            );
            self.context.device.cmd_draw(
                command_buffer,
                draw.vertex_count,
                1,
                draw.vertex_start,
                0,
            );

            self.context.device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipelines.path_cover_pipeline,
            );
            self.context
                .device
                .cmd_set_blend_constants(command_buffer, &[draw.alpha; 4]);
            self.context.device.cmd_draw(command_buffer, 4, 1, 0, 0);
        }
    }
}

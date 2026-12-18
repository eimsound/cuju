//! Mip chain generation for dirty sampled textures.

use ash::vk;
use cuju_platform::PlatformError;

use super::VulkanRenderer;
use crate::pipelines::BlurUniforms;

/// Level 0 extent of a mipmapped texture and the pass that downsamples its format.
struct MipChain {
    image: vk::Image,
    width: u32,
    height: u32,
    render_pass: vk::RenderPass,
    pipeline: vk::Pipeline,
}

impl VulkanRenderer {
    pub(super) fn encode_mipmaps(&mut self) -> Result<(), PlatformError> {
        let texture_count = self.textures.len();
        for index in 1..texture_count {
            let is_dirty = self.textures[index]
                .as_ref()
                .is_some_and(|texture| texture.mipmaps_dirty && texture.image.mipmap_levels > 1);
            if !is_dirty {
                continue;
            }
            let (chain, levels) = self.mip_chain(index);
            for level in 1..levels {
                self.encode_mip_level(index, &chain, level);
            }
        }
        Ok(())
    }

    /// Records that the mips encoded by [`Self::encode_mipmaps`] were submitted.
    pub(super) fn mark_mipmaps_generated(&mut self) {
        for texture in self.textures.iter_mut().flatten() {
            texture.mipmaps_dirty = false;
        }
    }

    /// Downsample inputs of texture `index` and its mip level count.
    fn mip_chain(&self, index: usize) -> (MipChain, u32) {
        let texture = self.textures[index].as_ref().unwrap();
        let (render_pass, pipeline) = if texture.vulkan_format == vk::Format::R8_UNORM {
            (
                self.pipelines.r8_render_pass_clear,
                self.pipelines.r8_downsample_pipeline,
            )
        } else {
            (
                self.pipelines.rgba8_pipelines.render_pass_clear,
                self.pipelines.rgba8_pipelines.downsample,
            )
        };
        let chain = MipChain {
            image: texture.image.image,
            width: texture.image.width,
            height: texture.image.height,
            render_pass,
            pipeline,
        };
        (chain, texture.image.mipmap_levels)
    }

    /// Downsamples `level - 1` into `level` and leaves it ready for sampling.
    fn encode_mip_level(&mut self, index: usize, chain: &MipChain, level: u32) {
        let command_buffer = self.command_buffer;
        let source_width = (chain.width >> (level - 1)).max(1);
        let source_height = (chain.height >> (level - 1)).max(1);
        let destination_width = (chain.width >> level).max(1);
        let destination_height = (chain.height >> level).max(1);

        let uniforms = BlurUniforms {
            source_offset: [0.0, 0.0],
            source_scale: [2.0, 2.0],
            inverse_source_size: [1.0 / source_width as f32, 1.0 / source_height as f32],
            direction: [0.0, 0.0],
            tap_count: 1,
            ..Default::default()
        };
        let blur_offset = self.push_uniform(&uniforms);

        let (destination_framebuffer, source_set1) = {
            let texture = self.textures[index].as_ref().unwrap();
            (
                texture.level_framebuffers[level as usize],
                texture.level_sets1[(level - 1) as usize],
            )
        };

        let clear_values = [vk::ClearValue {
            color: vk::ClearColorValue {
                float32: [0.0, 0.0, 0.0, 0.0],
            },
        }];
        let render_pass_begin = vk::RenderPassBeginInfo::default()
            .render_pass(chain.render_pass)
            .framebuffer(destination_framebuffer)
            .render_area(vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: vk::Extent2D {
                    width: destination_width,
                    height: destination_height,
                },
            })
            .clear_values(&clear_values);

        let viewport = vk::Viewport {
            x: 0.0,
            y: 0.0,
            width: destination_width as f32,
            height: destination_height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        let scissor = vk::Rect2D {
            offset: vk::Offset2D { x: 0, y: 0 },
            extent: vk::Extent2D {
                width: destination_width,
                height: destination_height,
            },
        };

        unsafe {
            self.context.device.cmd_begin_render_pass(
                command_buffer,
                &render_pass_begin,
                vk::SubpassContents::INLINE,
            );
            self.context.device.cmd_bind_pipeline(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                chain.pipeline,
            );
            self.context
                .device
                .cmd_set_viewport(command_buffer, 0, &[viewport]);
            self.context
                .device
                .cmd_set_scissor(command_buffer, 0, &[scissor]);
            self.context.device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipelines.blur_pipeline_layout,
                0,
                &[self.blur_set0],
                &[blur_offset],
            );
            self.context.device.cmd_bind_descriptor_sets(
                command_buffer,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipelines.blur_pipeline_layout,
                1,
                &[source_set1],
                &[],
            );
            self.context.device.cmd_draw(command_buffer, 4, 1, 0, 0);
            self.context.device.cmd_end_render_pass(command_buffer);
        }

        self.context.transition_image(
            command_buffer,
            chain.image,
            vk::ImageAspectFlags::COLOR,
            level,
            1,
            0,
            1,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );
    }
}

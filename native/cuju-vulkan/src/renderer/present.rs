//! Swapchain presentation: image acquisition, damage planning, encoding, submission, and present.

use ash::vk;
use cuju_platform::{PlatformError, SceneData, SurfaceSize};

use super::VulkanRenderer;
use super::scene_pass::{PassTarget, premultiply_rgba};
use crate::damage::DamagePlan;
use crate::swapchain::should_recreate_for_suboptimal;

/// Swapchain image acquired for the current frame.
struct AcquiredFrame {
    image_index: u32,
    suboptimal: bool,
    size: SurfaceSize,
    target: PassTarget,
    /// Frame id last presented in this image.
    previous_frame_id: u64,
    image_available: vk::Semaphore,
    render_finished: vk::Semaphore,
}

impl VulkanRenderer {
    pub(super) fn resize_surface(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
        if size == self.surface_size
            && self.swapchain.as_ref().is_none_or(|swapchain| {
                !swapchain.needs_recreate && swapchain.swapchain != vk::SwapchainKHR::null()
            })
        {
            return Ok(());
        }
        self.surface_size = size;
        self.swapchain_damage.reset();
        if let Some(ref mut swapchain) = self.swapchain {
            swapchain.needs_recreate = true;
            if size.width > 0 && size.height > 0 {
                let format = swapchain.format;
                self.pipelines
                    .ensure_swapchain_format(&self.context.device, format)?;
                let render_pass = self
                    .pipelines
                    .pipelines_for_format(format)
                    .render_pass_clear;
                swapchain.recreate(&self.context, size, render_pass)?;
            } else {
                self.wait_submitted_frame()?;
            }
        }
        if self
            .swapchain_intermediate
            .as_ref()
            .is_some_and(|intermediate| intermediate.size != size)
            && let Some(old) = self.swapchain_intermediate.take()
        {
            unsafe { self.destroy_offscreen_target(old) };
        }
        Ok(())
    }

    pub(super) fn present_scene(
        &mut self,
        scene: &SceneData,
        clear_rgba: [f32; 4],
    ) -> Result<(), PlatformError> {
        if self.swapchain.is_none() {
            return Err(PlatformError::Unsupported(String::from(
                "headless VulkanRenderer has no presentation surface; use render_to_pixels",
            )));
        }
        if self.surface_size.width == 0 || self.surface_size.height == 0 {
            return Ok(());
        }

        let result = self.present_next_frame(scene, clear_rgba);
        if result.is_err() {
            // This scene's damage may not have been recorded, so the next frame redraws everything.
            self.swapchain_damage.reset();
            if let Some(ref mut swapchain) = self.swapchain {
                swapchain.abandon_held_image();
            }
        }
        result
    }

    fn present_next_frame(
        &mut self,
        scene: &SceneData,
        clear_rgba: [f32; 4],
    ) -> Result<(), PlatformError> {
        self.wait_and_reset_frame()?;
        self.recreate_swapchain_if_needed()?;

        let Some(frame) = self.acquire_frame()? else {
            return Ok(());
        };
        let size = frame.size;
        let frame_id =
            self.swapchain_damage
                .record_frame(size, clear_rgba, &scene.damage_rectangles);
        self.prepared
            .prepare(scene, size, self.context.max_texture_size);

        let needs_intermediate = self.prepared.layer_plans[0].has_backdrop_blur;
        let is_partial =
            self.plan_present_damage(&frame, needs_intermediate) == DamagePlan::Partial;

        self.upload_scene_buffers_and_ensure_uniforms()?;
        if needs_intermediate {
            self.ensure_swapchain_intermediate(size)?;
        }
        let clear_premultiplied = premultiply_rgba(clear_rgba);

        self.begin_cmd()?;
        self.encode_mipmaps()?;
        self.encode_paths()?;
        self.encode_offscreen_layers()?;
        if needs_intermediate {
            self.encode_frame_via_intermediate(&frame, clear_premultiplied)?;
        } else {
            self.encode_frame_direct(&frame, clear_premultiplied, is_partial)?;
        }

        self.submit_frame(&frame, needs_intermediate)?;
        self.commit_submitted_frame();
        self.present_frame(&frame, frame_id, is_partial)?;
        self.release_frame_pooled_targets();
        Ok(())
    }

    /// Acquires the next swapchain image, or `None` when it is still out of date after recreating
    /// the swapchain once.
    fn acquire_frame(&mut self) -> Result<Option<AcquiredFrame>, PlatformError> {
        let acquired = {
            let swapchain = self.swapchain.as_mut().unwrap();
            swapchain.acquire_next_image()?
        };
        let (image_index, acquire_suboptimal) = match acquired {
            Some(pair) => pair,
            None => {
                // Out of date: recreate once and retry acquire.
                self.recreate_swapchain_if_needed()?;
                match self.swapchain.as_mut().unwrap().acquire_next_image()? {
                    Some(pair) => pair,
                    None => return Ok(None),
                }
            }
        };

        let swapchain = self.swapchain.as_ref().unwrap();
        let index = image_index as usize;
        let size = SurfaceSize {
            width: swapchain.extent.width,
            height: swapchain.extent.height,
        };
        Ok(Some(AcquiredFrame {
            image_index,
            suboptimal: acquire_suboptimal,
            size,
            target: PassTarget::surface(
                swapchain.images[index],
                swapchain.framebuffers[index],
                vk::DescriptorSet::null(),
                swapchain.format,
                size,
            ),
            previous_frame_id: swapchain.image_frame_id[index],
            image_available: swapchain.image_available_semaphore,
            render_finished: swapchain.render_finished_semaphores[index],
        }))
    }

    /// Plans the redraw into `scratch_damage`; frames through the intermediate target are full.
    fn plan_present_damage(
        &mut self,
        frame: &AcquiredFrame,
        needs_intermediate: bool,
    ) -> DamagePlan {
        if needs_intermediate {
            self.scratch_damage.clear();
            DamagePlan::Full
        } else {
            self.swapchain_damage.plan_for_target(
                frame.previous_frame_id,
                frame.size,
                &self.prepared.layers,
                &mut self.scratch_damage,
            )
        }
    }

    /// Renders layer 0 into an exact-size readable RGBA8 intermediate target (so backdrop
    /// blur UVs and CLAMP_TO_EDGE align precisely with window edges regardless of
    /// swapchain SAMPLED_BIT), then blits to the swapchain image.
    fn encode_frame_via_intermediate(
        &mut self,
        frame: &AcquiredFrame,
        clear_premultiplied: [f32; 4],
    ) -> Result<(), PlatformError> {
        let intermediate = self
            .swapchain_intermediate
            .as_ref()
            .expect("swapchain_intermediate exists")
            .pass_target();
        self.encode_layer0_full(&intermediate, clear_premultiplied)?;
        self.context.transition_image(
            self.command_buffer,
            intermediate.image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        );
        // Align source stage with queue_submit wait_dst_stage_mask (TRANSFER) so the post-acquire
        // layout transition does not execute ahead of image_available_semaphore.
        self.context.transition_image_with_stages(
            self.command_buffer,
            frame.target.image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
            vk::ImageLayout::UNDEFINED,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::PipelineStageFlags::TRANSFER,
            vk::AccessFlags::empty(),
            vk::PipelineStageFlags::TRANSFER,
            vk::AccessFlags::TRANSFER_WRITE,
        );
        self.record_surface_blit(intermediate.image, frame.target.image, frame.size);
        self.context.transition_image(
            self.command_buffer,
            frame.target.image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::PRESENT_SRC_KHR,
        );
        Ok(())
    }

    fn record_surface_blit(&self, source: vk::Image, destination: vk::Image, size: SurfaceSize) {
        let blit = vk::ImageBlit {
            src_subresource: vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            },
            src_offsets: [
                vk::Offset3D { x: 0, y: 0, z: 0 },
                vk::Offset3D {
                    x: size.width as i32,
                    y: size.height as i32,
                    z: 1,
                },
            ],
            dst_subresource: vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            },
            dst_offsets: [
                vk::Offset3D { x: 0, y: 0, z: 0 },
                vk::Offset3D {
                    x: size.width as i32,
                    y: size.height as i32,
                    z: 1,
                },
            ],
        };
        unsafe {
            self.context.device.cmd_blit_image(
                self.command_buffer,
                source,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                destination,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[blit],
                vk::Filter::NEAREST,
            );
        }
    }

    /// Renders layer 0 straight into the swapchain image, keeping its previous content outside the
    /// damage when `is_partial`.
    fn encode_frame_direct(
        &mut self,
        frame: &AcquiredFrame,
        clear_premultiplied: [f32; 4],
        is_partial: bool,
    ) -> Result<(), PlatformError> {
        if is_partial {
            self.context.transition_image(
                self.command_buffer,
                frame.target.image,
                vk::ImageAspectFlags::COLOR,
                0,
                1,
                0,
                1,
                vk::ImageLayout::PRESENT_SRC_KHR,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            );
        }
        self.encode_layer0_planned(&frame.target, clear_premultiplied, is_partial)?;
        self.context.transition_image(
            self.command_buffer,
            frame.target.image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::PRESENT_SRC_KHR,
        );
        Ok(())
    }

    fn submit_frame(
        &mut self,
        frame: &AcquiredFrame,
        needs_intermediate: bool,
    ) -> Result<(), PlatformError> {
        unsafe {
            self.context
                .device
                .end_command_buffer(self.command_buffer)
                .map_err(|error| {
                    PlatformError::Backend(format!("vkEndCommandBuffer failed: {error}"))
                })?;
            self.context
                .device
                .reset_fences(&[self.fence])
                .map_err(|error| {
                    PlatformError::Backend(format!("vkResetFences failed: {error}"))
                })?;

            let wait_semaphores = [frame.image_available];
            let wait_stages =
                if needs_intermediate {
                    [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
                        | vk::PipelineStageFlags::TRANSFER]
                } else {
                    [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT]
                };
            let command_buffers = [self.command_buffer];
            let signal_semaphores = [frame.render_finished];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(&wait_semaphores)
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(&command_buffers)
                .signal_semaphores(&signal_semaphores);
            self.context
                .device
                .queue_submit(self.context.graphics_queue, &[submit], self.fence)
                .map_err(|error| {
                    PlatformError::Backend(format!("vkQueueSubmit failed: {error}"))
                })?;
            self.fence_submitted = true;
        }
        Ok(())
    }

    fn present_frame(
        &mut self,
        frame: &AcquiredFrame,
        frame_id: u64,
        is_partial: bool,
    ) -> Result<(), PlatformError> {
        let partial_slice = if is_partial {
            Some(self.scratch_damage.as_slice())
        } else {
            None
        };
        let present_needs_recreate = {
            let swapchain = self.swapchain.as_mut().unwrap();
            swapchain.image_frame_id[frame.image_index as usize] = frame_id;
            swapchain.present(&self.context, frame.image_index, partial_slice)?
        };
        if let Some(ref mut swapchain) = self.swapchain
            && (present_needs_recreate
                || should_recreate_for_suboptimal(
                    frame.suboptimal,
                    swapchain.allow_suboptimal_present,
                ))
        {
            swapchain.needs_recreate = true;
        }
        Ok(())
    }
}

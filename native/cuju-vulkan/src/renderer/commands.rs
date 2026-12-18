//! Frame fence, command buffer recording/submission, and image readback copies.

use ash::vk;
use cuju_platform::{PlatformError, SurfaceSize};

use super::VulkanRenderer;

impl VulkanRenderer {
    /// Waits until the GPU finished the last submission. After an error it may still be running, so
    /// nothing it uses may be destroyed or reused.
    pub(super) fn wait_submitted_frame(&mut self) -> Result<(), PlatformError> {
        if self.fence_submitted {
            unsafe {
                self.context
                    .device
                    .wait_for_fences(&[self.fence], true, u64::MAX)
                    .map_err(|error| {
                        PlatformError::Backend(format!("vkWaitForFences failed: {error}"))
                    })?;
            }
            self.fence_submitted = false;
            self.destroy_abandoned_textures();
        }
        Ok(())
    }

    pub(super) fn wait_and_reset_frame(&mut self) -> Result<(), PlatformError> {
        self.wait_submitted_frame()?;
        unsafe {
            self.context
                .device
                .reset_command_buffer(self.command_buffer, vk::CommandBufferResetFlags::empty())
                .map_err(|error| {
                    PlatformError::Backend(format!("vkResetCommandBuffer failed: {error}"))
                })?;
        }
        self.uniform_used = 0;
        self.frame_counter += 1;
        Ok(())
    }

    pub(super) fn begin_cmd(&self) -> Result<(), PlatformError> {
        let begin_information = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        unsafe {
            self.context
                .device
                .begin_command_buffer(self.command_buffer, &begin_information)
        }
        .map_err(|error| PlatformError::Backend(format!("vkBeginCommandBuffer failed: {error}")))
    }

    pub(super) fn end_and_submit_wait(&mut self) -> Result<(), PlatformError> {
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

            let command_buffers = [self.command_buffer];
            let submit = vk::SubmitInfo::default().command_buffers(&command_buffers);
            self.context
                .device
                .queue_submit(self.context.graphics_queue, &[submit], self.fence)
                .map_err(|error| {
                    PlatformError::Backend(format!("vkQueueSubmit failed: {error}"))
                })?;
            self.fence_submitted = true;

            self.context
                .device
                .wait_for_fences(&[self.fence], true, u64::MAX)
                .map_err(|error| {
                    PlatformError::Backend(format!("vkWaitForFences failed: {error}"))
                })?;
            self.fence_submitted = false;
        }
        Ok(())
    }

    /// Updates the state that holds only once the encoded frame was submitted. A frame that fails
    /// earlier leaves it alone, so the next one encodes the same work again.
    pub(super) fn commit_submitted_frame(&mut self) {
        self.mark_mipmaps_generated();
        self.mark_paths_submitted();
    }

    pub(super) fn record_copy_image_to_staging(&self, image: vk::Image, size: SurfaceSize) {
        let region = vk::BufferImageCopy::default()
            .buffer_offset(0)
            .buffer_row_length(0)
            .buffer_image_height(0)
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
            .image_extent(vk::Extent3D {
                width: size.width,
                height: size.height,
                depth: 1,
            });
        unsafe {
            self.context.device.cmd_copy_image_to_buffer(
                self.command_buffer,
                image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                self.staging_buffer.buffer,
                &[region],
            );
        }
    }
}

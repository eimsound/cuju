//! Full-frame offscreen rendering with CPU pixel readback.

use ash::vk;
use cuju_platform::{PlatformError, SceneData, SurfaceSize};

use super::VulkanRenderer;
use super::scene_pass::premultiply_rgba;

impl VulkanRenderer {
    pub(super) fn render_full_offscreen(
        &mut self,
        scene: &SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        validate_offscreen_args(
            size,
            self.context.max_texture_size,
            output_rgba_premultiplied,
        )?;
        self.wait_and_reset_frame()?;
        self.ensure_offscreen(size)?;

        self.prepared
            .prepare(scene, size, self.context.max_texture_size);
        self.scratch_damage.clear();
        self.upload_scene_buffers_and_ensure_uniforms()?;

        let total_bytes = (size.width as u64) * (size.height as u64) * 4;
        self.staging_buffer
            .ensure_capacity(&self.context, total_bytes)?;

        let target = self
            .offscreen
            .as_ref()
            .expect("offscreen exists")
            .pass_target();

        let clear_premultiplied = premultiply_rgba(clear_rgba);
        self.begin_cmd()?;
        self.encode_mipmaps()?;
        self.encode_paths()?;
        self.encode_offscreen_layers()?;
        self.encode_layer0_full(&target, clear_premultiplied)?;

        self.context.transition_image(
            self.command_buffer,
            target.image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        );
        self.record_copy_image_to_staging(target.image, size);
        self.end_and_submit_wait()?;
        self.commit_submitted_frame();
        self.release_frame_pooled_targets();

        let source = self.staging_buffer.read_slice(0, total_bytes as usize);
        output_rgba_premultiplied[..total_bytes as usize].copy_from_slice(source);
        Ok(())
    }
}

pub(super) fn validate_offscreen_args(
    size: SurfaceSize,
    max_texture_size: u32,
    output_rgba_premultiplied: &[u8],
) -> Result<(), PlatformError> {
    if size.width == 0
        || size.height == 0
        || size.width > max_texture_size
        || size.height > max_texture_size
    {
        return Err(PlatformError::InvalidArgument(format!(
            "offscreen size {}x{} out of range 1..={max_texture_size}",
            size.width, size.height
        )));
    }
    let needed = (size.width as usize)
        .checked_mul(size.height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| {
            PlatformError::InvalidArgument(String::from("pixel buffer size overflow"))
        })?;
    if output_rgba_premultiplied.len() < needed {
        return Err(PlatformError::InvalidArgument(format!(
            "output pixel buffer too small: got {}, need {needed}",
            output_rgba_premultiplied.len()
        )));
    }
    Ok(())
}

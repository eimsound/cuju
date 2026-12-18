//! Damage-driven rendering into a persistent offscreen target.

use ash::vk;
use cuju_platform::{PlatformError, SceneData, SurfaceSize};

use super::VulkanRenderer;
use super::readback::validate_offscreen_args;
use super::scene_pass::premultiply_rgba;
use crate::damage::DamagePlan;

impl VulkanRenderer {
    /// Renders `scene` into a persistent offscreen target using multi-buffered damage-rectangle
    /// tracking (`LOAD_OP_LOAD` + `vkCmdSetScissor` + `vkCmdClearAttachments` when prior frame
    /// history is valid and merged damage <= 85% of viewport; full-frame redraw otherwise),
    /// reading back premultiplied RGBA8 pixels into `output_rgba_premultiplied`.
    ///
    /// Returns `Ok(true)` if partial damage-rectangle redraw was executed, or `Ok(false)` if a full
    /// frame redraw was performed.
    pub fn render_incremental_offscreen(
        &mut self,
        scene: &SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        output_rgba_premultiplied: &mut [u8],
    ) -> Result<bool, PlatformError> {
        validate_offscreen_args(
            size,
            self.context.max_texture_size,
            output_rgba_premultiplied,
        )?;
        // Recorded before anything can fail: the next frame has to redraw this damage then.
        let frame_id = self
            .offscreen_damage
            .record_frame(size, clear_rgba, &scene.damage_rectangles);
        self.wait_and_reset_frame()?;
        self.ensure_kept_offscreen(size)?;

        let previous_frame_id = self
            .kept_offscreen
            .as_ref()
            .map_or(0, |kept| kept.frame_id);

        self.prepared
            .prepare(scene, size, self.context.max_texture_size);
        let plan = self.offscreen_damage.plan_for_target(
            previous_frame_id,
            size,
            &self.prepared.layers,
            &mut self.scratch_damage,
        );
        let is_partial = plan == DamagePlan::Partial;

        self.upload_scene_buffers_and_ensure_uniforms()?;
        let row_bytes = (size.width as u64) * 4;
        let total_bytes = row_bytes * (size.height as u64);
        self.staging_buffer
            .ensure_capacity(&self.context, total_bytes)?;

        let target = self
            .kept_offscreen
            .as_ref()
            .expect("kept_offscreen exists")
            .pass_target();

        let clear_premultiplied = premultiply_rgba(clear_rgba);
        self.begin_cmd()?;

        // Transition kept_offscreen from TRANSFER_SRC_OPTIMAL (or UNDEFINED) to COLOR_ATTACHMENT_OPTIMAL
        if is_partial {
            self.context.transition_image(
                self.command_buffer,
                target.image,
                vk::ImageAspectFlags::COLOR,
                0,
                1,
                0,
                1,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            );
        }

        self.encode_mipmaps()?;
        self.encode_paths()?;
        self.encode_offscreen_layers()?;

        self.encode_layer0_planned(&target, clear_premultiplied, is_partial)?;

        // Transition to TRANSFER_SRC_OPTIMAL and copy to staging buffer for readback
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

        if let Some(ref mut kept) = self.kept_offscreen {
            kept.frame_id = frame_id;
        }
        self.release_frame_pooled_targets();

        let source = self.staging_buffer.read_slice(0, total_bytes as usize);
        output_rgba_premultiplied[..total_bytes as usize].copy_from_slice(source);
        Ok(is_partial)
    }
}

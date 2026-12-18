// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `TARGET_GRANULARITY`, `TARGET_IDLE_FRAMES`, `acquire_pooled_target`,
// `release_frame_pooled_targets`, and `round_up_granularity` port the 64px-granularity pooled
// offscreen target allocation, exact-size reuse, and 120-frame idle eviction policy from
// `WgpuRenderer.AcquireTarget` / `ReleaseTargets` in `src/Shared/Wgpu/WgpuRenderer.cs` of Fuju
// (https://github.com/eimsound/Fuju; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"),
// modified (translated from C# to Rust/Vulkan by the Cuju contributors) and remaining under the
// Apache License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other code in this file is offered
// under the MIT License. See `NOTICE` and section 1.5 of `THIRD-PARTY-NOTICES.md`.

//! Offscreen and pooled render targets, sized with granularity and reclaimed when idle.

use ash::vk;
use cuju_platform::{PlatformError, SurfaceSize};

use super::VulkanRenderer;
use super::descriptors::{alloc_set, write_backdrop_set2, write_texture_set1};
use super::scene_pass::PassTarget;
use crate::context::AllocatedImage;

pub(super) const TARGET_GRANULARITY: u32 = 64;
const TARGET_IDLE_FRAMES: u64 = 120;

#[derive(Default)]
pub(super) struct PooledTarget {
    pub(super) image: AllocatedImage,
    pub(super) view: vk::ImageView,
    pub(super) framebuffer: vk::Framebuffer,
    pub(super) set1: vk::DescriptorSet,
    pub(super) set2: vk::DescriptorSet,
    last_used: u64,
    in_use: bool,
}

#[derive(Default)]
pub(super) struct OffscreenTarget {
    pub(super) image: AllocatedImage,
    view: vk::ImageView,
    framebuffer: vk::Framebuffer,
    set1: vk::DescriptorSet,
    pub(super) size: SurfaceSize,
    pub(super) frame_id: u64,
}

impl OffscreenTarget {
    pub(super) fn pass_target(&self) -> PassTarget {
        PassTarget::surface(
            self.image.image,
            self.framebuffer,
            self.set1,
            vk::Format::R8G8B8A8_UNORM,
            self.size,
        )
    }
}

impl VulkanRenderer {
    #[cfg(test)]
    pub(crate) fn ensure_swapchain_intermediate_dims(
        &mut self,
        size: SurfaceSize,
    ) -> Result<(u32, u32), PlatformError> {
        self.ensure_swapchain_intermediate(size)?;
        let intermediate = self
            .swapchain_intermediate
            .as_ref()
            .expect("swapchain_intermediate exists");
        Ok((intermediate.image.width, intermediate.image.height))
    }

    pub(super) fn ensure_offscreen(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
        if self
            .offscreen
            .as_ref()
            .is_some_and(|offscreen| offscreen.size == size)
        {
            return Ok(());
        }
        if let Some(old) = self.offscreen.take() {
            unsafe { self.destroy_offscreen_target(old) };
        }
        let target = self.create_offscreen_target(size)?;
        self.offscreen = Some(target);
        Ok(())
    }

    pub(super) fn ensure_kept_offscreen(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
        if self
            .kept_offscreen
            .as_ref()
            .is_some_and(|offscreen| offscreen.size == size)
        {
            return Ok(());
        }
        if let Some(old) = self.kept_offscreen.take() {
            unsafe { self.destroy_offscreen_target(old) };
        }
        let target = self.create_offscreen_target(size)?;
        self.kept_offscreen = Some(target);
        Ok(())
    }

    pub(super) fn ensure_swapchain_intermediate(
        &mut self,
        size: SurfaceSize,
    ) -> Result<(), PlatformError> {
        if self
            .swapchain_intermediate
            .as_ref()
            .is_some_and(|intermediate| intermediate.size == size)
        {
            return Ok(());
        }
        if let Some(old) = self.swapchain_intermediate.take() {
            unsafe { self.destroy_offscreen_target(old) };
        }
        let target = self.create_offscreen_target(size)?;
        self.swapchain_intermediate = Some(target);
        Ok(())
    }

    fn create_offscreen_target(&self, size: SurfaceSize) -> Result<OffscreenTarget, PlatformError> {
        let mut target = OffscreenTarget {
            size,
            ..OffscreenTarget::default()
        };
        if let Err(error) = self.build_offscreen_target(&mut target) {
            unsafe { self.destroy_offscreen_target(target) };
            return Err(error);
        }
        Ok(target)
    }

    /// Stores each object as soon as it exists so the caller can destroy a partial target.
    fn build_offscreen_target(&self, target: &mut OffscreenTarget) -> Result<(), PlatformError> {
        let SurfaceSize { width, height } = target.size;
        target.image = self.create_target_image(width, height)?;
        target.view = self.create_target_view(&target.image)?;
        target.framebuffer = self
            .create_target_framebuffer(target.view, width, height)
            .map_err(|error| {
                PlatformError::Backend(format!("vkCreateFramebuffer failed: {error}"))
            })?;
        target.set1 = alloc_set(
            &self.context.device,
            self.descriptor_pool,
            self.pipelines.texture_set1_layout,
        )?;
        write_texture_set1(
            &self.context.device,
            target.set1,
            target.view,
            self.pipelines.linear_sampler,
        );
        Ok(())
    }

    /// RGBA8 color attachment that can be sampled and copied from.
    fn create_target_image(&self, width: u32, height: u32) -> Result<AllocatedImage, PlatformError> {
        self.context.create_image(
            width,
            height,
            1,
            1,
            vk::SampleCountFlags::TYPE_1,
            vk::Format::R8G8B8A8_UNORM,
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::SAMPLED,
        )
    }

    fn create_target_view(&self, image: &AllocatedImage) -> Result<vk::ImageView, PlatformError> {
        self.context.create_image_view(
            image.image,
            vk::ImageViewType::TYPE_2D,
            vk::Format::R8G8B8A8_UNORM,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            1,
        )
    }

    fn create_target_framebuffer(
        &self,
        view: vk::ImageView,
        width: u32,
        height: u32,
    ) -> Result<vk::Framebuffer, vk::Result> {
        let attachments = [view];
        let framebuffer_create_information = vk::FramebufferCreateInfo::default()
            .render_pass(self.pipelines.rgba8_pipelines.render_pass_clear)
            .attachments(&attachments)
            .width(width)
            .height(height)
            .layers(1);
        unsafe {
            self.context
                .device
                .create_framebuffer(&framebuffer_create_information, None)
        }
    }

    pub(super) unsafe fn destroy_offscreen_target(&self, mut target: OffscreenTarget) {
        unsafe {
            let _ = self
                .context
                .device
                .free_descriptor_sets(self.descriptor_pool, &[target.set1]);
            self.context
                .device
                .destroy_framebuffer(target.framebuffer, None);
            self.context.device.destroy_image_view(target.view, None);
            target.image.destroy(&self.context.device);
        }
    }

    pub(super) fn acquire_pooled_target(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<usize, PlatformError> {
        let aligned_width = round_up_granularity(width.max(1), TARGET_GRANULARITY)
            .min(self.context.max_texture_size);
        let aligned_height = round_up_granularity(height.max(1), TARGET_GRANULARITY)
            .min(self.context.max_texture_size);

        for (index, target) in self.pool_targets.iter_mut().enumerate() {
            if !target.in_use
                && target.image.width == aligned_width
                && target.image.height == aligned_height
            {
                target.in_use = true;
                target.last_used = self.frame_counter;
                return Ok(index);
            }
        }

        let mut target = PooledTarget {
            last_used: self.frame_counter,
            in_use: true,
            ..PooledTarget::default()
        };
        if let Err(error) = self.build_pooled_target(&mut target, aligned_width, aligned_height) {
            unsafe { self.destroy_pooled_target(target) };
            return Err(error);
        }
        let index = self.pool_targets.len();
        self.pool_targets.push(target);
        Ok(index)
    }

    /// Stores each object as soon as it exists so the caller can destroy a partial target.
    fn build_pooled_target(
        &self,
        target: &mut PooledTarget,
        width: u32,
        height: u32,
    ) -> Result<(), PlatformError> {
        target.image = self.create_target_image(width, height)?;
        target.view = self.create_target_view(&target.image)?;
        target.framebuffer = self
            .create_target_framebuffer(target.view, width, height)
            .map_err(|error| {
                PlatformError::Backend(format!("vkCreateFramebuffer (pool) failed: {error}"))
            })?;

        target.set1 = alloc_set(
            &self.context.device,
            self.descriptor_pool,
            self.pipelines.texture_set1_layout,
        )?;
        write_texture_set1(
            &self.context.device,
            target.set1,
            target.view,
            self.pipelines.linear_sampler,
        );
        target.set2 = alloc_set(
            &self.context.device,
            self.descriptor_pool,
            self.pipelines.backdrop_set2_layout,
        )?;
        write_backdrop_set2(&self.context.device, target.set2, target.view);
        Ok(())
    }

    pub(super) unsafe fn destroy_pooled_target(&self, mut target: PooledTarget) {
        unsafe {
            let _ = self
                .context
                .device
                .free_descriptor_sets(self.descriptor_pool, &[target.set1, target.set2]);
            self.context
                .device
                .destroy_framebuffer(target.framebuffer, None);
            self.context.device.destroy_image_view(target.view, None);
            target.image.destroy(&self.context.device);
        }
    }

    /// Makes every target available again, including those a failed frame left acquired.
    pub(super) fn reset_pooled_target_use(&mut self) {
        for target in &mut self.pool_targets {
            target.in_use = false;
        }
    }

    pub(super) fn release_frame_pooled_targets(&mut self) {
        let now = self.frame_counter;
        let mut i = 0;
        while i < self.pool_targets.len() {
            self.pool_targets[i].in_use = false;
            if now.saturating_sub(self.pool_targets[i].last_used) > TARGET_IDLE_FRAMES {
                let idle = self.pool_targets.swap_remove(i);
                unsafe { self.destroy_pooled_target(idle) };
            } else {
                i += 1;
            }
        }
    }

    pub(super) fn recreate_swapchain_if_needed(&mut self) -> Result<(), PlatformError> {
        let Some(ref mut swapchain) = self.swapchain else {
            return Ok(());
        };
        if !swapchain.needs_recreate && swapchain.swapchain != vk::SwapchainKHR::null() {
            return Ok(());
        }
        let format = swapchain.format;
        self.pipelines
            .ensure_swapchain_format(&self.context.device, format)?;
        let render_pass = self.pipelines.pipelines_for_format(format).render_pass_clear;
        swapchain.recreate(&self.context, self.surface_size, render_pass)?;
        if let Some(old) = self.swapchain_intermediate.take() {
            unsafe { self.destroy_offscreen_target(old) };
        }
        self.swapchain_damage.reset();
        Ok(())
    }
}

pub(super) fn round_up_granularity(value: u32, granularity: u32) -> u32 {
    value.div_ceil(granularity) * granularity
}

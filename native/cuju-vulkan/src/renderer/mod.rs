//! Pure native Vulkan implementation of [`cuju_platform::Renderer`].

mod backend;
mod commands;
mod composite_pass;
mod descriptors;
mod external_buffer;
mod incremental;
mod init;
mod mipmaps;
mod path_pass;
mod present;
mod readback;
mod scene_pass;
mod targets;
mod textures;
mod upload;

use ash::vk;
use cuju_platform::SurfaceSize;

use path_pass::PathTargets;
use targets::{OffscreenTarget, PooledTarget};
use textures::TextureEntry;

use crate::batch::{PreparedScene, PxRect};
use crate::context::{AllocatedImage, GrowableBuffer, VulkanContext};
use crate::damage::DamageHistory;
use crate::pipelines::{PipelineLibrary, PrimitiveKind};
use crate::swapchain::VulkanSwapchain;

pub use external_buffer::{
    ChromaLocation, ExternalHardwareBuffer, ExternalHardwareBufferDescription, YcbcrColorModel,
    YcbcrRange, choose_ycbcr_chroma_filter, choose_ycbcr_sampler_filter,
    external_buffer_requires_ycbcr, resolve_external_hardware_buffer_format,
    validate_external_hardware_buffer_dimensions,
};

/// Pure native Vulkan renderer implementing [`cuju_platform::Renderer`] (zero `wgpu`, zero `winit`).
pub struct VulkanRenderer {
    context: VulkanContext,
    pipelines: PipelineLibrary,
    swapchain: Option<VulkanSwapchain>,
    surface_size: SurfaceSize,

    // Command submission & sync
    command_pool: vk::CommandPool,
    command_buffer: vk::CommandBuffer,
    fence: vk::Fence,
    fence_submitted: bool,

    // Descriptor pool & static Set 0 / Path Set 1 descriptors
    descriptor_pool: vk::DescriptorPool,
    kind_set0: [vk::DescriptorSet; PrimitiveKind::COUNT],
    blur_set0: vk::DescriptorSet,
    path_pass_set0: vk::DescriptorSet,
    path_coverage_set1: vk::DescriptorSet,

    // Persistent growable GPU buffers (zero steady-state reallocation)
    kind_buffers: [GrowableBuffer; PrimitiveKind::COUNT],
    clip_buffer: GrowableBuffer,
    uniform_buffer: GrowableBuffer,
    uniform_used: u64,
    path_vertex_buffer: GrowableBuffer,
    staging_buffer: GrowableBuffer,

    // Dummy textures for unused bindings
    dummy_2d_image: AllocatedImage,
    dummy_2d_view: vk::ImageView,
    dummy_2d_set1: vk::DescriptorSet,
    dummy_2d_set2: vk::DescriptorSet,
    dummy_r8_array_image: AllocatedImage,
    dummy_r8_array_view: vk::ImageView,
    dummy_rgba_array_image: AllocatedImage,
    dummy_rgba_array_view: vk::ImageView,

    // Textures (slot 0 unused: TextureId::INVALID)
    textures: Vec<Option<TextureEntry>>,
    free_texture_ids: Vec<u32>,
    /// Textures whose creation failed and which the last submission may still use.
    abandoned_textures: Vec<TextureEntry>,

    // Pooled offscreen targets for layers & blurs
    pool_targets: Vec<PooledTarget>,
    layer_target_indices: Vec<Option<usize>>,
    frame_counter: u64,

    // Path 4x MSAA coverage targets
    path_targets: Option<PathTargets>,

    // Offscreen readback target, persistent incremental offscreen target,
    // and exact-size Wayland swapchain intermediate target (for backdrop blur).
    offscreen: Option<OffscreenTarget>,
    kept_offscreen: Option<OffscreenTarget>,
    swapchain_intermediate: Option<OffscreenTarget>,

    // Multi-buffered damage tracking
    swapchain_damage: DamageHistory,
    offscreen_damage: DamageHistory,
    scratch_damage: Vec<PxRect>,

    // Reusable CPU-side scene preparation scratch
    prepared: PreparedScene,
}

impl VulkanRenderer {
    /// Whether the underlying Vulkan device supports `VK_KHR_incremental_present`.
    pub fn supports_incremental_present(&self) -> bool {
        self.context.supports_incremental_present
    }

    #[cfg(test)]
    pub(crate) fn quad_buffer_info(&self) -> (u64, u64) {
        let buffer = &self.kind_buffers[PrimitiveKind::Quad as usize];
        (ash::vk::Handle::as_raw(buffer.buffer), buffer.capacity)
    }

    #[cfg(test)]
    pub(crate) fn set_max_texture_size_for_test(&mut self, max_size: u32) {
        self.context.max_texture_size = max_size;
    }

    /// Damage redrawn by the last planned frame; empty for a full redraw.
    #[cfg(test)]
    pub(crate) fn planned_damage(&self) -> &[PxRect] {
        &self.scratch_damage
    }

    #[cfg(test)]
    pub(crate) fn prepared_path_tex_layers(&self) -> u32 {
        self.prepared.path_texture_layers
    }
}

impl Drop for VulkanRenderer {
    fn drop(&mut self) {
        unsafe {
            // Everything is destroyed even if the wait fails: objects of a lost device may be, and the
            // surface must not outlive the renderer, as the window may be gone afterwards.
            let _ = self.context.device.device_wait_idle();

            if let Some(mut swapchain) = self.swapchain.take() {
                swapchain.destroy(&self.context.device);
            }
            if let Some(offscreen) = self.offscreen.take() {
                self.destroy_offscreen_target(offscreen);
            }
            if let Some(kept) = self.kept_offscreen.take() {
                self.destroy_offscreen_target(kept);
            }
            if let Some(intermediate) = self.swapchain_intermediate.take() {
                self.destroy_offscreen_target(intermediate);
            }
            if let Some(path_targets) = self.path_targets.take() {
                self.destroy_path_targets(path_targets);
            }
            for target in std::mem::take(&mut self.pool_targets) {
                self.destroy_pooled_target(target);
            }
            let abandoned = self.abandoned_textures.drain(..);
            for mut entry in self.textures.drain(..).flatten().chain(abandoned) {
                for framebuffer in entry.level_framebuffers.drain(..) {
                    self.context.device.destroy_framebuffer(framebuffer, None);
                }
                for level_view in entry.level_views.drain(..) {
                    self.context.device.destroy_image_view(level_view, None);
                }
                self.context.device.destroy_image_view(entry.view, None);
                entry.image.destroy(&self.context.device);
            }

            // Dummy images
            self.context
                .device
                .destroy_image_view(self.dummy_rgba_array_view, None);
            self.dummy_rgba_array_image.destroy(&self.context.device);
            self.context
                .device
                .destroy_image_view(self.dummy_r8_array_view, None);
            self.dummy_r8_array_image.destroy(&self.context.device);
            self.context
                .device
                .destroy_image_view(self.dummy_2d_view, None);
            self.dummy_2d_image.destroy(&self.context.device);

            // Buffers
            self.staging_buffer.destroy(&self.context.device);
            self.path_vertex_buffer.destroy(&self.context.device);
            self.uniform_buffer.destroy(&self.context.device);
            self.clip_buffer.destroy(&self.context.device);
            for buffer in &mut self.kind_buffers {
                buffer.destroy(&self.context.device);
            }

            // Descriptor pool, sync, command pool, pipelines, device/instance
            self.context
                .device
                .destroy_descriptor_pool(self.descriptor_pool, None);
            self.context.device.destroy_fence(self.fence, None);
            self.context
                .device
                .destroy_command_pool(self.command_pool, None);
            self.pipelines.destroy(&self.context.device);
            self.context.destroy();
        }
    }
}

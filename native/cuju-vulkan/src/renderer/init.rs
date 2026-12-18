//! Renderer construction: GPU buffers, descriptor sets, and dummy images.

use std::ffi::c_void;
use std::mem::size_of;

use ash::vk;
use cuju_platform::{
    ClipRect, GpuPathFill, LayerComposite, MonoSprite, PlatformError, PolySprite, Quad, Shadow,
    SurfaceHandle, SurfaceSize, Underline,
};

use super::VulkanRenderer;
use super::descriptors::{
    alloc_set, write_backdrop_set2, write_path_coverage_set1, write_texture_set1,
};
use crate::batch::PreparedScene;
use crate::context::{
    AllocatedImage, GrowableBuffer, SurfaceBundle, VulkanContext, VulkanSurfaceTarget,
};
use crate::damage::DamageHistory;
use crate::pipelines::{PipelineLibrary, PrimitiveKind};
use crate::swapchain::VulkanSwapchain;

const INITIAL_SSBO_ELEMENTS: usize = 256;
const INITIAL_UNIFORM_BYTES: u64 = 64 * 1024;
const INITIAL_PATH_VERTEX_BYTES: u64 = 32 * 1024;
const INITIAL_STAGING_BYTES: u64 = 64 * 1024;

impl VulkanRenderer {
    /// Creates a headless offscreen Vulkan renderer (no window system surface required).
    /// Supports [`Renderer::render_to_pixels`](cuju_platform::Renderer::render_to_pixels), [`Self::render_incremental_offscreen`],
    /// and all texture operations on any Vulkan 1.1+ driver including `llvmpipe`.
    pub fn new_headless() -> Result<Self, PlatformError> {
        let (context, surface) = VulkanContext::new(VulkanSurfaceTarget::Headless)?;
        Self::init_with_context(context, surface, SurfaceSize { width: 0, height: 0 })
    }

    /// Creates a Vulkan renderer bound to a native Wayland surface (`wl_display*`, `wl_surface*`).
    ///
    /// # Safety
    /// `display` and `surface` must be valid, live Wayland pointers that outlive this renderer.
    pub unsafe fn new_wayland(
        display: *mut c_void,
        surface: *mut c_void,
        size: SurfaceSize,
    ) -> Result<Self, PlatformError> {
        let (context, surface) =
            VulkanContext::new(VulkanSurfaceTarget::Wayland { display, surface })?;
        Self::init_with_context(context, surface, size)
    }

    /// Creates a Vulkan renderer bound to a native Android `ANativeWindow*` via
    /// `VK_KHR_android_surface`, reusing the exact same SPIR-V pipelines, damage history,
    /// 4x MSAA paths, and backdrop blur passes as Wayland and headless rendering.
    ///
    /// # Safety
    /// `native_window` must be a valid, acquired `ANativeWindow*` that outlives this renderer.
    #[cfg(target_os = "android")]
    pub unsafe fn new_android(
        native_window: *mut c_void,
        size: SurfaceSize,
    ) -> Result<Self, PlatformError> {
        let (context, surface) =
            VulkanContext::new(VulkanSurfaceTarget::Android { native_window })?;
        Self::init_with_context(context, surface, size)
    }

    /// Creates a Vulkan renderer for a [`SurfaceHandle`], dispatching to headless, Wayland, or
    /// Android Vulkan surfaces and returning [`PlatformError::Unsupported`] for non-Vulkan
    /// platform handles.
    ///
    /// # Safety
    /// Any native pointers embedded inside `handle` must be valid and outlive the returned
    /// renderer.
    pub unsafe fn new_for_surface_handle(
        handle: SurfaceHandle,
        size: SurfaceSize,
    ) -> Result<Self, PlatformError> {
        match handle {
            SurfaceHandle::Headless { .. } => Self::new_headless(),
            SurfaceHandle::Wayland { display, surface } => unsafe {
                Self::new_wayland(display, surface, size)
            },
            #[cfg(target_os = "android")]
            SurfaceHandle::AndroidNativeWindow { native_window } => unsafe {
                Self::new_android(native_window, size)
            },
            #[cfg(not(target_os = "android"))]
            SurfaceHandle::AndroidNativeWindow { .. } => Err(PlatformError::Unsupported(
                String::from("VK_KHR_android_surface is only available on Android targets"),
            )),
            SurfaceHandle::Win32 { .. } => Err(PlatformError::Unsupported(String::from(
                "VulkanRenderer does not yet support Win32 surfaces",
            ))),
            SurfaceHandle::AppKit { .. } => Err(PlatformError::Unsupported(String::from(
                "VulkanRenderer does not support macOS AppKit surfaces",
            ))),
            SurfaceHandle::UiKit { .. } => Err(PlatformError::Unsupported(String::from(
                "VulkanRenderer does not support iOS UIKit surfaces",
            ))),
        }
    }

    /// Builds the renderer in place, so an error at any step drops it and thereby releases the
    /// objects created so far, the surface, and `context`.
    fn init_with_context(
        context: VulkanContext,
        surface: Option<SurfaceBundle>,
        size: SurfaceSize,
    ) -> Result<Self, PlatformError> {
        let mut renderer = Self::unbuilt(context, surface, size);
        if let Some(ref mut swapchain) = renderer.swapchain {
            swapchain.init(&renderer.context)?;
        }
        let swapchain_format = renderer.swapchain.as_ref().map(|swapchain| swapchain.format);
        renderer
            .pipelines
            .build(&renderer.context, swapchain_format)?;

        if let Some(ref mut swapchain) = renderer.swapchain
            && size.width > 0
            && size.height > 0
        {
            let render_pass = renderer
                .pipelines
                .pipelines_for_format(swapchain.format)
                .render_pass_clear;
            swapchain.recreate(&renderer.context, size, render_pass)?;
        }

        renderer.create_frame_commands()?;
        renderer.descriptor_pool = create_descriptor_pool(&renderer.context.device)?;
        renderer.alloc_static_sets()?;
        renderer.create_scene_buffers()?;
        renderer.create_dummy_images()?;

        renderer.update_all_set0_descriptors();
        renderer.initialize_dummy_images()?;

        Ok(renderer)
    }

    /// Renderer owning `context` and the surface while all other Vulkan objects are still null, which
    /// every destroy function accepts.
    fn unbuilt(
        context: VulkanContext,
        surface: Option<SurfaceBundle>,
        size: SurfaceSize,
    ) -> Self {
        let swapchain = surface.map(|surface| VulkanSwapchain::new(&context, surface, size));
        let storage_buffer = || GrowableBuffer::unallocated(vk::BufferUsageFlags::STORAGE_BUFFER);
        Self {
            context,
            pipelines: PipelineLibrary::default(),
            swapchain,
            surface_size: size,
            command_pool: vk::CommandPool::null(),
            command_buffer: vk::CommandBuffer::null(),
            fence: vk::Fence::null(),
            fence_submitted: false,
            descriptor_pool: vk::DescriptorPool::null(),
            kind_set0: [vk::DescriptorSet::null(); PrimitiveKind::COUNT],
            blur_set0: vk::DescriptorSet::null(),
            path_pass_set0: vk::DescriptorSet::null(),
            path_coverage_set1: vk::DescriptorSet::null(),
            kind_buffers: std::array::from_fn(|_| storage_buffer()),
            clip_buffer: storage_buffer(),
            uniform_buffer: GrowableBuffer::unallocated(vk::BufferUsageFlags::UNIFORM_BUFFER),
            uniform_used: 0,
            path_vertex_buffer: GrowableBuffer::unallocated(vk::BufferUsageFlags::VERTEX_BUFFER),
            staging_buffer: GrowableBuffer::unallocated(
                vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST,
            ),
            dummy_2d_image: AllocatedImage::default(),
            dummy_2d_view: vk::ImageView::null(),
            dummy_2d_set1: vk::DescriptorSet::null(),
            dummy_2d_set2: vk::DescriptorSet::null(),
            dummy_r8_array_image: AllocatedImage::default(),
            dummy_r8_array_view: vk::ImageView::null(),
            dummy_rgba_array_image: AllocatedImage::default(),
            dummy_rgba_array_view: vk::ImageView::null(),
            textures: vec![None], // slot 0 reserved for TextureId::INVALID
            free_texture_ids: Vec::new(),
            abandoned_textures: Vec::new(),
            pool_targets: Vec::new(),
            layer_target_indices: Vec::new(),
            frame_counter: 0,
            path_targets: None,
            offscreen: None,
            kept_offscreen: None,
            swapchain_intermediate: None,
            swapchain_damage: DamageHistory::default(),
            offscreen_damage: DamageHistory::default(),
            scratch_damage: Vec::new(),
            prepared: PreparedScene::default(),
        }
    }

    /// Command pool, primary command buffer, and frame fence.
    fn create_frame_commands(&mut self) -> Result<(), PlatformError> {
        let device = &self.context.device;
        let pool_create_information = vk::CommandPoolCreateInfo::default()
            .queue_family_index(self.context.graphics_queue_family)
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        self.command_pool = unsafe { device.create_command_pool(&pool_create_information, None) }
            .map_err(|error| {
                PlatformError::InitializationFailed(format!(
                    "vkCreateCommandPool failed: {error}"
                ))
            })?;

        let allocate_information = vk::CommandBufferAllocateInfo::default()
            .command_pool(self.command_pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        self.command_buffer = unsafe { device.allocate_command_buffers(&allocate_information) }
            .map_err(|error| {
                PlatformError::InitializationFailed(format!(
                    "vkAllocateCommandBuffers failed: {error}"
                ))
            })?[0];

        let fence_create_information =
            vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED);
        self.fence = unsafe { device.create_fence(&fence_create_information, None) }.map_err(
            |error| PlatformError::InitializationFailed(format!("vkCreateFence failed: {error}")),
        )?;
        Ok(())
    }

    /// Set 0 and path Set 1 descriptor sets, which live as long as the descriptor pool.
    fn alloc_static_sets(&mut self) -> Result<(), PlatformError> {
        let allocate = |layout| alloc_set(&self.context.device, self.descriptor_pool, layout);
        for (set, &layout) in self
            .kind_set0
            .iter_mut()
            .zip(&self.pipelines.kind_set0_layouts)
        {
            *set = allocate(layout)?;
        }
        self.blur_set0 = allocate(self.pipelines.blur_set0_layout)?;
        self.path_pass_set0 = allocate(self.pipelines.path_pass_set0_layout)?;
        self.path_coverage_set1 = allocate(self.pipelines.path_coverage_set1_layout)?;
        Ok(())
    }

    fn create_scene_buffers(&mut self) -> Result<(), PlatformError> {
        let context = &self.context;
        // Indexed by `PrimitiveKind`.
        let element_sizes: [usize; PrimitiveKind::COUNT] = [
            size_of::<Quad>(),
            size_of::<MonoSprite>(),
            size_of::<Shadow>(),
            size_of::<Underline>(),
            size_of::<PolySprite>(),
            size_of::<LayerComposite>(),
            size_of::<GpuPathFill>(),
        ];
        for (buffer, size) in self.kind_buffers.iter_mut().zip(element_sizes) {
            buffer.ensure_capacity(context, (INITIAL_SSBO_ELEMENTS * size) as u64)?;
        }
        self.clip_buffer
            .ensure_capacity(context, (INITIAL_SSBO_ELEMENTS * size_of::<ClipRect>()) as u64)?;
        self.uniform_buffer
            .ensure_capacity(context, INITIAL_UNIFORM_BYTES)?;
        self.path_vertex_buffer
            .ensure_capacity(context, INITIAL_PATH_VERTEX_BYTES)?;
        self.staging_buffer
            .ensure_capacity(context, INITIAL_STAGING_BYTES)?;
        Ok(())
    }

    /// Creates the 1x1 images bound where a composite has no content or backdrop and where path
    /// coverage is unused.
    fn create_dummy_images(&mut self) -> Result<(), PlatformError> {
        let context = &self.context;
        let rgba8 = vk::Format::R8G8B8A8_UNORM;
        self.dummy_2d_image = create_dummy_image(context, rgba8, 1)?;
        self.dummy_2d_view =
            create_dummy_view(context, &self.dummy_2d_image, rgba8, vk::ImageViewType::TYPE_2D)?;
        self.dummy_2d_set1 = alloc_set(
            &context.device,
            self.descriptor_pool,
            self.pipelines.texture_set1_layout,
        )?;
        write_texture_set1(
            &context.device,
            self.dummy_2d_set1,
            self.dummy_2d_view,
            self.pipelines.linear_sampler,
        );
        self.dummy_2d_set2 = alloc_set(
            &context.device,
            self.descriptor_pool,
            self.pipelines.backdrop_set2_layout,
        )?;
        write_backdrop_set2(&context.device, self.dummy_2d_set2, self.dummy_2d_view);

        let array = vk::ImageViewType::TYPE_2D_ARRAY;
        let r8_format = vk::Format::R8_UNORM;
        self.dummy_r8_array_image = create_dummy_image(context, r8_format, 2)?;
        self.dummy_r8_array_view =
            create_dummy_view(context, &self.dummy_r8_array_image, r8_format, array)?;
        self.dummy_rgba_array_image = create_dummy_image(context, rgba8, 2)?;
        self.dummy_rgba_array_view =
            create_dummy_view(context, &self.dummy_rgba_array_image, rgba8, array)?;
        write_path_coverage_set1(
            &context.device,
            self.path_coverage_set1,
            self.dummy_r8_array_view,
            self.dummy_rgba_array_view,
        );
        Ok(())
    }

    fn initialize_dummy_images(&mut self) -> Result<(), PlatformError> {
        self.wait_and_reset_frame()?;
        let zero_bytes = [0u8; 16];
        self.staging_buffer.write_at(0, &zero_bytes);

        self.begin_cmd()?;
        for (image, layers) in [
            (self.dummy_2d_image.image, 1u32),
            (self.dummy_r8_array_image.image, 2u32),
            (self.dummy_rgba_array_image.image, 2u32),
        ] {
            self.record_dummy_upload(image, layers);
        }

        self.end_and_submit_wait()
    }

    /// Fills a 1x1 image with `layers` array layers from the staging buffer and makes it sampleable.
    fn record_dummy_upload(&self, image: vk::Image, layers: u32) {
        let command_buffer = self.command_buffer;
        self.context.transition_image(
            command_buffer,
            image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            layers,
            vk::ImageLayout::UNDEFINED,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        let region = vk::BufferImageCopy::default()
            .buffer_offset(0)
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: layers,
            })
            .image_extent(vk::Extent3D {
                width: 1,
                height: 1,
                depth: 1,
            });
        unsafe {
            self.context.device.cmd_copy_buffer_to_image(
                command_buffer,
                self.staging_buffer.buffer,
                image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            );
        }
        self.context.transition_image(
            command_buffer,
            image,
            vk::ImageAspectFlags::COLOR,
            0,
            1,
            0,
            layers,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );
    }
}

fn create_descriptor_pool(device: &ash::Device) -> Result<vk::DescriptorPool, PlatformError> {
    let pool_sizes = [
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
            descriptor_count: 64,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::STORAGE_BUFFER,
            descriptor_count: 64,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLED_IMAGE,
            descriptor_count: 2048,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLER,
            descriptor_count: 2048,
        },
    ];
    let pool_create_information = vk::DescriptorPoolCreateInfo::default()
        .flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET)
        .max_sets(2048)
        .pool_sizes(&pool_sizes);
    unsafe { device.create_descriptor_pool(&pool_create_information, None) }.map_err(|error| {
        PlatformError::InitializationFailed(format!("vkCreateDescriptorPool failed: {error}"))
    })
}

fn create_dummy_image(
    context: &VulkanContext,
    format: vk::Format,
    array_layers: u32,
) -> Result<AllocatedImage, PlatformError> {
    context.create_image(
        1,
        1,
        1,
        array_layers,
        vk::SampleCountFlags::TYPE_1,
        format,
        vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
    )
}

/// View over all array layers of a dummy image.
fn create_dummy_view(
    context: &VulkanContext,
    image: &AllocatedImage,
    format: vk::Format,
    view_type: vk::ImageViewType,
) -> Result<vk::ImageView, PlatformError> {
    context.create_image_view(
        image.image,
        view_type,
        format,
        vk::ImageAspectFlags::COLOR,
        0,
        1,
        0,
        image.array_layers,
    )
}

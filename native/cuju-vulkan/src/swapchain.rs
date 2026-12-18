//! Native `VK_KHR_wayland_surface` / `VK_KHR_android_surface` + `VK_KHR_swapchain` +
//! `VK_KHR_incremental_present` manager.

use ash::vk;
use cuju_platform::{PlatformError, SurfaceSize};

use crate::batch::PxRect;
use crate::context::{SurfaceBundle, VulkanContext};
use crate::damage::MAX_DAMAGE_RECTS;
use crate::loader;

/// Manages the Wayland Vulkan surface, swapchain images, framebuffers, sync primitives,
/// and per-image frame ID history for multi-buffered partial damage redraws.
pub(crate) struct VulkanSwapchain {
    pub surface_loader: ash::khr::surface::Instance,
    pub swapchain_loader: ash::khr::swapchain::Device,
    pub surface: vk::SurfaceKHR,
    pub swapchain: vk::SwapchainKHR,
    pub format: vk::Format,
    pub extent: vk::Extent2D,
    pub supports_sampled: bool,

    pub images: Vec<vk::Image>,
    pub views: Vec<vk::ImageView>,
    pub framebuffers: Vec<vk::Framebuffer>,
    pub image_frame_id: Vec<u64>,
    pub render_finished_semaphores: Vec<vk::Semaphore>,
    pub image_available_semaphore: vk::Semaphore,
    pub needs_recreate: bool,
    /// Whether `VK_SUBOPTIMAL_KHR` is expected on every acquire/present because `pre_transform`
    /// intentionally differs from `capabilities.current_transform` (e.g., rotated Android surface
    /// using `IDENTITY` pre-transform).
    pub allow_suboptimal_present: bool,
    /// An image was acquired and not presented since.
    image_held: bool,
}

/// Per-image objects of one swapchain generation.
struct SwapchainAttachments {
    images: Vec<vk::Image>,
    views: Vec<vk::ImageView>,
    framebuffers: Vec<vk::Framebuffer>,
    render_finished: Vec<vk::Semaphore>,
}

impl VulkanSwapchain {
    /// Takes ownership of an already-created Wayland `VkSurfaceKHR`, which [`Self::destroy`]
    /// releases. [`Self::init`] has to succeed before any other use.
    pub fn new(
        context: &VulkanContext,
        (surface_loader, surface): SurfaceBundle,
        size: SurfaceSize,
    ) -> Self {
        Self {
            surface_loader,
            swapchain_loader: loader::load_swapchain_functions(&context.instance, &context.device),
            surface,
            swapchain: vk::SwapchainKHR::null(),
            format: vk::Format::UNDEFINED,
            extent: vk::Extent2D {
                width: size.width.max(1),
                height: size.height.max(1),
            },
            supports_sampled: false,
            images: Vec::new(),
            views: Vec::new(),
            framebuffers: Vec::new(),
            image_frame_id: Vec::new(),
            render_finished_semaphores: Vec::new(),
            image_available_semaphore: vk::Semaphore::null(),
            needs_recreate: true,
            allow_suboptimal_present: false,
            image_held: false,
        }
    }

    /// Chooses the surface format and creates the acquire semaphore; the swapchain itself is
    /// created by [`Self::recreate`].
    pub fn init(&mut self, context: &VulkanContext) -> Result<(), PlatformError> {
        self.format =
            choose_surface_format(&self.surface_loader, context.physical_device, self.surface)?;
        let semaphore_create_information = vk::SemaphoreCreateInfo::default();
        self.image_available_semaphore = unsafe {
            context
                .device
                .create_semaphore(&semaphore_create_information, None)
        }
        .map_err(|error| {
            PlatformError::InitializationFailed(format!("vkCreateSemaphore failed: {error}"))
        })?;
        Ok(())
    }

    /// Gives up the image of a frame that failed between acquisition and presentation.
    ///
    /// Only destroying the swapchain returns an image without presenting it, so the swapchain is
    /// recreated before the next acquisition.
    pub fn abandon_held_image(&mut self) {
        if self.image_held {
            self.needs_recreate = true;
        }
    }

    /// Replaces the acquire semaphore if the held image's frame was abandoned. It may still be
    /// signaled with nothing left to wait for it, and must not be passed to another acquisition then.
    fn replace_abandoned_semaphore(
        &mut self,
        context: &VulkanContext,
    ) -> Result<(), PlatformError> {
        if !self.image_held {
            return Ok(());
        }
        let semaphore_create_information = vk::SemaphoreCreateInfo::default();
        let fresh = unsafe {
            context
                .device
                .create_semaphore(&semaphore_create_information, None)
        }
        .map_err(|error| {
            PlatformError::SurfaceLost(format!("vkCreateSemaphore failed: {error}"))
        })?;
        unsafe {
            context
                .device
                .destroy_semaphore(self.image_available_semaphore, None);
        }
        self.image_available_semaphore = fresh;
        self.image_held = false;
        Ok(())
    }

    /// Creates or recreates the swapchain and its image views & framebuffers for `size`.
    pub fn recreate(
        &mut self,
        context: &VulkanContext,
        size: SurfaceSize,
        render_pass: vk::RenderPass,
    ) -> Result<(), PlatformError> {
        if size.width == 0 || size.height == 0 {
            self.needs_recreate = true;
            return Ok(());
        }

        // After an error the GPU may still use the current swapchain, so it stays until a later attempt.
        unsafe { context.device.device_wait_idle() }.map_err(|error| {
            PlatformError::SurfaceLost(format!("vkDeviceWaitIdle failed: {error}"))
        })?;

        let capabilities = unsafe {
            self.surface_loader
                .get_physical_device_surface_capabilities(context.physical_device, self.surface)
        }
        .map_err(|error| {
            PlatformError::SurfaceLost(format!("get surface capabilities failed: {error}"))
        })?;

        let pre_transform = choose_pre_transform(&capabilities, cfg!(target_os = "android"));
        let extent = choose_extent(
            &capabilities,
            pre_transform,
            size,
            cfg!(target_os = "android"),
        );
        let supports_sampled = capabilities
            .supported_usage_flags
            .contains(vk::ImageUsageFlags::SAMPLED);

        let present_mode = self.choose_present_mode(context);
        let allow_suboptimal_present =
            allows_suboptimal_present(pre_transform, capabilities.current_transform);
        let old_swapchain = self.swapchain;
        let created = self.create_swapchain_khr(
            &capabilities,
            extent,
            pre_transform,
            present_mode,
            old_swapchain,
        );

        // Clean up old framebuffers, views, semaphores, and old swapchain. The latter is retired even
        // if the creation failed, so it can neither present nor be passed as `oldSwapchain` again.
        unsafe {
            self.destroy_swapchain_resources(&context.device);
            if old_swapchain != vk::SwapchainKHR::null() {
                self.swapchain_loader.destroy_swapchain(old_swapchain, None);
            }
        }
        self.swapchain = vk::SwapchainKHR::null();
        self.needs_recreate = true;
        self.allow_suboptimal_present = false;
        let new_swapchain = created?;

        let SwapchainAttachments {
            images,
            views,
            framebuffers,
            render_finished,
        } = match self
            .replace_abandoned_semaphore(context)
            .and_then(|()| self.build_attachments(context, new_swapchain, extent, render_pass))
        {
            Ok(built) => built,
            Err(error) => {
                unsafe {
                    self.swapchain_loader.destroy_swapchain(new_swapchain, None);
                }
                self.needs_recreate = true;
                return Err(error);
            }
        };

        self.swapchain = new_swapchain;
        self.extent = extent;
        self.supports_sampled = supports_sampled;
        self.image_frame_id = vec![0; images.len()];
        self.images = images;
        self.views = views;
        self.framebuffers = framebuffers;
        self.render_finished_semaphores = render_finished;
        self.needs_recreate = false;
        self.allow_suboptimal_present = allow_suboptimal_present;
        Ok(())
    }

    /// Prefers `MAILBOX` when advertised by the surface so presentation never adds a second
    /// blocking vblank stall on top of the window system's own frame callback pacing.
    fn choose_present_mode(&self, context: &VulkanContext) -> vk::PresentModeKHR {
        let modes = unsafe {
            self.surface_loader
                .get_physical_device_surface_present_modes(context.physical_device, self.surface)
        };
        if let Ok(modes) = modes
            && modes.contains(&vk::PresentModeKHR::MAILBOX)
        {
            return vk::PresentModeKHR::MAILBOX;
        }
        vk::PresentModeKHR::FIFO
    }

    fn create_swapchain_khr(
        &self,
        capabilities: &vk::SurfaceCapabilitiesKHR,
        extent: vk::Extent2D,
        pre_transform: vk::SurfaceTransformFlagsKHR,
        present_mode: vk::PresentModeKHR,
        old_swapchain: vk::SwapchainKHR,
    ) -> Result<vk::SwapchainKHR, PlatformError> {
        let create_information = vk::SwapchainCreateInfoKHR::default()
            .surface(self.surface)
            .min_image_count(choose_image_count(capabilities))
            .image_format(self.format)
            .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
            .image_extent(extent)
            .image_array_layers(1)
            .image_usage(choose_image_usage(capabilities))
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(pre_transform)
            .composite_alpha(choose_composite_alpha(capabilities))
            .present_mode(present_mode)
            .clipped(true)
            .old_swapchain(old_swapchain);

        unsafe { loader::create_swapchain(&self.swapchain_loader, &create_information) }.map_err(
            |error| PlatformError::SurfaceLost(format!("vkCreateSwapchainKHR failed: {error}")),
        )
    }

    /// Creates the view, framebuffer, and render-finished semaphore of every image of
    /// `new_swapchain`. On failure everything created here is destroyed again; the swapchain itself
    /// stays with the caller.
    fn build_attachments(
        &self,
        context: &VulkanContext,
        new_swapchain: vk::SwapchainKHR,
        extent: vk::Extent2D,
        render_pass: vk::RenderPass,
    ) -> Result<SwapchainAttachments, PlatformError> {
        let images = unsafe { self.swapchain_loader.get_swapchain_images(new_swapchain) }.map_err(
            |error| PlatformError::SurfaceLost(format!("vkGetSwapchainImagesKHR failed: {error}")),
        )?;

        let mut built = SwapchainAttachments {
            views: Vec::with_capacity(images.len()),
            framebuffers: Vec::with_capacity(images.len()),
            render_finished: Vec::with_capacity(images.len()),
            images,
        };
        if let Err(error) = self.create_image_attachments(context, extent, render_pass, &mut built)
        {
            unsafe {
                for framebuffer in built.framebuffers {
                    context.device.destroy_framebuffer(framebuffer, None);
                }
                for view in built.views {
                    context.device.destroy_image_view(view, None);
                }
                for semaphore in built.render_finished {
                    context.device.destroy_semaphore(semaphore, None);
                }
            }
            return Err(error);
        }
        Ok(built)
    }

    /// Appends each created object to `built` immediately so the caller can destroy a partial set.
    fn create_image_attachments(
        &self,
        context: &VulkanContext,
        extent: vk::Extent2D,
        render_pass: vk::RenderPass,
        built: &mut SwapchainAttachments,
    ) -> Result<(), PlatformError> {
        let semaphore_create_information = vk::SemaphoreCreateInfo::default();
        for &image in &built.images {
            let view = context.create_image_view(
                image,
                vk::ImageViewType::TYPE_2D,
                self.format,
                vk::ImageAspectFlags::COLOR,
                0,
                1,
                0,
                1,
            )?;
            built.views.push(view);

            let attachments = [view];
            let framebuffer_create_information = vk::FramebufferCreateInfo::default()
                .render_pass(render_pass)
                .attachments(&attachments)
                .width(extent.width)
                .height(extent.height)
                .layers(1);
            let framebuffer = unsafe {
                context
                    .device
                    .create_framebuffer(&framebuffer_create_information, None)
            }
            .map_err(|error| {
                PlatformError::SurfaceLost(format!(
                    "vkCreateFramebuffer (swapchain) failed: {error}"
                ))
            })?;
            built.framebuffers.push(framebuffer);

            let semaphore = unsafe {
                context
                    .device
                    .create_semaphore(&semaphore_create_information, None)
            }
            .map_err(|error| {
                PlatformError::SurfaceLost(format!("vkCreateSemaphore failed: {error}"))
            })?;
            built.render_finished.push(semaphore);
        }
        Ok(())
    }

    /// Acquires the next presentable swapchain image index. Returns `Ok(None)` when the swapchain
    /// was out of date and requires recreation by the caller.
    pub fn acquire_next_image(&mut self) -> Result<Option<(u32, bool)>, PlatformError> {
        if self.swapchain == vk::SwapchainKHR::null() || self.needs_recreate {
            return Ok(None);
        }
        match unsafe {
            self.swapchain_loader.acquire_next_image(
                self.swapchain,
                u64::MAX,
                self.image_available_semaphore,
                vk::Fence::null(),
            )
        } {
            Ok((index, suboptimal)) => {
                self.image_held = true;
                Ok(Some((index, suboptimal)))
            }
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                self.needs_recreate = true;
                Ok(None)
            }
            Err(error) => Err(PlatformError::SurfaceLost(format!(
                "vkAcquireNextImageKHR failed: {error}"
            ))),
        }
    }

    /// Presents `image_index`, optionally attaching `VK_KHR_incremental_present` damage regions.
    pub fn present(
        &mut self,
        context: &VulkanContext,
        image_index: u32,
        partial_rectangles: Option<&[PxRect]>,
    ) -> Result<bool, PlatformError> {
        let wait_semaphores = [self.render_finished_semaphores[image_index as usize]];
        let swapchains = [self.swapchain];
        let indices = [image_index];

        let mut vulkan_rectangles = [vk::RectLayerKHR::default(); MAX_DAMAGE_RECTS];
        let mut vulkan_rectangle_count = 0usize;
        let present_region;
        let mut present_regions_extension;

        let mut present_information = vk::PresentInfoKHR::default()
            .wait_semaphores(&wait_semaphores)
            .swapchains(&swapchains)
            .image_indices(&indices);

        if context.supports_incremental_present
            && let Some(rectangles) = partial_rectangles
            && !rectangles.is_empty()
        {
            let non_empty_count = rectangles
                .iter()
                .filter(|rectangle| !rectangle.is_empty())
                .count();
            if non_empty_count > 0 && non_empty_count <= MAX_DAMAGE_RECTS {
                for rectangle in rectangles {
                    if !rectangle.is_empty() {
                        vulkan_rectangles[vulkan_rectangle_count] = vk::RectLayerKHR {
                            offset: vk::Offset2D {
                                x: rectangle.x,
                                y: rectangle.y,
                            },
                            extent: vk::Extent2D {
                                width: rectangle.width as u32,
                                height: rectangle.height as u32,
                            },
                            layer: 0,
                        };
                        vulkan_rectangle_count += 1;
                    }
                }
                present_region = vk::PresentRegionKHR::default()
                    .rectangles(&vulkan_rectangles[..vulkan_rectangle_count]);
                present_regions_extension =
                    vk::PresentRegionsKHR::default().regions(std::slice::from_ref(&present_region));
                present_information = present_information.push_next(&mut present_regions_extension);
            }
        }

        match unsafe {
            self.swapchain_loader
                .queue_present(context.graphics_queue, &present_information)
        } {
            Ok(suboptimal) => {
                self.image_held = false;
                let recreate =
                    should_recreate_for_suboptimal(suboptimal, self.allow_suboptimal_present);
                if recreate {
                    self.needs_recreate = true;
                }
                Ok(recreate)
            }
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                // The presentation still waits for its semaphore and releases the image.
                self.image_held = false;
                self.needs_recreate = true;
                Ok(true)
            }
            Err(error) => Err(PlatformError::SurfaceLost(format!(
                "vkQueuePresentKHR failed: {error}"
            ))),
        }
    }

    unsafe fn destroy_swapchain_resources(&mut self, device: &ash::Device) {
        unsafe {
            for framebuffer in self.framebuffers.drain(..) {
                device.destroy_framebuffer(framebuffer, None);
            }
            for view in self.views.drain(..) {
                device.destroy_image_view(view, None);
            }
            for semaphore in self.render_finished_semaphores.drain(..) {
                device.destroy_semaphore(semaphore, None);
            }
            self.images.clear();
            self.image_frame_id.clear();
        }
    }

    pub unsafe fn destroy(&mut self, device: &ash::Device) {
        unsafe {
            self.destroy_swapchain_resources(device);
            if self.swapchain != vk::SwapchainKHR::null() {
                self.swapchain_loader
                    .destroy_swapchain(self.swapchain, None);
                self.swapchain = vk::SwapchainKHR::null();
            }
            if self.image_available_semaphore != vk::Semaphore::null() {
                device.destroy_semaphore(self.image_available_semaphore, None);
                self.image_available_semaphore = vk::Semaphore::null();
            }
            if self.surface != vk::SurfaceKHR::null() {
                self.surface_loader.destroy_surface(self.surface, None);
                self.surface = vk::SurfaceKHR::null();
            }
        }
    }
}

fn transform_swaps_axes(transform: vk::SurfaceTransformFlagsKHR) -> bool {
    matches!(
        transform,
        vk::SurfaceTransformFlagsKHR::ROTATE_90
            | vk::SurfaceTransformFlagsKHR::ROTATE_270
            | vk::SurfaceTransformFlagsKHR::HORIZONTAL_MIRROR_ROTATE_90
            | vk::SurfaceTransformFlagsKHR::HORIZONTAL_MIRROR_ROTATE_270
    )
}

pub(crate) fn choose_extent(
    capabilities: &vk::SurfaceCapabilitiesKHR,
    pre_transform: vk::SurfaceTransformFlagsKHR,
    size: SurfaceSize,
    prefer_requested_size: bool,
) -> vk::Extent2D {
    let min_width = capabilities.min_image_extent.width.max(1);
    let max_width = capabilities.max_image_extent.width.max(min_width);
    let min_height = capabilities.min_image_extent.height.max(1);
    let max_height = capabilities.max_image_extent.height.max(min_height);

    if prefer_requested_size && size.width > 0 && size.height > 0 {
        return vk::Extent2D {
            width: size.width.clamp(min_width, max_width),
            height: size.height.clamp(min_height, max_height),
        };
    }

    if capabilities.current_extent.width != u32::MAX && capabilities.current_extent.width > 0 {
        let current = capabilities.current_extent;
        if transform_swaps_axes(capabilities.current_transform)
            != transform_swaps_axes(pre_transform)
        {
            vk::Extent2D {
                width: current.height.clamp(min_width, max_width),
                height: current.width.clamp(min_height, max_height),
            }
        } else {
            current
        }
    } else {
        vk::Extent2D {
            width: size.width.clamp(min_width, max_width),
            height: size.height.clamp(min_height, max_height),
        }
    }
}

fn choose_image_count(capabilities: &vk::SurfaceCapabilitiesKHR) -> u32 {
    let mut image_count = capabilities.min_image_count.max(2);
    if capabilities.max_image_count > 0 && image_count > capabilities.max_image_count {
        image_count = capabilities.max_image_count;
    }
    image_count
}

pub(crate) fn choose_pre_transform(
    capabilities: &vk::SurfaceCapabilitiesKHR,
    prefer_identity: bool,
) -> vk::SurfaceTransformFlagsKHR {
    if prefer_identity
        && capabilities
            .supported_transforms
            .contains(vk::SurfaceTransformFlagsKHR::IDENTITY)
    {
        vk::SurfaceTransformFlagsKHR::IDENTITY
    } else {
        capabilities.current_transform
    }
}

/// Returns `true` when `pre_transform` intentionally differs from `current_transform`, in which
/// case Android 10+ reports `VK_SUBOPTIMAL_KHR` on every acquire/present even though the swapchain
/// is healthy.
pub(crate) fn allows_suboptimal_present(
    pre_transform: vk::SurfaceTransformFlagsKHR,
    current_transform: vk::SurfaceTransformFlagsKHR,
) -> bool {
    pre_transform != current_transform
}

/// Decides whether a `VK_SUBOPTIMAL_KHR` result from `vkAcquireNextImageKHR` or `vkQueuePresentKHR`
/// should schedule a swapchain recreation.
pub(crate) fn should_recreate_for_suboptimal(
    suboptimal: bool,
    allow_suboptimal_present: bool,
) -> bool {
    suboptimal && !allow_suboptimal_present
}

fn choose_composite_alpha(capabilities: &vk::SurfaceCapabilitiesKHR) -> vk::CompositeAlphaFlagsKHR {
    if capabilities
        .supported_composite_alpha
        .contains(vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED)
    {
        vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED
    } else if capabilities
        .supported_composite_alpha
        .contains(vk::CompositeAlphaFlagsKHR::OPAQUE)
    {
        vk::CompositeAlphaFlagsKHR::OPAQUE
    } else {
        vk::CompositeAlphaFlagsKHR::INHERIT
    }
}

fn choose_image_usage(capabilities: &vk::SurfaceCapabilitiesKHR) -> vk::ImageUsageFlags {
    let mut usage = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_DST;
    if capabilities
        .supported_usage_flags
        .contains(vk::ImageUsageFlags::SAMPLED)
    {
        usage |= vk::ImageUsageFlags::SAMPLED;
    }
    if capabilities
        .supported_usage_flags
        .contains(vk::ImageUsageFlags::TRANSFER_SRC)
    {
        usage |= vk::ImageUsageFlags::TRANSFER_SRC;
    }
    usage
}

fn choose_surface_format(
    surface_loader: &ash::khr::surface::Instance,
    physical_device: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> Result<vk::Format, PlatformError> {
    let formats =
        unsafe { surface_loader.get_physical_device_surface_formats(physical_device, surface) }
            .map_err(|error| {
                PlatformError::InitializationFailed(format!(
                    "vkGetPhysicalDeviceSurfaceFormatsKHR failed: {error}"
                ))
            })?;

    // Prefer non-sRGB BGRA8_UNORM (gamma-space premultiplied blending), fallback to RGBA8_UNORM.
    for preferred in [vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM] {
        if formats.iter().any(|surface_format| {
            surface_format.format == preferred
                && surface_format.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
        }) {
            return Ok(preferred);
        }
    }
    formats
        .first()
        .map(|surface_format| surface_format.format)
        .ok_or_else(|| PlatformError::InitializationFailed(String::from("no surface formats")))
}

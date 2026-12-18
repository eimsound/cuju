//! Core Vulkan instance, physical/logical device, memory allocation, and buffer/image helpers.

use std::ffi::{CStr, CString, c_void};
use std::ptr;

use ash::vk;
use cuju_platform::PlatformError;

use crate::loader;
#[cfg(test)]
use crate::tests::fault::load_entry;

/// Native presentation surface target passed to [`VulkanContext::new`].
pub(crate) enum VulkanSurfaceTarget {
    Headless,
    Wayland {
        display: *mut c_void,
        surface: *mut c_void,
    },
    #[cfg(target_os = "android")]
    Android {
        native_window: *mut c_void,
    },
}

/// The `VK_KHR_surface` loader together with the surface it created.
pub(crate) type SurfaceBundle = (ash::khr::surface::Instance, vk::SurfaceKHR);

/// Wraps a Vulkan instance, selected physical device, logical device, and graphics queue.
pub(crate) struct VulkanContext {
    /// Kept alive for the full lifetime of `instance` and `device` so `libvulkan` stays loaded.
    _entry: ash::Entry,
    pub instance: ash::Instance,
    pub physical_device: vk::PhysicalDevice,
    pub device: ash::Device,
    pub graphics_queue_family: u32,
    pub graphics_queue: vk::Queue,
    pub memory_properties: vk::PhysicalDeviceMemoryProperties,
    pub max_texture_size: u32,
    pub min_uniform_alignment: u64,
    pub stencil_format: vk::Format,
    pub msaa_samples: vk::SampleCountFlags,
    pub supports_incremental_present: bool,
    pub supports_android_hardware_buffer_import: bool,
    pub supports_ycbcr_conversion: bool,
}

impl VulkanContext {
    /// Creates a Vulkan context for headless rendering or a native Wayland / Android surface.
    ///
    /// When targeting a window surface, enables `VK_KHR_surface`, the platform surface extension
    /// (`VK_KHR_wayland_surface` or `VK_KHR_android_surface`), `VK_KHR_swapchain`, and optionally
    /// `VK_KHR_incremental_present` (plus `VK_ANDROID_external_memory_android_hardware_buffer` and
    /// `samplerYcbcrConversion` on Android), returning the created `VkSurfaceKHR` alongside the
    /// context.
    pub fn new(
        target: VulkanSurfaceTarget,
    ) -> Result<(Self, Option<SurfaceBundle>), PlatformError> {
        let entry = unsafe { load_entry() }.map_err(|error| {
            PlatformError::InitializationFailed(format!("failed to load libvulkan: {error}"))
        })?;

        let has_surface = !matches!(target, VulkanSurfaceTarget::Headless);
        let instance = create_instance(&entry, &target)?;
        let surface_bundle = match target {
            VulkanSurfaceTarget::Headless => None,
            VulkanSurfaceTarget::Wayland { display, surface } => {
                Some(create_wayland_surface(&entry, &instance, display, surface)?)
            }
            #[cfg(target_os = "android")]
            VulkanSurfaceTarget::Android { native_window } => {
                Some(create_android_surface(&entry, &instance, native_window)?)
            }
        };

        let (physical_device, graphics_queue_family, device_extensions) =
            select_physical_device(&instance, &surface_bundle)?;
        let has_extension = |name: &CStr| {
            device_extensions
                .iter()
                .any(|extension| extension.as_c_str() == name)
        };
        let supports_incremental_present =
            has_surface && has_extension(ash::khr::incremental_present::NAME);

        let properties = unsafe { instance.get_physical_device_properties(physical_device) };
        let supports_ycbcr_conversion = if properties.api_version >= vk::API_VERSION_1_1 {
            let mut ycbcr_features = vk::PhysicalDeviceSamplerYcbcrConversionFeatures::default();
            let mut features2_query =
                vk::PhysicalDeviceFeatures2::default().push_next(&mut ycbcr_features);
            unsafe {
                instance.get_physical_device_features2(physical_device, &mut features2_query);
            }
            ycbcr_features.sampler_ycbcr_conversion == vk::TRUE
        } else {
            false
        };

        #[cfg(target_os = "android")]
        let supports_android_hardware_buffer_import =
            has_extension(ash::android::external_memory_android_hardware_buffer::NAME)
                && has_extension(ash::ext::queue_family_foreign::NAME)
                && supports_ycbcr_conversion;
        #[cfg(not(target_os = "android"))]
        let supports_android_hardware_buffer_import = false;

        let device = create_logical_device(
            &instance,
            physical_device,
            graphics_queue_family,
            supports_incremental_present,
            supports_ycbcr_conversion,
            supports_android_hardware_buffer_import,
            &surface_bundle,
        )?;

        let graphics_queue = unsafe { device.get_device_queue(graphics_queue_family, 0) };
        let memory_properties =
            unsafe { instance.get_physical_device_memory_properties(physical_device) };

        let max_texture_size = properties.limits.max_image_dimension2_d.max(256);
        let min_uniform_alignment = properties
            .limits
            .min_uniform_buffer_offset_alignment
            .max(256);
        let stencil_format = pick_stencil_format(&instance, physical_device);

        let msaa_samples = pick_msaa_samples(&properties.limits);

        let context = Self {
            _entry: entry,
            instance,
            physical_device,
            device,
            graphics_queue_family,
            graphics_queue,
            memory_properties,
            max_texture_size,
            min_uniform_alignment,
            stencil_format,
            msaa_samples,
            supports_incremental_present,
            supports_android_hardware_buffer_import,
            supports_ycbcr_conversion,
        };
        Ok((context, surface_bundle))
    }

    /// Finds a memory type index satisfying `type_filter` and `required` flags.
    pub fn find_memory_type(
        &self,
        type_filter: u32,
        required: vk::MemoryPropertyFlags,
    ) -> Result<u32, PlatformError> {
        for i in 0..self.memory_properties.memory_type_count {
            let bit = 1u32 << i;
            if (type_filter & bit) != 0
                && self.memory_properties.memory_types[i as usize]
                    .property_flags
                    .contains(required)
            {
                return Ok(i);
            }
        }
        Err(PlatformError::Backend(format!(
            "no Vulkan memory type matching filter=0x{type_filter:x} flags=0x{:x}",
            required.as_raw()
        )))
    }

    /// Creates a 2D image and binds device-local memory to it.
    #[allow(clippy::too_many_arguments)]
    pub fn create_image(
        &self,
        width: u32,
        height: u32,
        mipmap_levels: u32,
        array_layers: u32,
        samples: vk::SampleCountFlags,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
    ) -> Result<AllocatedImage, PlatformError> {
        let image_create_information = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(mipmap_levels)
            .array_layers(array_layers)
            .samples(samples)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);

        let image = unsafe { self.device.create_image(&image_create_information, None) }
            .map_err(|error| PlatformError::Backend(format!("vkCreateImage failed: {error}")))?;

        let mut allocated = AllocatedImage {
            image,
            memory: vk::DeviceMemory::null(),
            width,
            height,
            mipmap_levels,
            array_layers,
        };
        if let Err(error) = self.back_image_with_memory(&mut allocated) {
            unsafe { allocated.destroy(&self.device) };
            return Err(error);
        }
        Ok(allocated)
    }

    /// Allocates device-local memory (or any usable type) for `allocated` and binds it.
    fn back_image_with_memory(&self, allocated: &mut AllocatedImage) -> Result<(), PlatformError> {
        let memory_requirements =
            unsafe { self.device.get_image_memory_requirements(allocated.image) };
        let memory_type = self
            .find_memory_type(
                memory_requirements.memory_type_bits,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )
            .or_else(|_| {
                self.find_memory_type(
                    memory_requirements.memory_type_bits,
                    vk::MemoryPropertyFlags::empty(),
                )
            })?;

        let allocate_information = vk::MemoryAllocateInfo::default()
            .allocation_size(memory_requirements.size)
            .memory_type_index(memory_type);
        allocated.memory = unsafe { self.device.allocate_memory(&allocate_information, None) }
            .map_err(|error| {
                PlatformError::Backend(format!("vkAllocateMemory (image) failed: {error}"))
            })?;
        unsafe {
            self.device
                .bind_image_memory(allocated.image, allocated.memory, 0)
        }
        .map_err(|error| PlatformError::Backend(format!("vkBindImageMemory failed: {error}")))
    }

    /// Creates an image view over `image`.
    #[allow(clippy::too_many_arguments)]
    pub fn create_image_view(
        &self,
        image: vk::Image,
        view_type: vk::ImageViewType,
        format: vk::Format,
        aspect_mask: vk::ImageAspectFlags,
        base_mipmap_level: u32,
        level_count: u32,
        base_array_layer: u32,
        layer_count: u32,
    ) -> Result<vk::ImageView, PlatformError> {
        let create_information = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(view_type)
            .format(format)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask,
                base_mip_level: base_mipmap_level,
                level_count,
                base_array_layer,
                layer_count,
            });
        unsafe { self.device.create_image_view(&create_information, None) }
            .map_err(|error| PlatformError::Backend(format!("vkCreateImageView failed: {error}")))
    }

    /// Records a pipeline barrier transitioning an image subresource range between layouts.
    #[allow(clippy::too_many_arguments)]
    pub fn transition_image(
        &self,
        command_buffer: vk::CommandBuffer,
        image: vk::Image,
        aspect_mask: vk::ImageAspectFlags,
        base_mipmap_level: u32,
        level_count: u32,
        base_array_layer: u32,
        layer_count: u32,
        old_layout: vk::ImageLayout,
        new_layout: vk::ImageLayout,
    ) {
        let (source_access, source_stage) = layout_stage_access(old_layout, true);
        let (destination_access, destination_stage) = layout_stage_access(new_layout, false);
        self.transition_image_with_stages(
            command_buffer,
            image,
            aspect_mask,
            base_mipmap_level,
            level_count,
            base_array_layer,
            layer_count,
            old_layout,
            new_layout,
            source_stage,
            source_access,
            destination_stage,
            destination_access,
        );
    }

    /// Records a pipeline barrier transitioning an image subresource range with explicit stage and access masks.
    #[allow(clippy::too_many_arguments)]
    pub fn transition_image_with_stages(
        &self,
        command_buffer: vk::CommandBuffer,
        image: vk::Image,
        aspect_mask: vk::ImageAspectFlags,
        base_mipmap_level: u32,
        level_count: u32,
        base_array_layer: u32,
        layer_count: u32,
        old_layout: vk::ImageLayout,
        new_layout: vk::ImageLayout,
        source_stage: vk::PipelineStageFlags,
        source_access: vk::AccessFlags,
        destination_stage: vk::PipelineStageFlags,
        destination_access: vk::AccessFlags,
    ) {
        let barrier = vk::ImageMemoryBarrier::default()
            .src_access_mask(source_access)
            .dst_access_mask(destination_access)
            .old_layout(old_layout)
            .new_layout(new_layout)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask,
                base_mip_level: base_mipmap_level,
                level_count,
                base_array_layer,
                layer_count,
            });

        unsafe {
            self.device.cmd_pipeline_barrier(
                command_buffer,
                source_stage,
                destination_stage,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
        }
    }

    /// Destroys the logical device and instance (caller must have already waited idle and freed children).
    pub unsafe fn destroy(&self) {
        unsafe {
            loader::destroy_device(&self.device);
            loader::destroy_instance(&self.instance);
        }
    }
}

#[cfg(not(test))]
unsafe fn load_entry() -> Result<ash::Entry, ash::LoadingError> {
    unsafe { ash::Entry::load() }
}

fn create_instance(
    entry: &ash::Entry,
    target: &VulkanSurfaceTarget,
) -> Result<ash::Instance, PlatformError> {
    let mut instance_extensions: Vec<*const libc::c_char> = Vec::new();
    match target {
        VulkanSurfaceTarget::Headless => {}
        VulkanSurfaceTarget::Wayland { .. } => {
            instance_extensions.push(ash::khr::surface::NAME.as_ptr());
            instance_extensions.push(ash::khr::wayland_surface::NAME.as_ptr());
        }
        #[cfg(target_os = "android")]
        VulkanSurfaceTarget::Android { .. } => {
            instance_extensions.push(ash::khr::surface::NAME.as_ptr());
            instance_extensions.push(ash::khr::android_surface::NAME.as_ptr());
        }
    }

    let application_name = CString::new("Cuju").expect("static string");
    let engine_name = CString::new("cuju-vulkan").expect("static string");
    let application_information = vk::ApplicationInfo::default()
        .application_name(&application_name)
        .application_version(vk::make_api_version(0, 0, 1, 0))
        .engine_name(&engine_name)
        .engine_version(vk::make_api_version(0, 0, 1, 0))
        .api_version(vk::API_VERSION_1_1);

    let instance_create = vk::InstanceCreateInfo::default()
        .application_info(&application_information)
        .enabled_extension_names(&instance_extensions);

    unsafe { loader::create_instance(entry, &instance_create) }.map_err(|error| {
        PlatformError::InitializationFailed(format!("vkCreateInstance failed: {error}"))
    })
}

/// Creates the Wayland `VkSurfaceKHR`; destroys `instance` on failure.
fn create_wayland_surface(
    entry: &ash::Entry,
    instance: &ash::Instance,
    display: *mut c_void,
    surface: *mut c_void,
) -> Result<SurfaceBundle, PlatformError> {
    if display.is_null() || surface.is_null() {
        unsafe { loader::destroy_instance(instance) };
        return Err(PlatformError::InvalidArgument(String::from(
            "Wayland display and surface pointers must be non-null",
        )));
    }
    let surface_loader = ash::khr::surface::Instance::new(entry, instance);
    let wayland_loader = ash::khr::wayland_surface::Instance::new(entry, instance);
    let create_information = vk::WaylandSurfaceCreateInfoKHR::default()
        .display(display)
        .surface(surface);
    let vulkan_surface =
        unsafe { wayland_loader.create_wayland_surface(&create_information, None) }.map_err(
            |error| {
                unsafe { loader::destroy_instance(instance) };
                PlatformError::InitializationFailed(format!(
                    "vkCreateWaylandSurfaceKHR failed: {error}"
                ))
            },
        )?;
    Ok((surface_loader, vulkan_surface))
}

/// Creates the Android `VkSurfaceKHR` via `VK_KHR_android_surface`; destroys `instance` on failure.
#[cfg(target_os = "android")]
fn create_android_surface(
    entry: &ash::Entry,
    instance: &ash::Instance,
    native_window: *mut c_void,
) -> Result<SurfaceBundle, PlatformError> {
    if native_window.is_null() {
        unsafe { loader::destroy_instance(instance) };
        return Err(PlatformError::InvalidArgument(String::from(
            "Android ANativeWindow pointer must be non-null",
        )));
    }
    let surface_loader = ash::khr::surface::Instance::new(entry, instance);
    let android_loader = ash::khr::android_surface::Instance::new(entry, instance);
    let create_information = vk::AndroidSurfaceCreateInfoKHR::default().window(native_window);
    let vulkan_surface =
        unsafe { android_loader.create_android_surface(&create_information, None) }.map_err(
            |error| {
                unsafe { loader::destroy_instance(instance) };
                let message = format!("vkCreateAndroidSurfaceKHR failed: {error}");
                if matches!(
                    error,
                    vk::Result::ERROR_NATIVE_WINDOW_IN_USE_KHR | vk::Result::ERROR_SURFACE_LOST_KHR
                ) {
                    PlatformError::SurfaceLost(message)
                } else {
                    PlatformError::InitializationFailed(message)
                }
            },
        )?;
    Ok((surface_loader, vulkan_surface))
}

/// Picks a physical device, its graphics queue family, and its extensions; destroys the surface and
/// `instance` on failure.
fn select_physical_device(
    instance: &ash::Instance,
    surface_bundle: &Option<SurfaceBundle>,
) -> Result<(vk::PhysicalDevice, u32, Vec<CString>), PlatformError> {
    let physical_devices =
        unsafe { loader::enumerate_physical_devices(instance) }.map_err(|error| {
            destroy_surface_and_instance(instance, surface_bundle);
            PlatformError::InitializationFailed(format!(
                "vkEnumeratePhysicalDevices failed: {error}"
            ))
        })?;

    if physical_devices.is_empty() {
        destroy_surface_and_instance(instance, surface_bundle);
        return Err(PlatformError::InitializationFailed(String::from(
            "no Vulkan physical devices available",
        )));
    }

    pick_physical_device(instance, &physical_devices, surface_bundle.as_ref()).ok_or_else(|| {
        destroy_surface_and_instance(instance, surface_bundle);
        PlatformError::InitializationFailed(String::from(
            "no suitable Vulkan device with graphics (and surface present) queue found",
        ))
    })
}

/// Creates the logical device (with a swapchain when a surface exists); destroys the surface and
/// `instance` on failure.
fn create_logical_device(
    instance: &ash::Instance,
    physical_device: vk::PhysicalDevice,
    graphics_queue_family: u32,
    supports_incremental_present: bool,
    supports_ycbcr_conversion: bool,
    supports_android_hardware_buffer_import: bool,
    surface_bundle: &Option<SurfaceBundle>,
) -> Result<ash::Device, PlatformError> {
    let mut enabled_device_extensions: Vec<*const libc::c_char> = Vec::new();
    if surface_bundle.is_some() {
        enabled_device_extensions.push(ash::khr::swapchain::NAME.as_ptr());
    }
    if supports_incremental_present {
        enabled_device_extensions.push(ash::khr::incremental_present::NAME.as_ptr());
    }
    #[cfg(target_os = "android")]
    if supports_android_hardware_buffer_import {
        enabled_device_extensions
            .push(ash::android::external_memory_android_hardware_buffer::NAME.as_ptr());
        enabled_device_extensions.push(ash::ext::queue_family_foreign::NAME.as_ptr());
    }
    #[cfg(not(target_os = "android"))]
    let _ = supports_android_hardware_buffer_import;

    let queue_priority = [1.0f32];
    let queue_create_informations = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(graphics_queue_family)
        .queue_priorities(&queue_priority)];

    let features = vk::PhysicalDeviceFeatures::default();
    let mut ycbcr_enable = vk::PhysicalDeviceSamplerYcbcrConversionFeatures::default()
        .sampler_ycbcr_conversion(supports_ycbcr_conversion);
    let mut device_create = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_create_informations)
        .enabled_extension_names(&enabled_device_extensions)
        .enabled_features(&features);
    if supports_ycbcr_conversion {
        device_create = device_create.push_next(&mut ycbcr_enable);
    }

    unsafe { loader::create_device(instance, physical_device, &device_create) }.map_err(|error| {
        destroy_surface_and_instance(instance, surface_bundle);
        PlatformError::InitializationFailed(format!("vkCreateDevice failed: {error}"))
    })
}

fn pick_msaa_samples(limits: &vk::PhysicalDeviceLimits) -> vk::SampleCountFlags {
    let sample_mask =
        limits.framebuffer_color_sample_counts & limits.framebuffer_stencil_sample_counts;
    if sample_mask.contains(vk::SampleCountFlags::TYPE_4) {
        vk::SampleCountFlags::TYPE_4
    } else {
        vk::SampleCountFlags::TYPE_1
    }
}

fn destroy_surface_and_instance(instance: &ash::Instance, surface_bundle: &Option<SurfaceBundle>) {
    unsafe {
        if let Some((surface_loader, surface)) = surface_bundle {
            surface_loader.destroy_surface(*surface, None);
        }
        loader::destroy_instance(instance);
    }
}

fn pick_physical_device(
    instance: &ash::Instance,
    devices: &[vk::PhysicalDevice],
    surface_bundle: Option<&SurfaceBundle>,
) -> Option<(vk::PhysicalDevice, u32, Vec<CString>)> {
    let mut best: Option<(i32, vk::PhysicalDevice, u32, Vec<CString>)> = None;

    for &physical_device in devices {
        let properties = unsafe { instance.get_physical_device_properties(physical_device) };
        let families =
            unsafe { instance.get_physical_device_queue_family_properties(physical_device) };
        let Ok(raw_extensions) =
            (unsafe { instance.enumerate_device_extension_properties(physical_device) })
        else {
            continue;
        };
        let extensions: Vec<CString> = raw_extensions
            .iter()
            .filter_map(|extension| {
                let extension_name = unsafe { CStr::from_ptr(extension.extension_name.as_ptr()) };
                CString::new(extension_name.to_bytes()).ok()
            })
            .collect();

        if surface_bundle.is_some()
            && !extensions
                .iter()
                .any(|extension| extension.as_c_str() == ash::khr::swapchain::NAME)
        {
            continue;
        }

        let mut chosen_family = None;
        for (index, queue_family) in families.iter().enumerate() {
            if !queue_family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                || queue_family.queue_count == 0
            {
                continue;
            }
            if let Some((surface_loader, surface)) = surface_bundle {
                let supported = unsafe {
                    surface_loader.get_physical_device_surface_support(
                        physical_device,
                        index as u32,
                        *surface,
                    )
                }
                .unwrap_or(false);
                if !supported {
                    continue;
                }
            }
            chosen_family = Some(index as u32);
            break;
        }

        let Some(family) = chosen_family else {
            continue;
        };

        let score = match properties.device_type {
            vk::PhysicalDeviceType::DISCRETE_GPU => 1000,
            vk::PhysicalDeviceType::INTEGRATED_GPU => 500,
            vk::PhysicalDeviceType::VIRTUAL_GPU => 250,
            vk::PhysicalDeviceType::CPU => 100,
            _ => 10,
        };

        if best.as_ref().is_none_or(|candidate| score > candidate.0) {
            best = Some((score, physical_device, family, extensions));
        }
    }

    best.map(|(_, physical_device, family, extensions)| (physical_device, family, extensions))
}

fn pick_stencil_format(
    instance: &ash::Instance,
    physical_device: vk::PhysicalDevice,
) -> vk::Format {
    let candidates = [
        vk::Format::S8_UINT,
        vk::Format::D24_UNORM_S8_UINT,
        vk::Format::D32_SFLOAT_S8_UINT,
    ];
    for format in candidates {
        let properties =
            unsafe { instance.get_physical_device_format_properties(physical_device, format) };
        if properties
            .optimal_tiling_features
            .contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT)
        {
            return format;
        }
    }
    vk::Format::D24_UNORM_S8_UINT
}

pub(crate) fn stencil_aspect_for_format(format: vk::Format) -> vk::ImageAspectFlags {
    match format {
        vk::Format::S8_UINT => vk::ImageAspectFlags::STENCIL,
        _ => vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL,
    }
}

fn layout_stage_access(
    layout: vk::ImageLayout,
    is_source: bool,
) -> (vk::AccessFlags, vk::PipelineStageFlags) {
    match layout {
        vk::ImageLayout::UNDEFINED => (
            vk::AccessFlags::empty(),
            if is_source {
                vk::PipelineStageFlags::TOP_OF_PIPE
            } else {
                vk::PipelineStageFlags::BOTTOM_OF_PIPE
            },
        ),
        vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL => (
            vk::AccessFlags::COLOR_ATTACHMENT_READ | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
        ),
        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL => (
            vk::AccessFlags::SHADER_READ,
            vk::PipelineStageFlags::FRAGMENT_SHADER,
        ),
        vk::ImageLayout::TRANSFER_DST_OPTIMAL => (
            vk::AccessFlags::TRANSFER_WRITE,
            vk::PipelineStageFlags::TRANSFER,
        ),
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL => (
            vk::AccessFlags::TRANSFER_READ,
            vk::PipelineStageFlags::TRANSFER,
        ),
        vk::ImageLayout::PRESENT_SRC_KHR => (
            vk::AccessFlags::empty(),
            if is_source {
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT
            } else {
                vk::PipelineStageFlags::BOTTOM_OF_PIPE
            },
        ),
        _ => (
            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
            vk::PipelineStageFlags::ALL_COMMANDS,
        ),
    }
}

/// Owned `VkImage` + bound `VkDeviceMemory`; both null by default.
#[derive(Default)]
pub(crate) struct AllocatedImage {
    pub image: vk::Image,
    pub memory: vk::DeviceMemory,
    pub width: u32,
    pub height: u32,
    pub mipmap_levels: u32,
    pub array_layers: u32,
}

impl AllocatedImage {
    pub unsafe fn destroy(&mut self, device: &ash::Device) {
        unsafe {
            if self.image != vk::Image::null() {
                device.destroy_image(self.image, None);
                self.image = vk::Image::null();
            }
            if self.memory != vk::DeviceMemory::null() {
                device.free_memory(self.memory, None);
                self.memory = vk::DeviceMemory::null();
            }
        }
    }
}

/// Persistently mapped host-visible, host-coherent Vulkan buffer that grows by doubling.
pub(crate) struct GrowableBuffer {
    pub buffer: vk::Buffer,
    pub memory: vk::DeviceMemory,
    pub capacity: u64,
    pub mapped: *mut u8,
    usage: vk::BufferUsageFlags,
}

impl GrowableBuffer {
    /// Buffer without a `VkBuffer`; `destroy` does nothing until it is allocated.
    pub const fn unallocated(usage: vk::BufferUsageFlags) -> Self {
        Self {
            buffer: vk::Buffer::null(),
            memory: vk::DeviceMemory::null(),
            capacity: 0,
            mapped: ptr::null_mut(),
            usage,
        }
    }

    /// Ensures the buffer can hold at least `needed_bytes`, growing by powers of two if required.
    /// Returns `true` if the underlying `VkBuffer` handle was recreated.
    pub fn ensure_capacity(
        &mut self,
        context: &VulkanContext,
        needed_bytes: u64,
    ) -> Result<bool, PlatformError> {
        let target = needed_bytes.max(256);
        if self.capacity >= target && self.buffer != vk::Buffer::null() {
            return Ok(false);
        }

        let mut new_capacity = self.capacity.max(256);
        while new_capacity < target {
            new_capacity = new_capacity.saturating_mul(2);
        }

        let mut grown = Self::unallocated(self.usage);
        if let Err(error) = grown.allocate(context, new_capacity) {
            unsafe { grown.destroy(&context.device) };
            return Err(error);
        }

        // Destroy old buffer after the new one succeeded.
        unsafe { self.destroy(&context.device) };
        *self = grown;
        Ok(true)
    }

    /// Creates, backs, and maps the buffer, storing each object as soon as it exists.
    fn allocate(&mut self, context: &VulkanContext, capacity: u64) -> Result<(), PlatformError> {
        let buffer_create_information = vk::BufferCreateInfo::default()
            .size(capacity)
            .usage(self.usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        self.buffer = unsafe {
            context
                .device
                .create_buffer(&buffer_create_information, None)
        }
        .map_err(|error| PlatformError::Backend(format!("vkCreateBuffer failed: {error}")))?;

        let memory_requirements =
            unsafe { context.device.get_buffer_memory_requirements(self.buffer) };
        let memory_type = context.find_memory_type(
            memory_requirements.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        let allocate_information = vk::MemoryAllocateInfo::default()
            .allocation_size(memory_requirements.size)
            .memory_type_index(memory_type);
        self.memory = unsafe { context.device.allocate_memory(&allocate_information, None) }
            .map_err(|error| {
                PlatformError::Backend(format!("vkAllocateMemory (buffer) failed: {error}"))
            })?;
        unsafe {
            context
                .device
                .bind_buffer_memory(self.buffer, self.memory, 0)
        }
        .map_err(|error| PlatformError::Backend(format!("vkBindBufferMemory failed: {error}")))?;
        self.mapped = unsafe {
            context
                .device
                .map_memory(self.memory, 0, capacity, vk::MemoryMapFlags::empty())
        }
        .map_err(|error| PlatformError::Backend(format!("vkMapMemory failed: {error}")))?
        .cast();
        self.capacity = capacity;
        Ok(())
    }

    /// Writes `data` at byte offset `offset` (caller must have ensured capacity).
    pub fn write_at(&self, offset: u64, data: &[u8]) {
        assert!(
            offset
                .checked_add(data.len() as u64)
                .is_some_and(|end| end <= self.capacity),
            "GrowableBuffer::write_at out of bounds: offset={offset}, len={}, capacity={}",
            data.len(),
            self.capacity
        );
        if data.is_empty() {
            return;
        }
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), self.mapped.add(offset as usize), data.len());
        }
    }

    /// Returns a mutable slice view into the mapped buffer (`offset..offset+length`).
    pub fn write_slice_mut(&mut self, offset: u64, length: usize) -> &mut [u8] {
        assert!(
            offset
                .checked_add(length as u64)
                .is_some_and(|end| end <= self.capacity),
            "GrowableBuffer::write_slice_mut out of bounds: offset={offset}, length={length}, capacity={}",
            self.capacity
        );
        if length == 0 {
            return &mut [];
        }
        unsafe { std::slice::from_raw_parts_mut(self.mapped.add(offset as usize), length) }
    }

    /// Returns a slice view into the mapped buffer (`offset..offset+length`).
    pub fn read_slice(&self, offset: u64, length: usize) -> &[u8] {
        assert!(
            offset
                .checked_add(length as u64)
                .is_some_and(|end| end <= self.capacity),
            "GrowableBuffer::read_slice out of bounds: offset={offset}, length={length}, capacity={}",
            self.capacity
        );
        if length == 0 {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.mapped.add(offset as usize), length) }
    }

    pub unsafe fn destroy(&mut self, device: &ash::Device) {
        unsafe {
            if !self.mapped.is_null() && self.memory != vk::DeviceMemory::null() {
                device.unmap_memory(self.memory);
                self.mapped = ptr::null_mut();
            }
            if self.buffer != vk::Buffer::null() {
                device.destroy_buffer(self.buffer, None);
                self.buffer = vk::Buffer::null();
            }
            if self.memory != vk::DeviceMemory::null() {
                device.free_memory(self.memory, None);
                self.memory = vk::DeviceMemory::null();
            }
            self.capacity = 0;
        }
    }
}

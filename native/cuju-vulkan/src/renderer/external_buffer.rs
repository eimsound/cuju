//! Android `AHardwareBuffer` (`VK_ANDROID_external_memory_android_hardware_buffer`) and
//! `VkSamplerYcbcrConversion` interop types, pure helpers, and Vulkan import/destroy methods.

#[cfg(target_os = "android")]
use std::ffi::c_void;

use ash::vk;
use cuju_platform::PlatformError;

use super::VulkanRenderer;

/// Y'CbCr color model mapped to `VkSamplerYcbcrModelConversion`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum YcbcrColorModel {
    #[default]
    RgbIdentity = 0,
    YcbcrIdentity = 1,
    Ycbcr709 = 2,
    Ycbcr601 = 3,
    Ycbcr2020 = 4,
}

impl YcbcrColorModel {
    /// Converts to the Vulkan `VkSamplerYcbcrModelConversion` enum value.
    pub const fn to_vk(self) -> vk::SamplerYcbcrModelConversion {
        match self {
            Self::RgbIdentity => vk::SamplerYcbcrModelConversion::RGB_IDENTITY,
            Self::YcbcrIdentity => vk::SamplerYcbcrModelConversion::YCBCR_IDENTITY,
            Self::Ycbcr709 => vk::SamplerYcbcrModelConversion::YCBCR_709,
            Self::Ycbcr601 => vk::SamplerYcbcrModelConversion::YCBCR_601,
            Self::Ycbcr2020 => vk::SamplerYcbcrModelConversion::YCBCR_2020,
        }
    }
}

/// Y'CbCr value range mapped to `VkSamplerYcbcrRange`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum YcbcrRange {
    Full = 0,
    #[default]
    Narrow = 1,
}

impl YcbcrRange {
    /// Converts to the Vulkan `VkSamplerYcbcrRange` enum value.
    pub const fn to_vk(self) -> vk::SamplerYcbcrRange {
        match self {
            Self::Full => vk::SamplerYcbcrRange::ITU_FULL,
            Self::Narrow => vk::SamplerYcbcrRange::ITU_NARROW,
        }
    }
}

/// Chroma sample location mapped to `VkChromaLocation`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ChromaLocation {
    #[default]
    CositedEven = 0,
    Midpoint = 1,
}

impl ChromaLocation {
    /// Converts to the Vulkan `VkChromaLocation` enum value.
    pub const fn to_vk(self) -> vk::ChromaLocation {
        match self {
            Self::CositedEven => vk::ChromaLocation::COSITED_EVEN,
            Self::Midpoint => vk::ChromaLocation::MIDPOINT,
        }
    }
}

/// Description for importing an external Android `AHardwareBuffer` with optional
/// `VkSamplerYcbcrConversion` into Vulkan.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExternalHardwareBufferDescription {
    pub width: u32,
    pub height: u32,
    /// Known Vulkan format (`vk::Format::UNDEFINED` when `external_format != 0`).
    pub vk_format: vk::Format,
    /// Opaque driver external format identifier from `VkAndroidHardwareBufferFormatPropertiesANDROID`.
    pub external_format: u64,
    pub ycbcr_model: YcbcrColorModel,
    pub ycbcr_range: YcbcrRange,
    pub x_chroma_offset: ChromaLocation,
    pub y_chroma_offset: ChromaLocation,
    pub linear_chroma_filter: bool,
}

impl std::fmt::Debug for ExternalHardwareBufferDescription {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ExternalHardwareBufferDescription")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("vk_format_raw", &self.vk_format.as_raw())
            .field("external_format", &self.external_format)
            .field("ycbcr_model", &self.ycbcr_model)
            .field("ycbcr_range", &self.ycbcr_range)
            .field("x_chroma_offset", &self.x_chroma_offset)
            .field("y_chroma_offset", &self.y_chroma_offset)
            .field("linear_chroma_filter", &self.linear_chroma_filter)
            .finish()
    }
}

impl Default for ExternalHardwareBufferDescription {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            vk_format: vk::Format::UNDEFINED,
            external_format: 0,
            ycbcr_model: YcbcrColorModel::Ycbcr709,
            ycbcr_range: YcbcrRange::Narrow,
            x_chroma_offset: ChromaLocation::Midpoint,
            y_chroma_offset: ChromaLocation::Midpoint,
            linear_chroma_filter: true,
        }
    }
}

/// Imported Vulkan image, memory, sampler, view, and optional `VkSamplerYcbcrConversion`
/// backed by an external Android `AHardwareBuffer` (zero-CPU-copy video/camera interop
/// foundation handle).
///
/// # Lifecycle
/// This handle is an import foundation primitive only; descriptor binding and renderer lifecycle
/// tracking are deferred to the Android video/camera rendering pass. Callers own this handle and
/// **must** invoke [`VulkanRenderer::destroy_external_hardware_buffer`] before dropping the owning
/// [`VulkanRenderer`] (and after the GPU has finished referencing it).
pub struct ExternalHardwareBuffer {
    pub image: vk::Image,
    pub memory: vk::DeviceMemory,
    pub ycbcr_conversion: vk::SamplerYcbcrConversion,
    pub sampler: vk::Sampler,
    pub view: vk::ImageView,
    pub description: ExternalHardwareBufferDescription,
}

impl std::fmt::Debug for ExternalHardwareBuffer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ExternalHardwareBuffer")
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

/// Resolves the canonical `(vk_format, external_format)` pair from driver-reported
/// `VkAndroidHardwareBufferFormatPropertiesANDROID` fields.
pub fn resolve_external_hardware_buffer_format(
    reported_format: vk::Format,
    reported_external_format: u64,
) -> (vk::Format, u64) {
    if reported_format != vk::Format::UNDEFINED {
        (reported_format, 0)
    } else {
        (vk::Format::UNDEFINED, reported_external_format)
    }
}

/// Returns `true` when sampling an imported external buffer requires `VkSamplerYcbcrConversion`.
pub fn external_buffer_requires_ycbcr(vulkan_format: vk::Format, external_format: u64) -> bool {
    external_format != 0
        || !matches!(
            vulkan_format,
            vk::Format::R8G8B8A8_UNORM
                | vk::Format::R8G8B8A8_SRGB
                | vk::Format::B8G8R8A8_UNORM
                | vk::Format::R8G8B8_UNORM
                | vk::Format::R5G6B5_UNORM_PACK16
                | vk::Format::R16G16B16A16_SFLOAT
                | vk::Format::A2B10G10R10_UNORM_PACK32
        )
}

/// Validates that an imported external hardware buffer has positive non-zero dimensions.
pub fn validate_external_hardware_buffer_dimensions(
    width: u32,
    height: u32,
) -> Result<(), PlatformError> {
    if width == 0 || height == 0 {
        return Err(PlatformError::InvalidArgument(format!(
            "invalid AHardwareBuffer dimensions {width}x{height}"
        )));
    }
    Ok(())
}

/// Chooses the YCbCr chroma reconstruction filter supported by `format_features`.
pub fn choose_ycbcr_chroma_filter(
    linear_chroma_filter: bool,
    format_features: vk::FormatFeatureFlags,
) -> vk::Filter {
    if linear_chroma_filter
        && format_features
            .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_YCBCR_CONVERSION_LINEAR_FILTER)
    {
        vk::Filter::LINEAR
    } else {
        vk::Filter::NEAREST
    }
}

/// Chooses the sampler min/mag filter compliant with Vulkan YCbCr reconstruction constraints.
pub fn choose_ycbcr_sampler_filter(
    has_ycbcr_conversion: bool,
    chroma_filter: vk::Filter,
    format_features: vk::FormatFeatureFlags,
) -> vk::Filter {
    if has_ycbcr_conversion
        && !format_features.contains(
            vk::FormatFeatureFlags::SAMPLED_IMAGE_YCBCR_CONVERSION_SEPARATE_RECONSTRUCTION_FILTER,
        )
    {
        chroma_filter
    } else {
        vk::Filter::LINEAR
    }
}

impl VulkanRenderer {
    /// Returns `true` when the active Vulkan device enabled
    /// `VK_ANDROID_external_memory_android_hardware_buffer` and `samplerYcbcrConversion`.
    pub fn supports_android_hardware_buffers(&self) -> bool {
        self.context.supports_android_hardware_buffer_import
            && self.context.supports_ycbcr_conversion
    }

    /// Returns `true` when the active Vulkan device enabled `samplerYcbcrConversion`.
    pub fn supports_ycbcr_conversion(&self) -> bool {
        self.context.supports_ycbcr_conversion
    }

    /// Imports an Android `AHardwareBuffer*` into a sampled Vulkan image with an immutable
    /// `VkSamplerYcbcrConversion` when required by external or YCbCr formats.
    ///
    /// # Safety
    /// `hardware_buffer` must be a valid non-null `AHardwareBuffer*` with
    /// `AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE` that remains alive until the returned
    /// [`ExternalHardwareBuffer`] is destroyed via [`Self::destroy_external_hardware_buffer`].
    #[cfg(target_os = "android")]
    pub unsafe fn import_android_hardware_buffer(
        &self,
        hardware_buffer: *mut c_void,
        mut description: ExternalHardwareBufferDescription,
    ) -> Result<ExternalHardwareBuffer, PlatformError> {
        if hardware_buffer.is_null() {
            return Err(PlatformError::InvalidArgument(String::from(
                "AHardwareBuffer pointer must be non-null",
            )));
        }
        if !self.supports_android_hardware_buffers() {
            return Err(PlatformError::Unsupported(String::from(
                "VK_ANDROID_external_memory_android_hardware_buffer or samplerYcbcrConversion unsupported",
            )));
        }
        validate_external_hardware_buffer_dimensions(description.width, description.height)?;

        let hardware_buffer_loader = crate::loader::load_android_hardware_buffer_functions(
            &self.context.instance,
            &self.context.device,
        );
        let mut format_properties = vk::AndroidHardwareBufferFormatPropertiesANDROID::default();
        let (allocation_size, memory_type_bits) = {
            let mut buffer_properties = vk::AndroidHardwareBufferPropertiesANDROID::default()
                .push_next(&mut format_properties);
            unsafe {
                hardware_buffer_loader.get_android_hardware_buffer_properties(
                    hardware_buffer.cast::<vk::AHardwareBuffer>(),
                    &mut buffer_properties,
                )
            }
            .map_err(|error| {
                PlatformError::Backend(format!(
                    "vkGetAndroidHardwareBufferPropertiesANDROID failed: {error}"
                ))
            })?;
            (
                buffer_properties.allocation_size,
                buffer_properties.memory_type_bits,
            )
        };

        let (resolved_format, resolved_external_format) = resolve_external_hardware_buffer_format(
            format_properties.format,
            format_properties.external_format,
        );
        description.vk_format = resolved_format;
        description.external_format = resolved_external_format;

        let mut imported = ExternalHardwareBuffer {
            image: vk::Image::null(),
            memory: vk::DeviceMemory::null(),
            ycbcr_conversion: vk::SamplerYcbcrConversion::null(),
            sampler: vk::Sampler::null(),
            view: vk::ImageView::null(),
            description,
        };

        let build_result = self.populate_android_hardware_buffer(
            hardware_buffer,
            &format_properties,
            allocation_size,
            memory_type_bits,
            &mut imported,
        );
        if let Err(error) = build_result {
            unsafe { self.destroy_external_hardware_buffer(&mut imported) };
            return Err(error);
        }
        Ok(imported)
    }

    #[cfg(target_os = "android")]
    fn populate_android_hardware_buffer(
        &self,
        hardware_buffer: *mut c_void,
        format_properties: &vk::AndroidHardwareBufferFormatPropertiesANDROID<'_>,
        allocation_size: u64,
        memory_type_bits: u32,
        imported: &mut ExternalHardwareBuffer,
    ) -> Result<(), PlatformError> {
        let description = imported.description;
        let requires_ycbcr =
            external_buffer_requires_ycbcr(description.vk_format, description.external_format);
        let chroma_filter = if requires_ycbcr {
            let filter = choose_ycbcr_chroma_filter(
                description.linear_chroma_filter,
                format_properties.format_features,
            );
            let mut external_format_information =
                vk::ExternalFormatANDROID::default().external_format(description.external_format);
            let mut ycbcr_create_information = vk::SamplerYcbcrConversionCreateInfo::default()
                .format(description.vk_format)
                .ycbcr_model(if description.external_format != 0 {
                    format_properties.suggested_ycbcr_model
                } else {
                    description.ycbcr_model.to_vk()
                })
                .ycbcr_range(if description.external_format != 0 {
                    format_properties.suggested_ycbcr_range
                } else {
                    description.ycbcr_range.to_vk()
                })
                .components(format_properties.sampler_ycbcr_conversion_components)
                .x_chroma_offset(if description.external_format != 0 {
                    format_properties.suggested_x_chroma_offset
                } else {
                    description.x_chroma_offset.to_vk()
                })
                .y_chroma_offset(if description.external_format != 0 {
                    format_properties.suggested_y_chroma_offset
                } else {
                    description.y_chroma_offset.to_vk()
                })
                .chroma_filter(filter)
                .force_explicit_reconstruction(false);
            if description.external_format != 0 {
                ycbcr_create_information =
                    ycbcr_create_information.push_next(&mut external_format_information);
            }
            imported.ycbcr_conversion = unsafe {
                self.context
                    .device
                    .create_sampler_ycbcr_conversion(&ycbcr_create_information, None)
            }
            .map_err(|error| {
                PlatformError::Backend(format!("vkCreateSamplerYcbcrConversion failed: {error}"))
            })?;
            filter
        } else {
            vk::Filter::LINEAR
        };

        let mut external_memory_image_information = vk::ExternalMemoryImageCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::ANDROID_HARDWARE_BUFFER_ANDROID);
        let mut external_format_image_information =
            vk::ExternalFormatANDROID::default().external_format(description.external_format);
        let mut image_create_information = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(description.vk_format)
            .extent(vk::Extent3D {
                width: description.width,
                height: description.height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::SAMPLED)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut external_memory_image_information);
        if description.external_format != 0 {
            image_create_information =
                image_create_information.push_next(&mut external_format_image_information);
        }
        imported.image = unsafe {
            self.context
                .device
                .create_image(&image_create_information, None)
        }
        .map_err(|error| {
            PlatformError::Backend(format!("vkCreateImage (AHardwareBuffer) failed: {error}"))
        })?;

        let memory_type_index = self
            .context
            .find_memory_type(memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)
            .or_else(|_| {
                self.context
                    .find_memory_type(memory_type_bits, vk::MemoryPropertyFlags::empty())
            })?;

        let mut import_memory_information = vk::ImportAndroidHardwareBufferInfoANDROID::default()
            .buffer(hardware_buffer.cast::<vk::AHardwareBuffer>());
        let mut dedicated_allocation =
            vk::MemoryDedicatedAllocateInfo::default().image(imported.image);
        let allocate_information = vk::MemoryAllocateInfo::default()
            .allocation_size(allocation_size)
            .memory_type_index(memory_type_index)
            .push_next(&mut import_memory_information)
            .push_next(&mut dedicated_allocation);
        imported.memory = unsafe {
            self.context
                .device
                .allocate_memory(&allocate_information, None)
        }
        .map_err(|error| {
            PlatformError::Backend(format!(
                "vkAllocateMemory (AHardwareBuffer import) failed: {error}"
            ))
        })?;

        unsafe {
            self.context
                .device
                .bind_image_memory(imported.image, imported.memory, 0)
        }
        .map_err(|error| {
            PlatformError::Backend(format!(
                "vkBindImageMemory (AHardwareBuffer) failed: {error}"
            ))
        })?;

        let has_ycbcr_conversion = imported.ycbcr_conversion != vk::SamplerYcbcrConversion::null();
        let mut ycbcr_view_information =
            vk::SamplerYcbcrConversionInfo::default().conversion(imported.ycbcr_conversion);
        let mut view_create_information = vk::ImageViewCreateInfo::default()
            .image(imported.image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(description.vk_format)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            });
        if has_ycbcr_conversion {
            view_create_information =
                view_create_information.push_next(&mut ycbcr_view_information);
        }
        imported.view = unsafe {
            self.context
                .device
                .create_image_view(&view_create_information, None)
        }
        .map_err(|error| {
            PlatformError::Backend(format!(
                "vkCreateImageView (AHardwareBuffer) failed: {error}"
            ))
        })?;

        let sampler_filter = choose_ycbcr_sampler_filter(
            has_ycbcr_conversion,
            chroma_filter,
            format_properties.format_features,
        );
        let mut ycbcr_sampler_information =
            vk::SamplerYcbcrConversionInfo::default().conversion(imported.ycbcr_conversion);
        let mut sampler_create_information = vk::SamplerCreateInfo::default()
            .mag_filter(sampler_filter)
            .min_filter(sampler_filter)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .unnormalized_coordinates(false);
        if has_ycbcr_conversion {
            sampler_create_information =
                sampler_create_information.push_next(&mut ycbcr_sampler_information);
        }
        imported.sampler = unsafe {
            self.context
                .device
                .create_sampler(&sampler_create_information, None)
        }
        .map_err(|error| {
            PlatformError::Backend(format!("vkCreateSampler (AHardwareBuffer) failed: {error}"))
        })?;

        Ok(())
    }

    /// Destroys all Vulkan objects associated with an [`ExternalHardwareBuffer`].
    ///
    /// # Safety
    /// The GPU must no longer be referencing `buffer` in any in-flight command buffer.
    #[cfg(target_os = "android")]
    pub unsafe fn destroy_external_hardware_buffer(&self, buffer: &mut ExternalHardwareBuffer) {
        unsafe {
            if buffer.sampler != vk::Sampler::null() {
                self.context.device.destroy_sampler(buffer.sampler, None);
                buffer.sampler = vk::Sampler::null();
            }
            if buffer.view != vk::ImageView::null() {
                self.context.device.destroy_image_view(buffer.view, None);
                buffer.view = vk::ImageView::null();
            }
            if buffer.image != vk::Image::null() {
                self.context.device.destroy_image(buffer.image, None);
                buffer.image = vk::Image::null();
            }
            if buffer.memory != vk::DeviceMemory::null() {
                self.context.device.free_memory(buffer.memory, None);
                buffer.memory = vk::DeviceMemory::null();
            }
            if buffer.ycbcr_conversion != vk::SamplerYcbcrConversion::null() {
                self.context
                    .device
                    .destroy_sampler_ycbcr_conversion(buffer.ycbcr_conversion, None);
                buffer.ycbcr_conversion = vk::SamplerYcbcrConversion::null();
            }
        }
    }
}

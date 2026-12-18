//! Host-runnable unit tests for Android Vulkan surface helpers, `AHardwareBuffer` /
//! `VkSamplerYcbcrConversion` interop logic, and `SurfaceHandle` dispatch.

use std::ptr;

use ash::vk;
use cuju_platform::{PlatformError, SurfaceHandle, SurfaceSize};

use crate::swapchain::{
    allows_suboptimal_present, choose_pre_transform, should_recreate_for_suboptimal,
};
use crate::{
    ChromaLocation, ExternalHardwareBufferDescription, VulkanRenderer, YcbcrColorModel, YcbcrRange,
    choose_ycbcr_chroma_filter, choose_ycbcr_sampler_filter, external_buffer_requires_ycbcr,
    resolve_external_hardware_buffer_format, validate_external_hardware_buffer_dimensions,
};

#[test]
fn ycbcr_enum_conversions_match_vulkan_constants() {
    assert_eq!(
        YcbcrColorModel::RgbIdentity.to_vk().as_raw(),
        vk::SamplerYcbcrModelConversion::RGB_IDENTITY.as_raw()
    );
    assert_eq!(
        YcbcrColorModel::YcbcrIdentity.to_vk().as_raw(),
        vk::SamplerYcbcrModelConversion::YCBCR_IDENTITY.as_raw()
    );
    assert_eq!(
        YcbcrColorModel::Ycbcr709.to_vk().as_raw(),
        vk::SamplerYcbcrModelConversion::YCBCR_709.as_raw()
    );
    assert_eq!(
        YcbcrColorModel::Ycbcr601.to_vk().as_raw(),
        vk::SamplerYcbcrModelConversion::YCBCR_601.as_raw()
    );
    assert_eq!(
        YcbcrColorModel::Ycbcr2020.to_vk().as_raw(),
        vk::SamplerYcbcrModelConversion::YCBCR_2020.as_raw()
    );

    assert_eq!(
        YcbcrRange::Full.to_vk().as_raw(),
        vk::SamplerYcbcrRange::ITU_FULL.as_raw()
    );
    assert_eq!(
        YcbcrRange::Narrow.to_vk().as_raw(),
        vk::SamplerYcbcrRange::ITU_NARROW.as_raw()
    );

    assert_eq!(
        ChromaLocation::CositedEven.to_vk().as_raw(),
        vk::ChromaLocation::COSITED_EVEN.as_raw()
    );
    assert_eq!(
        ChromaLocation::Midpoint.to_vk().as_raw(),
        vk::ChromaLocation::MIDPOINT.as_raw()
    );
}

#[test]
fn external_buffer_format_resolution_and_ycbcr_requirement() {
    let (format_a, external_a) =
        resolve_external_hardware_buffer_format(vk::Format::R8G8B8A8_UNORM, 99);
    assert_eq!(format_a.as_raw(), vk::Format::R8G8B8A8_UNORM.as_raw());
    assert_eq!(external_a, 0);

    let (format_b, external_b) =
        resolve_external_hardware_buffer_format(vk::Format::UNDEFINED, 0x1234);
    assert_eq!(format_b.as_raw(), vk::Format::UNDEFINED.as_raw());
    assert_eq!(external_b, 0x1234);

    // Direct RGB/RGBA formats with no external format do not require YCbCr conversion.
    for rgb_format in [
        vk::Format::R8G8B8A8_UNORM,
        vk::Format::R8G8B8A8_SRGB,
        vk::Format::B8G8R8A8_UNORM,
        vk::Format::R8G8B8_UNORM,
        vk::Format::R5G6B5_UNORM_PACK16,
        vk::Format::R16G16B16A16_SFLOAT,
        vk::Format::A2B10G10R10_UNORM_PACK32,
    ] {
        assert!(!external_buffer_requires_ycbcr(rgb_format, 0));
    }

    // External formats and planar/YCbCr Vulkan formats require YCbCr conversion.
    assert!(external_buffer_requires_ycbcr(vk::Format::UNDEFINED, 42));
    assert!(external_buffer_requires_ycbcr(
        vk::Format::G8_B8R8_2PLANE_420_UNORM,
        0
    ));
    assert!(external_buffer_requires_ycbcr(
        vk::Format::R8G8B8A8_UNORM,
        1
    ));
}

#[test]
fn external_buffer_dimensions_and_ycbcr_filter_selection() {
    assert!(validate_external_hardware_buffer_dimensions(1920, 1080).is_ok());
    assert!(matches!(
        validate_external_hardware_buffer_dimensions(0, 1080),
        Err(PlatformError::InvalidArgument(_))
    ));
    assert!(matches!(
        validate_external_hardware_buffer_dimensions(1920, 0),
        Err(PlatformError::InvalidArgument(_))
    ));

    let linear_flag = vk::FormatFeatureFlags::SAMPLED_IMAGE_YCBCR_CONVERSION_LINEAR_FILTER;
    let separate_flag =
        vk::FormatFeatureFlags::SAMPLED_IMAGE_YCBCR_CONVERSION_SEPARATE_RECONSTRUCTION_FILTER;

    assert_eq!(
        choose_ycbcr_chroma_filter(true, linear_flag).as_raw(),
        vk::Filter::LINEAR.as_raw()
    );
    assert_eq!(
        choose_ycbcr_chroma_filter(true, vk::FormatFeatureFlags::empty()).as_raw(),
        vk::Filter::NEAREST.as_raw()
    );
    assert_eq!(
        choose_ycbcr_chroma_filter(false, linear_flag).as_raw(),
        vk::Filter::NEAREST.as_raw()
    );

    assert_eq!(
        choose_ycbcr_sampler_filter(true, vk::Filter::NEAREST, vk::FormatFeatureFlags::empty())
            .as_raw(),
        vk::Filter::NEAREST.as_raw()
    );
    assert_eq!(
        choose_ycbcr_sampler_filter(true, vk::Filter::NEAREST, separate_flag).as_raw(),
        vk::Filter::LINEAR.as_raw()
    );
    assert_eq!(
        choose_ycbcr_sampler_filter(false, vk::Filter::NEAREST, vk::FormatFeatureFlags::empty())
            .as_raw(),
        vk::Filter::LINEAR.as_raw()
    );

    let default_description = ExternalHardwareBufferDescription::default();
    assert_eq!(default_description.ycbcr_model, YcbcrColorModel::Ycbcr709);
    assert_eq!(default_description.ycbcr_range, YcbcrRange::Narrow);
    assert!(default_description.linear_chroma_filter);
}

#[test]
fn swapchain_pre_transform_prefers_identity_when_requested_and_supported() {
    let mut capabilities = vk::SurfaceCapabilitiesKHR {
        current_transform: vk::SurfaceTransformFlagsKHR::ROTATE_90,
        supported_transforms: vk::SurfaceTransformFlagsKHR::IDENTITY
            | vk::SurfaceTransformFlagsKHR::ROTATE_90,
        ..Default::default()
    };

    assert_eq!(
        choose_pre_transform(&capabilities, true).as_raw(),
        vk::SurfaceTransformFlagsKHR::IDENTITY.as_raw()
    );
    assert_eq!(
        choose_pre_transform(&capabilities, false).as_raw(),
        vk::SurfaceTransformFlagsKHR::ROTATE_90.as_raw()
    );

    capabilities.supported_transforms = vk::SurfaceTransformFlagsKHR::ROTATE_90;
    assert_eq!(
        choose_pre_transform(&capabilities, true).as_raw(),
        vk::SurfaceTransformFlagsKHR::ROTATE_90.as_raw()
    );
}

#[test]
fn swapchain_suboptimal_policy_avoids_android_rotation_recreation_loop() {
    // Rotated Android surface (ROTATE_90) using deliberate IDENTITY pre-transform:
    // VK_SUBOPTIMAL_KHR is expected every frame and must not trigger swapchain recreation.
    let rotated_capabilities = vk::SurfaceCapabilitiesKHR {
        current_transform: vk::SurfaceTransformFlagsKHR::ROTATE_90,
        supported_transforms: vk::SurfaceTransformFlagsKHR::IDENTITY
            | vk::SurfaceTransformFlagsKHR::ROTATE_90,
        ..Default::default()
    };
    let android_pre_transform = choose_pre_transform(&rotated_capabilities, true);
    assert_eq!(
        android_pre_transform.as_raw(),
        vk::SurfaceTransformFlagsKHR::IDENTITY.as_raw()
    );
    let android_allow_suboptimal = allows_suboptimal_present(
        android_pre_transform,
        rotated_capabilities.current_transform,
    );
    assert!(android_allow_suboptimal);
    assert!(!should_recreate_for_suboptimal(
        true,
        android_allow_suboptimal
    ));
    assert!(!should_recreate_for_suboptimal(
        false,
        android_allow_suboptimal
    ));

    // Normal desktop / unrotated surface: pre_transform matches current_transform, so
    // VK_SUBOPTIMAL_KHR indicates a real surface change and must trigger swapchain recreation.
    let desktop_pre_transform = choose_pre_transform(&rotated_capabilities, false);
    assert_eq!(
        desktop_pre_transform.as_raw(),
        vk::SurfaceTransformFlagsKHR::ROTATE_90.as_raw()
    );
    let desktop_allow_suboptimal = allows_suboptimal_present(
        desktop_pre_transform,
        rotated_capabilities.current_transform,
    );
    assert!(!desktop_allow_suboptimal);
    assert!(should_recreate_for_suboptimal(
        true,
        desktop_allow_suboptimal
    ));
    assert!(!should_recreate_for_suboptimal(
        false,
        desktop_allow_suboptimal
    ));

    // Unrotated Android surface (current_transform == IDENTITY): no deliberate mismatch.
    let portrait_capabilities = vk::SurfaceCapabilitiesKHR {
        current_transform: vk::SurfaceTransformFlagsKHR::IDENTITY,
        supported_transforms: vk::SurfaceTransformFlagsKHR::IDENTITY
            | vk::SurfaceTransformFlagsKHR::ROTATE_90,
        ..Default::default()
    };
    let portrait_pre_transform = choose_pre_transform(&portrait_capabilities, true);
    assert!(!allows_suboptimal_present(
        portrait_pre_transform,
        portrait_capabilities.current_transform
    ));
    assert!(should_recreate_for_suboptimal(true, false));

    // When Android reports a stale portrait `current_extent` (1080x2400) while `surfaceChanged`
    // supplies rotated landscape dimensions (2400x1080), `choose_extent` with
    // `prefer_requested_size = true` must clamp and use the landscape dimensions.
    let stale_landscape_capabilities = vk::SurfaceCapabilitiesKHR {
        current_extent: vk::Extent2D {
            width: 1080,
            height: 2400,
        },
        min_image_extent: vk::Extent2D {
            width: 1,
            height: 1,
        },
        max_image_extent: vk::Extent2D {
            width: 4096,
            height: 4096,
        },
        current_transform: vk::SurfaceTransformFlagsKHR::ROTATE_90,
        supported_transforms: vk::SurfaceTransformFlagsKHR::IDENTITY
            | vk::SurfaceTransformFlagsKHR::ROTATE_90,
        ..Default::default()
    };
    let landscape_extent = crate::swapchain::choose_extent(
        &stale_landscape_capabilities,
        vk::SurfaceTransformFlagsKHR::IDENTITY,
        SurfaceSize {
            width: 2400,
            height: 1080,
        },
        true,
    );
    assert_eq!(
        (landscape_extent.width, landscape_extent.height),
        (2400, 1080)
    );
    // And even without `prefer_requested_size`, mismatched axis transforms swap `current_extent`.
    let swapped_extent = crate::swapchain::choose_extent(
        &stale_landscape_capabilities,
        vk::SurfaceTransformFlagsKHR::IDENTITY,
        SurfaceSize {
            width: 0,
            height: 0,
        },
        false,
    );
    assert_eq!((swapped_extent.width, swapped_extent.height), (2400, 1080));
}

#[test]
fn surface_handle_dispatch_rejects_unsupported_platforms() {
    let size = SurfaceSize {
        width: 320,
        height: 240,
    };
    let unsupported_handles = [
        SurfaceHandle::Win32 {
            window_handle: ptr::null_mut(),
            instance_handle: ptr::null_mut(),
        },
        SurfaceHandle::AppKit {
            ns_view: ptr::null_mut(),
            metal_layer: ptr::null_mut(),
        },
        SurfaceHandle::UiKit {
            ui_view: ptr::null_mut(),
            metal_layer: ptr::null_mut(),
        },
        #[cfg(not(target_os = "android"))]
        SurfaceHandle::AndroidNativeWindow {
            native_window: ptr::null_mut(),
        },
    ];
    for handle in unsupported_handles {
        let result = unsafe { VulkanRenderer::new_for_surface_handle(handle, size) };
        assert!(
            matches!(result, Err(PlatformError::Unsupported(_))),
            "expected PlatformError::Unsupported for {handle:?}"
        );
    }
}

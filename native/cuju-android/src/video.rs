//! Android `AHardwareBuffer` + Vulkan `VK_ANDROID_external_memory_android_hardware_buffer` /
//! `VK_KHR_sampler_ycbcr_conversion` video hardware-buffer planning, colorimetry mapping,
//! crop UV normalization, and bounded format-plan metadata cache.

use std::collections::HashMap;

use ash::vk;
use cuju_vulkan::{ChromaLocation, ExternalHardwareBufferDescription, YcbcrColorModel, YcbcrRange};

use crate::abi::{self, AHardwareBuffer_Desc};

/// Maximum number of cached [`AhbFormatPlan`] metadata records retained by [`AndroidVideoInterop`]
/// by default.
pub const DEFAULT_YCBCR_CACHE_CAPACITY: usize = 32;

/// Colorimetry metadata describing a decoded `MediaCodec` / `AImageReader` video frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VideoColorimetry {
    pub model: YcbcrColorModel,
    pub range: YcbcrRange,
    pub x_chroma_offset: ChromaLocation,
    pub y_chroma_offset: ChromaLocation,
}

impl Default for VideoColorimetry {
    fn default() -> Self {
        Self::bt709_narrow()
    }
}

impl VideoColorimetry {
    pub const fn bt709_narrow() -> Self {
        Self {
            model: YcbcrColorModel::Ycbcr709,
            range: YcbcrRange::Narrow,
            x_chroma_offset: ChromaLocation::Midpoint,
            y_chroma_offset: ChromaLocation::Midpoint,
        }
    }

    pub const fn bt601_narrow() -> Self {
        Self {
            model: YcbcrColorModel::Ycbcr601,
            range: YcbcrRange::Narrow,
            x_chroma_offset: ChromaLocation::CositedEven,
            y_chroma_offset: ChromaLocation::CositedEven,
        }
    }

    pub const fn bt2020_narrow() -> Self {
        Self {
            model: YcbcrColorModel::Ycbcr2020,
            range: YcbcrRange::Narrow,
            x_chroma_offset: ChromaLocation::CositedEven,
            y_chroma_offset: ChromaLocation::CositedEven,
        }
    }

    pub const fn bt709_full() -> Self {
        Self {
            model: YcbcrColorModel::Ycbcr709,
            range: YcbcrRange::Full,
            x_chroma_offset: ChromaLocation::Midpoint,
            y_chroma_offset: ChromaLocation::Midpoint,
        }
    }
}

/// Visible crop rectangle inside an `AHardwareBuffer` (MediaCodec frames often have coded padding).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VideoCropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl VideoCropRect {
    /// Converts the crop rectangle into normalized shader UV transform `[scale_u, scale_v, offset_u, offset_v]`.
    ///
    /// Returns `None` if the crop rectangle is empty or lies outside `(buffer_width, buffer_height)`.
    pub fn normalized_uv_transform(
        self,
        buffer_width: u32,
        buffer_height: u32,
    ) -> Option<[f32; 4]> {
        if self.width == 0 || self.height == 0 || buffer_width == 0 || buffer_height == 0 {
            return None;
        }
        let right = self.x.checked_add(self.width)?;
        let bottom = self.y.checked_add(self.height)?;
        if right > buffer_width || bottom > buffer_height {
            return None;
        }
        let buffer_width_f32 = buffer_width as f32;
        let buffer_height_f32 = buffer_height as f32;
        Some([
            self.width as f32 / buffer_width_f32,
            self.height as f32 / buffer_height_f32,
            self.x as f32 / buffer_width_f32,
            self.y as f32 / buffer_height_f32,
        ])
    }
}

/// Whether an [`AhbFormatPlan`] already carries a concrete Vulkan or driver external format,
/// or defers format discovery to `vkGetAndroidHardwareBufferPropertiesANDROID` during import.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormatResolution {
    /// Concrete `vk::Format` or non-zero driver `external_format` is known.
    Resolved,
    /// `AHARDWAREBUFFER_FORMAT_IMPLEMENTATION_DEFINED` or vendor format whose concrete
    /// `vk::Format` / `external_format` will be queried from the Vulkan driver at import time.
    DeferredToDriver,
}

/// Vulkan import plan computed from an [`AHardwareBuffer_Desc`] + optional driver external format.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct AhbFormatPlan {
    pub ahb_format: u32,
    pub width: u32,
    pub height: u32,
    /// Known Vulkan format, or `vk::Format::UNDEFINED` when `external_format != 0` or deferred.
    pub vk_format: vk::Format,
    /// Opaque Vulkan driver external format (`0` for standard Vulkan formats or when deferred).
    pub external_format: u64,
    /// Explicit state indicating whether format resolution is complete or deferred to the driver.
    pub format_resolution: FormatResolution,
    /// Number of memory planes (`1` for RGBA, `2`/`3` for YCbCr 4:2:0).
    pub plane_count: u8,
    /// Whether sampling requires a `VkSamplerYcbcrConversion` bound to the view & immutable sampler.
    pub requires_ycbcr_conversion: bool,
    /// Colorimetry parameters used when `requires_ycbcr_conversion` is `true`.
    pub colorimetry: VideoColorimetry,
    /// Whether linear chroma filtering is requested when supported by `format_features`.
    pub linear_chroma_filter: bool,
    /// Whether the buffer carries DRM/protected content (`AHARDWAREBUFFER_USAGE_PROTECTED_CONTENT`).
    pub protected_content: bool,
}

impl std::fmt::Debug for AhbFormatPlan {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AhbFormatPlan")
            .field("ahb_format", &self.ahb_format)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("vk_format_raw", &self.vk_format.as_raw())
            .field("external_format", &self.external_format)
            .field("format_resolution", &self.format_resolution)
            .field("plane_count", &self.plane_count)
            .field("requires_ycbcr_conversion", &self.requires_ycbcr_conversion)
            .field("colorimetry", &self.colorimetry)
            .field("linear_chroma_filter", &self.linear_chroma_filter)
            .field("protected_content", &self.protected_content)
            .finish()
    }
}

impl AhbFormatPlan {
    /// Plans the Vulkan import strategy for an [`AHardwareBuffer_Desc`] with strict external-format
    /// validation.
    ///
    /// - Standard RGBA/RGBX/FP16/RGB10A2 buffers map directly to Vulkan color formats without YCbCr.
    /// - `AHARDWAREBUFFER_FORMAT_Y8Cb8Cr8_420` (`0x23`) maps to `G8_B8R8_2PLANE_420_UNORM` (or
    ///   driver `external_format` when provided) with `VkSamplerYcbcrConversion`.
    /// - `AHARDWAREBUFFER_FORMAT_YV12` maps to `G8_B8_R8_3PLANE_420_UNORM` with YCbCr conversion.
    /// - `AHARDWAREBUFFER_FORMAT_IMPLEMENTATION_DEFINED` (`0x22`) or vendor formats require a
    ///   pre-queried non-zero `driver_external_format` here; use [`Self::plan_for_vulkan_import`]
    ///   when importing through [`cuju_vulkan::VulkanRenderer::import_android_hardware_buffer`],
    ///   which queries `vkGetAndroidHardwareBufferPropertiesANDROID` internally.
    pub fn plan(
        description: &AHardwareBuffer_Desc,
        driver_external_format: u64,
        colorimetry: VideoColorimetry,
    ) -> Result<Self, String> {
        Self::plan_with_policy(description, driver_external_format, colorimetry, false)
    }

    /// Plans the Vulkan import strategy for live runtime import through
    /// [`cuju_vulkan::VulkanRenderer::import_android_hardware_buffer`].
    ///
    /// Unlike [`Self::plan`], this allows `driver_external_format == 0` for
    /// `AHARDWAREBUFFER_FORMAT_IMPLEMENTATION_DEFINED` (`0x22`) and vendor-specific MediaCodec
    /// YUV formats: the resulting plan sets `vk_format = vk::Format::UNDEFINED` and
    /// `external_format = 0`, letting `cuju-vulkan` resolve the concrete driver format from
    /// `vkGetAndroidHardwareBufferPropertiesANDROID`.
    pub fn plan_for_vulkan_import(
        description: &AHardwareBuffer_Desc,
        driver_external_format: u64,
        colorimetry: VideoColorimetry,
    ) -> Result<Self, String> {
        Self::plan_with_policy(description, driver_external_format, colorimetry, true)
    }

    fn plan_with_policy(
        description: &AHardwareBuffer_Desc,
        driver_external_format: u64,
        colorimetry: VideoColorimetry,
        allow_runtime_external_format_resolution: bool,
    ) -> Result<Self, String> {
        if description.width == 0 || description.height == 0 {
            return Err(format!(
                "AHardwareBuffer has empty dimensions {}x{}",
                description.width, description.height
            ));
        }
        let protected_content =
            (description.usage & abi::AHARDWAREBUFFER_USAGE_PROTECTED_CONTENT) != 0;

        let (vk_format, external_format, plane_count, requires_ycbcr, format_resolution) =
            match description.format {
                abi::AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM
                | abi::AHARDWAREBUFFER_FORMAT_R8G8B8X8_UNORM => (
                    vk::Format::R8G8B8A8_UNORM,
                    0,
                    1,
                    false,
                    FormatResolution::Resolved,
                ),
                abi::AHARDWAREBUFFER_FORMAT_R8G8B8_UNORM => (
                    vk::Format::R8G8B8_UNORM,
                    0,
                    1,
                    false,
                    FormatResolution::Resolved,
                ),
                abi::AHARDWAREBUFFER_FORMAT_R5G6B5_UNORM => (
                    vk::Format::R5G6B5_UNORM_PACK16,
                    0,
                    1,
                    false,
                    FormatResolution::Resolved,
                ),
                abi::AHARDWAREBUFFER_FORMAT_R16G16B16A16_FLOAT => (
                    vk::Format::R16G16B16A16_SFLOAT,
                    0,
                    1,
                    false,
                    FormatResolution::Resolved,
                ),
                abi::AHARDWAREBUFFER_FORMAT_R10G10B10A2_UNORM => (
                    vk::Format::A2B10G10R10_UNORM_PACK32,
                    0,
                    1,
                    false,
                    FormatResolution::Resolved,
                ),
                abi::AHARDWAREBUFFER_FORMAT_Y8Cb8Cr8_420 => {
                    if driver_external_format != 0 {
                        (
                            vk::Format::UNDEFINED,
                            driver_external_format,
                            2,
                            true,
                            FormatResolution::Resolved,
                        )
                    } else {
                        (
                            vk::Format::G8_B8R8_2PLANE_420_UNORM,
                            0,
                            2,
                            true,
                            FormatResolution::Resolved,
                        )
                    }
                }
                abi::AHARDWAREBUFFER_FORMAT_YV12 => {
                    if driver_external_format != 0 {
                        (
                            vk::Format::UNDEFINED,
                            driver_external_format,
                            3,
                            true,
                            FormatResolution::Resolved,
                        )
                    } else {
                        (
                            vk::Format::G8_B8_R8_3PLANE_420_UNORM,
                            0,
                            3,
                            true,
                            FormatResolution::Resolved,
                        )
                    }
                }
                abi::AHARDWAREBUFFER_FORMAT_BLOB => {
                    return Err(String::from(
                        "AHARDWAREBUFFER_FORMAT_BLOB cannot be sampled as a video image",
                    ));
                }
                _ => {
                    // Implementation-defined (0x22) or vendor-specific MediaCodec YUV format:
                    // uses `VkExternalFormatANDROID` + `VkSamplerYcbcrConversion`. When importing
                    // through `cuju-vulkan`, `external_format == 0` is resolved at runtime via
                    // `vkGetAndroidHardwareBufferPropertiesANDROID`.
                    if driver_external_format == 0 {
                        if !allow_runtime_external_format_resolution {
                            return Err(format!(
                                "vendor/implementation AHardwareBuffer format 0x{:x} requires non-zero Vulkan externalFormat",
                                description.format
                            ));
                        }
                        (
                            vk::Format::UNDEFINED,
                            0,
                            2,
                            true,
                            FormatResolution::DeferredToDriver,
                        )
                    } else {
                        (
                            vk::Format::UNDEFINED,
                            driver_external_format,
                            2,
                            true,
                            FormatResolution::Resolved,
                        )
                    }
                }
            };

        let effective_colorimetry = if requires_ycbcr {
            colorimetry
        } else {
            VideoColorimetry {
                model: YcbcrColorModel::RgbIdentity,
                range: YcbcrRange::Full,
                x_chroma_offset: ChromaLocation::CositedEven,
                y_chroma_offset: ChromaLocation::CositedEven,
            }
        };

        Ok(Self {
            ahb_format: description.format,
            width: description.width,
            height: description.height,
            vk_format,
            external_format,
            format_resolution,
            plane_count,
            requires_ycbcr_conversion: requires_ycbcr,
            colorimetry: effective_colorimetry,
            linear_chroma_filter: requires_ycbcr,
            protected_content,
        })
    }

    /// Returns a copy of this plan updated with the concrete Vulkan / external format reported by
    /// the driver (`vkGetAndroidHardwareBufferPropertiesANDROID`).
    ///
    /// Transitions [`FormatResolution::DeferredToDriver`] to [`FormatResolution::Resolved`] when
    /// the driver reports either a concrete `vk_format != vk::Format::UNDEFINED` or a non-zero
    /// `external_format`.
    pub fn with_driver_resolved_format(self, vk_format: vk::Format, external_format: u64) -> Self {
        let format_resolution = if vk_format != vk::Format::UNDEFINED || external_format != 0 {
            FormatResolution::Resolved
        } else {
            FormatResolution::DeferredToDriver
        };
        Self {
            vk_format,
            external_format,
            format_resolution,
            ..self
        }
    }

    /// Converts this plan into a [`cuju_vulkan::ExternalHardwareBufferDescription`] ready for
    /// `VulkanRenderer::import_android_hardware_buffer`.
    pub const fn to_vulkan_description(self) -> ExternalHardwareBufferDescription {
        ExternalHardwareBufferDescription {
            width: self.width,
            height: self.height,
            vk_format: self.vk_format,
            external_format: self.external_format,
            ycbcr_model: self.colorimetry.model,
            ycbcr_range: self.colorimetry.range,
            x_chroma_offset: self.colorimetry.x_chroma_offset,
            y_chroma_offset: self.colorimetry.y_chroma_offset,
            linear_chroma_filter: self.linear_chroma_filter,
        }
    }

    /// Returns the cache key for reusing an immutable `VkSamplerYcbcrConversion` + sampler,
    /// or `None` when no YCbCr conversion is needed.
    pub const fn ycbcr_key(self) -> Option<YcbcrConversionKey> {
        if !self.requires_ycbcr_conversion {
            return None;
        }
        Some(YcbcrConversionKey {
            vk_format_raw: self.vk_format.as_raw(),
            external_format: self.external_format,
            model: self.colorimetry.model,
            range: self.colorimetry.range,
            x_chroma_offset: self.colorimetry.x_chroma_offset,
            y_chroma_offset: self.colorimetry.y_chroma_offset,
            linear_chroma_filter: self.linear_chroma_filter,
        })
    }
}

/// Deduplication key identifying a YCbCr format + colorimetry configuration in
/// [`YcbcrConversionCache`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct YcbcrConversionKey {
    pub vk_format_raw: i32,
    pub external_format: u64,
    pub model: YcbcrColorModel,
    pub range: YcbcrRange,
    pub x_chroma_offset: ChromaLocation,
    pub y_chroma_offset: ChromaLocation,
    pub linear_chroma_filter: bool,
}

#[derive(Debug)]
struct CacheSlot<V> {
    value: V,
    last_used: u64,
}

/// Generic bounded LRU cache keyed by [`YcbcrConversionKey`].
///
/// In [`AndroidVideoInterop`], this cache stores pure [`AhbFormatPlan`] metadata records (NOT
/// Vulkan `VkSamplerYcbcrConversion` GPU handles; `cuju-vulkan` creates and destroys the concrete
/// Vulkan `VkSamplerYcbcrConversion`, `VkSampler`, and `VkImageView` objects per imported
/// [`cuju_vulkan::ExternalHardwareBuffer`]).
///
/// Evicts the least-recently-used entry when inserting past `capacity`, returning the evicted
/// `(key, value)` pair to the caller.
#[derive(Debug)]
pub struct YcbcrConversionCache<V> {
    capacity: usize,
    tick: u64,
    entries: HashMap<YcbcrConversionKey, CacheSlot<V>>,
}

impl<V> YcbcrConversionCache<V> {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            tick: 0,
            entries: HashMap::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Looks up `key`, refreshing its LRU timestamp on hit.
    pub fn get(&mut self, key: &YcbcrConversionKey) -> Option<&V> {
        self.tick = self.tick.saturating_add(1);
        let now = self.tick;
        let slot = self.entries.get_mut(key)?;
        slot.last_used = now;
        Some(&slot.value)
    }

    /// Inserts `(key, value)`, returning any evicted `(evicted_key, evicted_value)` if full.
    pub fn insert(&mut self, key: YcbcrConversionKey, value: V) -> Option<(YcbcrConversionKey, V)> {
        self.tick = self.tick.saturating_add(1);
        let now = self.tick;

        if let Some(existing) = self.entries.get_mut(&key) {
            existing.last_used = now;
            let previous = std::mem::replace(&mut existing.value, value);
            return Some((key, previous));
        }

        let mut evicted = None;
        if self.entries.len() >= self.capacity
            && let Some(lru_key) = self
                .entries
                .iter()
                .min_by_key(|(_, slot)| slot.last_used)
                .map(|(&entry_key, _)| entry_key)
            && let Some(slot) = self.entries.remove(&lru_key)
        {
            evicted = Some((lru_key, slot.value));
        }

        self.entries.insert(
            key,
            CacheSlot {
                value,
                last_used: now,
            },
        );
        evicted
    }

    /// Drains all entries (e.g. on device reset or shutdown).
    pub fn drain(&mut self) -> Vec<(YcbcrConversionKey, V)> {
        self.entries
            .drain()
            .map(|(entry_key, slot)| (entry_key, slot.value))
            .collect()
    }
}

/// High-level video hardware-buffer interop coordinator tracking pure [`AhbFormatPlan`] metadata
/// records in a bounded LRU cache and bridging `AHardwareBuffer*` frames into `cuju-vulkan`.
///
/// Note: This coordinator caches pure [`AhbFormatPlan`] metadata records rather than Vulkan
/// `VkSamplerYcbcrConversion` GPU handles; `cuju-vulkan::VulkanRenderer` creates and destroys the
/// per-frame `VkSamplerYcbcrConversion` and `VkSampler` handles inside
/// [`cuju_vulkan::ExternalHardwareBuffer`].
#[derive(Debug)]
pub struct AndroidVideoInterop {
    cache: YcbcrConversionCache<AhbFormatPlan>,
}

impl Default for AndroidVideoInterop {
    fn default() -> Self {
        Self::new(DEFAULT_YCBCR_CACHE_CAPACITY)
    }
}

impl AndroidVideoInterop {
    pub fn new(cache_capacity: usize) -> Self {
        Self {
            cache: YcbcrConversionCache::new(cache_capacity),
        }
    }

    /// Returns the number of cached [`AhbFormatPlan`] metadata records currently retained.
    pub fn cached_conversions(&self) -> usize {
        self.cache.len()
    }

    /// Plans an `AHardwareBuffer` import with strict external-format validation and caches the
    /// resulting [`AhbFormatPlan`] metadata record when YCbCr conversion is required.
    ///
    /// Note: Only pure [`AhbFormatPlan`] metadata is cached here; Vulkan
    /// `VkSamplerYcbcrConversion` GPU handles are created and destroyed per imported frame by
    /// `cuju-vulkan`.
    pub fn plan_frame(
        &mut self,
        description: &AHardwareBuffer_Desc,
        driver_external_format: u64,
        colorimetry: VideoColorimetry,
    ) -> Result<AhbFormatPlan, String> {
        let plan = AhbFormatPlan::plan(description, driver_external_format, colorimetry)?;
        self.cache_plan_if_resolved(plan);
        Ok(plan)
    }

    /// Plans an `AHardwareBuffer` for live Vulkan import via
    /// [`cuju_vulkan::VulkanRenderer::import_android_hardware_buffer`], permitting
    /// `driver_external_format == 0` for `AHARDWAREBUFFER_FORMAT_IMPLEMENTATION_DEFINED` (`0x22`)
    /// and vendor YUV formats so `cuju-vulkan` resolves the real driver format via
    /// `vkGetAndroidHardwareBufferPropertiesANDROID`.
    ///
    /// Caches pure [`AhbFormatPlan`] metadata records once a concrete Vulkan or external format
    /// is known (Vulkan `VkSamplerYcbcrConversion` GPU handles are owned per imported frame by
    /// `cuju-vulkan`).
    pub fn plan_frame_for_vulkan_import(
        &mut self,
        description: &AHardwareBuffer_Desc,
        driver_external_format: u64,
        colorimetry: VideoColorimetry,
    ) -> Result<AhbFormatPlan, String> {
        let plan = AhbFormatPlan::plan_for_vulkan_import(
            description,
            driver_external_format,
            colorimetry,
        )?;
        self.cache_plan_if_resolved(plan);
        Ok(plan)
    }

    /// Backfills the metadata cache once the Vulkan driver reports a concrete `vk_format` or
    /// `external_format` for a previously deferred plan.
    pub fn record_driver_resolved_plan(
        &mut self,
        plan: AhbFormatPlan,
        vk_format: vk::Format,
        external_format: u64,
    ) -> AhbFormatPlan {
        let resolved_plan = match plan.format_resolution {
            FormatResolution::DeferredToDriver => {
                plan.with_driver_resolved_format(vk_format, external_format)
            }
            FormatResolution::Resolved => plan,
        };
        self.cache_plan_if_resolved(resolved_plan);
        resolved_plan
    }

    fn cache_plan_if_resolved(&mut self, plan: AhbFormatPlan) {
        if plan.format_resolution == FormatResolution::Resolved
            && let Some(key) = plan.ycbcr_key()
            && self.cache.get(&key).is_none()
        {
            let _ = self.cache.insert(key, plan);
        }
    }

    /// Imports a live Android `AHardwareBuffer*` into `VulkanRenderer` on Android targets.
    ///
    /// Allows `driver_external_format == 0` for `AHARDWAREBUFFER_FORMAT_IMPLEMENTATION_DEFINED`
    /// (`0x22`) and vendor YUV formats, delegating concrete format resolution to
    /// `cuju_vulkan::VulkanRenderer::import_android_hardware_buffer` via
    /// `vkGetAndroidHardwareBufferPropertiesANDROID`.
    ///
    /// # Safety
    /// `hardware_buffer` must be a valid non-null `AHardwareBuffer*` that outlives the returned
    /// [`cuju_vulkan::ExternalHardwareBuffer`].
    #[cfg(target_os = "android")]
    pub unsafe fn import_frame(
        &mut self,
        renderer: &cuju_vulkan::VulkanRenderer,
        hardware_buffer: *mut abi::AHardwareBuffer,
        driver_external_format: u64,
        colorimetry: VideoColorimetry,
    ) -> Result<cuju_vulkan::ExternalHardwareBuffer, cuju_platform::PlatformError> {
        let description = unsafe { abi::ndk::hardware_buffer_describe(hardware_buffer) }
            .ok_or_else(|| {
                cuju_platform::PlatformError::InvalidArgument(String::from(
                    "failed to describe AHardwareBuffer (null pointer or unavailable NDK symbol)",
                ))
            })?;
        let plan = self
            .plan_frame_for_vulkan_import(&description, driver_external_format, colorimetry)
            .map_err(cuju_platform::PlatformError::InvalidArgument)?;
        let imported = unsafe {
            renderer.import_android_hardware_buffer(
                hardware_buffer.cast(),
                plan.to_vulkan_description(),
            )
        }?;
        if plan.format_resolution == FormatResolution::DeferredToDriver {
            let _ = self.record_driver_resolved_plan(
                plan,
                imported.description.vk_format,
                imported.description.external_format,
            );
        }
        Ok(imported)
    }

    /// Destroys a previously imported [`cuju_vulkan::ExternalHardwareBuffer`] via `VulkanRenderer`.
    ///
    /// # Safety
    /// The GPU must no longer be referencing `buffer` in any in-flight command buffer.
    #[cfg(target_os = "android")]
    pub unsafe fn destroy_frame(
        &self,
        renderer: &cuju_vulkan::VulkanRenderer,
        buffer: &mut cuju_vulkan::ExternalHardwareBuffer,
    ) {
        unsafe { renderer.destroy_external_hardware_buffer(buffer) };
    }
}

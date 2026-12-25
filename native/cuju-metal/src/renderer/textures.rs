// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `TargetPool::acquire` and `TargetPool::release_all` port the 64px-granularity
// pooled offscreen target allocation, reuse, and 120-frame idle eviction logic from
// `MetalRenderer.AcquireTarget` / `ReleaseTargets` in `src/Fuju.Apple/Metal/MetalRenderer.cs` of
// Fuju (https://github.com/eimsound/Fuju; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"),
// modified (translated from C# to Rust by the Cuju contributors) and remaining under the Apache
// License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other code in this file is offered under the
// MIT License. See `NOTICE` and section 1.5 of `THIRD-PARTY-NOTICES.md`.

//! Metal buffer slots, texture allocations, staged uploads, pooled offscreen render targets,
//! 4x MSAA path coverage target caching, and `IOSurface` backing-identity inspection.

use core::ffi::c_void;

use cuju_platform::{PlatformError, TextureFormat};

use crate::abi::{Id, MTLRegion, NSUInteger, mtl};
use crate::objc::{
    NO, ObjectPtr, YES, get_class, msg_id, msg_id_1, msg_id_2, msg_id_4,
    msg_metal_replace_region, msg_metal_replace_region_slice, msg_uint, msg_void, msg_void_1,
    responds_to_selector, sel,
};
use crate::shaders::{
    FrameBufferLayout, MIN_FRAME_BUFFER_BYTES, TARGET_IDLE_FRAMES, align_target_dim,
};

pub(crate) const MAX_TEXTURE_SIZE: u32 = 16_384;

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    fn IOSurfaceGetID(buffer: *mut c_void) -> u32;
}

/// Per-frame ring buffer slot storing shared CPU/GPU instance, staging, and path vertex buffers.
#[derive(Default)]
pub(crate) struct FrameSlot {
    pub(crate) instances: Option<ObjectPtr>,
    pub(crate) instance_capacity: usize,
    pub(crate) staging: Option<ObjectPtr>,
    pub(crate) staging_capacity: usize,
    pub(crate) staging_used: usize,
    pub(crate) path_vertices: Option<ObjectPtr>,
    pub(crate) path_vertex_capacity: usize,
    pub(crate) last_command_buffer: Option<ObjectPtr>,
}

impl FrameSlot {
    /// Waits for the previous GPU submission referencing this ring slot to complete before
    /// overwriting its shared CPU/GPU buffers.
    pub(crate) fn wait_last_command_buffer(&mut self) {
        if let Some(previous) = self.last_command_buffer.take() {
            unsafe {
                let status = msg_uint(previous.as_ptr(), sel(c"status"));
                if status < mtl::COMMAND_BUFFER_STATUS_COMPLETED {
                    msg_void(previous.as_ptr(), sel(c"waitUntilCompleted"));
                }
            }
        }
    }

    pub(crate) fn ensure_instance_buffer(
        &mut self,
        device: Id,
        required_bytes: usize,
    ) -> Result<Id, PlatformError> {
        let required = required_bytes.max(MIN_FRAME_BUFFER_BYTES);
        if self.instances.is_none() || self.instance_capacity < required {
            let capacity = FrameBufferLayout::ring_slot_capacity(self.instance_capacity, required);
            let buffer = create_shared_buffer(device, capacity, true)?;
            self.instances = Some(buffer);
            self.instance_capacity = capacity;
        }
        Ok(self
            .instances
            .as_ref()
            .expect("instance buffer initialized")
            .as_ptr())
    }

    pub(crate) fn ensure_path_vertex_buffer(
        &mut self,
        device: Id,
        required_bytes: usize,
    ) -> Result<Id, PlatformError> {
        let required = required_bytes.max(MIN_FRAME_BUFFER_BYTES / 2);
        if self.path_vertices.is_none() || self.path_vertex_capacity < required {
            let capacity =
                FrameBufferLayout::ring_slot_capacity(self.path_vertex_capacity, required);
            let buffer = create_shared_buffer(device, capacity, true)?;
            self.path_vertices = Some(buffer);
            self.path_vertex_capacity = capacity;
        }
        Ok(self
            .path_vertices
            .as_ref()
            .expect("path vertex buffer initialized")
            .as_ptr())
    }
}

pub(crate) struct TextureEntry {
    pub(crate) handle: ObjectPtr,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: TextureFormat,
    pub(crate) mipmapped: bool,
}

/// Staged texture upload retaining its OWN `staging: ObjectPtr` so mid-frame staging buffer growth
/// NEVER invalidates earlier queued uploads.
pub(crate) struct PendingUpload {
    pub(crate) staging: ObjectPtr,
    pub(crate) texture: ObjectPtr,
    pub(crate) mipmapped: bool,
    pub(crate) staging_offset: usize,
    pub(crate) bytes_per_row: usize,
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

pub(crate) struct PooledTarget {
    pub(crate) texture: ObjectPtr,
    pub(crate) pixel_format: NSUInteger,
    pub(crate) allocated_width: u32,
    pub(crate) allocated_height: u32,
    pub(crate) last_used_frame: u64,
    pub(crate) in_use: bool,
}

/// Pool of 64px-granularity offscreen render targets keyed by `(pixel_format, width, height)` with
/// 120-frame idle reclamation.
#[derive(Default)]
pub(crate) struct TargetPool {
    targets: Vec<PooledTarget>,
}

impl TargetPool {
    pub(crate) fn acquire(
        &mut self,
        device: Id,
        width: u32,
        height: u32,
        pixel_format: NSUInteger,
        frame_counter: u64,
    ) -> Result<usize, PlatformError> {
        let allocated_width = align_target_dim(width, MAX_TEXTURE_SIZE);
        let allocated_height = align_target_dim(height, MAX_TEXTURE_SIZE);
        for (index, target) in self.targets.iter_mut().enumerate() {
            if !target.in_use
                && target.pixel_format == pixel_format
                && target.allocated_width == allocated_width
                && target.allocated_height == allocated_height
            {
                target.in_use = true;
                target.last_used_frame = frame_counter;
                return Ok(index);
            }
        }
        let texture = create_2d_texture(
            device,
            allocated_width,
            allocated_height,
            pixel_format,
            false,
            mtl::TEXTURE_USAGE_SHADER_READ | mtl::TEXTURE_USAGE_RENDER_TARGET,
            mtl::STORAGE_MODE_PRIVATE,
        )?;
        let index = self.targets.len();
        self.targets.push(PooledTarget {
            texture,
            pixel_format,
            allocated_width,
            allocated_height,
            last_used_frame: frame_counter,
            in_use: true,
        });
        Ok(index)
    }

    pub(crate) fn get(&self, index: usize) -> &PooledTarget {
        &self.targets[index]
    }

    pub(crate) fn release_one(&mut self, index: usize) {
        if let Some(target) = self.targets.get_mut(index) {
            target.in_use = false;
        }
    }

    pub(crate) fn release_all(&mut self, frame_counter: u64) {
        for target in &mut self.targets {
            target.in_use = false;
        }
        self.targets
            .retain(|target| frame_counter.saturating_sub(target.last_used_frame) <= TARGET_IDLE_FRAMES);
    }
}

pub(crate) struct PathTargets {
    pub(crate) coverage_array: ObjectPtr,
    pub(crate) msaa_r8: ObjectPtr,
    pub(crate) msaa_stencil: ObjectPtr,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) layers: u32,
}

/// Monotonic high-water-mark cache for 4x MSAA path coverage textures.
#[derive(Default)]
pub(crate) struct PathTargetCache {
    targets: Option<PathTargets>,
}

impl PathTargetCache {
    pub(crate) fn get(&self) -> Option<&PathTargets> {
        self.targets.as_ref()
    }

    pub(crate) fn ensure(
        &mut self,
        device: Id,
        required_width: u32,
        required_height: u32,
        required_layers: u32,
    ) -> Result<&PathTargets, PlatformError> {
        let aligned_height = align_target_dim(required_height.max(1), MAX_TEXTURE_SIZE);
        let (allocated_width, allocated_height, allocated_layers, needs_allocation) =
            match self.targets {
                Some(ref existing) => {
                    let target_width = existing.width.max(required_width);
                    let target_height = existing.height.max(aligned_height);
                    let target_layers = existing.layers.max(required_layers);
                    let needs_growth = target_width > existing.width
                        || target_height > existing.height
                        || target_layers > existing.layers;
                    (target_width, target_height, target_layers, needs_growth)
                }
                None => (required_width, aligned_height, required_layers, true),
            };
        if needs_allocation {
            let coverage_array = create_2d_array_texture(
                device,
                allocated_width,
                allocated_height,
                allocated_layers,
                mtl::PIXEL_FORMAT_R8_UNORM,
                mtl::TEXTURE_USAGE_SHADER_READ | mtl::TEXTURE_USAGE_RENDER_TARGET,
                mtl::STORAGE_MODE_PRIVATE,
            )?;
            let msaa_r8 = create_msaa_texture(
                device,
                allocated_width,
                allocated_height,
                mtl::PIXEL_FORMAT_R8_UNORM,
            )?;
            let msaa_stencil = create_msaa_texture(
                device,
                allocated_width,
                allocated_height,
                mtl::PIXEL_FORMAT_STENCIL8,
            )?;
            self.targets = Some(PathTargets {
                coverage_array,
                msaa_r8,
                msaa_stencil,
                width: allocated_width,
                height: allocated_height,
                layers: allocated_layers,
            });
        }
        Ok(self.targets.as_ref().expect("path targets allocated"))
    }
}

/// Queries the unique kernel `IOSurfaceID` backing a `CAMetalLayer` drawable texture (`0` when
/// unavailable, which causes [`crate::damage::DrawableDamageTracker`] to force a full redraw).
pub(crate) unsafe fn query_texture_backing_id(texture: Id) -> u64 {
    if texture.is_null() {
        return 0;
    }
    let selector = sel(c"iosurface");
    if !unsafe { responds_to_selector(texture, selector) } {
        return 0;
    }
    let surface = unsafe { msg_id(texture, selector) };
    if surface.is_null() {
        0
    } else {
        u64::from(unsafe { IOSurfaceGetID(surface) })
    }
}

pub(crate) fn create_shared_buffer(
    device: Id,
    length: usize,
    write_combined: bool,
) -> Result<ObjectPtr, PlatformError> {
    let options = if write_combined {
        mtl::RESOURCE_SHARED_WRITE_COMBINED
    } else {
        mtl::RESOURCE_STORAGE_MODE_SHARED
    };
    let raw = unsafe {
        msg_id_2(
            device,
            sel(c"newBufferWithLength:options:"),
            length.max(16) as NSUInteger,
            options,
        )
    };
    unsafe { ObjectPtr::from_owned(raw) }.ok_or_else(|| {
        PlatformError::Backend(format!("MTLDevice.newBufferWithLength({length}) failed"))
    })
}

pub(crate) fn create_2d_texture(
    device: Id,
    width: u32,
    height: u32,
    pixel_format: NSUInteger,
    mipmapped: bool,
    usage: NSUInteger,
    storage_mode: NSUInteger,
) -> Result<ObjectPtr, PlatformError> {
    let descriptor_class = get_class(c"MTLTextureDescriptor");
    unsafe {
        let descriptor = msg_id_4(
            descriptor_class,
            sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
            pixel_format,
            width.max(1) as NSUInteger,
            height.max(1) as NSUInteger,
            if mipmapped { YES } else { NO },
        );
        if descriptor.is_null() {
            return Err(PlatformError::Backend(String::from(
                "MTLTextureDescriptor.texture2DDescriptorWithPixelFormat returned nil",
            )));
        }
        msg_void_1(descriptor, sel(c"setUsage:"), usage);
        msg_void_1(descriptor, sel(c"setStorageMode:"), storage_mode);
        ObjectPtr::from_owned(msg_id_1(
            device,
            sel(c"newTextureWithDescriptor:"),
            descriptor,
        ))
        .ok_or_else(|| {
            PlatformError::Backend(format!("failed to allocate Metal texture {width}x{height}"))
        })
    }
}

pub(crate) fn create_2d_array_texture(
    device: Id,
    width: u32,
    height: u32,
    layers: u32,
    pixel_format: NSUInteger,
    usage: NSUInteger,
    storage_mode: NSUInteger,
) -> Result<ObjectPtr, PlatformError> {
    let descriptor_class = get_class(c"MTLTextureDescriptor");
    unsafe {
        let descriptor = msg_id_4(
            descriptor_class,
            sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
            pixel_format,
            width.max(1) as NSUInteger,
            height.max(1) as NSUInteger,
            NO,
        );
        if descriptor.is_null() {
            return Err(PlatformError::Backend(String::from(
                "MTLTextureDescriptor (2D array) returned nil",
            )));
        }
        msg_void_1(descriptor, sel(c"setTextureType:"), mtl::TEXTURE_TYPE_2D_ARRAY);
        msg_void_1(descriptor, sel(c"setArrayLength:"), layers.max(1) as NSUInteger);
        msg_void_1(descriptor, sel(c"setUsage:"), usage);
        msg_void_1(descriptor, sel(c"setStorageMode:"), storage_mode);
        ObjectPtr::from_owned(msg_id_1(
            device,
            sel(c"newTextureWithDescriptor:"),
            descriptor,
        ))
        .ok_or_else(|| {
            PlatformError::Backend(format!(
                "failed to allocate Metal 2D array texture {width}x{height}x{layers}"
            ))
        })
    }
}

pub(crate) fn create_msaa_texture(
    device: Id,
    width: u32,
    height: u32,
    pixel_format: NSUInteger,
) -> Result<ObjectPtr, PlatformError> {
    let descriptor_class = get_class(c"MTLTextureDescriptor");
    unsafe {
        let descriptor = msg_id_4(
            descriptor_class,
            sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
            pixel_format,
            width.max(1) as NSUInteger,
            height.max(1) as NSUInteger,
            NO,
        );
        if descriptor.is_null() {
            return Err(PlatformError::Backend(String::from(
                "MTLTextureDescriptor (MSAA) returned nil",
            )));
        }
        msg_void_1(
            descriptor,
            sel(c"setTextureType:"),
            mtl::TEXTURE_TYPE_2D_MULTISAMPLE,
        );
        msg_void_1(descriptor, sel(c"setSampleCount:"), 4usize);
        msg_void_1(
            descriptor,
            sel(c"setUsage:"),
            mtl::TEXTURE_USAGE_RENDER_TARGET,
        );
        msg_void_1(descriptor, sel(c"setStorageMode:"), mtl::STORAGE_MODE_PRIVATE);
        ObjectPtr::from_owned(msg_id_1(
            device,
            sel(c"newTextureWithDescriptor:"),
            descriptor,
        ))
        .ok_or_else(|| {
            PlatformError::Backend(format!(
                "failed to allocate Metal 4x MSAA texture {width}x{height}"
            ))
        })
    }
}

/// Zero-initializes a 1x1 shared dummy 2D texture so unbound shader reads are deterministic.
pub(crate) fn zero_init_dummy_2d(texture: Id, bytes_per_row: usize) {
    const ZERO_PIXEL: [u8; 4] = [0u8; 4];
    let region = MTLRegion::make_2d(0, 0, 1, 1);
    unsafe {
        msg_metal_replace_region(
            texture,
            sel(c"replaceRegion:mipmapLevel:withBytes:bytesPerRow:"),
            region,
            0,
            ZERO_PIXEL.as_ptr().cast::<c_void>(),
            bytes_per_row,
        );
    }
}

/// Zero-initializes slice 0 of a 1x1x1 shared dummy 2D array texture.
pub(crate) fn zero_init_dummy_2d_array(texture: Id, bytes_per_row: usize) {
    const ZERO_PIXEL: [u8; 4] = [0u8; 4];
    let region = MTLRegion::make_2d(0, 0, 1, 1);
    unsafe {
        msg_metal_replace_region_slice(
            texture,
            sel(c"replaceRegion:mipmapLevel:slice:withBytes:bytesPerRow:bytesPerImage:"),
            region,
            0,
            0,
            ZERO_PIXEL.as_ptr().cast::<c_void>(),
            bytes_per_row,
            bytes_per_row,
        );
    }
}

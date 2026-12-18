// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `encode_backdrop_blur_passes` ports the backdrop blur downsample schedule,
// variance-adjusted sigma calculation, and pass setup from `MetalRenderer.EncodeBackdrop` /
// `EncodeBlurredRegion`, and `acquire_pooled_target` / `release_all_pooled_targets` port the
// 64px-granularity pooled offscreen target allocation, reuse, and 120-frame idle eviction logic
// from `MetalRenderer.AcquireTarget` / `ReleaseTargets`, in `src/Fuju.Apple/Metal/MetalRenderer.cs`
// of Fuju (https://github.com/eimsound/Fuju; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"),
// modified (translated from C# to Rust by the Cuju contributors) and remaining under the Apache
// License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other code in this file is offered under the
// MIT License. See `NOTICE` and section 1.5 of `THIRD-PARTY-NOTICES.md`.

//! Pure-Rust native iOS / iPadOS Metal 2.3+ renderer implementing [`cuju_platform::Renderer`].
//!
//! Architecture & safety guarantees:
//! - 12 compiled Metal pipelines (both `BGRA8Unorm` swapchain and `RGBA8Unorm` offscreen target
//!   variants) plus 4x MSAA stencil-then-cover path pipelines.
//! - Split-pass downsampled Gaussian backdrop blur (`endEncoding` -> downsample -> H/V blur ->
//!   resume pass with `MTLLoadActionLoad`).
//! - 3-frame `dispatch_semaphore_t` ring buffer guarded by RAII [`SemaphorePermit`] so early error
//!   returns NEVER leak semaphore permits.
//! - Every [`PendingUpload`] retains its own `staging: ObjectPtr`, so mid-frame staging buffer
//!   growth NEVER invalidates earlier staged uploads.
//! - `slot.last_command_buffer` is waited on before writing staging data into a reused slot.
//! - Straight-alpha [`TextureFormat::Rgba8`] uploads are premultiplied via [`premultiply_rgba8_into`].
//! - [`PooledTarget`] tracks `pixel_format` and sets an explicit `MTLViewport` matching the
//!   64px-aligned / active layer dimensions.
//! - `CAMetalLayer` reusable drawable partial damage redraw via [`DrawableDamageTracker`].

use core::ffi::{CStr, c_void};
use core::mem::size_of;
use core::ptr;

use bytemuck::{bytes_of, cast_slice};
use cuju_platform::{
    LayerComposite, PlatformError, Renderer, SceneData, SurfaceSize, TextureFormat, TextureId,
};

use crate::abi::{CGSize, MTLClearColor, MTLOrigin, MTLRegion, MTLScissorRect, MTLSize, MTLViewport, mtl};
use crate::damage::{DamagePlan, DrawableDamageTracker, PxRect};
use crate::objc::{
    AutoreleasePool, Id, NIL, ObjCBool, ObjectPtr, get_class, msg_send, nserror_description,
    nsstring_from_str, sel,
};
use crate::shaders::{
    BUFFER_INDEX_BLUR_UNIFORMS, BUFFER_INDEX_CLIPS, BUFFER_INDEX_COMPOSITE_UNIFORMS,
    BUFFER_INDEX_PATH_VERTICES, BUFFER_INDEX_SIZES, BUFFER_INDEX_UNIFORMS, BlurUniforms,
    CompositeUniforms, FRAMES_IN_FLIGHT, FrameBufferLayout, GENERATED_METALLIB, GENERATED_MSL,
    MIN_BUFFER_CAPACITY, MslBufferSizes, PreparedScene, PrimitiveKind, SAMPLER_INDEX_LINEAR,
    STAGING_ALIGNMENT, TARGET_IDLE_FRAMES, TEXTURE_INDEX_BACKDROP, TEXTURE_INDEX_BOUND,
    TEXTURE_INDEX_PATH_COVERAGE, TEXTURE_INDEX_PATH_PICTURES, Uniforms, align_target_dim, align_up,
    compute_blur_taps, premultiply_rgba8_into,
};

const MAX_TEXTURE_SIZE: u32 = 16_384;
const DISPATCH_TIME_FOREVER: u64 = u64::MAX;

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> Id;
}

unsafe extern "C" {
    static _NSConcreteStackBlock: c_void;

    fn dispatch_semaphore_create(value: isize) -> *mut c_void;
    fn dispatch_semaphore_wait(dsema: *mut c_void, timeout: u64) -> isize;
    fn dispatch_semaphore_signal(dsema: *mut c_void) -> isize;
    fn dispatch_retain(object: *mut c_void);
    fn dispatch_release(object: *mut c_void);
    fn dispatch_data_create(
        buffer: *const c_void,
        size: usize,
        queue: *mut c_void,
        destructor: *const c_void,
    ) -> *mut c_void;
}

// ---- RAII SemaphorePermit + Apple ABI Objective-C completion block ----

struct SemaphorePermit {
    semaphore: *mut c_void,
    released: bool,
}

impl SemaphorePermit {
    fn acquire(semaphore: *mut c_void) -> Self {
        unsafe {
            dispatch_semaphore_wait(semaphore, DISPATCH_TIME_FOREVER);
        }
        Self {
            semaphore,
            released: false,
        }
    }

    /// Transfers signaling responsibility to the GPU command buffer completion handler.
    fn disarm(mut self) {
        self.released = true;
    }
}

impl Drop for SemaphorePermit {
    fn drop(&mut self) {
        if !self.released && !self.semaphore.is_null() {
            unsafe {
                dispatch_semaphore_signal(self.semaphore);
            }
            self.released = true;
        }
    }
}

const BLOCK_HAS_COPY_DISPOSE: i32 = 1 << 25;

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
    copy_helper: extern "C" fn(*mut SemaphoreSignalBlock, *const SemaphoreSignalBlock),
    dispose_helper: extern "C" fn(*mut SemaphoreSignalBlock),
}

#[repr(C)]
struct SemaphoreSignalBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: extern "C" fn(*mut SemaphoreSignalBlock, Id),
    descriptor: *const BlockDescriptor,
    semaphore: *mut c_void,
}

static SIGNAL_BLOCK_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: size_of::<SemaphoreSignalBlock>(),
    copy_helper: signal_semaphore_block_copy,
    dispose_helper: signal_semaphore_block_dispose,
};

extern "C" fn signal_semaphore_block_copy(
    dst: *mut SemaphoreSignalBlock,
    src: *const SemaphoreSignalBlock,
) {
    if !dst.is_null() && !src.is_null() {
        let sem = unsafe { (*src).semaphore };
        unsafe { (*dst).semaphore = sem };
        if !sem.is_null() {
            unsafe { dispatch_retain(sem) };
        }
    }
}

extern "C" fn signal_semaphore_block_dispose(block: *mut SemaphoreSignalBlock) {
    if !block.is_null() {
        let sem = unsafe { (*block).semaphore };
        if !sem.is_null() {
            unsafe {
                (*block).semaphore = ptr::null_mut();
                dispatch_release(sem);
            }
        }
    }
}

extern "C" fn signal_semaphore_block_invoke(block: *mut SemaphoreSignalBlock, _cmd_buf: Id) {
    if !block.is_null() {
        let sem = unsafe { (*block).semaphore };
        if !sem.is_null() {
            unsafe {
                dispatch_semaphore_signal(sem);
            }
        }
    }
}

fn attach_semaphore_completion_handler(cmd_buf: Id, semaphore: *mut c_void) {
    let mut stack_block = SemaphoreSignalBlock {
        isa: &raw const _NSConcreteStackBlock,
        flags: BLOCK_HAS_COPY_DISPOSE,
        reserved: 0,
        invoke: signal_semaphore_block_invoke,
        descriptor: &raw const SIGNAL_BLOCK_DESCRIPTOR,
        semaphore,
    };
    unsafe {
        msg_send!(
            cmd_buf,
            sel(c"addCompletedHandler:"),
            (&raw mut stack_block).cast::<c_void>() => Id
            => ()
        );
    }
}

// ---- Internal GPU resource structs ----

struct TargetPipelines {
    pixel_format: usize,
    quad: ObjectPtr,
    mono_sprite: ObjectPtr,
    shadow: ObjectPtr,
    underline: ObjectPtr,
    poly_sprite: ObjectPtr,
    composite: ObjectPtr,
    path: ObjectPtr,
    blur: ObjectPtr,
    downsample: ObjectPtr,
    fill: ObjectPtr,
}

impl TargetPipelines {
    fn pipeline_for_kind(&self, kind: PrimitiveKind) -> Id {
        match kind {
            PrimitiveKind::Quad => self.quad.as_ptr(),
            PrimitiveKind::MonoSprite => self.mono_sprite.as_ptr(),
            PrimitiveKind::Shadow => self.shadow.as_ptr(),
            PrimitiveKind::Underline => self.underline.as_ptr(),
            PrimitiveKind::PolySprite => self.poly_sprite.as_ptr(),
            PrimitiveKind::Layer => self.composite.as_ptr(),
            PrimitiveKind::Path => self.path.as_ptr(),
        }
    }
}

#[derive(Default)]
struct FrameSlot {
    instances: Option<ObjectPtr>,
    instance_capacity: usize,
    staging: Option<ObjectPtr>,
    staging_capacity: usize,
    staging_used: usize,
    path_vertices: Option<ObjectPtr>,
    path_vertex_capacity: usize,
    last_command_buffer: Option<ObjectPtr>,
}

impl FrameSlot {
    fn wait_last_command_buffer(&mut self) {
        if let Some(cmd) = self.last_command_buffer.take() {
            let status = unsafe { msg_send!(cmd.as_ptr(), sel(c"status") => usize) };
            if status < mtl::COMMAND_BUFFER_STATUS_COMPLETED {
                unsafe { msg_send!(cmd.as_ptr(), sel(c"waitUntilCompleted") => ()) };
            }
        }
    }
}

struct TextureEntry {
    texture: ObjectPtr,
    width: u32,
    height: u32,
    format: TextureFormat,
    mipmapped: bool,
}

/// Staged upload holding its OWN retained `staging` `MTLBuffer` so mid-frame staging buffer
/// growth NEVER invalidates queued uploads.
struct PendingUpload {
    staging: ObjectPtr,
    texture: ObjectPtr,
    mipmapped: bool,
    offset: usize,
    bytes_per_row: usize,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

struct PooledTarget {
    texture: ObjectPtr,
    pixel_format: usize,
    allocated_width: u32,
    allocated_height: u32,
    last_used_frame: u64,
    in_use: bool,
}

struct PathTargets {
    coverage_array: ObjectPtr,
    msaa_color: ObjectPtr,
    msaa_stencil: ObjectPtr,
    width: u32,
    height: u32,
    layers: u32,
}

/// Native iOS / iPadOS Metal renderer implementing [`cuju_platform::Renderer`].
pub struct IosMetalRenderer {
    device: ObjectPtr,
    queue: ObjectPtr,
    linear_sampler: ObjectPtr,
    layer: Option<ObjectPtr>,
    surface_size: SurfaceSize,
    layer_pixel_format: usize,

    // 12 pipelines (10 color target pipelines for BGRA8/RGBA8 + 2 4x MSAA path pipelines)
    bgra8_pipelines: TargetPipelines,
    rgba8_pipelines: TargetPipelines,
    path_stencil_pipeline: ObjectPtr,
    path_cover_pipeline: ObjectPtr,
    stencil_non_zero_state: ObjectPtr,
    stencil_even_odd_state: ObjectPtr,
    stencil_cover_state: ObjectPtr,

    // 3-frame ring buffer paced by `dispatch_semaphore_t`
    frame_semaphore: *mut c_void,
    slots: [FrameSlot; FRAMES_IN_FLIGHT],
    slot_index: usize,
    frame_counter: u64,

    // Dummy textures for unused bindings
    dummy_2d_rgba: ObjectPtr,
    dummy_2d_array_r8: ObjectPtr,
    dummy_2d_array_rgba: ObjectPtr,

    // User textures & staged uploads
    textures: Vec<Option<TextureEntry>>,
    free_texture_ids: Vec<u32>,
    pending_uploads: Vec<PendingUpload>,

    // Pooled offscreen targets (layers & blur passes)
    pool_targets: Vec<PooledTarget>,
    layer_target_indices: Vec<Option<usize>>,

    // 4x MSAA path coverage resources
    path_targets: Option<PathTargets>,

    // Offscreen readback target + shared readback buffer
    offscreen_target: Option<ObjectPtr>,
    offscreen_size: SurfaceSize,
    readback_buffer: Option<ObjectPtr>,
    readback_capacity: usize,

    // Partial damage tracking for `CAMetalLayer` reusable drawables
    damage_tracker: DrawableDamageTracker,
    scratch_damage: Vec<PxRect>,

    // Reusable CPU-side scene preparation scratch
    prepared: PreparedScene,
}

impl IosMetalRenderer {
    /// Creates an offscreen-only Metal renderer supporting [`Renderer::render_to_pixels`] and all
    /// texture operations without a `CAMetalLayer`.
    pub fn new_offscreen() -> Result<Self, PlatformError> {
        Self::init(None, SurfaceSize { width: 0, height: 0 }, false)
    }

    /// Returns whether a UIKit `CAMetalLayer*` is currently configured as non-opaque (transparent),
    /// reflecting the owning window's active backdrop material and transparency configuration.
    ///
    /// # Safety
    /// `metal_layer` must be null or a valid live `CAMetalLayer*` pointer.
    pub unsafe fn layer_is_transparent(metal_layer: *mut c_void) -> bool {
        if metal_layer.is_null() {
            return false;
        }
        // Safety: caller guarantees `metal_layer` is a live `CALayer` / `CAMetalLayer` object,
        // which responds to `-[CALayer isOpaque]` returning `BOOL` (`ObjCBool`).
        let is_opaque = unsafe { msg_send!(metal_layer, sel(c"isOpaque") => ObjCBool) };
        !is_opaque
    }

    /// Creates a Metal renderer targeting a UIKit `CAMetalLayer*`.
    ///
    /// # Safety
    /// `metal_layer` must be a valid live `CAMetalLayer*` pointer.
    pub unsafe fn new_layer(
        metal_layer: *mut c_void,
        size: SurfaceSize,
        transparent: bool,
    ) -> Result<Self, PlatformError> {
        let retained = unsafe { ObjectPtr::from_retained(metal_layer) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("CAMetalLayer pointer is null"))
        })?;
        Self::init(Some(retained), size, transparent)
    }

    fn init(
        layer: Option<ObjectPtr>,
        size: SurfaceSize,
        transparent: bool,
    ) -> Result<Self, PlatformError> {
        let _pool = AutoreleasePool::push();
        let device_raw = unsafe { MTLCreateSystemDefaultDevice() };
        let device = unsafe { ObjectPtr::from_owned(device_raw) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from(
                "MTLCreateSystemDefaultDevice returned nil",
            ))
        })?;

        let queue_raw = unsafe { msg_send!(device.as_ptr(), sel(c"newCommandQueue") => Id) };
        let queue = unsafe { ObjectPtr::from_owned(queue_raw) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("newCommandQueue returned nil"))
        })?;

        let library = create_shader_library(device.as_ptr())?;
        let linear_sampler = create_linear_sampler(device.as_ptr())?;

        let bgra8_pipelines = build_target_pipelines(
            device.as_ptr(),
            library.as_ptr(),
            mtl::PIXEL_FORMAT_BGRA8_UNORM,
        )?;
        let rgba8_pipelines = build_target_pipelines(
            device.as_ptr(),
            library.as_ptr(),
            mtl::PIXEL_FORMAT_RGBA8_UNORM,
        )?;
        let (
            path_stencil_pipeline,
            path_cover_pipeline,
            stencil_non_zero_state,
            stencil_even_odd_state,
            stencil_cover_state,
        ) = build_path_msaa_pipelines(device.as_ptr(), library.as_ptr())?;

        let layer_pixel_format = mtl::PIXEL_FORMAT_BGRA8_UNORM;
        if let Some(ref ml) = layer {
            unsafe {
                msg_send!(ml.as_ptr(), sel(c"setDevice:"), device.as_ptr() => Id => ());
                msg_send!(ml.as_ptr(), sel(c"setPixelFormat:"), layer_pixel_format => usize => ());
                // Backdrop blur reads the drawable texture, so framebufferOnly must be NO.
                msg_send!(ml.as_ptr(), sel(c"setFramebufferOnly:"), false => ObjCBool => ());
                msg_send!(ml.as_ptr(), sel(c"setOpaque:"), !transparent => ObjCBool => ());
                if size.width > 0 && size.height > 0 {
                    msg_send!(
                        ml.as_ptr(),
                        sel(c"setDrawableSize:"),
                        CGSize::new(f64::from(size.width), f64::from(size.height)) => CGSize
                        => ()
                    );
                }
            }
        }

        let dummy_2d_rgba = create_texture_2d(
            device.as_ptr(),
            mtl::PIXEL_FORMAT_RGBA8_UNORM,
            1,
            1,
            false,
            mtl::TEXTURE_USAGE_SHADER_READ,
            mtl::STORAGE_MODE_SHARED,
        )?;
        let dummy_2d_array_r8 = create_texture_2d_array(
            device.as_ptr(),
            mtl::PIXEL_FORMAT_R8_UNORM,
            1,
            1,
            1,
            mtl::TEXTURE_USAGE_SHADER_READ,
            mtl::STORAGE_MODE_SHARED,
        )?;
        let dummy_2d_array_rgba = create_texture_2d_array(
            device.as_ptr(),
            mtl::PIXEL_FORMAT_RGBA8_UNORM,
            1,
            1,
            1,
            mtl::TEXTURE_USAGE_SHADER_READ,
            mtl::STORAGE_MODE_SHARED,
        )?;
        zero_init_dummy_2d(dummy_2d_rgba.as_ptr(), 4);
        zero_init_dummy_2d_array(dummy_2d_array_r8.as_ptr(), 1);
        zero_init_dummy_2d_array(dummy_2d_array_rgba.as_ptr(), 4);

        let frame_semaphore = unsafe { dispatch_semaphore_create(FRAMES_IN_FLIGHT as isize) };
        if frame_semaphore.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "dispatch_semaphore_create failed",
            )));
        }

        Ok(Self {
            device,
            queue,
            linear_sampler,
            layer,
            surface_size: size,
            layer_pixel_format,
            bgra8_pipelines,
            rgba8_pipelines,
            path_stencil_pipeline,
            path_cover_pipeline,
            stencil_non_zero_state,
            stencil_even_odd_state,
            stencil_cover_state,
            frame_semaphore,
            slots: std::array::from_fn(|_| FrameSlot::default()),
            slot_index: 0,
            frame_counter: 0,
            dummy_2d_rgba,
            dummy_2d_array_r8,
            dummy_2d_array_rgba,
            textures: vec![None], // slot 0 reserved for TextureId::INVALID
            free_texture_ids: Vec::new(),
            pending_uploads: Vec::new(),
            pool_targets: Vec::new(),
            layer_target_indices: Vec::new(),
            path_targets: None,
            offscreen_target: None,
            offscreen_size: SurfaceSize {
                width: 0,
                height: 0,
            },
            readback_buffer: None,
            readback_capacity: 0,
            damage_tracker: DrawableDamageTracker::new(),
            scratch_damage: Vec::new(),
            prepared: PreparedScene::default(),
        })
    }

    fn pipelines_for_format(&self, pixel_format: usize) -> &TargetPipelines {
        if pixel_format == self.bgra8_pipelines.pixel_format {
            &self.bgra8_pipelines
        } else {
            debug_assert_eq!(pixel_format, self.rgba8_pipelines.pixel_format);
            &self.rgba8_pipelines
        }
    }

    fn ensure_slot_instance_buffer(
        device: Id,
        slot: &mut FrameSlot,
        needed_bytes: usize,
    ) -> Result<Id, PlatformError> {
        let required = needed_bytes.max(MIN_BUFFER_CAPACITY);
        if slot.instances.is_none() || slot.instance_capacity < required {
            let cap = required.next_power_of_two();
            let buf = create_shared_buffer(device, cap, true)?;
            slot.instances = Some(buf);
            slot.instance_capacity = cap;
        }
        Ok(slot
            .instances
            .as_ref()
            .expect("instance buffer initialized")
            .as_ptr())
    }

    fn ensure_slot_path_vertex_buffer(
        device: Id,
        slot: &mut FrameSlot,
        needed_bytes: usize,
    ) -> Result<Id, PlatformError> {
        let required = needed_bytes.max(MIN_BUFFER_CAPACITY);
        if slot.path_vertices.is_none() || slot.path_vertex_capacity < required {
            let cap = required.next_power_of_two();
            let buf = create_shared_buffer(device, cap, true)?;
            slot.path_vertices = Some(buf);
            slot.path_vertex_capacity = cap;
        }
        Ok(slot
            .path_vertices
            .as_ref()
            .expect("path vertex buffer initialized")
            .as_ptr())
    }

    fn allocate_staging_region(
        &mut self,
        bytes: usize,
    ) -> Result<(ObjectPtr, usize, *mut u8), PlatformError> {
        let slot = &mut self.slots[self.slot_index];
        // Wait for any previous GPU submission referencing this slot before writing staging bytes.
        slot.wait_last_command_buffer();

        let aligned_start = align_up(slot.staging_used, STAGING_ALIGNMENT);
        let needed_end = aligned_start.checked_add(bytes).ok_or_else(|| {
            PlatformError::InvalidArgument(String::from("staging buffer size overflow"))
        })?;

        if slot.staging.is_none() || slot.staging_capacity < needed_end {
            // Allocate a brand-new larger buffer; earlier `PendingUpload` entries keep their
            // own retained `staging: ObjectPtr`, so replacing `slot.staging` is 100% sound.
            let cap = bytes.max(MIN_BUFFER_CAPACITY).next_power_of_two();
            let new_buf = create_shared_buffer(self.device.as_ptr(), cap, true)?;
            slot.staging = Some(new_buf);
            slot.staging_capacity = cap;
            slot.staging_used = 0;
        }

        let offset = align_up(slot.staging_used, STAGING_ALIGNMENT);
        let buf = slot
            .staging
            .as_ref()
            .expect("staging buffer initialized")
            .clone();
        let contents = unsafe { msg_send!(buf.as_ptr(), sel(c"contents") => *mut u8) };
        if contents.is_null() {
            return Err(PlatformError::Backend(String::from(
                "MTLBuffer.contents returned null",
            )));
        }
        slot.staging_used = offset + bytes;
        let ptr = unsafe { contents.add(offset) };
        Ok((buf, offset, ptr))
    }

    fn flush_pending_uploads(&mut self, cmd_buf: Id) {
        if self.pending_uploads.is_empty() {
            return;
        }
        let blit = unsafe { msg_send!(cmd_buf, sel(c"blitCommandEncoder") => Id) };
        if blit.is_null() {
            self.pending_uploads.clear();
            return;
        }
        for up in self.pending_uploads.drain(..) {
            let src_size = MTLSize {
                width: up.width as usize,
                height: up.height as usize,
                depth: 1,
            };
            let dst_origin = MTLOrigin {
                x: up.x as usize,
                y: up.y as usize,
                z: 0,
            };
            unsafe {
                msg_send!(
                    blit,
                    sel(c"copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:"),
                    up.staging.as_ptr() => Id,
                    up.offset => usize,
                    up.bytes_per_row => usize,
                    up.bytes_per_row * (up.height as usize) => usize,
                    src_size => MTLSize,
                    up.texture.as_ptr() => Id,
                    0usize => usize,
                    0usize => usize,
                    dst_origin => MTLOrigin
                    => ()
                );
                if up.mipmapped {
                    msg_send!(
                        blit,
                        sel(c"generateMipmapsForTexture:"),
                        up.texture.as_ptr() => Id
                        => ()
                    );
                }
            }
        }
        unsafe { msg_send!(blit, sel(c"endEncoding") => ()) };
    }

    fn acquire_pooled_target(
        &mut self,
        width: u32,
        height: u32,
        pixel_format: usize,
    ) -> Result<usize, PlatformError> {
        let req_w = align_target_dim(width, MAX_TEXTURE_SIZE);
        let req_h = align_target_dim(height, MAX_TEXTURE_SIZE);
        for (idx, t) in self.pool_targets.iter_mut().enumerate() {
            if !t.in_use
                && t.pixel_format == pixel_format
                && t.allocated_width == req_w
                && t.allocated_height == req_h
            {
                t.in_use = true;
                t.last_used_frame = self.frame_counter;
                return Ok(idx);
            }
        }

        let tex = create_texture_2d(
            self.device.as_ptr(),
            pixel_format,
            req_w,
            req_h,
            false,
            mtl::TEXTURE_USAGE_SHADER_READ | mtl::TEXTURE_USAGE_RENDER_TARGET,
            mtl::STORAGE_MODE_PRIVATE,
        )?;
        let idx = self.pool_targets.len();
        self.pool_targets.push(PooledTarget {
            texture: tex,
            pixel_format,
            allocated_width: req_w,
            allocated_height: req_h,
            last_used_frame: self.frame_counter,
            in_use: true,
        });
        Ok(idx)
    }

    fn release_all_pooled_targets(&mut self) {
        let cur = self.frame_counter;
        for t in &mut self.pool_targets {
            t.in_use = false;
        }
        self.pool_targets
            .retain(|t| cur.saturating_sub(t.last_used_frame) <= TARGET_IDLE_FRAMES);
    }

    fn ensure_path_targets(&mut self) -> Result<(), PlatformError> {
        let width = self.prepared.path_texture_width;
        let height = self.prepared.path_texture_height;
        let layers = self.prepared.path_texture_layers;
        if width == 0 || height == 0 || layers == 0 {
            return Ok(());
        }
        let needs_recreate = self.path_targets.as_ref().is_none_or(|targets| {
            targets.width < width || targets.height < height || targets.layers < layers
        });
        if !needs_recreate {
            return Ok(());
        }

        let coverage_array = create_texture_2d_array(
            self.device.as_ptr(),
            mtl::PIXEL_FORMAT_R8_UNORM,
            width,
            height,
            layers,
            mtl::TEXTURE_USAGE_SHADER_READ | mtl::TEXTURE_USAGE_RENDER_TARGET,
            mtl::STORAGE_MODE_PRIVATE,
        )?;
        let msaa_color = create_texture_2d_msaa(
            self.device.as_ptr(),
            mtl::PIXEL_FORMAT_R8_UNORM,
            width,
            height,
            4,
        )?;
        let msaa_stencil = create_texture_2d_msaa(
            self.device.as_ptr(),
            mtl::PIXEL_FORMAT_STENCIL8,
            width,
            height,
            4,
        )?;
        self.path_targets = Some(PathTargets {
            coverage_array,
            msaa_color,
            msaa_stencil,
            width,
            height,
            layers,
        });
        Ok(())
    }

    fn encode_path_coverage_passes(
        &mut self,
        cmd_buf: Id,
        vertex_buf: Id,
    ) -> Result<(), PlatformError> {
        if self.prepared.path_draws.is_empty() {
            return Ok(());
        }
        self.ensure_path_targets()?;
        let Some(ref pt) = self.path_targets else {
            return Ok(());
        };

        let rpd_cls = get_class(c"MTLRenderPassDescriptor");
        for layer_index in 0..self.prepared.path_texture_layers {
            let has_draws = self
                .prepared
                .path_draws
                .iter()
                .any(|draw| draw.layer == layer_index);
            if !has_draws {
                continue;
            }

            let rpd = unsafe { msg_send!(rpd_cls, sel(c"renderPassDescriptor") => Id) };
            let color_atts = unsafe { msg_send!(rpd, sel(c"colorAttachments") => Id) };
            let color0 = unsafe { msg_send!(color_atts, sel(c"objectAtIndexedSubscript:"), 0usize => usize => Id) };
            let stencil_att = unsafe { msg_send!(rpd, sel(c"stencilAttachment") => Id) };

            unsafe {
                msg_send!(color0, sel(c"setTexture:"), pt.msaa_color.as_ptr() => Id => ());
                msg_send!(color0, sel(c"setResolveTexture:"), pt.coverage_array.as_ptr() => Id => ());
                msg_send!(color0, sel(c"setResolveSlice:"), layer_index as usize => usize => ());
                msg_send!(color0, sel(c"setLoadAction:"), mtl::LOAD_ACTION_CLEAR => usize => ());
                msg_send!(color0, sel(c"setStoreAction:"), mtl::STORE_ACTION_MULTISAMPLE_RESOLVE => usize => ());
                msg_send!(color0, sel(c"setClearColor:"), MTLClearColor::new(0.0, 0.0, 0.0, 0.0) => MTLClearColor => ());

                msg_send!(stencil_att, sel(c"setTexture:"), pt.msaa_stencil.as_ptr() => Id => ());
                msg_send!(stencil_att, sel(c"setLoadAction:"), mtl::LOAD_ACTION_CLEAR => usize => ());
                msg_send!(stencil_att, sel(c"setStoreAction:"), mtl::STORE_ACTION_DONT_CARE => usize => ());
                msg_send!(stencil_att, sel(c"setClearStencil:"), 0u32 => u32 => ());
            }

            let enc = unsafe {
                msg_send!(cmd_buf, sel(c"renderCommandEncoderWithDescriptor:"), rpd => Id => Id)
            };
            if enc.is_null() {
                return Err(PlatformError::Backend(String::from(
                    "path coverage renderCommandEncoderWithDescriptor returned nil",
                )));
            }

            let vp = MTLViewport {
                origin_x: 0.0,
                origin_y: 0.0,
                width: f64::from(pt.width),
                height: f64::from(pt.height),
                znear: 0.0,
                zfar: 1.0,
            };
            let uniforms = Uniforms {
                viewport: [pt.width as f32, pt.height as f32],
                clip_count: 1,
                reserved: 0,
                origin: [0.0, 0.0],
                reserved1: [0.0, 0.0],
            };
            unsafe {
                msg_send!(enc, sel(c"setViewport:"), vp => MTLViewport => ());
                msg_send!(
                    enc,
                    sel(c"setVertexBytes:length:atIndex:"),
                    bytes_of(&uniforms).as_ptr().cast::<c_void>() => *const c_void,
                    size_of::<Uniforms>() => usize,
                    BUFFER_INDEX_UNIFORMS => usize
                    => ()
                );
                msg_send!(
                    enc,
                    sel(c"setVertexBuffer:offset:atIndex:"),
                    vertex_buf => Id,
                    0usize => usize,
                    BUFFER_INDEX_PATH_VERTICES => usize
                    => ()
                );
            }

            for draw in &self.prepared.path_draws {
                if draw.layer != layer_index {
                    continue;
                }
                let sc = MTLScissorRect {
                    x: draw.scissor.x.max(0) as usize,
                    y: draw.scissor.y.max(0) as usize,
                    width: draw.scissor.width.max(1) as usize,
                    height: draw.scissor.height.max(1) as usize,
                };
                let stencil_state = if draw.even_odd {
                    self.stencil_even_odd_state.as_ptr()
                } else {
                    self.stencil_non_zero_state.as_ptr()
                };
                unsafe {
                    msg_send!(enc, sel(c"setScissorRect:"), sc => MTLScissorRect => ());
                    msg_send!(
                        enc,
                        sel(c"setRenderPipelineState:"),
                        self.path_stencil_pipeline.as_ptr() => Id
                        => ()
                    );
                    msg_send!(enc, sel(c"setDepthStencilState:"), stencil_state => Id => ());
                    msg_send!(
                        enc,
                        sel(c"drawPrimitives:vertexStart:vertexCount:"),
                        mtl::PRIMITIVE_TYPE_TRIANGLE => usize,
                        draw.vertex_start as usize => usize,
                        draw.vertex_count as usize => usize
                        => ()
                    );

                    // Cover pass resolves non-zero stencil pixels into coverage mask and clears stencil.
                    msg_send!(
                        enc,
                        sel(c"setRenderPipelineState:"),
                        self.path_cover_pipeline.as_ptr() => Id
                        => ()
                    );
                    msg_send!(
                        enc,
                        sel(c"setDepthStencilState:"),
                        self.stencil_cover_state.as_ptr() => Id
                        => ()
                    );
                    msg_send!(
                        enc,
                        sel(c"drawPrimitives:vertexStart:vertexCount:"),
                        mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP => usize,
                        0usize => usize,
                        4usize => usize
                        => ()
                    );
                }
            }

            unsafe { msg_send!(enc, sel(c"endEncoding") => ()) };
        }
        Ok(())
    }

    fn upload_prepared_buffers(
        &mut self,
    ) -> Result<(Id, Option<Id>, FrameBufferLayout), PlatformError> {
        let layout = FrameBufferLayout::compute(&self.prepared);
        let slot = &mut self.slots[self.slot_index];
        slot.wait_last_command_buffer();
        slot.staging_used = 0;

        let inst_buf =
            Self::ensure_slot_instance_buffer(self.device.as_ptr(), slot, layout.total_bytes)?;
        let base_ptr = unsafe { msg_send!(inst_buf, sel(c"contents") => *mut u8) };
        if base_ptr.is_null() {
            return Err(PlatformError::Backend(String::from(
                "instance MTLBuffer.contents returned null",
            )));
        }
        // Zero buffer prefix for sentinel elements of any empty arrays.
        unsafe { ptr::write_bytes(base_ptr, 0, layout.total_bytes) };

        let copy_slice = |offset: usize, bytes: &[u8]| {
            if !bytes.is_empty() {
                unsafe {
                    ptr::copy_nonoverlapping(bytes.as_ptr(), base_ptr.add(offset), bytes.len());
                }
            }
        };

        copy_slice(layout.clips_offset, cast_slice(&self.prepared.clips));
        copy_slice(layout.quads_offset, cast_slice(&self.prepared.quads));
        copy_slice(
            layout.mono_sprites_offset,
            cast_slice(&self.prepared.monochrome_sprites),
        );
        copy_slice(layout.shadows_offset, cast_slice(&self.prepared.shadows));
        copy_slice(
            layout.underlines_offset,
            cast_slice(&self.prepared.underlines),
        );
        copy_slice(
            layout.poly_sprites_offset,
            cast_slice(&self.prepared.polychrome_sprites),
        );
        copy_slice(layout.composites_offset, cast_slice(&self.prepared.layers));
        copy_slice(
            layout.paths_offset,
            cast_slice(&self.prepared.gpu_path_fills),
        );

        let path_vbuf = if !self.prepared.path_vertices_xy.is_empty() {
            let bytes: &[u8] = cast_slice(&self.prepared.path_vertices_xy);
            let vb = Self::ensure_slot_path_vertex_buffer(self.device.as_ptr(), slot, bytes.len())?;
            let vp = unsafe { msg_send!(vb, sel(c"contents") => *mut u8) };
            if !vp.is_null() {
                unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), vp, bytes.len()) };
            }
            Some(vb)
        } else {
            None
        };

        Ok((inst_buf, path_vbuf, layout))
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_scene_into_target(
        &mut self,
        cmd_buf: Id,
        target_tex: Id,
        target_size: SurfaceSize,
        target_format: usize,
        clear_rgba: [f32; 4],
        damage_plan: DamagePlan,
        inst_buf: Id,
        layout: FrameBufferLayout,
    ) -> Result<(), PlatformError> {
        let result = self.encode_scene_into_target_inner(
            cmd_buf,
            target_tex,
            target_size,
            target_format,
            clear_rgba,
            damage_plan,
            inst_buf,
            layout,
        );
        self.release_all_pooled_targets();
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_scene_into_target_inner(
        &mut self,
        cmd_buf: Id,
        target_tex: Id,
        target_size: SurfaceSize,
        target_format: usize,
        clear_rgba: [f32; 4],
        damage_plan: DamagePlan,
        inst_buf: Id,
        layout: FrameBufferLayout,
    ) -> Result<(), PlatformError> {
        let layer_count = self.prepared.layer_plans.len();
        self.layer_target_indices.clear();
        self.layer_target_indices.resize(layer_count, None);

        // Render child offscreen layers bottom-up (highest layer index down to 1).
        for layer_idx in (1..layer_count).rev() {
            let plan = self.prepared.layer_plans[layer_idx];
            if plan.rect.is_empty() || plan.batch_count == 0 {
                continue;
            }
            let pool_idx = self.acquire_pooled_target(
                plan.rect.width as u32,
                plan.rect.height as u32,
                mtl::PIXEL_FORMAT_RGBA8_UNORM,
            )?;
            self.layer_target_indices[layer_idx] = Some(pool_idx);
            let layer_tex = self.pool_targets[pool_idx].texture.as_ptr();
            let layer_w = self.pool_targets[pool_idx].allocated_width;
            let layer_h = self.pool_targets[pool_idx].allocated_height;
            self.encode_layer_pass(
                cmd_buf,
                layer_idx,
                layer_tex,
                layer_w,
                layer_h,
                mtl::PIXEL_FORMAT_RGBA8_UNORM,
                plan.rect,
                [0.0, 0.0, 0.0, 0.0],
                DamagePlan::Full,
                &[],
                inst_buf,
                layout,
            )?;
        }

        // Render root layer 0 into the destination target (swapchain drawable or offscreen RGBA8).
        let damage_rects = self.scratch_damage.clone();
        self.encode_layer_pass(
            cmd_buf,
            0,
            target_tex,
            target_size.width,
            target_size.height,
            target_format,
            PxRect::from_surface(target_size),
            clear_rgba,
            damage_plan,
            &damage_rects,
            inst_buf,
            layout,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_layer_pass(
        &mut self,
        cmd_buf: Id,
        layer_idx: usize,
        target_tex: Id,
        target_alloc_w: u32,
        target_alloc_h: u32,
        target_format: usize,
        layer_rect: PxRect,
        clear_rgba: [f32; 4],
        damage_plan: DamagePlan,
        damage_rects: &[PxRect],
        inst_buf: Id,
        layout: FrameBufferLayout,
    ) -> Result<(), PlatformError> {
        let plan = self.prepared.layer_plans[layer_idx];
        let batches: Vec<_> =
            self.prepared.batches[plan.batch_start..plan.batch_start + plan.batch_count].to_vec();

        let partial_rects: Vec<PxRect> = if damage_plan == DamagePlan::Partial {
            if damage_rects.is_empty() {
                return Ok(());
            }
            damage_rects.to_vec()
        } else {
            vec![PxRect::new(0, 0, layer_rect.width, layer_rect.height)]
        };

        let clear_premul = [
            clear_rgba[0] * clear_rgba[3],
            clear_rgba[1] * clear_rgba[3],
            clear_rgba[2] * clear_rgba[3],
            clear_rgba[3],
        ];

        let mut enc = begin_color_pass(
            cmd_buf,
            target_tex,
            if damage_plan == DamagePlan::Full {
                mtl::LOAD_ACTION_CLEAR
            } else {
                mtl::LOAD_ACTION_LOAD
            },
            clear_premul,
        )?;

        let viewport_w = layer_rect.width.max(1) as u32;
        let viewport_h = layer_rect.height.max(1) as u32;
        let uniforms = Uniforms {
            viewport: [viewport_w as f32, viewport_h as f32],
            clip_count: self.prepared.clips.len() as u32,
            reserved: 0,
            origin: [layer_rect.x as f32, layer_rect.y as f32],
            reserved1: [0.0, 0.0],
        };

        let setup_pass_state = |encoder: Id,
                                uniforms: &Uniforms,
                                sizes: &MslBufferSizes,
                                inst_buf: Id,
                                layout: FrameBufferLayout,
                                linear_sampler: Id,
                                vp_w: u32,
                                vp_h: u32| {
            let vp = MTLViewport {
                origin_x: 0.0,
                origin_y: 0.0,
                width: f64::from(vp_w),
                height: f64::from(vp_h),
                znear: 0.0,
                zfar: 1.0,
            };
            unsafe {
                msg_send!(encoder, sel(c"setViewport:"), vp => MTLViewport => ());
                msg_send!(
                    encoder,
                    sel(c"setVertexBytes:length:atIndex:"),
                    bytes_of(uniforms).as_ptr().cast::<c_void>() => *const c_void,
                    size_of::<Uniforms>() => usize,
                    BUFFER_INDEX_UNIFORMS => usize
                    => ()
                );
                msg_send!(
                    encoder,
                    sel(c"setFragmentBytes:length:atIndex:"),
                    bytes_of(uniforms).as_ptr().cast::<c_void>() => *const c_void,
                    size_of::<Uniforms>() => usize,
                    BUFFER_INDEX_UNIFORMS => usize
                    => ()
                );
                msg_send!(
                    encoder,
                    sel(c"setVertexBytes:length:atIndex:"),
                    bytes_of(sizes).as_ptr().cast::<c_void>() => *const c_void,
                    size_of::<MslBufferSizes>() => usize,
                    BUFFER_INDEX_SIZES => usize
                    => ()
                );
                msg_send!(
                    encoder,
                    sel(c"setFragmentBytes:length:atIndex:"),
                    bytes_of(sizes).as_ptr().cast::<c_void>() => *const c_void,
                    size_of::<MslBufferSizes>() => usize,
                    BUFFER_INDEX_SIZES => usize
                    => ()
                );
                msg_send!(
                    encoder,
                    sel(c"setVertexBuffer:offset:atIndex:"),
                    inst_buf => Id,
                    layout.clips_offset => usize,
                    BUFFER_INDEX_CLIPS => usize
                    => ()
                );
                msg_send!(
                    encoder,
                    sel(c"setFragmentBuffer:offset:atIndex:"),
                    inst_buf => Id,
                    layout.clips_offset => usize,
                    BUFFER_INDEX_CLIPS => usize
                    => ()
                );
                msg_send!(
                    encoder,
                    sel(c"setFragmentSamplerState:atIndex:"),
                    linear_sampler => Id,
                    SAMPLER_INDEX_LINEAR => usize
                    => ()
                );
            }
        };

        setup_pass_state(
            enc,
            &uniforms,
            &layout.sizes,
            inst_buf,
            layout,
            self.linear_sampler.as_ptr(),
            viewport_w,
            viewport_h,
        );

        // On Partial damage redraw, clear each damaged scissor rect via `fill_fragment` before drawing.
        if damage_plan == DamagePlan::Partial {
            let mut fill_u = BlurUniforms::default();
            fill_u.taps[0] = clear_premul;
            let fill_pipe = self.pipelines_for_format(target_format).fill.as_ptr();
            unsafe {
                msg_send!(enc, sel(c"setRenderPipelineState:"), fill_pipe => Id => ());
                msg_send!(
                    enc,
                    sel(c"setFragmentBytes:length:atIndex:"),
                    bytes_of(&fill_u).as_ptr().cast::<c_void>() => *const c_void,
                    size_of::<BlurUniforms>() => usize,
                    BUFFER_INDEX_BLUR_UNIFORMS => usize
                    => ()
                );
            }
            for &r in &partial_rects {
                let sc = clamp_scissor(r, target_alloc_w, target_alloc_h);
                if sc.width == 0 || sc.height == 0 {
                    continue;
                }
                unsafe {
                    msg_send!(enc, sel(c"setScissorRect:"), sc => MTLScissorRect => ());
                    msg_send!(
                        enc,
                        sel(c"drawPrimitives:vertexStart:vertexCount:"),
                        mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP => usize,
                        0usize => usize,
                        4usize => usize
                        => ()
                    );
                }
            }
        }

        for batch in &batches {
            if batch.kind == PrimitiveKind::Layer {
                let comp = self.prepared.layers[batch.first_instance as usize];
                let mut backdrop_pool_idx: Option<usize> = None;
                let mut backdrop_rect = [0.0f32; 4];
                let mut backdrop_size = [1.0f32, 1.0f32];

                // Split-pass downsampled Gaussian backdrop blur:
                // 1) end current render pass so `target_tex` is readable,
                // 2) downsample + H-blur + V-blur into pooled targets,
                // 3) resume render pass with `MTLLoadActionLoad`.
                if (comp.flags & LayerComposite::BACKDROP_FLAG) != 0 {
                    unsafe { msg_send!(enc, sel(c"endEncoding") => ()) };

                    let (b_idx, b_rect, b_size) = self.encode_backdrop_blur_passes(
                        cmd_buf,
                        target_tex,
                        target_alloc_w,
                        target_alloc_h,
                        layer_rect,
                        &comp,
                    )?;
                    backdrop_pool_idx = Some(b_idx);
                    backdrop_rect = b_rect;
                    backdrop_size = b_size;

                    enc = begin_color_pass(cmd_buf, target_tex, mtl::LOAD_ACTION_LOAD, clear_premul)?;
                    setup_pass_state(
                        enc,
                        &uniforms,
                        &layout.sizes,
                        inst_buf,
                        layout,
                        self.linear_sampler.as_ptr(),
                        viewport_w,
                        viewport_h,
                    );
                }

                let src_layer = comp.source as usize;
                let content_pool_idx = self
                    .layer_target_indices
                    .get(src_layer)
                    .copied()
                    .flatten();
                let content_tex = content_pool_idx.map_or(self.dummy_2d_rgba.as_ptr(), |idx| {
                    self.pool_targets[idx].texture.as_ptr()
                });
                let content_rect = if content_pool_idx.is_some() {
                    let content_px = self
                        .prepared
                        .layer_plans
                        .get(src_layer)
                        .map_or(PxRect::default(), |p| p.rect);
                    [
                        content_px.x as f32,
                        content_px.y as f32,
                        content_px.width.max(0) as f32,
                        content_px.height.max(0) as f32,
                    ]
                } else {
                    [0.0; 4]
                };
                let backdrop_tex = backdrop_pool_idx.map_or(self.dummy_2d_rgba.as_ptr(), |idx| {
                    self.pool_targets[idx].texture.as_ptr()
                });

                let comp_u = CompositeUniforms {
                    content_rect,
                    backdrop_rect,
                    backdrop_size,
                    reserved: [0.0, 0.0],
                };

                let pipe = self.pipelines_for_format(target_format).composite.as_ptr();
                let buf_slot = PrimitiveKind::Layer.metal_buffer_index();
                let buf_off = layout.offset_for_kind(PrimitiveKind::Layer);
                unsafe {
                    msg_send!(enc, sel(c"setRenderPipelineState:"), pipe => Id => ());
                    msg_send!(
                        enc,
                        sel(c"setVertexBuffer:offset:atIndex:"),
                        inst_buf => Id,
                        buf_off => usize,
                        buf_slot => usize
                        => ()
                    );
                    msg_send!(
                        enc,
                        sel(c"setFragmentBuffer:offset:atIndex:"),
                        inst_buf => Id,
                        buf_off => usize,
                        buf_slot => usize
                        => ()
                    );
                    msg_send!(
                        enc,
                        sel(c"setFragmentBytes:length:atIndex:"),
                        bytes_of(&comp_u).as_ptr().cast::<c_void>() => *const c_void,
                        size_of::<CompositeUniforms>() => usize,
                        BUFFER_INDEX_COMPOSITE_UNIFORMS => usize
                        => ()
                    );
                    msg_send!(
                        enc,
                        sel(c"setFragmentTexture:atIndex:"),
                        content_tex => Id,
                        TEXTURE_INDEX_BOUND => usize
                        => ()
                    );
                    msg_send!(
                        enc,
                        sel(c"setFragmentTexture:atIndex:"),
                        backdrop_tex => Id,
                        TEXTURE_INDEX_BACKDROP => usize
                        => ()
                    );
                }
                for &r in &partial_rects {
                    let sc = clamp_scissor(r, target_alloc_w, target_alloc_h);
                    if sc.width == 0 || sc.height == 0 {
                        continue;
                    }
                    unsafe {
                        msg_send!(enc, sel(c"setScissorRect:"), sc => MTLScissorRect => ());
                        msg_send!(
                            enc,
                            sel(c"drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:"),
                            mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP => usize,
                            0usize => usize,
                            4usize => usize,
                            1usize => usize,
                            batch.first_instance as usize => usize
                            => ()
                        );
                    }
                }
                if let Some(b_idx) = backdrop_pool_idx {
                    self.pool_targets[b_idx].in_use = false;
                }
                continue;
            }

            let pipe = self
                .pipelines_for_format(target_format)
                .pipeline_for_kind(batch.kind);
            let buf_slot = batch.kind.metal_buffer_index();
            let buf_off = layout.offset_for_kind(batch.kind);
            unsafe {
                msg_send!(enc, sel(c"setRenderPipelineState:"), pipe => Id => ());
                msg_send!(
                    enc,
                    sel(c"setVertexBuffer:offset:atIndex:"),
                    inst_buf => Id,
                    buf_off => usize,
                    buf_slot => usize
                    => ()
                );
                msg_send!(
                    enc,
                    sel(c"setFragmentBuffer:offset:atIndex:"),
                    inst_buf => Id,
                    buf_off => usize,
                    buf_slot => usize
                    => ()
                );
            }

            match batch.kind {
                PrimitiveKind::MonoSprite | PrimitiveKind::PolySprite => {
                    let tex = self
                        .textures
                        .get(batch.texture_id as usize)
                        .and_then(|e| e.as_ref())
                        .map_or(self.dummy_2d_rgba.as_ptr(), |e| e.texture.as_ptr());
                    unsafe {
                        msg_send!(
                            enc,
                            sel(c"setFragmentTexture:atIndex:"),
                            tex => Id,
                            TEXTURE_INDEX_BOUND => usize
                            => ()
                        );
                    }
                }
                PrimitiveKind::Path => {
                    let cov = self
                        .path_targets
                        .as_ref()
                        .map_or(self.dummy_2d_array_r8.as_ptr(), |pt| {
                            pt.coverage_array.as_ptr()
                        });
                    unsafe {
                        msg_send!(
                            enc,
                            sel(c"setFragmentTexture:atIndex:"),
                            cov => Id,
                            TEXTURE_INDEX_PATH_COVERAGE => usize
                            => ()
                        );
                        msg_send!(
                            enc,
                            sel(c"setFragmentTexture:atIndex:"),
                            self.dummy_2d_array_rgba.as_ptr() => Id,
                            TEXTURE_INDEX_PATH_PICTURES => usize
                            => ()
                        );
                    }
                }
                _ => {}
            }

            for &r in &partial_rects {
                let sc = clamp_scissor(r, target_alloc_w, target_alloc_h);
                if sc.width == 0 || sc.height == 0 {
                    continue;
                }
                unsafe {
                    msg_send!(enc, sel(c"setScissorRect:"), sc => MTLScissorRect => ());
                    msg_send!(
                        enc,
                        sel(c"drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:"),
                        mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP => usize,
                        0usize => usize,
                        4usize => usize,
                        batch.count as usize => usize,
                        batch.first_instance as usize => usize
                        => ()
                    );
                }
            }
        }

        unsafe { msg_send!(enc, sel(c"endEncoding") => ()) };
        Ok(())
    }

    /// Downsampled separable Gaussian backdrop blur pass (`downsample` -> `blur H` -> `blur V`).
    fn encode_backdrop_blur_passes(
        &mut self,
        cmd_buf: Id,
        source_tex: Id,
        source_alloc_w: u32,
        source_alloc_h: u32,
        source_layer_rect: PxRect,
        comp: &LayerComposite,
    ) -> Result<(usize, [f32; 4], [f32; 2]), PlatformError> {
        let sigma = comp.backdrop_sigma.max(0.0);
        let factor: u32 = if sigma <= 8.0 {
            1
        } else if sigma <= 16.0 {
            2
        } else if sigma <= 32.0 {
            4
        } else {
            8
        };
        let scaled_sigma = if factor == 1 {
            sigma
        } else {
            (sigma * sigma - (factor * factor) as f32 * 0.25)
                .max(0.25)
                .sqrt()
                / (factor as f32)
        };
        let margin = (3.0 * sigma).ceil().clamp(0.0, 1e7) as i32 + (factor as i32) + 1;
        let region = PxRect::cover(comp.bounds)
            .inflate(margin)
            .intersect(source_layer_rect);

        let w = ((region.width.max(1) as u32).div_ceil(factor)).max(1);
        let h = ((region.height.max(1) as u32).div_ceil(factor)).max(1);

        let idx_a = self.acquire_pooled_target(w, h, mtl::PIXEL_FORMAT_RGBA8_UNORM)?;
        let idx_b = self.acquire_pooled_target(w, h, mtl::PIXEL_FORMAT_RGBA8_UNORM)?;

        let tex_a = self.pool_targets[idx_a].texture.as_ptr();
        let tex_a_w = self.pool_targets[idx_a].allocated_width;
        let tex_a_h = self.pool_targets[idx_a].allocated_height;
        let tex_b = self.pool_targets[idx_b].texture.as_ptr();
        let tex_b_w = self.pool_targets[idx_b].allocated_width;
        let tex_b_h = self.pool_targets[idx_b].allocated_height;

        let mut h_src_tex = source_tex;
        let mut h_src_offset = [
            (region.x - source_layer_rect.x) as f32,
            (region.y - source_layer_rect.y) as f32,
        ];
        let mut h_inv_size = [
            1.0 / (source_alloc_w.max(1) as f32),
            1.0 / (source_alloc_h.max(1) as f32),
        ];

        // Pass 1: Downsample from `source_tex` -> `tex_a` (only when `factor > 1`).
        if factor > 1 {
            let ds_u = BlurUniforms {
                source_offset: h_src_offset,
                source_scale: [factor as f32, factor as f32],
                inverse_source_size: h_inv_size,
                direction: [0.0, 0.0],
                tap_count: (factor / 2).max(1),
                ..BlurUniforms::default()
            };
            self.run_fullscreen_blur_pass(
                cmd_buf,
                self.rgba8_pipelines.downsample.as_ptr(),
                source_tex,
                tex_a,
                tex_a_w,
                tex_a_h,
                &ds_u,
            )?;
            h_src_tex = tex_a;
            h_src_offset = [0.0, 0.0];
            h_inv_size = [1.0 / (tex_a_w.max(1) as f32), 1.0 / (tex_a_h.max(1) as f32)];
        }

        // Pass 2: Horizontal blur `h_src_tex` -> `tex_b` over full allocated target dimensions.
        let mut h_u = BlurUniforms {
            source_offset: h_src_offset,
            source_scale: [1.0, 1.0],
            inverse_source_size: h_inv_size,
            direction: [1.0, 0.0],
            ..BlurUniforms::default()
        };
        h_u.tap_count = compute_blur_taps(scaled_sigma, &mut h_u);
        self.run_fullscreen_blur_pass(
            cmd_buf,
            self.rgba8_pipelines.blur.as_ptr(),
            h_src_tex,
            tex_b,
            tex_b_w,
            tex_b_h,
            &h_u,
        )?;

        // Pass 3: Vertical blur `tex_b` -> `tex_a` over full allocated target dimensions.
        let mut v_u = BlurUniforms {
            source_offset: [0.0, 0.0],
            source_scale: [1.0, 1.0],
            inverse_source_size: [1.0 / (tex_b_w.max(1) as f32), 1.0 / (tex_b_h.max(1) as f32)],
            direction: [0.0, 1.0],
            ..BlurUniforms::default()
        };
        v_u.tap_count = compute_blur_taps(scaled_sigma, &mut v_u);
        self.run_fullscreen_blur_pass(
            cmd_buf,
            self.rgba8_pipelines.blur.as_ptr(),
            tex_b,
            tex_a,
            tex_a_w,
            tex_a_h,
            &v_u,
        )?;

        self.pool_targets[idx_b].in_use = false;

        Ok((
            idx_a,
            [region.x as f32, region.y as f32, factor as f32, 0.0],
            [tex_a_w as f32, tex_a_h as f32],
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn run_fullscreen_blur_pass(
        &self,
        cmd_buf: Id,
        pipeline: Id,
        src_tex: Id,
        dst_tex: Id,
        alloc_w: u32,
        alloc_h: u32,
        uniforms: &BlurUniforms,
    ) -> Result<(), PlatformError> {
        let enc = begin_color_pass(cmd_buf, dst_tex, mtl::LOAD_ACTION_CLEAR, [0.0; 4])?;
        let vp = MTLViewport {
            origin_x: 0.0,
            origin_y: 0.0,
            width: f64::from(alloc_w.max(1)),
            height: f64::from(alloc_h.max(1)),
            znear: 0.0,
            zfar: 1.0,
        };
        let sc = MTLScissorRect {
            x: 0,
            y: 0,
            width: alloc_w.max(1) as usize,
            height: alloc_h.max(1) as usize,
        };
        unsafe {
            msg_send!(enc, sel(c"setViewport:"), vp => MTLViewport => ());
            msg_send!(enc, sel(c"setScissorRect:"), sc => MTLScissorRect => ());
            msg_send!(enc, sel(c"setRenderPipelineState:"), pipeline => Id => ());
            msg_send!(
                enc,
                sel(c"setFragmentBytes:length:atIndex:"),
                bytes_of(uniforms).as_ptr().cast::<c_void>() => *const c_void,
                size_of::<BlurUniforms>() => usize,
                BUFFER_INDEX_BLUR_UNIFORMS => usize
                => ()
            );
            msg_send!(
                enc,
                sel(c"setFragmentTexture:atIndex:"),
                src_tex => Id,
                TEXTURE_INDEX_BOUND => usize
                => ()
            );
            msg_send!(
                enc,
                sel(c"setFragmentSamplerState:atIndex:"),
                self.linear_sampler.as_ptr() => Id,
                SAMPLER_INDEX_LINEAR => usize
                => ()
            );
            msg_send!(
                enc,
                sel(c"drawPrimitives:vertexStart:vertexCount:"),
                mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP => usize,
                0usize => usize,
                4usize => usize
                => ()
            );
            msg_send!(enc, sel(c"endEncoding") => ());
        }
        Ok(())
    }
}

impl Drop for IosMetalRenderer {
    fn drop(&mut self) {
        for slot in &mut self.slots {
            slot.wait_last_command_buffer();
        }
        if !self.frame_semaphore.is_null() {
            unsafe {
                // Drain all permits so every asynchronous `addCompletedHandler:` callback has
                // finished signaling, then restore the initial count before `dispatch_release`
                // so libdispatch does not trap on deallocating a semaphore with count < initial.
                for _ in 0..FRAMES_IN_FLIGHT {
                    dispatch_semaphore_wait(self.frame_semaphore, DISPATCH_TIME_FOREVER);
                }
                for _ in 0..FRAMES_IN_FLIGHT {
                    dispatch_semaphore_signal(self.frame_semaphore);
                }
                dispatch_release(self.frame_semaphore);
            }
            self.frame_semaphore = ptr::null_mut();
        }
    }
}

impl Renderer for IosMetalRenderer {
    fn max_texture_size(&self) -> u32 {
        MAX_TEXTURE_SIZE
    }

    fn supports_mipmaps(&self) -> bool {
        true
    }

    fn resize(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
        self.surface_size = size;
        self.damage_tracker.reset();
        if let Some(ref ml) = self.layer
            && size.width > 0
            && size.height > 0
        {
            unsafe {
                msg_send!(
                    ml.as_ptr(),
                    sel(c"setDrawableSize:"),
                    CGSize::new(f64::from(size.width), f64::from(size.height)) => CGSize
                    => ()
                );
            }
        }
        Ok(())
    }

    fn render(&mut self, scene: &SceneData, clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        let _pool = AutoreleasePool::push();
        let Some(layer_ptr) = self.layer.as_ref().map(ObjectPtr::as_ptr) else {
            return Err(PlatformError::SurfaceLost(String::from(
                "IosMetalRenderer has no attached CAMetalLayer",
            )));
        };
        if self.surface_size.width == 0 || self.surface_size.height == 0 {
            return Ok(());
        }

        // Acquire RAII semaphore permit FIRST; any early return automatically signals it!
        let permit = SemaphorePermit::acquire(self.frame_semaphore);

        let drawable = unsafe { msg_send!(layer_ptr, sel(c"nextDrawable") => Id) };
        if drawable.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "CAMetalLayer.nextDrawable returned nil",
            )));
        }
        let drawable_tex = unsafe { msg_send!(drawable, sel(c"texture") => Id) };
        if drawable_tex.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "CAMetalDrawable.texture returned nil",
            )));
        }

        let draw_w = (unsafe { msg_send!(drawable_tex, sel(c"width") => usize) }) as u32;
        let draw_h = (unsafe { msg_send!(drawable_tex, sel(c"height") => usize) }) as u32;
        let actual_size = SurfaceSize {
            width: draw_w.max(1),
            height: draw_h.max(1),
        };

        self.frame_counter += 1;
        self.prepared.prepare(scene, actual_size, MAX_TEXTURE_SIZE);

        let (frame_id, damage_plan) = self.damage_tracker.begin_frame(
            drawable_tex as usize,
            actual_size,
            clear_rgba,
            &scene.damage_rectangles,
            &self.prepared.layers,
            &mut self.scratch_damage,
        );

        let (inst_buf, path_vbuf, layout) = self.upload_prepared_buffers()?;

        let cmd_buf_raw = unsafe { msg_send!(self.queue.as_ptr(), sel(c"commandBuffer") => Id) };
        let cmd_buf = unsafe { ObjectPtr::from_retained(cmd_buf_raw) }.ok_or_else(|| {
            PlatformError::Backend(String::from("MTLCommandQueue.commandBuffer returned nil"))
        })?;

        self.flush_pending_uploads(cmd_buf.as_ptr());
        if let Some(vb) = path_vbuf {
            self.encode_path_coverage_passes(cmd_buf.as_ptr(), vb)?;
        }

        self.encode_scene_into_target(
            cmd_buf.as_ptr(),
            drawable_tex,
            actual_size,
            self.layer_pixel_format,
            clear_rgba,
            damage_plan,
            inst_buf,
            layout,
        )?;

        attach_semaphore_completion_handler(cmd_buf.as_ptr(), self.frame_semaphore);
        unsafe {
            msg_send!(cmd_buf.as_ptr(), sel(c"presentDrawable:"), drawable => Id => ());
            msg_send!(cmd_buf.as_ptr(), sel(c"commit") => ());
        }
        // Only disarm AFTER command buffer commit so GPU completion owns the signal.
        permit.disarm();

        self.damage_tracker
            .commit_drawable(drawable_tex as usize, frame_id);
        self.slots[self.slot_index].last_command_buffer = Some(cmd_buf);
        self.slot_index = (self.slot_index + 1) % FRAMES_IN_FLIGHT;
        Ok(())
    }

    fn render_to_pixels(
        &mut self,
        scene: &SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        if size.width == 0 || size.height == 0 {
            return Err(PlatformError::InvalidArgument(String::from(
                "render_to_pixels requires non-zero dimensions",
            )));
        }
        let needed = (size.width as usize)
            .checked_mul(size.height as usize)
            .and_then(|pixel_count| pixel_count.checked_mul(4))
            .ok_or_else(|| {
                PlatformError::InvalidArgument(String::from("render_to_pixels byte size overflow"))
            })?;
        if output_rgba_premultiplied.len() < needed {
            return Err(PlatformError::InvalidArgument(format!(
                "output_rgba_premultiplied too small: got {}, need {needed}",
                output_rgba_premultiplied.len()
            )));
        }

        let _pool = AutoreleasePool::push();
        if self.offscreen_target.is_none() || self.offscreen_size != size {
            let tex = create_texture_2d(
                self.device.as_ptr(),
                mtl::PIXEL_FORMAT_RGBA8_UNORM,
                size.width,
                size.height,
                false,
                mtl::TEXTURE_USAGE_SHADER_READ | mtl::TEXTURE_USAGE_RENDER_TARGET,
                mtl::STORAGE_MODE_PRIVATE,
            )?;
            self.offscreen_target = Some(tex);
            self.offscreen_size = size;
        }
        let bytes_per_row = align_up((size.width as usize) * 4, 256);
        let readback_len = bytes_per_row * (size.height as usize);
        if self.readback_buffer.is_none() || self.readback_capacity < readback_len {
            let buf = create_shared_buffer(self.device.as_ptr(), readback_len, false)?;
            self.readback_buffer = Some(buf);
            self.readback_capacity = readback_len;
        }

        self.frame_counter += 1;
        self.prepared.prepare(scene, size, MAX_TEXTURE_SIZE);
        let (inst_buf, path_vbuf, layout) = self.upload_prepared_buffers()?;

        let cmd_buf_raw = unsafe { msg_send!(self.queue.as_ptr(), sel(c"commandBuffer") => Id) };
        let cmd_buf = unsafe { ObjectPtr::from_retained(cmd_buf_raw) }.ok_or_else(|| {
            PlatformError::Backend(String::from("MTLCommandQueue.commandBuffer returned nil"))
        })?;

        self.flush_pending_uploads(cmd_buf.as_ptr());
        if let Some(vb) = path_vbuf {
            self.encode_path_coverage_passes(cmd_buf.as_ptr(), vb)?;
        }

        let target_tex = self
            .offscreen_target
            .as_ref()
            .expect("offscreen target allocated")
            .as_ptr();
        self.encode_scene_into_target(
            cmd_buf.as_ptr(),
            target_tex,
            size,
            mtl::PIXEL_FORMAT_RGBA8_UNORM,
            clear_rgba,
            DamagePlan::Full,
            inst_buf,
            layout,
        )?;

        let readback_ptr = self
            .readback_buffer
            .as_ref()
            .expect("readback buffer allocated")
            .as_ptr();
        let blit = unsafe { msg_send!(cmd_buf.as_ptr(), sel(c"blitCommandEncoder") => Id) };
        if !blit.is_null() {
            let origin = MTLOrigin { x: 0, y: 0, z: 0 };
            let extent = MTLSize {
                width: size.width as usize,
                height: size.height as usize,
                depth: 1,
            };
            unsafe {
                msg_send!(
                    blit,
                    sel(c"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:"),
                    target_tex => Id,
                    0usize => usize,
                    0usize => usize,
                    origin => MTLOrigin,
                    extent => MTLSize,
                    readback_ptr => Id,
                    0usize => usize,
                    bytes_per_row => usize,
                    readback_len => usize
                    => ()
                );
                msg_send!(blit, sel(c"endEncoding") => ());
            }
        }

        unsafe {
            msg_send!(cmd_buf.as_ptr(), sel(c"commit") => ());
            msg_send!(cmd_buf.as_ptr(), sel(c"waitUntilCompleted") => ());
        }

        let src_base = unsafe { msg_send!(readback_ptr, sel(c"contents") => *const u8) };
        if src_base.is_null() {
            return Err(PlatformError::Backend(String::from(
                "readback MTLBuffer.contents returned null",
            )));
        }
        let row_bytes = (size.width as usize) * 4;
        for row_index in 0..(size.height as usize) {
            let source_row = unsafe {
                core::slice::from_raw_parts(src_base.add(row_index * bytes_per_row), row_bytes)
            };
            let destination_offset = row_index * row_bytes;
            output_rgba_premultiplied[destination_offset..destination_offset + row_bytes]
                .copy_from_slice(source_row);
        }
        Ok(())
    }

    fn create_texture(
        &mut self,
        size: SurfaceSize,
        format: TextureFormat,
        mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        if size.width == 0
            || size.height == 0
            || size.width > MAX_TEXTURE_SIZE
            || size.height > MAX_TEXTURE_SIZE
        {
            return Err(PlatformError::InvalidArgument(format!(
                "invalid texture dimensions {}x{}",
                size.width, size.height
            )));
        }

        let _pool = AutoreleasePool::push();
        let pixel_format = match format {
            TextureFormat::Alpha8 => mtl::PIXEL_FORMAT_R8_UNORM,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => {
                mtl::PIXEL_FORMAT_RGBA8_UNORM
            }
        };
        let effective_mipmapped = mipmapped && (size.width > 1 || size.height > 1);
        let texture = create_texture_2d(
            self.device.as_ptr(),
            pixel_format,
            size.width,
            size.height,
            effective_mipmapped,
            mtl::TEXTURE_USAGE_SHADER_READ,
            mtl::STORAGE_MODE_PRIVATE,
        )?;
        let entry = TextureEntry {
            texture,
            width: size.width,
            height: size.height,
            format,
            mipmapped: effective_mipmapped,
        };

        let id = if let Some(reused) = self.free_texture_ids.pop() {
            self.textures[reused as usize] = Some(entry);
            reused
        } else {
            let next = u32::try_from(self.textures.len()).map_err(|_| {
                PlatformError::Backend(String::from("texture ID table overflow"))
            })?;
            self.textures.push(Some(entry));
            next
        };
        Ok(TextureId(id))
    }

    fn update_texture(
        &mut self,
        texture: TextureId,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), PlatformError> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        let (tex_obj, format, mipmapped, tex_w, tex_h) = {
            let entry = self
                .textures
                .get(texture.0 as usize)
                .and_then(|e| e.as_ref())
                .ok_or_else(|| {
                    PlatformError::InvalidArgument(format!("unknown texture id {}", texture.0))
                })?;
            (
                entry.texture.clone(),
                entry.format,
                entry.mipmapped,
                entry.width,
                entry.height,
            )
        };

        if x.saturating_add(width) > tex_w || y.saturating_add(height) > tex_h {
            return Err(PlatformError::InvalidArgument(format!(
                "texture update rect ({x},{y},{width}x{height}) exceeds texture {tex_w}x{tex_h}"
            )));
        }

        let bpp = match format {
            TextureFormat::Alpha8 => 1usize,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => 4usize,
        };
        let bytes_per_row = (width as usize) * bpp;
        let expected_bytes = bytes_per_row * (height as usize);
        if pixels.len() < expected_bytes {
            return Err(PlatformError::InvalidArgument(format!(
                "texture update buffer too small: got {}, need {expected_bytes}",
                pixels.len()
            )));
        }

        let (staging, offset, dst_ptr) = self.allocate_staging_region(expected_bytes)?;
        let dst_slice = unsafe { core::slice::from_raw_parts_mut(dst_ptr, expected_bytes) };
        if format == TextureFormat::Rgba8 {
            premultiply_rgba8_into(&pixels[..expected_bytes], dst_slice);
        } else {
            dst_slice.copy_from_slice(&pixels[..expected_bytes]);
        }

        self.pending_uploads.push(PendingUpload {
            staging,
            texture: tex_obj,
            mipmapped,
            offset,
            bytes_per_row,
            x,
            y,
            width,
            height,
        });
        Ok(())
    }

    fn destroy_texture(&mut self, texture: TextureId) -> Result<(), PlatformError> {
        if !texture.is_valid() {
            return Ok(());
        }
        let idx = texture.0 as usize;
        if idx < self.textures.len() && self.textures[idx].take().is_some() {
            self.free_texture_ids.push(texture.0);
        }
        Ok(())
    }
}

// ---- Metal object construction helpers ----

fn clamp_scissor(r: PxRect, max_w: u32, max_h: u32) -> MTLScissorRect {
    let x = r.x.max(0) as u32;
    let y = r.y.max(0) as u32;
    if x >= max_w || y >= max_h || r.width <= 0 || r.height <= 0 {
        return MTLScissorRect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    let w = (r.width as u32).min(max_w - x);
    let h = (r.height as u32).min(max_h - y);
    MTLScissorRect {
        x: x as usize,
        y: y as usize,
        width: w as usize,
        height: h as usize,
    }
}

fn begin_color_pass(
    cmd_buf: Id,
    target_tex: Id,
    load_action: usize,
    clear_premul: [f32; 4],
) -> Result<Id, PlatformError> {
    let rpd_cls = get_class(c"MTLRenderPassDescriptor");
    let rpd = unsafe { msg_send!(rpd_cls, sel(c"renderPassDescriptor") => Id) };
    let color_atts = unsafe { msg_send!(rpd, sel(c"colorAttachments") => Id) };
    let color0 = unsafe { msg_send!(color_atts, sel(c"objectAtIndexedSubscript:"), 0usize => usize => Id) };
    unsafe {
        msg_send!(color0, sel(c"setTexture:"), target_tex => Id => ());
        msg_send!(color0, sel(c"setLoadAction:"), load_action => usize => ());
        msg_send!(color0, sel(c"setStoreAction:"), mtl::STORE_ACTION_STORE => usize => ());
        if load_action == mtl::LOAD_ACTION_CLEAR {
            let cc = MTLClearColor::new(
                f64::from(clear_premul[0]),
                f64::from(clear_premul[1]),
                f64::from(clear_premul[2]),
                f64::from(clear_premul[3]),
            );
            msg_send!(color0, sel(c"setClearColor:"), cc => MTLClearColor => ());
        }
    }
    let enc =
        unsafe { msg_send!(cmd_buf, sel(c"renderCommandEncoderWithDescriptor:"), rpd => Id => Id) };
    if enc.is_null() {
        return Err(PlatformError::Backend(String::from(
            "renderCommandEncoderWithDescriptor returned nil",
        )));
    }
    Ok(enc)
}

fn create_shader_library(device: Id) -> Result<ObjectPtr, PlatformError> {
    if let Some(metallib_bytes) = GENERATED_METALLIB {
        let data = unsafe {
            dispatch_data_create(
                metallib_bytes.as_ptr().cast::<c_void>(),
                metallib_bytes.len(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if !data.is_null() {
            let mut err: Id = NIL;
            let lib_raw = unsafe {
                msg_send!(
                    device,
                    sel(c"newLibraryWithData:error:"),
                    data => Id,
                    &raw mut err => *mut Id
                    => Id
                )
            };
            unsafe { dispatch_release(data) };
            if let Some(lib) = unsafe { ObjectPtr::from_owned(lib_raw) } {
                return Ok(lib);
            }
        }
    }

    let source = nsstring_from_str(GENERATED_MSL).ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("failed to encode MSL as NSString"))
    })?;
    let opts_cls = get_class(c"MTLCompileOptions");
    let opts = if !opts_cls.is_null() {
        let raw = unsafe {
            let a = msg_send!(opts_cls, sel(c"alloc") => Id);
            msg_send!(a, sel(c"init") => Id)
        };
        let opt = unsafe { ObjectPtr::from_owned(raw) };
        if let Some(ref o) = opt {
            unsafe {
                msg_send!(
                    o.as_ptr(),
                    sel(c"setLanguageVersion:"),
                    mtl::LANGUAGE_VERSION_2_3 => usize
                    => ()
                );
            }
        }
        opt
    } else {
        None
    };

    let mut err: Id = NIL;
    let lib_raw = unsafe {
        msg_send!(
            device,
            sel(c"newLibraryWithSource:options:error:"),
            source.as_ptr() => Id,
            opts.as_ref().map_or(NIL, ObjectPtr::as_ptr) => Id,
            &raw mut err => *mut Id
            => Id
        )
    };
    unsafe { ObjectPtr::from_owned(lib_raw) }.ok_or_else(|| {
        let desc = unsafe { nserror_description(err) };
        PlatformError::InitializationFailed(format!("Metal shader compilation failed: {desc}"))
    })
}

fn create_linear_sampler(device: Id) -> Result<ObjectPtr, PlatformError> {
    let desc_cls = get_class(c"MTLSamplerDescriptor");
    let desc_raw = unsafe {
        let a = msg_send!(desc_cls, sel(c"alloc") => Id);
        msg_send!(a, sel(c"init") => Id)
    };
    let desc = unsafe { ObjectPtr::from_owned(desc_raw) }.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("MTLSamplerDescriptor init failed"))
    })?;
    unsafe {
        msg_send!(desc.as_ptr(), sel(c"setMinFilter:"), mtl::SAMPLER_MIN_MAG_FILTER_LINEAR => usize => ());
        msg_send!(desc.as_ptr(), sel(c"setMagFilter:"), mtl::SAMPLER_MIN_MAG_FILTER_LINEAR => usize => ());
        msg_send!(desc.as_ptr(), sel(c"setMipFilter:"), mtl::SAMPLER_MIP_FILTER_LINEAR => usize => ());
        msg_send!(desc.as_ptr(), sel(c"setSAddressMode:"), mtl::SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE => usize => ());
        msg_send!(desc.as_ptr(), sel(c"setTAddressMode:"), mtl::SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE => usize => ());
    }
    let sampler_raw =
        unsafe { msg_send!(device, sel(c"newSamplerStateWithDescriptor:"), desc.as_ptr() => Id => Id) };
    unsafe { ObjectPtr::from_owned(sampler_raw) }.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("newSamplerStateWithDescriptor failed"))
    })
}

fn create_shared_buffer(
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
        msg_send!(
            device,
            sel(c"newBufferWithLength:options:"),
            length.max(16) => usize,
            options => usize
            => Id
        )
    };
    unsafe { ObjectPtr::from_owned(raw) }.ok_or_else(|| {
        PlatformError::Backend(format!("newBufferWithLength({length}) returned nil"))
    })
}

fn create_texture_2d(
    device: Id,
    pixel_format: usize,
    width: u32,
    height: u32,
    mipmapped: bool,
    usage: usize,
    storage_mode: usize,
) -> Result<ObjectPtr, PlatformError> {
    let desc_cls = get_class(c"MTLTextureDescriptor");
    let desc = unsafe {
        msg_send!(
            desc_cls,
            sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
            pixel_format => usize,
            width.max(1) as usize => usize,
            height.max(1) as usize => usize,
            mipmapped => ObjCBool
            => Id
        )
    };
    if desc.is_null() {
        return Err(PlatformError::Backend(String::from(
            "texture2DDescriptorWithPixelFormat returned nil",
        )));
    }
    unsafe {
        msg_send!(desc, sel(c"setUsage:"), usage => usize => ());
        msg_send!(desc, sel(c"setStorageMode:"), storage_mode => usize => ());
    }
    let raw = unsafe { msg_send!(device, sel(c"newTextureWithDescriptor:"), desc => Id => Id) };
    unsafe { ObjectPtr::from_owned(raw) }.ok_or_else(|| {
        PlatformError::Backend(format!("newTextureWithDescriptor({width}x{height}) returned nil"))
    })
}

fn zero_init_dummy_2d(texture: Id, bytes_per_row: usize) {
    const ZERO_PIXEL: [u8; 4] = [0u8; 4];
    let region = MTLRegion::make_2d(0, 0, 1, 1);
    unsafe {
        msg_send!(
            texture,
            sel(c"replaceRegion:mipmapLevel:withBytes:bytesPerRow:"),
            region => MTLRegion,
            0usize => usize,
            ZERO_PIXEL.as_ptr().cast::<c_void>() => *const c_void,
            bytes_per_row => usize
            => ()
        );
    }
}

fn zero_init_dummy_2d_array(texture: Id, bytes_per_row: usize) {
    const ZERO_PIXEL: [u8; 4] = [0u8; 4];
    let region = MTLRegion::make_2d(0, 0, 1, 1);
    unsafe {
        msg_send!(
            texture,
            sel(c"replaceRegion:mipmapLevel:slice:withBytes:bytesPerRow:bytesPerImage:"),
            region => MTLRegion,
            0usize => usize,
            0usize => usize,
            ZERO_PIXEL.as_ptr().cast::<c_void>() => *const c_void,
            bytes_per_row => usize,
            bytes_per_row => usize
            => ()
        );
    }
}

fn create_texture_2d_array(
    device: Id,
    pixel_format: usize,
    width: u32,
    height: u32,
    layers: u32,
    usage: usize,
    storage_mode: usize,
) -> Result<ObjectPtr, PlatformError> {
    let desc_cls = get_class(c"MTLTextureDescriptor");
    let desc = unsafe {
        msg_send!(
            desc_cls,
            sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
            pixel_format => usize,
            width.max(1) as usize => usize,
            height.max(1) as usize => usize,
            false => ObjCBool
            => Id
        )
    };
    unsafe {
        msg_send!(desc, sel(c"setTextureType:"), mtl::TEXTURE_TYPE_2D_ARRAY => usize => ());
        msg_send!(desc, sel(c"setArrayLength:"), layers.max(1) as usize => usize => ());
        msg_send!(desc, sel(c"setUsage:"), usage => usize => ());
        msg_send!(desc, sel(c"setStorageMode:"), storage_mode => usize => ());
    }
    let raw = unsafe { msg_send!(device, sel(c"newTextureWithDescriptor:"), desc => Id => Id) };
    unsafe { ObjectPtr::from_owned(raw) }.ok_or_else(|| {
        PlatformError::Backend(String::from("newTextureWithDescriptor (2D array) returned nil"))
    })
}

fn create_texture_2d_msaa(
    device: Id,
    pixel_format: usize,
    width: u32,
    height: u32,
    samples: usize,
) -> Result<ObjectPtr, PlatformError> {
    let desc_cls = get_class(c"MTLTextureDescriptor");
    let desc = unsafe {
        msg_send!(
            desc_cls,
            sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
            pixel_format => usize,
            width.max(1) as usize => usize,
            height.max(1) as usize => usize,
            false => ObjCBool
            => Id
        )
    };
    unsafe {
        msg_send!(desc, sel(c"setTextureType:"), mtl::TEXTURE_TYPE_2D_MULTISAMPLE => usize => ());
        msg_send!(desc, sel(c"setSampleCount:"), samples => usize => ());
        msg_send!(desc, sel(c"setUsage:"), mtl::TEXTURE_USAGE_RENDER_TARGET => usize => ());
        msg_send!(desc, sel(c"setStorageMode:"), mtl::STORAGE_MODE_PRIVATE => usize => ());
    }
    let raw = unsafe { msg_send!(device, sel(c"newTextureWithDescriptor:"), desc => Id => Id) };
    unsafe { ObjectPtr::from_owned(raw) }.ok_or_else(|| {
        PlatformError::Backend(String::from("newTextureWithDescriptor (MSAA) returned nil"))
    })
}

fn get_function(library: Id, name: &CStr) -> Result<ObjectPtr, PlatformError> {
    let ns_name = nsstring_from_str(name.to_str().unwrap_or("")).ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("invalid shader function name"))
    })?;
    let fn_raw =
        unsafe { msg_send!(library, sel(c"newFunctionWithName:"), ns_name.as_ptr() => Id => Id) };
    unsafe { ObjectPtr::from_owned(fn_raw) }.ok_or_else(|| {
        PlatformError::InitializationFailed(format!("MSL function `{name:?}` not found in library"))
    })
}

fn build_color_pipeline(
    device: Id,
    library: Id,
    vs_name: &CStr,
    fs_name: &CStr,
    pixel_format: usize,
    blend_premul_over: bool,
) -> Result<ObjectPtr, PlatformError> {
    let vs = get_function(library, vs_name)?;
    let fs = get_function(library, fs_name)?;
    let desc_cls = get_class(c"MTLRenderPipelineDescriptor");
    let desc_raw = unsafe {
        let a = msg_send!(desc_cls, sel(c"alloc") => Id);
        msg_send!(a, sel(c"init") => Id)
    };
    let desc = unsafe { ObjectPtr::from_owned(desc_raw) }.ok_or_else(|| {
        PlatformError::InitializationFailed(String::from("MTLRenderPipelineDescriptor init failed"))
    })?;

    unsafe {
        msg_send!(desc.as_ptr(), sel(c"setVertexFunction:"), vs.as_ptr() => Id => ());
        msg_send!(desc.as_ptr(), sel(c"setFragmentFunction:"), fs.as_ptr() => Id => ());
        let atts = msg_send!(desc.as_ptr(), sel(c"colorAttachments") => Id);
        let c0 = msg_send!(atts, sel(c"objectAtIndexedSubscript:"), 0usize => usize => Id);
        msg_send!(c0, sel(c"setPixelFormat:"), pixel_format => usize => ());
        if blend_premul_over {
            msg_send!(c0, sel(c"setBlendingEnabled:"), true => ObjCBool => ());
            msg_send!(c0, sel(c"setSourceRGBBlendFactor:"), mtl::BLEND_FACTOR_ONE => usize => ());
            msg_send!(c0, sel(c"setDestinationRGBBlendFactor:"), mtl::BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA => usize => ());
            msg_send!(c0, sel(c"setRgbBlendOperation:"), mtl::BLEND_OPERATION_ADD => usize => ());
            msg_send!(c0, sel(c"setSourceAlphaBlendFactor:"), mtl::BLEND_FACTOR_ONE => usize => ());
            msg_send!(c0, sel(c"setDestinationAlphaBlendFactor:"), mtl::BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA => usize => ());
            msg_send!(c0, sel(c"setAlphaBlendOperation:"), mtl::BLEND_OPERATION_ADD => usize => ());
        }
    }

    let mut err: Id = NIL;
    let pso_raw = unsafe {
        msg_send!(
            device,
            sel(c"newRenderPipelineStateWithDescriptor:error:"),
            desc.as_ptr() => Id,
            &raw mut err => *mut Id
            => Id
        )
    };
    unsafe { ObjectPtr::from_owned(pso_raw) }.ok_or_else(|| {
        let msg = unsafe { nserror_description(err) };
        PlatformError::InitializationFailed(format!(
            "newRenderPipelineState({vs_name:?}/{fs_name:?}) failed: {msg}"
        ))
    })
}

fn build_target_pipelines(
    device: Id,
    library: Id,
    pixel_format: usize,
) -> Result<TargetPipelines, PlatformError> {
    Ok(TargetPipelines {
        pixel_format,
        quad: build_color_pipeline(
            device,
            library,
            c"quad_vertex",
            c"quad_fragment",
            pixel_format,
            true,
        )?,
        mono_sprite: build_color_pipeline(
            device,
            library,
            c"mono_sprite_vertex",
            c"mono_sprite_fragment",
            pixel_format,
            true,
        )?,
        shadow: build_color_pipeline(
            device,
            library,
            c"shadow_vertex",
            c"shadow_fragment",
            pixel_format,
            true,
        )?,
        underline: build_color_pipeline(
            device,
            library,
            c"underline_vertex",
            c"underline_fragment",
            pixel_format,
            true,
        )?,
        poly_sprite: build_color_pipeline(
            device,
            library,
            c"poly_sprite_vertex",
            c"poly_sprite_fragment",
            pixel_format,
            true,
        )?,
        composite: build_color_pipeline(
            device,
            library,
            c"composite_vertex",
            c"composite_fragment",
            pixel_format,
            true,
        )?,
        path: build_color_pipeline(
            device,
            library,
            c"path_vertex",
            c"path_fragment",
            pixel_format,
            true,
        )?,
        blur: build_color_pipeline(
            device,
            library,
            c"fullscreen_vertex",
            c"blur_fragment",
            pixel_format,
            false,
        )?,
        downsample: build_color_pipeline(
            device,
            library,
            c"fullscreen_vertex",
            c"downsample_fragment",
            pixel_format,
            false,
        )?,
        fill: build_color_pipeline(
            device,
            library,
            c"fullscreen_vertex",
            c"fill_fragment",
            pixel_format,
            false,
        )?,
    })
}

fn build_path_msaa_pipelines(
    device: Id,
    library: Id,
) -> Result<(ObjectPtr, ObjectPtr, ObjectPtr, ObjectPtr, ObjectPtr), PlatformError> {
    let desc_cls = get_class(c"MTLRenderPipelineDescriptor");
    let vdesc_cls = get_class(c"MTLVertexDescriptor");

    // 1. Stencil pass pipeline (4x MSAA, colorWriteMask = None, vertex attr 0 at buffer(11))
    let stencil_vs = get_function(library, c"path_coverage_vertex")?;
    let stencil_fs = get_function(library, c"path_stencil_fragment")?;
    let s_desc = unsafe {
        let a = msg_send!(desc_cls, sel(c"alloc") => Id);
        ObjectPtr::from_owned(msg_send!(a, sel(c"init") => Id))
    }
    .ok_or_else(|| PlatformError::InitializationFailed(String::from("stencil descriptor nil")))?;

    let vdesc = unsafe { msg_send!(vdesc_cls, sel(c"vertexDescriptor") => Id) };
    unsafe {
        let attrs = msg_send!(vdesc, sel(c"attributes") => Id);
        let a0 = msg_send!(attrs, sel(c"objectAtIndexedSubscript:"), 0usize => usize => Id);
        msg_send!(a0, sel(c"setFormat:"), mtl::VERTEX_FORMAT_FLOAT2 => usize => ());
        msg_send!(a0, sel(c"setOffset:"), 0usize => usize => ());
        msg_send!(a0, sel(c"setBufferIndex:"), BUFFER_INDEX_PATH_VERTICES => usize => ());

        let layouts = msg_send!(vdesc, sel(c"layouts") => Id);
        let l_path = msg_send!(layouts, sel(c"objectAtIndexedSubscript:"), BUFFER_INDEX_PATH_VERTICES => usize => Id);
        msg_send!(l_path, sel(c"setStride:"), 8usize => usize => ());
        msg_send!(l_path, sel(c"setStepFunction:"), mtl::VERTEX_STEP_FUNCTION_PER_VERTEX => usize => ());
        msg_send!(l_path, sel(c"setStepRate:"), 1usize => usize => ());

        msg_send!(s_desc.as_ptr(), sel(c"setVertexFunction:"), stencil_vs.as_ptr() => Id => ());
        msg_send!(s_desc.as_ptr(), sel(c"setFragmentFunction:"), stencil_fs.as_ptr() => Id => ());
        msg_send!(s_desc.as_ptr(), sel(c"setVertexDescriptor:"), vdesc => Id => ());
        msg_send!(s_desc.as_ptr(), sel(c"setSampleCount:"), 4usize => usize => ());
        msg_send!(s_desc.as_ptr(), sel(c"setStencilAttachmentPixelFormat:"), mtl::PIXEL_FORMAT_STENCIL8 => usize => ());

        let atts = msg_send!(s_desc.as_ptr(), sel(c"colorAttachments") => Id);
        let c0 = msg_send!(atts, sel(c"objectAtIndexedSubscript:"), 0usize => usize => Id);
        msg_send!(c0, sel(c"setPixelFormat:"), mtl::PIXEL_FORMAT_R8_UNORM => usize => ());
        msg_send!(c0, sel(c"setWriteMask:"), mtl::COLOR_WRITE_MASK_NONE => usize => ());
    }
    let mut err: Id = NIL;
    let stencil_pso = unsafe {
        ObjectPtr::from_owned(msg_send!(
            device,
            sel(c"newRenderPipelineStateWithDescriptor:error:"),
            s_desc.as_ptr() => Id,
            &raw mut err => *mut Id
            => Id
        ))
    }
    .ok_or_else(|| {
        let msg = unsafe { nserror_description(err) };
        PlatformError::InitializationFailed(format!("path stencil pipeline failed: {msg}"))
    })?;

    // 2. Cover pass pipeline (4x MSAA, R8Unorm color output)
    let cover_vs = get_function(library, c"path_cover_vertex")?;
    let cover_fs = get_function(library, c"path_cover_fragment")?;
    let c_desc = unsafe {
        let a = msg_send!(desc_cls, sel(c"alloc") => Id);
        ObjectPtr::from_owned(msg_send!(a, sel(c"init") => Id))
    }
    .ok_or_else(|| PlatformError::InitializationFailed(String::from("cover descriptor nil")))?;
    unsafe {
        msg_send!(c_desc.as_ptr(), sel(c"setVertexFunction:"), cover_vs.as_ptr() => Id => ());
        msg_send!(c_desc.as_ptr(), sel(c"setFragmentFunction:"), cover_fs.as_ptr() => Id => ());
        msg_send!(c_desc.as_ptr(), sel(c"setSampleCount:"), 4usize => usize => ());
        msg_send!(c_desc.as_ptr(), sel(c"setStencilAttachmentPixelFormat:"), mtl::PIXEL_FORMAT_STENCIL8 => usize => ());
        let atts = msg_send!(c_desc.as_ptr(), sel(c"colorAttachments") => Id);
        let c0 = msg_send!(atts, sel(c"objectAtIndexedSubscript:"), 0usize => usize => Id);
        msg_send!(c0, sel(c"setPixelFormat:"), mtl::PIXEL_FORMAT_R8_UNORM => usize => ());
        msg_send!(c0, sel(c"setWriteMask:"), mtl::COLOR_WRITE_MASK_ALL => usize => ());
    }
    err = NIL;
    let cover_pso = unsafe {
        ObjectPtr::from_owned(msg_send!(
            device,
            sel(c"newRenderPipelineStateWithDescriptor:error:"),
            c_desc.as_ptr() => Id,
            &raw mut err => *mut Id
            => Id
        ))
    }
    .ok_or_else(|| {
        let msg = unsafe { nserror_description(err) };
        PlatformError::InitializationFailed(format!("path cover pipeline failed: {msg}"))
    })?;

    // 3. Depth-stencil states (non-zero, even-odd, and cover/clear)
    let ds_nz = build_stencil_state(
        device,
        mtl::COMPARE_FUNCTION_ALWAYS,
        mtl::STENCIL_OP_INCREMENT_WRAP,
        mtl::STENCIL_OP_DECREMENT_WRAP,
        0xFF,
    )?;
    let ds_eo = build_stencil_state(
        device,
        mtl::COMPARE_FUNCTION_ALWAYS,
        mtl::STENCIL_OP_INVERT,
        mtl::STENCIL_OP_INVERT,
        0x01,
    )?;
    let ds_cover = build_stencil_state(
        device,
        mtl::COMPARE_FUNCTION_NOT_EQUAL,
        mtl::STENCIL_OP_ZERO,
        mtl::STENCIL_OP_ZERO,
        0xFF,
    )?;

    Ok((stencil_pso, cover_pso, ds_nz, ds_eo, ds_cover))
}

fn build_stencil_state(
    device: Id,
    compare_fn: usize,
    front_pass_op: usize,
    back_pass_op: usize,
    mask: u32,
) -> Result<ObjectPtr, PlatformError> {
    let ds_cls = get_class(c"MTLDepthStencilDescriptor");
    let st_cls = get_class(c"MTLStencilDescriptor");
    let ds = unsafe {
        let a = msg_send!(ds_cls, sel(c"alloc") => Id);
        ObjectPtr::from_owned(msg_send!(a, sel(c"init") => Id))
    }
    .ok_or_else(|| PlatformError::InitializationFailed(String::from("MTLDepthStencilDescriptor nil")))?;

    let front = unsafe {
        let a = msg_send!(st_cls, sel(c"alloc") => Id);
        ObjectPtr::from_owned(msg_send!(a, sel(c"init") => Id))
    }
    .ok_or_else(|| PlatformError::InitializationFailed(String::from("MTLStencilDescriptor nil")))?;
    let back = unsafe {
        let a = msg_send!(st_cls, sel(c"alloc") => Id);
        ObjectPtr::from_owned(msg_send!(a, sel(c"init") => Id))
    }
    .ok_or_else(|| PlatformError::InitializationFailed(String::from("MTLStencilDescriptor nil")))?;

    unsafe {
        for (st, pass_op) in [(front.as_ptr(), front_pass_op), (back.as_ptr(), back_pass_op)] {
            msg_send!(st, sel(c"setStencilCompareFunction:"), compare_fn => usize => ());
            msg_send!(st, sel(c"setStencilFailureOperation:"), mtl::STENCIL_OP_KEEP => usize => ());
            msg_send!(st, sel(c"setDepthFailureOperation:"), mtl::STENCIL_OP_KEEP => usize => ());
            msg_send!(st, sel(c"setDepthStencilPassOperation:"), pass_op => usize => ());
            msg_send!(st, sel(c"setReadMask:"), mask => u32 => ());
            msg_send!(st, sel(c"setWriteMask:"), mask => u32 => ());
        }
        msg_send!(ds.as_ptr(), sel(c"setFrontFaceStencil:"), front.as_ptr() => Id => ());
        msg_send!(ds.as_ptr(), sel(c"setBackFaceStencil:"), back.as_ptr() => Id => ());
    }

    let state = unsafe {
        ObjectPtr::from_owned(msg_send!(
            device,
            sel(c"newDepthStencilStateWithDescriptor:"),
            ds.as_ptr() => Id
            => Id
        ))
    }
    .ok_or_else(|| PlatformError::InitializationFailed(String::from("newDepthStencilState failed")))?;
    Ok(state)
}

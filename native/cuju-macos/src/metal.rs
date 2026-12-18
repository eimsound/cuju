// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `encode_backdrop_blur` ports the backdrop blur downsample schedule,
// variance-adjusted sigma calculation, and pass setup from `MetalRenderer.EncodeBackdrop` /
// `EncodeBlurredRegion`, and `TARGET_GRANULARITY`, `TARGET_IDLE_FRAMES`,
// `acquire_pooled_target`, and `release_pooled_targets` port the 64px-granularity pooled
// offscreen target allocation, reuse, and 120-frame idle eviction logic from
// `MetalRenderer.AcquireTarget` / `ReleaseTargets`, in `src/Fuju.Apple/Metal/MetalRenderer.cs` of
// Fuju (https://github.com/eimsound/Fuju; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"),
// modified (translated from C# to Rust by the Cuju contributors) and remaining under the Apache
// License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other code in this file is offered under the
// MIT License. See `NOTICE` and section 1.5 of `THIRD-PARTY-NOTICES.md`.

//! Native Metal [`cuju_platform::Renderer`] implementation (zero `wgpu`, zero runtime `naga`).
//!
//! Uses build-time generated MSL ([`crate::shaders::GENERATED_MSL`] or precompiled
//! `GENERATED_METALLIB`), 3-frame-in-flight ring buffers synchronized via `dispatch_semaphore_t`,
//! staged texture uploads, reusable `CAMetalLayer` drawable partial damage redraw via
//! [`crate::damage::DrawableDamageTracker`], 4x MSAA stencil-then-cover vector paths, dual-pass
//! separable Gaussian backdrop blur, and offscreen `render_to_pixels` readback.

use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;

use bytemuck::{Pod, bytes_of, cast_slice};
use cuju_platform::{
    LayerComposite, PlatformError, Renderer, SceneData, SurfaceSize, TextureFormat, TextureId,
};

use crate::abi::mtl;
use crate::abi::{
    CGSize, Id, MTLClearColor, MTLOrigin, MTLRegion, MTLScissorRect, MTLSize, NSUInteger,
};
use crate::damage::{DamagePlan, DrawableDamageTracker, PxRect};
use crate::objc::{
    AutoreleasePool, NIL, NO, ObjectPtr, YES, get_class, msg_id, msg_id_1, msg_id_2, msg_id_3,
    msg_id_4, msg_metal_clear_color, msg_metal_copy_buffer_to_texture,
    msg_metal_copy_texture_to_buffer, msg_metal_replace_region, msg_metal_scissor, msg_uint,
    msg_void, msg_void_1, msg_void_2, msg_void_3, nsstring_from_str, nsstring_to_string, sel,
};
use crate::shaders::{
    BlurUniforms, CompositeUniforms, FRAMES_IN_FLIGHT, FrameBufferLayout, MIN_FRAME_BUFFER_BYTES,
    MslBufferSizes, PreparedScene, PrimitiveKind, QuadDrawMode, Uniforms, align_up_256, bindings,
    classify_quad, compute_blur_taps, premultiply_rgba8_into,
};

type DispatchSemaphoreT = *mut c_void;
type DispatchTimeT = u64;

const DISPATCH_TIME_FOREVER: DispatchTimeT = u64::MAX;
const MAX_TEXTURE_SIZE: u32 = 16_384;
const TARGET_GRANULARITY: u32 = 64;
const TARGET_IDLE_FRAMES: u64 = 120;

unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> Id;
    fn dispatch_semaphore_create(value: isize) -> DispatchSemaphoreT;
    fn dispatch_semaphore_wait(semaphore: DispatchSemaphoreT, timeout: DispatchTimeT) -> isize;
    fn dispatch_semaphore_signal(semaphore: DispatchSemaphoreT) -> isize;
    fn dispatch_release(object: *mut c_void);
}

#[cfg(cuju_has_metallib)]
unsafe extern "C" {
    fn dispatch_data_create(
        buffer: *const c_void,
        size: usize,
        queue: *mut c_void,
        destructor: *const c_void,
    ) -> *mut c_void;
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

struct TextureEntry {
    handle: ObjectPtr,
    width: u32,
    height: u32,
    format: TextureFormat,
    mipmapped: bool,
}

struct PendingUpload {
    texture: ObjectPtr,
    staging: ObjectPtr,
    mipmapped: bool,
    staging_offset: usize,
    bytes_per_row: usize,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

struct PooledTarget {
    texture: ObjectPtr,
    width: u32,
    height: u32,
    pixel_format: u64,
    last_used: u64,
    in_use: bool,
}

/// RAII drop guard ensuring an acquired `in_flight_semaphore` permit is ALWAYS signaled on both
/// normal completion and early `?` error returns.
struct SemaphorePermit {
    semaphore: DispatchSemaphoreT,
}

impl Drop for SemaphorePermit {
    fn drop(&mut self) {
        if !self.semaphore.is_null() {
            unsafe {
                let _ = dispatch_semaphore_signal(self.semaphore);
            }
            self.semaphore = ptr::null_mut();
        }
    }
}

struct PathTargets {
    coverage_array: ObjectPtr,
    msaa_r8: ObjectPtr,
    msaa_stencil: ObjectPtr,
    width: u32,
    height: u32,
    layers: u32,
}

struct PipelineSet {
    quad: ObjectPtr,
    quad_opaque: ObjectPtr,
    quad_simple: ObjectPtr,
    quad_interior_opaque: ObjectPtr,
    quad_interior_simple: ObjectPtr,
    quad_frame: ObjectPtr,
    mono_sprite: ObjectPtr,
    shadow: ObjectPtr,
    underline: ObjectPtr,
    poly_sprite: ObjectPtr,
    composite: ObjectPtr,
    path: ObjectPtr,
    path_stencil: ObjectPtr,
    path_cover: ObjectPtr,
    blur: ObjectPtr,
    downsample: ObjectPtr,
    fill: ObjectPtr,
    depth_stencil_nonzero: ObjectPtr,
    depth_stencil_even_odd: ObjectPtr,
    depth_stencil_cover: ObjectPtr,
}

/// Pure native Metal renderer implementing [`cuju_platform::Renderer`].
pub struct MetalRenderer {
    device: ObjectPtr,
    queue: ObjectPtr,
    #[allow(dead_code)]
    library: ObjectPtr,
    linear_sampler: ObjectPtr,
    pipelines_bgra: PipelineSet,
    pipelines_rgba: PipelineSet,
    layer: Option<ObjectPtr>,
    surface_size: SurfaceSize,

    in_flight_semaphore: DispatchSemaphoreT,
    slots: [FrameSlot; FRAMES_IN_FLIGHT],
    slot_index: usize,

    textures: Vec<Option<TextureEntry>>,
    free_texture_ids: Vec<u32>,
    pending_uploads: Vec<PendingUpload>,

    dummy_2d: ObjectPtr,
    dummy_r8_array: ObjectPtr,
    dummy_rgba_array: ObjectPtr,

    pool_targets: Vec<PooledTarget>,
    layer_targets: Vec<Option<usize>>,
    frame_counter: u64,

    path_targets: Option<PathTargets>,
    offscreen_target: Option<(ObjectPtr, SurfaceSize)>,
    readback_buffer: Option<(ObjectPtr, usize)>,

    damage: DrawableDamageTracker,
    scratch_damage: Vec<PxRect>,
    prepared: PreparedScene,
}

impl MetalRenderer {
    /// Creates an offscreen Metal renderer for headless `render_to_pixels` rendering.
    pub fn new_offscreen() -> Result<Self, PlatformError> {
        Self::init(
            None,
            SurfaceSize {
                width: 0,
                height: 0,
            },
        )
    }

    /// Creates a Metal renderer bound to a native `CAMetalLayer*`.
    ///
    /// # Safety
    /// `metal_layer` must be a valid, live `CAMetalLayer*` pointer.
    pub unsafe fn new_layer(
        metal_layer: *mut c_void,
        size: SurfaceSize,
    ) -> Result<Self, PlatformError> {
        if metal_layer.is_null() {
            return Err(PlatformError::InvalidArgument(String::from(
                "CAMetalLayer pointer is null",
            )));
        }
        let retained = unsafe { ObjectPtr::retain(metal_layer) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("failed to retain CAMetalLayer"))
        })?;
        Self::init(Some(retained), size)
    }

    fn init(layer: Option<ObjectPtr>, size: SurfaceSize) -> Result<Self, PlatformError> {
        let _pool = AutoreleasePool::new();
        let device =
            unsafe { ObjectPtr::from_owned(MTLCreateSystemDefaultDevice()) }.ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "MTLCreateSystemDefaultDevice returned nil",
                ))
            })?;

        let queue =
            unsafe { ObjectPtr::from_owned(msg_id(device.as_ptr(), sel(c"newCommandQueue"))) }
                .ok_or_else(|| {
                    PlatformError::InitializationFailed(String::from(
                        "MTLDevice.newCommandQueue failed",
                    ))
                })?;

        let library = Self::build_shader_library(device.as_ptr())?;
        let linear_sampler = Self::create_linear_sampler(device.as_ptr())?;
        let pipelines_bgra = Self::build_pipelines(
            device.as_ptr(),
            library.as_ptr(),
            mtl::PIXEL_FORMAT_BGRA8_UNORM,
        )?;
        let pipelines_rgba = Self::build_pipelines(
            device.as_ptr(),
            library.as_ptr(),
            mtl::PIXEL_FORMAT_RGBA8_UNORM,
        )?;

        if let Some(ref metal_layer) = layer {
            unsafe {
                msg_void_1(metal_layer.as_ptr(), sel(c"setDevice:"), device.as_ptr());
                msg_void_1(
                    metal_layer.as_ptr(),
                    sel(c"setPixelFormat:"),
                    mtl::PIXEL_FORMAT_BGRA8_UNORM,
                );
                // Not framebuffer-only so backdrop blur can sample the drawable texture.
                msg_void_1(metal_layer.as_ptr(), sel(c"setFramebufferOnly:"), NO);
                if size.width > 0 && size.height > 0 {
                    msg_void_1(
                        metal_layer.as_ptr(),
                        sel(c"setDrawableSize:"),
                        CGSize::new(f64::from(size.width), f64::from(size.height)),
                    );
                }
            }
        }

        let dummy_2d = Self::create_2d_texture(
            device.as_ptr(),
            1,
            1,
            mtl::PIXEL_FORMAT_RGBA8_UNORM,
            false,
            mtl::TEXTURE_USAGE_SHADER_READ,
            mtl::STORAGE_MODE_PRIVATE,
        )?;
        let dummy_r8_array =
            Self::create_2d_array_texture(device.as_ptr(), 1, 1, 1, mtl::PIXEL_FORMAT_R8_UNORM)?;
        let dummy_rgba_array =
            Self::create_2d_array_texture(device.as_ptr(), 1, 1, 1, mtl::PIXEL_FORMAT_RGBA8_UNORM)?;

        let in_flight_semaphore = unsafe { dispatch_semaphore_create(FRAMES_IN_FLIGHT as isize) };

        Ok(Self {
            device,
            queue,
            library,
            linear_sampler,
            pipelines_bgra,
            pipelines_rgba,
            layer,
            surface_size: size,
            in_flight_semaphore,
            slots: std::array::from_fn(|_| FrameSlot::default()),
            slot_index: 0,
            textures: vec![None], // index 0 reserved for TextureId::INVALID
            free_texture_ids: Vec::new(),
            pending_uploads: Vec::new(),
            dummy_2d,
            dummy_r8_array,
            dummy_rgba_array,
            pool_targets: Vec::new(),
            layer_targets: Vec::new(),
            frame_counter: 0,
            path_targets: None,
            offscreen_target: None,
            readback_buffer: None,
            damage: DrawableDamageTracker::new(),
            scratch_damage: Vec::new(),
            prepared: PreparedScene::default(),
        })
    }

    fn build_shader_library(device: Id) -> Result<ObjectPtr, PlatformError> {
        #[cfg(cuju_has_metallib)]
        {
            let bytes = crate::shaders::GENERATED_METALLIB;
            unsafe {
                let data = dispatch_data_create(
                    bytes.as_ptr().cast::<c_void>(),
                    bytes.len(),
                    ptr::null_mut(),
                    ptr::null(),
                );
                if !data.is_null() {
                    let mut error: Id = NIL;
                    let library = msg_id_2(
                        device,
                        sel(c"newLibraryWithData:error:"),
                        data,
                        &raw mut error,
                    );
                    dispatch_release(data);
                    if let Some(owned) = ObjectPtr::from_owned(library) {
                        return Ok(owned);
                    }
                }
            }
        }

        let source = nsstring_from_str(crate::shaders::GENERATED_MSL).ok_or_else(|| {
            PlatformError::InitializationFailed(String::from(
                "failed to allocate NSString for MSL source",
            ))
        })?;
        unsafe {
            let mut error: Id = NIL;
            let library = msg_id_3(
                device,
                sel(c"newLibraryWithSource:options:error:"),
                source.as_ptr(),
                NIL,
                &raw mut error,
            );
            if let Some(owned) = ObjectPtr::from_owned(library) {
                Ok(owned)
            } else {
                let detail = if !error.is_null() {
                    nsstring_to_string(msg_id(error, sel(c"localizedDescription")))
                } else {
                    String::from("unknown Metal shader compilation error")
                };
                Err(PlatformError::InitializationFailed(format!(
                    "Metal MSL compilation failed: {detail}"
                )))
            }
        }
    }

    fn create_linear_sampler(device: Id) -> Result<ObjectPtr, PlatformError> {
        let sampler_descriptor_class = get_class(c"MTLSamplerDescriptor");
        unsafe {
            let descriptor = ObjectPtr::from_owned(msg_id(
                msg_id(sampler_descriptor_class, sel(c"alloc")),
                sel(c"init"),
            ))
            .ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "MTLSamplerDescriptor allocation failed",
                ))
            })?;
            msg_void_1(
                descriptor.as_ptr(),
                sel(c"setMinFilter:"),
                mtl::SAMPLER_MIN_MAG_FILTER_LINEAR,
            );
            msg_void_1(
                descriptor.as_ptr(),
                sel(c"setMagFilter:"),
                mtl::SAMPLER_MIN_MAG_FILTER_LINEAR,
            );
            msg_void_1(
                descriptor.as_ptr(),
                sel(c"setMipFilter:"),
                mtl::SAMPLER_MIP_FILTER_LINEAR,
            );
            msg_void_1(
                descriptor.as_ptr(),
                sel(c"setSAddressMode:"),
                mtl::SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
            );
            msg_void_1(
                descriptor.as_ptr(),
                sel(c"setTAddressMode:"),
                mtl::SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
            );
            ObjectPtr::from_owned(msg_id_1(
                device,
                sel(c"newSamplerStateWithDescriptor:"),
                descriptor.as_ptr(),
            ))
            .ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "MTLDevice.newSamplerStateWithDescriptor failed",
                ))
            })
        }
    }

    fn load_function(library: Id, name: &str) -> Result<ObjectPtr, PlatformError> {
        let function_name = nsstring_from_str(name).ok_or_else(|| {
            PlatformError::InitializationFailed(format!("failed to create NSString `{name}`"))
        })?;
        unsafe {
            ObjectPtr::from_owned(msg_id_1(
                library,
                sel(c"newFunctionWithName:"),
                function_name.as_ptr(),
            ))
            .ok_or_else(|| {
                PlatformError::InitializationFailed(format!(
                    "MSL entry point `{name}` not found in MTLLibrary"
                ))
            })
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_pipeline(
        device: Id,
        library: Id,
        vertex_name: &str,
        fragment_name: &str,
        color_format: NSUInteger,
        blend: bool,
        sample_count: NSUInteger,
        stencil_format: NSUInteger,
        color_write_mask: NSUInteger,
        with_path_vertex_descriptor: bool,
    ) -> Result<ObjectPtr, PlatformError> {
        let vertex_function = Self::load_function(library, vertex_name)?;
        let fragment_function = Self::load_function(library, fragment_name)?;
        let descriptor_class = get_class(c"MTLRenderPipelineDescriptor");
        unsafe {
            let descriptor = ObjectPtr::from_owned(msg_id(
                msg_id(descriptor_class, sel(c"alloc")),
                sel(c"init"),
            ))
            .ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "MTLRenderPipelineDescriptor allocation failed",
                ))
            })?;
            msg_void_1(
                descriptor.as_ptr(),
                sel(c"setVertexFunction:"),
                vertex_function.as_ptr(),
            );
            msg_void_1(
                descriptor.as_ptr(),
                sel(c"setFragmentFunction:"),
                fragment_function.as_ptr(),
            );
            if sample_count > 1 {
                msg_void_1(
                    descriptor.as_ptr(),
                    sel(c"setRasterSampleCount:"),
                    sample_count,
                );
            }
            if stencil_format != 0 {
                msg_void_1(
                    descriptor.as_ptr(),
                    sel(c"setStencilAttachmentPixelFormat:"),
                    stencil_format,
                );
            }

            if with_path_vertex_descriptor {
                let vertex_descriptor =
                    msg_id(get_class(c"MTLVertexDescriptor"), sel(c"vertexDescriptor"));
                let attributes = msg_id(vertex_descriptor, sel(c"attributes"));
                let attribute_zero =
                    msg_id_1(attributes, sel(c"objectAtIndexedSubscript:"), 0usize);
                msg_void_1(
                    attribute_zero,
                    sel(c"setFormat:"),
                    mtl::VERTEX_FORMAT_FLOAT2,
                );
                msg_void_1(attribute_zero, sel(c"setOffset:"), 0usize);
                msg_void_1(
                    attribute_zero,
                    sel(c"setBufferIndex:"),
                    bindings::BUFFER_PATH_VERTICES,
                );

                let layouts = msg_id(vertex_descriptor, sel(c"layouts"));
                let layout = msg_id_1(
                    layouts,
                    sel(c"objectAtIndexedSubscript:"),
                    bindings::BUFFER_PATH_VERTICES,
                );
                msg_void_1(layout, sel(c"setStride:"), size_of::<[f32; 2]>());
                msg_void_1(
                    layout,
                    sel(c"setStepFunction:"),
                    mtl::VERTEX_STEP_FUNCTION_PER_VERTEX,
                );
                msg_void_1(
                    descriptor.as_ptr(),
                    sel(c"setVertexDescriptor:"),
                    vertex_descriptor,
                );
            }

            let attachments = msg_id(descriptor.as_ptr(), sel(c"colorAttachments"));
            let color_attachment_zero =
                msg_id_1(attachments, sel(c"objectAtIndexedSubscript:"), 0usize);
            msg_void_1(color_attachment_zero, sel(c"setPixelFormat:"), color_format);
            msg_void_1(
                color_attachment_zero,
                sel(c"setWriteMask:"),
                color_write_mask,
            );
            if blend {
                msg_void_1(color_attachment_zero, sel(c"setBlendingEnabled:"), YES);
                msg_void_1(
                    color_attachment_zero,
                    sel(c"setSourceRGBBlendFactor:"),
                    mtl::BLEND_FACTOR_ONE,
                );
                msg_void_1(
                    color_attachment_zero,
                    sel(c"setDestinationRGBBlendFactor:"),
                    mtl::BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
                );
                msg_void_1(
                    color_attachment_zero,
                    sel(c"setRgbBlendOperation:"),
                    mtl::BLEND_OPERATION_ADD,
                );
                msg_void_1(
                    color_attachment_zero,
                    sel(c"setSourceAlphaBlendFactor:"),
                    mtl::BLEND_FACTOR_ONE,
                );
                msg_void_1(
                    color_attachment_zero,
                    sel(c"setDestinationAlphaBlendFactor:"),
                    mtl::BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA,
                );
                msg_void_1(
                    color_attachment_zero,
                    sel(c"setAlphaBlendOperation:"),
                    mtl::BLEND_OPERATION_ADD,
                );
            }

            let mut error: Id = NIL;
            let state = msg_id_2(
                device,
                sel(c"newRenderPipelineStateWithDescriptor:error:"),
                descriptor.as_ptr(),
                &raw mut error,
            );
            ObjectPtr::from_owned(state).ok_or_else(|| {
                let detail = if !error.is_null() {
                    nsstring_to_string(msg_id(error, sel(c"localizedDescription")))
                } else {
                    String::from("unknown pipeline creation error")
                };
                PlatformError::InitializationFailed(format!(
                    "Metal pipeline ({vertex_name}/{fragment_name}) failed: {detail}"
                ))
            })
        }
    }

    fn make_depth_stencil(
        device: Id,
        front_pass: NSUInteger,
        back_pass: NSUInteger,
        compare: NSUInteger,
    ) -> Result<ObjectPtr, PlatformError> {
        unsafe {
            let depth_stencil_descriptor_class = get_class(c"MTLDepthStencilDescriptor");
            let stencil_descriptor_class = get_class(c"MTLStencilDescriptor");
            let depth_stencil_descriptor = ObjectPtr::from_owned(msg_id(
                msg_id(depth_stencil_descriptor_class, sel(c"alloc")),
                sel(c"init"),
            ))
            .ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "MTLDepthStencilDescriptor alloc failed",
                ))
            })?;

            let front = ObjectPtr::from_owned(msg_id(
                msg_id(stencil_descriptor_class, sel(c"alloc")),
                sel(c"init"),
            ))
            .ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "MTLStencilDescriptor alloc failed",
                ))
            })?;
            msg_void_1(front.as_ptr(), sel(c"setStencilCompareFunction:"), compare);
            msg_void_1(
                front.as_ptr(),
                sel(c"setDepthStencilPassOperation:"),
                front_pass,
            );

            let back = ObjectPtr::from_owned(msg_id(
                msg_id(stencil_descriptor_class, sel(c"alloc")),
                sel(c"init"),
            ))
            .ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "MTLStencilDescriptor alloc failed",
                ))
            })?;
            msg_void_1(back.as_ptr(), sel(c"setStencilCompareFunction:"), compare);
            msg_void_1(
                back.as_ptr(),
                sel(c"setDepthStencilPassOperation:"),
                back_pass,
            );

            msg_void_1(
                depth_stencil_descriptor.as_ptr(),
                sel(c"setFrontFaceStencil:"),
                front.as_ptr(),
            );
            msg_void_1(
                depth_stencil_descriptor.as_ptr(),
                sel(c"setBackFaceStencil:"),
                back.as_ptr(),
            );

            ObjectPtr::from_owned(msg_id_1(
                device,
                sel(c"newDepthStencilStateWithDescriptor:"),
                depth_stencil_descriptor.as_ptr(),
            ))
            .ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "newDepthStencilStateWithDescriptor failed",
                ))
            })
        }
    }

    fn build_pipelines(
        device: Id,
        library: Id,
        color_format: NSUInteger,
    ) -> Result<PipelineSet, PlatformError> {
        let all = mtl::COLOR_WRITE_MASK_ALL;
        Ok(PipelineSet {
            quad: Self::make_pipeline(
                device,
                library,
                "quad_vertex",
                "quad_fragment",
                color_format,
                true,
                1,
                0,
                all,
                false,
            )?,
            quad_opaque: Self::make_pipeline(
                device,
                library,
                "simple_quad_vertex",
                "simple_quad_fragment",
                color_format,
                false,
                1,
                0,
                all,
                false,
            )?,
            quad_simple: Self::make_pipeline(
                device,
                library,
                "simple_quad_vertex",
                "simple_quad_fragment",
                color_format,
                true,
                1,
                0,
                all,
                false,
            )?,
            quad_interior_opaque: Self::make_pipeline(
                device,
                library,
                "quad_interior_vertex",
                "simple_quad_fragment",
                color_format,
                false,
                1,
                0,
                all,
                false,
            )?,
            quad_interior_simple: Self::make_pipeline(
                device,
                library,
                "quad_interior_vertex",
                "simple_quad_fragment",
                color_format,
                true,
                1,
                0,
                all,
                false,
            )?,
            quad_frame: Self::make_pipeline(
                device,
                library,
                "quad_frame_vertex",
                "quad_fragment",
                color_format,
                true,
                1,
                0,
                all,
                false,
            )?,
            mono_sprite: Self::make_pipeline(
                device,
                library,
                "mono_sprite_vertex",
                "mono_sprite_fragment",
                color_format,
                true,
                1,
                0,
                all,
                false,
            )?,
            shadow: Self::make_pipeline(
                device,
                library,
                "shadow_vertex",
                "shadow_fragment",
                color_format,
                true,
                1,
                0,
                all,
                false,
            )?,
            underline: Self::make_pipeline(
                device,
                library,
                "underline_vertex",
                "underline_fragment",
                color_format,
                true,
                1,
                0,
                all,
                false,
            )?,
            poly_sprite: Self::make_pipeline(
                device,
                library,
                "poly_sprite_vertex",
                "poly_sprite_fragment",
                color_format,
                true,
                1,
                0,
                all,
                false,
            )?,
            composite: Self::make_pipeline(
                device,
                library,
                "composite_vertex",
                "composite_fragment",
                color_format,
                true,
                1,
                0,
                all,
                false,
            )?,
            path: Self::make_pipeline(
                device,
                library,
                "path_vertex",
                "path_fragment",
                color_format,
                true,
                1,
                0,
                all,
                false,
            )?,
            path_stencil: Self::make_pipeline(
                device,
                library,
                "path_coverage_vertex",
                "path_stencil_fragment",
                mtl::PIXEL_FORMAT_R8_UNORM,
                false,
                4,
                mtl::PIXEL_FORMAT_STENCIL8,
                mtl::COLOR_WRITE_MASK_NONE,
                true,
            )?,
            path_cover: Self::make_pipeline(
                device,
                library,
                "path_cover_vertex",
                "path_cover_fragment",
                mtl::PIXEL_FORMAT_R8_UNORM,
                false,
                4,
                mtl::PIXEL_FORMAT_STENCIL8,
                all,
                false,
            )?,
            blur: Self::make_pipeline(
                device,
                library,
                "fullscreen_vertex",
                "blur_fragment",
                color_format,
                false,
                1,
                0,
                all,
                false,
            )?,
            downsample: Self::make_pipeline(
                device,
                library,
                "fullscreen_vertex",
                "downsample_fragment",
                color_format,
                false,
                1,
                0,
                all,
                false,
            )?,
            fill: Self::make_pipeline(
                device,
                library,
                "fullscreen_vertex",
                "fill_fragment",
                color_format,
                false,
                1,
                0,
                all,
                false,
            )?,
            depth_stencil_nonzero: Self::make_depth_stencil(
                device,
                mtl::STENCIL_OPERATION_INCREMENT_WRAP,
                mtl::STENCIL_OPERATION_DECREMENT_WRAP,
                mtl::COMPARE_FUNCTION_ALWAYS,
            )?,
            depth_stencil_even_odd: Self::make_depth_stencil(
                device,
                mtl::STENCIL_OPERATION_INVERT,
                mtl::STENCIL_OPERATION_INVERT,
                mtl::COMPARE_FUNCTION_ALWAYS,
            )?,
            depth_stencil_cover: Self::make_depth_stencil(
                device,
                mtl::STENCIL_OPERATION_ZERO,
                mtl::STENCIL_OPERATION_ZERO,
                mtl::COMPARE_FUNCTION_NOT_EQUAL,
            )?,
        })
    }

    fn create_2d_texture(
        device: Id,
        width: u32,
        height: u32,
        pixel_format: NSUInteger,
        mipmapped: bool,
        usage: NSUInteger,
        storage_mode: NSUInteger,
    ) -> Result<ObjectPtr, PlatformError> {
        let texture_descriptor_class = get_class(c"MTLTextureDescriptor");
        unsafe {
            let descriptor = msg_id_4(
                texture_descriptor_class,
                sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
                pixel_format,
                width as NSUInteger,
                height as NSUInteger,
                if mipmapped { YES } else { NO },
            );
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

    fn create_2d_array_texture(
        device: Id,
        width: u32,
        height: u32,
        layers: u32,
        pixel_format: NSUInteger,
    ) -> Result<ObjectPtr, PlatformError> {
        let texture_descriptor_class = get_class(c"MTLTextureDescriptor");
        unsafe {
            let descriptor = msg_id_4(
                texture_descriptor_class,
                sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
                pixel_format,
                width as NSUInteger,
                height as NSUInteger,
                NO,
            );
            msg_void_1(
                descriptor,
                sel(c"setTextureType:"),
                mtl::TEXTURE_TYPE_2D_ARRAY,
            );
            msg_void_1(descriptor, sel(c"setArrayLength:"), layers as NSUInteger);
            msg_void_1(
                descriptor,
                sel(c"setUsage:"),
                mtl::TEXTURE_USAGE_SHADER_READ | mtl::TEXTURE_USAGE_RENDER_TARGET,
            );
            msg_void_1(
                descriptor,
                sel(c"setStorageMode:"),
                mtl::STORAGE_MODE_PRIVATE,
            );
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

    fn create_msaa_texture(
        device: Id,
        width: u32,
        height: u32,
        pixel_format: NSUInteger,
    ) -> Result<ObjectPtr, PlatformError> {
        let texture_descriptor_class = get_class(c"MTLTextureDescriptor");
        unsafe {
            let descriptor = msg_id_4(
                texture_descriptor_class,
                sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
                pixel_format,
                width as NSUInteger,
                height as NSUInteger,
                NO,
            );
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
            msg_void_1(
                descriptor,
                sel(c"setStorageMode:"),
                mtl::STORAGE_MODE_PRIVATE,
            );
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

    fn ensure_buffer(
        device: Id,
        slot_buffer: &mut Option<ObjectPtr>,
        slot_capacity: &mut usize,
        required: usize,
        options: NSUInteger,
    ) -> Result<Id, PlatformError> {
        if slot_buffer.is_none() || *slot_capacity < required {
            let capacity = FrameBufferLayout::ring_slot_capacity(*slot_capacity, required);
            let buffer = unsafe {
                ObjectPtr::from_owned(msg_id_2(
                    device,
                    sel(c"newBufferWithLength:options:"),
                    capacity as NSUInteger,
                    options,
                ))
            }
            .ok_or_else(|| {
                PlatformError::Backend(format!("MTLDevice.newBufferWithLength({capacity}) failed"))
            })?;
            *slot_buffer = Some(buffer);
            *slot_capacity = capacity;
        }
        Ok(slot_buffer.as_ref().map_or(NIL, ObjectPtr::as_ptr))
    }

    fn acquire_pooled_target(
        &mut self,
        width: u32,
        height: u32,
        is_bgra: bool,
    ) -> Result<usize, PlatformError> {
        let rounded_width = width.max(1).div_ceil(TARGET_GRANULARITY) * TARGET_GRANULARITY;
        let rounded_height = height.max(1).div_ceil(TARGET_GRANULARITY) * TARGET_GRANULARITY;
        let pixel_format = if is_bgra {
            mtl::PIXEL_FORMAT_BGRA8_UNORM
        } else {
            mtl::PIXEL_FORMAT_RGBA8_UNORM
        };
        let pixel_format_u64 = pixel_format as u64;
        for (index, target) in self.pool_targets.iter_mut().enumerate() {
            if !target.in_use
                && target.width == rounded_width
                && target.height == rounded_height
                && target.pixel_format == pixel_format_u64
            {
                target.in_use = true;
                target.last_used = self.frame_counter;
                return Ok(index);
            }
        }
        let texture = Self::create_2d_texture(
            self.device.as_ptr(),
            rounded_width,
            rounded_height,
            pixel_format,
            false,
            mtl::TEXTURE_USAGE_SHADER_READ | mtl::TEXTURE_USAGE_RENDER_TARGET,
            mtl::STORAGE_MODE_PRIVATE,
        )?;
        let index = self.pool_targets.len();
        self.pool_targets.push(PooledTarget {
            texture,
            width: rounded_width,
            height: rounded_height,
            pixel_format: pixel_format_u64,
            last_used: self.frame_counter,
            in_use: true,
        });
        Ok(index)
    }

    fn release_pooled_targets(&mut self) {
        let now = self.frame_counter;
        for target in &mut self.pool_targets {
            target.in_use = false;
        }
        self.pool_targets
            .retain(|target| now.saturating_sub(target.last_used) <= TARGET_IDLE_FRAMES);
    }

    fn flush_uploads(&mut self, command_buffer: Id) {
        if self.pending_uploads.is_empty() {
            return;
        }
        unsafe {
            let blit = msg_id(command_buffer, sel(c"blitCommandEncoder"));
            if blit.is_null() {
                self.pending_uploads.clear();
                return;
            }
            let copy_selector = sel(c"copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:");
            for upload in self.pending_uploads.drain(..) {
                msg_metal_copy_buffer_to_texture(
                    blit,
                    copy_selector,
                    upload.staging.as_ptr(),
                    upload.staging_offset,
                    upload.bytes_per_row,
                    upload.bytes_per_row * (upload.height as usize),
                    MTLSize {
                        width: upload.width as usize,
                        height: upload.height as usize,
                        depth: 1,
                    },
                    upload.texture.as_ptr(),
                    0,
                    0,
                    MTLOrigin {
                        x: upload.x as usize,
                        y: upload.y as usize,
                        z: 0,
                    },
                );
                if upload.mipmapped {
                    msg_void_1(
                        blit,
                        sel(c"generateMipmapsForTexture:"),
                        upload.texture.as_ptr(),
                    );
                }
            }
            msg_void(blit, sel(c"endEncoding"));
        }
        self.slots[self.slot_index].staging_used = 0;
    }

    fn upload_scene_to_slot(
        &mut self,
        layout: &FrameBufferLayout,
    ) -> Result<(Id, Id), PlatformError> {
        let slot = &mut self.slots[self.slot_index];
        let instance_buffer = Self::ensure_buffer(
            self.device.as_ptr(),
            &mut slot.instances,
            &mut slot.instance_capacity,
            layout.total_bytes,
            mtl::RESOURCE_SHARED_WRITE_COMBINED,
        )?;
        unsafe {
            let base = msg_id(instance_buffer, sel(c"contents")).cast::<u8>();
            copy_pod_slice(base, layout.quads_offset, &self.prepared.quads);
            copy_pod_slice(
                base,
                layout.mono_sprites_offset,
                &self.prepared.monochrome_sprites,
            );
            copy_pod_slice(base, layout.clips_offset, &self.prepared.clips);
            copy_pod_slice(base, layout.shadows_offset, &self.prepared.shadows);
            copy_pod_slice(base, layout.underlines_offset, &self.prepared.underlines);
            copy_pod_slice(
                base,
                layout.poly_sprites_offset,
                &self.prepared.polychrome_sprites,
            );
            copy_pod_slice(base, layout.composites_offset, &self.prepared.layers);
            copy_pod_slice(base, layout.paths_offset, &self.prepared.gpu_path_fills);
        }

        let path_vertex_bytes = self
            .prepared
            .path_vertices_xy
            .len()
            .max(1)
            .saturating_mul(size_of::<[f32; 2]>());
        let path_vertex_buffer = Self::ensure_buffer(
            self.device.as_ptr(),
            &mut slot.path_vertices,
            &mut slot.path_vertex_capacity,
            align_up_256(path_vertex_bytes).max(MIN_FRAME_BUFFER_BYTES / 2),
            mtl::RESOURCE_SHARED_WRITE_COMBINED,
        )?;
        if !self.prepared.path_vertices_xy.is_empty() {
            unsafe {
                let destination = msg_id(path_vertex_buffer, sel(c"contents")).cast::<u8>();
                let source = cast_slice::<[f32; 2], u8>(&self.prepared.path_vertices_xy);
                ptr::copy_nonoverlapping(source.as_ptr(), destination, source.len());
            }
        }
        Ok((instance_buffer, path_vertex_buffer))
    }

    fn encode_path_coverage_passes(
        &mut self,
        command_buffer: Id,
        path_vertex_buffer: Id,
        is_bgra: bool,
    ) -> Result<(), PlatformError> {
        if self.prepared.path_draws.is_empty() {
            return Ok(());
        }
        let width = self.prepared.path_texture_width;
        let height = self.prepared.path_texture_height;
        let layers = self.prepared.path_texture_layers;

        // Grow path coverage targets monotonically (high-water mark) so alternating width/height
        // spikes do not trigger per-frame texture reallocations.
        let (allocated_width, allocated_height, allocated_layers, needs_allocation) =
            match self.path_targets {
                Some(ref existing_targets) => {
                    let target_width = existing_targets.width.max(width);
                    let target_height = existing_targets.height.max(height);
                    let target_layers = existing_targets.layers.max(layers);
                    let needs_growth = target_width > existing_targets.width
                        || target_height > existing_targets.height
                        || target_layers > existing_targets.layers;
                    (target_width, target_height, target_layers, needs_growth)
                }
                None => (width, height, layers, true),
            };
        if needs_allocation {
            let coverage_array = Self::create_2d_array_texture(
                self.device.as_ptr(),
                allocated_width,
                allocated_height,
                allocated_layers,
                mtl::PIXEL_FORMAT_R8_UNORM,
            )?;
            let msaa_r8 = Self::create_msaa_texture(
                self.device.as_ptr(),
                allocated_width,
                allocated_height,
                mtl::PIXEL_FORMAT_R8_UNORM,
            )?;
            let msaa_stencil = Self::create_msaa_texture(
                self.device.as_ptr(),
                allocated_width,
                allocated_height,
                mtl::PIXEL_FORMAT_STENCIL8,
            )?;
            self.path_targets = Some(PathTargets {
                coverage_array,
                msaa_r8,
                msaa_stencil,
                width: allocated_width,
                height: allocated_height,
                layers: allocated_layers,
            });
        }

        let path_texture = self.path_targets.as_ref().expect("path targets allocated");
        let pipelines = if is_bgra {
            &self.pipelines_bgra
        } else {
            &self.pipelines_rgba
        };
        let uniforms = Uniforms {
            viewport: [path_texture.width as f32, path_texture.height as f32],
            clip_count: 1,
            reserved: 0,
            origin: [0.0, 0.0],
            reserved1: [0.0, 0.0],
        };

        for layer_index in 0..layers {
            unsafe {
                let render_pass_descriptor = msg_id(
                    get_class(c"MTLRenderPassDescriptor"),
                    sel(c"renderPassDescriptor"),
                );
                let color_attachment = msg_id_1(
                    msg_id(render_pass_descriptor, sel(c"colorAttachments")),
                    sel(c"objectAtIndexedSubscript:"),
                    0usize,
                );
                msg_void_1(
                    color_attachment,
                    sel(c"setTexture:"),
                    path_texture.msaa_r8.as_ptr(),
                );
                msg_void_1(
                    color_attachment,
                    sel(c"setResolveTexture:"),
                    path_texture.coverage_array.as_ptr(),
                );
                msg_void_1(
                    color_attachment,
                    sel(c"setResolveSlice:"),
                    layer_index as NSUInteger,
                );
                msg_void_1(
                    color_attachment,
                    sel(c"setLoadAction:"),
                    mtl::LOAD_ACTION_CLEAR,
                );
                msg_void_1(
                    color_attachment,
                    sel(c"setStoreAction:"),
                    mtl::STORE_ACTION_MULTISAMPLE_RESOLVE,
                );
                msg_metal_clear_color(
                    color_attachment,
                    sel(c"setClearColor:"),
                    MTLClearColor::new(0.0, 0.0, 0.0, 0.0),
                );

                let stencil_attachment = msg_id(render_pass_descriptor, sel(c"stencilAttachment"));
                msg_void_1(
                    stencil_attachment,
                    sel(c"setTexture:"),
                    path_texture.msaa_stencil.as_ptr(),
                );
                msg_void_1(
                    stencil_attachment,
                    sel(c"setLoadAction:"),
                    mtl::LOAD_ACTION_CLEAR,
                );
                msg_void_1(
                    stencil_attachment,
                    sel(c"setStoreAction:"),
                    mtl::STORE_ACTION_DONT_CARE,
                );

                let encoder = msg_id_1(
                    command_buffer,
                    sel(c"renderCommandEncoderWithDescriptor:"),
                    render_pass_descriptor,
                );
                if encoder.is_null() {
                    continue;
                }
                msg_void_3(
                    encoder,
                    sel(c"setVertexBytes:length:atIndex:"),
                    bytes_of(&uniforms).as_ptr().cast::<c_void>(),
                    size_of::<Uniforms>(),
                    bindings::BUFFER_UNIFORMS,
                );
                msg_void_3(
                    encoder,
                    sel(c"setVertexBuffer:offset:atIndex:"),
                    path_vertex_buffer,
                    0usize,
                    bindings::BUFFER_PATH_VERTICES,
                );
                msg_void_1(encoder, sel(c"setStencilReferenceValue:"), 0u32);

                for draw in &self.prepared.path_draws {
                    if draw.layer != layer_index {
                        continue;
                    }
                    if let Some(scissor) = draw.scissor.to_mtl_scissor(SurfaceSize {
                        width: path_texture.width,
                        height: path_texture.height,
                    }) {
                        msg_metal_scissor(encoder, sel(c"setScissorRect:"), scissor);
                    }
                    // Step 1: stencil pass
                    msg_void_1(
                        encoder,
                        sel(c"setRenderPipelineState:"),
                        pipelines.path_stencil.as_ptr(),
                    );
                    msg_void_1(
                        encoder,
                        sel(c"setDepthStencilState:"),
                        if draw.even_odd {
                            pipelines.depth_stencil_even_odd.as_ptr()
                        } else {
                            pipelines.depth_stencil_nonzero.as_ptr()
                        },
                    );
                    msg_void_3(
                        encoder,
                        sel(c"drawPrimitives:vertexStart:vertexCount:"),
                        mtl::PRIMITIVE_TYPE_TRIANGLE,
                        draw.vertex_start as NSUInteger,
                        draw.vertex_count as NSUInteger,
                    );
                    // Step 2: cover pass (test != 0, zero stencil)
                    msg_void_1(
                        encoder,
                        sel(c"setRenderPipelineState:"),
                        pipelines.path_cover.as_ptr(),
                    );
                    msg_void_1(
                        encoder,
                        sel(c"setDepthStencilState:"),
                        pipelines.depth_stencil_cover.as_ptr(),
                    );
                    msg_void_3(
                        encoder,
                        sel(c"drawPrimitives:vertexStart:vertexCount:"),
                        mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                        0usize,
                        4usize,
                    );
                }

                msg_void(encoder, sel(c"endEncoding"));
            }
        }
        Ok(())
    }

    unsafe fn begin_color_render_encoder(
        command_buffer: Id,
        target_texture: Id,
        load_action: NSUInteger,
        clear_color: Option<MTLClearColor>,
    ) -> Id {
        unsafe {
            let render_pass_descriptor = msg_id(
                get_class(c"MTLRenderPassDescriptor"),
                sel(c"renderPassDescriptor"),
            );
            let color_attachment_zero = msg_id_1(
                msg_id(render_pass_descriptor, sel(c"colorAttachments")),
                sel(c"objectAtIndexedSubscript:"),
                0usize,
            );
            msg_void_1(color_attachment_zero, sel(c"setTexture:"), target_texture);
            msg_void_1(color_attachment_zero, sel(c"setLoadAction:"), load_action);
            msg_void_1(
                color_attachment_zero,
                sel(c"setStoreAction:"),
                mtl::STORE_ACTION_STORE,
            );
            if let Some(color) = clear_color {
                msg_metal_clear_color(color_attachment_zero, sel(c"setClearColor:"), color);
            }
            msg_id_1(
                command_buffer,
                sel(c"renderCommandEncoderWithDescriptor:"),
                render_pass_descriptor,
            )
        }
    }

    unsafe fn bind_common_pass_state(
        &self,
        encoder: Id,
        instance_buffer: Id,
        layout: &FrameBufferLayout,
        uniforms: &Uniforms,
    ) {
        unsafe {
            msg_void_3(
                encoder,
                sel(c"setVertexBytes:length:atIndex:"),
                bytes_of(uniforms).as_ptr().cast::<c_void>(),
                size_of::<Uniforms>(),
                bindings::BUFFER_UNIFORMS,
            );
            msg_void_3(
                encoder,
                sel(c"setFragmentBytes:length:atIndex:"),
                bytes_of(uniforms).as_ptr().cast::<c_void>(),
                size_of::<Uniforms>(),
                bindings::BUFFER_UNIFORMS,
            );
            msg_void_3(
                encoder,
                sel(c"setVertexBuffer:offset:atIndex:"),
                instance_buffer,
                layout.clips_offset,
                bindings::BUFFER_CLIPS,
            );
            msg_void_3(
                encoder,
                sel(c"setFragmentBuffer:offset:atIndex:"),
                instance_buffer,
                layout.clips_offset,
                bindings::BUFFER_CLIPS,
            );
            msg_void_3(
                encoder,
                sel(c"setVertexBytes:length:atIndex:"),
                bytes_of(&layout.sizes).as_ptr().cast::<c_void>(),
                size_of::<MslBufferSizes>(),
                bindings::BUFFER_MSL_SIZES,
            );
            msg_void_3(
                encoder,
                sel(c"setFragmentBytes:length:atIndex:"),
                bytes_of(&layout.sizes).as_ptr().cast::<c_void>(),
                size_of::<MslBufferSizes>(),
                bindings::BUFFER_MSL_SIZES,
            );
            msg_void_2(
                encoder,
                sel(c"setFragmentSamplerState:atIndex:"),
                self.linear_sampler.as_ptr(),
                bindings::SAMPLER_LINEAR,
            );
            let path_coverage = self
                .path_targets
                .as_ref()
                .map_or(self.dummy_r8_array.as_ptr(), |path_texture| {
                    path_texture.coverage_array.as_ptr()
                });
            msg_void_2(
                encoder,
                sel(c"setFragmentTexture:atIndex:"),
                path_coverage,
                bindings::TEXTURE_PATH_COVERAGE,
            );
            msg_void_2(
                encoder,
                sel(c"setFragmentTexture:atIndex:"),
                self.dummy_rgba_array.as_ptr(),
                bindings::TEXTURE_PATH_PICTURES,
            );
            msg_void_2(
                encoder,
                sel(c"setFragmentTexture:atIndex:"),
                self.dummy_2d.as_ptr(),
                bindings::TEXTURE_BACKDROP,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_fullscreen_to_pooled(
        &self,
        command_buffer: Id,
        target_index: usize,
        pipeline: Id,
        uniforms: &BlurUniforms,
        source_texture: Id,
    ) {
        let destination = self.pool_targets[target_index].texture.as_ptr();
        unsafe {
            let encoder = Self::begin_color_render_encoder(
                command_buffer,
                destination,
                mtl::LOAD_ACTION_CLEAR,
                Some(MTLClearColor::new(0.0, 0.0, 0.0, 0.0)),
            );
            if encoder.is_null() {
                return;
            }
            msg_void_1(encoder, sel(c"setRenderPipelineState:"), pipeline);
            msg_void_3(
                encoder,
                sel(c"setFragmentBytes:length:atIndex:"),
                bytes_of(uniforms).as_ptr().cast::<c_void>(),
                size_of::<BlurUniforms>(),
                bindings::BUFFER_BLUR_UNIFORMS,
            );
            msg_void_2(
                encoder,
                sel(c"setFragmentTexture:atIndex:"),
                source_texture,
                bindings::TEXTURE_BOUND,
            );
            msg_void_2(
                encoder,
                sel(c"setFragmentSamplerState:atIndex:"),
                self.linear_sampler.as_ptr(),
                bindings::SAMPLER_LINEAR,
            );
            msg_void_3(
                encoder,
                sel(c"drawPrimitives:vertexStart:vertexCount:"),
                mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                0usize,
                4usize,
            );
            msg_void(encoder, sel(c"endEncoding"));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_backdrop_blur(
        &mut self,
        command_buffer: Id,
        source_texture: Id,
        source_rectangle: PxRect,
        source_width: u32,
        source_height: u32,
        composite: &LayerComposite,
        clip_bounds: [f32; 4],
        is_bgra: bool,
        output_composite_uniforms: &mut CompositeUniforms,
    ) -> Result<Option<usize>, PlatformError> {
        let region = PxRect::cover(composite.bounds)
            .inflate(1)
            .intersect(source_rectangle)
            .intersect(PxRect::cover(clip_bounds));
        if region.is_empty() {
            return Ok(None);
        }

        let sigma = composite.backdrop_sigma.max(0.0);
        let factor: i32 = if sigma <= 8.0 {
            1
        } else if sigma <= 16.0 {
            2
        } else if sigma <= 32.0 {
            4
        } else {
            8
        };
        let reduced = if factor == 1 {
            sigma
        } else {
            (sigma * sigma - (factor * factor) as f32 * 0.25)
                .max(0.25)
                .sqrt()
                / (factor as f32)
        };
        let margin = (3.0 * sigma).ceil() as i32 + factor;
        let extent = region.inflate(margin);
        let work_width = ((extent.width + factor - 1) / factor).max(1) as u32;
        let work_height = ((extent.height + factor - 1) / factor).max(1) as u32;

        let downsample_pipeline = if is_bgra {
            self.pipelines_bgra.downsample.as_ptr()
        } else {
            self.pipelines_rgba.downsample.as_ptr()
        };
        let blur_pipeline = if is_bgra {
            self.pipelines_bgra.blur.as_ptr()
        } else {
            self.pipelines_rgba.blur.as_ptr()
        };

        let mut input_texture = source_texture;
        let mut offset_x = (extent.x - source_rectangle.x) as f32;
        let mut offset_y = (extent.y - source_rectangle.y) as f32;
        let mut inverse_width = 1.0 / (source_width.max(1) as f32);
        let mut inverse_height = 1.0 / (source_height.max(1) as f32);

        if factor > 1 {
            let downsample_target_index =
                self.acquire_pooled_target(work_width, work_height, is_bgra)?;
            let downsample_uniforms = BlurUniforms {
                source_offset: [offset_x, offset_y],
                source_scale: [factor as f32, factor as f32],
                inverse_source_size: [inverse_width, inverse_height],
                direction: [0.0, 0.0],
                tap_count: (factor / 2).max(1) as u32,
                ..BlurUniforms::default()
            };
            self.encode_fullscreen_to_pooled(
                command_buffer,
                downsample_target_index,
                downsample_pipeline,
                &downsample_uniforms,
                input_texture,
            );
            let downsample_target = &self.pool_targets[downsample_target_index];
            input_texture = downsample_target.texture.as_ptr();
            offset_x = 0.0;
            offset_y = 0.0;
            inverse_width = 1.0 / (downsample_target.width as f32);
            inverse_height = 1.0 / (downsample_target.height as f32);
        }

        // Horizontal blur pass
        let ping_index = self.acquire_pooled_target(work_width, work_height, is_bgra)?;
        let mut pass_uniforms = BlurUniforms {
            source_offset: [offset_x, offset_y],
            source_scale: [1.0, 1.0],
            inverse_source_size: [inverse_width, inverse_height],
            direction: [1.0, 0.0],
            tap_count: 1,
            ..BlurUniforms::default()
        };
        pass_uniforms.tap_count = compute_blur_taps(reduced, &mut pass_uniforms);
        self.encode_fullscreen_to_pooled(
            command_buffer,
            ping_index,
            blur_pipeline,
            &pass_uniforms,
            input_texture,
        );

        // Vertical blur pass using the actual pooled horizontal target dimensions
        let pong_index = self.acquire_pooled_target(work_width, work_height, is_bgra)?;
        let (ping_texture, ping_width, ping_height) = {
            let pooled_target = &self.pool_targets[ping_index];
            (
                pooled_target.texture.as_ptr(),
                pooled_target.width,
                pooled_target.height,
            )
        };
        pass_uniforms.source_offset = [0.0, 0.0];
        pass_uniforms.inverse_source_size = [1.0 / (ping_width as f32), 1.0 / (ping_height as f32)];
        pass_uniforms.direction = [0.0, 1.0];
        self.encode_fullscreen_to_pooled(
            command_buffer,
            pong_index,
            blur_pipeline,
            &pass_uniforms,
            ping_texture,
        );

        let pong = &self.pool_targets[pong_index];
        output_composite_uniforms.backdrop_rect =
            [extent.x as f32, extent.y as f32, factor as f32, 0.0];
        output_composite_uniforms.backdrop_size = [pong.width as f32, pong.height as f32];
        Ok(Some(pong_index))
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_render_pass_batches(
        &mut self,
        command_buffer: Id,
        encoder: &mut Id,
        target_texture: Id,
        target_rectangle: PxRect,
        target_width: u32,
        target_height: u32,
        is_bgra: bool,
        instance_buffer: Id,
        layout: &FrameBufferLayout,
        uniforms: &Uniforms,
        batch_start: usize,
        batch_count: usize,
        active_scissor: Option<MTLScissorRect>,
    ) -> Result<(), PlatformError> {
        if encoder.is_null() {
            return Ok(());
        }
        unsafe {
            self.bind_common_pass_state(*encoder, instance_buffer, layout, uniforms);
            if let Some(scissor_rectangle) = active_scissor {
                msg_metal_scissor(*encoder, sel(c"setScissorRect:"), scissor_rectangle);
            }
        }

        let draw_selector =
            sel(c"drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:");
        let draw_instanced: unsafe extern "C" fn(
            Id,
            crate::abi::Sel,
            NSUInteger,
            NSUInteger,
            NSUInteger,
            NSUInteger,
            NSUInteger,
        ) = unsafe { core::mem::transmute(crate::objc::objc_msgSend as *const c_void) };

        for batch_index in batch_start..(batch_start + batch_count) {
            let batch = self.prepared.batches[batch_index];
            if batch.kind == PrimitiveKind::Layer {
                let composite = self.prepared.layers[batch.first_instance as usize];
                let source_layer_index = composite.source as usize;
                let layer_target = self
                    .layer_targets
                    .get(source_layer_index)
                    .copied()
                    .flatten();
                let source_rectangle = self
                    .prepared
                    .layer_plans
                    .get(source_layer_index)
                    .map_or(PxRect::default(), |plan| plan.rectangle);

                let mut composite_uniforms = CompositeUniforms {
                    content_rect: if layer_target.is_some() {
                        [
                            source_rectangle.x as f32,
                            source_rectangle.y as f32,
                            source_rectangle.width as f32,
                            source_rectangle.height as f32,
                        ]
                    } else {
                        [0.0; 4]
                    },
                    backdrop_rect: [0.0, 0.0, 1.0, 0.0],
                    backdrop_size: [1.0, 1.0],
                    reserved: [0.0, 0.0],
                };

                let mut backdrop_target: Option<usize> = None;
                if (composite.flags & LayerComposite::BACKDROP_FLAG) != 0 {
                    let clip_index = if (composite.clip as usize) < self.prepared.clips.len() {
                        composite.clip as usize
                    } else {
                        0
                    };
                    let clip_bounds = self.prepared.clips[clip_index].bounds;

                    // Suspend render pass so prior draws into `target_texture` are visible to the
                    // backdrop blur passes, then resume on `target_texture` with `MTLLoadActionLoad`.
                    unsafe {
                        msg_void(*encoder, sel(c"endEncoding"));
                    }
                    *encoder = NIL;

                    backdrop_target = self.encode_backdrop_blur(
                        command_buffer,
                        target_texture,
                        target_rectangle,
                        target_width,
                        target_height,
                        &composite,
                        clip_bounds,
                        is_bgra,
                        &mut composite_uniforms,
                    )?;

                    *encoder = unsafe {
                        Self::begin_color_render_encoder(
                            command_buffer,
                            target_texture,
                            mtl::LOAD_ACTION_LOAD,
                            None,
                        )
                    };
                    if encoder.is_null() {
                        return Ok(());
                    }
                    unsafe {
                        self.bind_common_pass_state(*encoder, instance_buffer, layout, uniforms);
                        if let Some(scissor_rectangle) = active_scissor {
                            msg_metal_scissor(*encoder, sel(c"setScissorRect:"), scissor_rectangle);
                        }
                    }
                }

                if layer_target.is_none() && backdrop_target.is_none() {
                    continue;
                }

                let content_texture = layer_target.map_or(self.dummy_2d.as_ptr(), |pool_index| {
                    self.pool_targets[pool_index].texture.as_ptr()
                });
                let backdrop_texture = backdrop_target
                    .map_or(self.dummy_2d.as_ptr(), |pool_index| {
                        self.pool_targets[pool_index].texture.as_ptr()
                    });
                let composite_pipeline = if is_bgra {
                    self.pipelines_bgra.composite.as_ptr()
                } else {
                    self.pipelines_rgba.composite.as_ptr()
                };

                unsafe {
                    msg_void_1(
                        *encoder,
                        sel(c"setRenderPipelineState:"),
                        composite_pipeline,
                    );
                    msg_void_3(
                        *encoder,
                        sel(c"setVertexBuffer:offset:atIndex:"),
                        instance_buffer,
                        layout.composites_offset,
                        bindings::BUFFER_COMPOSITES,
                    );
                    msg_void_3(
                        *encoder,
                        sel(c"setFragmentBuffer:offset:atIndex:"),
                        instance_buffer,
                        layout.composites_offset,
                        bindings::BUFFER_COMPOSITES,
                    );
                    msg_void_3(
                        *encoder,
                        sel(c"setFragmentBytes:length:atIndex:"),
                        bytes_of(&composite_uniforms).as_ptr().cast::<c_void>(),
                        size_of::<CompositeUniforms>(),
                        bindings::BUFFER_COMPOSITE_UNIFORMS,
                    );
                    msg_void_2(
                        *encoder,
                        sel(c"setFragmentTexture:atIndex:"),
                        content_texture,
                        bindings::TEXTURE_BOUND,
                    );
                    msg_void_2(
                        *encoder,
                        sel(c"setFragmentTexture:atIndex:"),
                        backdrop_texture,
                        bindings::TEXTURE_BACKDROP,
                    );
                    draw_instanced(
                        *encoder,
                        draw_selector,
                        mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                        0,
                        4,
                        batch.count as NSUInteger,
                        batch.first_instance as NSUInteger,
                    );
                }
                continue;
            }

            let pipelines = if is_bgra {
                &self.pipelines_bgra
            } else {
                &self.pipelines_rgba
            };

            if batch.kind == PrimitiveKind::Quad {
                unsafe {
                    msg_void_3(
                        *encoder,
                        sel(c"setVertexBuffer:offset:atIndex:"),
                        instance_buffer,
                        layout.quads_offset,
                        bindings::BUFFER_QUADS,
                    );
                    msg_void_3(
                        *encoder,
                        sel(c"setFragmentBuffer:offset:atIndex:"),
                        instance_buffer,
                        layout.quads_offset,
                        bindings::BUFFER_QUADS,
                    );
                }

                let end_instance = batch.first_instance + batch.count;
                let mut instance_index = batch.first_instance;
                while instance_index < end_instance {
                    let mode = classify_quad(
                        &self.prepared.quads[instance_index as usize],
                        &self.prepared.clips,
                    );
                    match mode {
                        QuadDrawMode::Skip => {
                            instance_index += 1;
                        }
                        QuadDrawMode::Opaque | QuadDrawMode::Simple | QuadDrawMode::Shaped => {
                            let run_start = instance_index;
                            instance_index += 1;
                            while instance_index < end_instance
                                && classify_quad(
                                    &self.prepared.quads[instance_index as usize],
                                    &self.prepared.clips,
                                ) == mode
                            {
                                instance_index += 1;
                            }
                            let pipeline = match mode {
                                QuadDrawMode::Opaque => pipelines.quad_opaque.as_ptr(),
                                QuadDrawMode::Simple => pipelines.quad_simple.as_ptr(),
                                _ => pipelines.quad.as_ptr(),
                            };
                            unsafe {
                                msg_void_1(*encoder, sel(c"setRenderPipelineState:"), pipeline);
                                draw_instanced(
                                    *encoder,
                                    draw_selector,
                                    mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                                    0,
                                    4,
                                    (instance_index - run_start) as NSUInteger,
                                    run_start as NSUInteger,
                                );
                            }
                        }
                        QuadDrawMode::Split {
                            interior_opaque,
                            skip_interior,
                        } => {
                            if !skip_interior {
                                let interior_pipeline = if interior_opaque {
                                    pipelines.quad_interior_opaque.as_ptr()
                                } else {
                                    pipelines.quad_interior_simple.as_ptr()
                                };
                                unsafe {
                                    msg_void_1(
                                        *encoder,
                                        sel(c"setRenderPipelineState:"),
                                        interior_pipeline,
                                    );
                                    draw_instanced(
                                        *encoder,
                                        draw_selector,
                                        mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                                        0,
                                        4,
                                        1,
                                        instance_index as NSUInteger,
                                    );
                                }
                            }
                            unsafe {
                                msg_void_1(
                                    *encoder,
                                    sel(c"setRenderPipelineState:"),
                                    pipelines.quad_frame.as_ptr(),
                                );
                                draw_instanced(
                                    *encoder,
                                    draw_selector,
                                    mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                                    0,
                                    10,
                                    1,
                                    instance_index as NSUInteger,
                                );
                            }
                            instance_index += 1;
                        }
                    }
                }
                continue;
            }

            let (pipeline, buffer_offset, buffer_slot) = match batch.kind {
                PrimitiveKind::Quad => unreachable!(),
                PrimitiveKind::MonoSprite => (
                    pipelines.mono_sprite.as_ptr(),
                    layout.mono_sprites_offset,
                    bindings::BUFFER_MONO_SPRITES,
                ),
                PrimitiveKind::Shadow => (
                    pipelines.shadow.as_ptr(),
                    layout.shadows_offset,
                    bindings::BUFFER_SHADOWS,
                ),
                PrimitiveKind::Underline => (
                    pipelines.underline.as_ptr(),
                    layout.underlines_offset,
                    bindings::BUFFER_UNDERLINES,
                ),
                PrimitiveKind::PolySprite => (
                    pipelines.poly_sprite.as_ptr(),
                    layout.poly_sprites_offset,
                    bindings::BUFFER_POLY_SPRITES,
                ),
                PrimitiveKind::Path => (
                    pipelines.path.as_ptr(),
                    layout.paths_offset,
                    bindings::BUFFER_PATHS,
                ),
                PrimitiveKind::Layer => unreachable!(),
            };

            unsafe {
                msg_void_1(*encoder, sel(c"setRenderPipelineState:"), pipeline);
                msg_void_3(
                    *encoder,
                    sel(c"setVertexBuffer:offset:atIndex:"),
                    instance_buffer,
                    buffer_offset,
                    buffer_slot,
                );
                msg_void_3(
                    *encoder,
                    sel(c"setFragmentBuffer:offset:atIndex:"),
                    instance_buffer,
                    buffer_offset,
                    buffer_slot,
                );
                if matches!(
                    batch.kind,
                    PrimitiveKind::MonoSprite | PrimitiveKind::PolySprite
                ) {
                    let texture = self
                        .textures
                        .get(batch.texture_id as usize)
                        .and_then(|option| option.as_ref())
                        .map_or(self.dummy_2d.as_ptr(), |entry| entry.handle.as_ptr());
                    msg_void_2(
                        *encoder,
                        sel(c"setFragmentTexture:atIndex:"),
                        texture,
                        bindings::TEXTURE_BOUND,
                    );
                }
                draw_instanced(
                    *encoder,
                    draw_selector,
                    mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                    0,
                    4,
                    batch.count as NSUInteger,
                    batch.first_instance as NSUInteger,
                );
            }
        }
        Ok(())
    }

    fn render_into_target(
        &mut self,
        scene: &SceneData,
        target_texture: Id,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        is_bgra: bool,
        partial_scissors: Option<&[MTLScissorRect]>,
    ) -> Result<Id, PlatformError> {
        self.frame_counter = self.frame_counter.saturating_add(1);
        let layout = self.prepared.prepare(scene, size, MAX_TEXTURE_SIZE);
        let (instance_buffer, path_vertex_buffer) = self.upload_scene_to_slot(&layout)?;

        let command_buffer = unsafe { msg_id(self.queue.as_ptr(), sel(c"commandBuffer")) };
        if command_buffer.is_null() {
            return Err(PlatformError::Backend(String::from(
                "MTLCommandQueue.commandBuffer returned nil",
            )));
        }

        self.flush_uploads(command_buffer);
        self.encode_path_coverage_passes(command_buffer, path_vertex_buffer, is_bgra)?;

        // Render offscreen child layers (highest layer index down to 1).
        self.layer_targets.clear();
        self.layer_targets
            .resize(self.prepared.layer_plans.len(), None);
        for layer_index in (1..self.prepared.layer_plans.len()).rev() {
            let plan = self.prepared.layer_plans[layer_index];
            if plan.rectangle.is_empty() || plan.batch_count == 0 {
                continue;
            }
            let target_index = self.acquire_pooled_target(
                plan.rectangle.width as u32,
                plan.rectangle.height as u32,
                is_bgra,
            )?;
            self.layer_targets[layer_index] = Some(target_index);
            let (layer_texture, target_width, target_height) = {
                let pooled_target = &self.pool_targets[target_index];
                (
                    pooled_target.texture.as_ptr(),
                    pooled_target.width,
                    pooled_target.height,
                )
            };
            // Match the pooled texture's actual (64px-aligned) dimensions so non-64px layers
            // render at exact 1:1 pixel mapping without stretching.
            let uniforms = Uniforms {
                viewport: [target_width as f32, target_height as f32],
                clip_count: self.prepared.clips.len() as u32,
                reserved: 0,
                origin: [plan.rectangle.x as f32, plan.rectangle.y as f32],
                reserved1: [0.0, 0.0],
            };
            let mut encoder = unsafe {
                Self::begin_color_render_encoder(
                    command_buffer,
                    layer_texture,
                    mtl::LOAD_ACTION_CLEAR,
                    Some(MTLClearColor::new(0.0, 0.0, 0.0, 0.0)),
                )
            };
            if !encoder.is_null() {
                self.encode_render_pass_batches(
                    command_buffer,
                    &mut encoder,
                    layer_texture,
                    plan.rectangle,
                    target_width,
                    target_height,
                    is_bgra,
                    instance_buffer,
                    &layout,
                    &uniforms,
                    plan.batch_start,
                    plan.batch_count,
                    None,
                )?;
                if !encoder.is_null() {
                    unsafe { msg_void(encoder, sel(c"endEncoding")) };
                }
            }
        }

        // Layer-0 main pass (full clear or partial damage load + scissor fill + clipped draw,
        // automatically splitting the render pass around any backdrop-blur composites).
        let plan_zero = self.prepared.layer_plans[0];
        let surface_rectangle = PxRect::from_surface(size);
        let uniforms_zero = Uniforms {
            viewport: [size.width as f32, size.height as f32],
            clip_count: self.prepared.clips.len() as u32,
            reserved: 0,
            origin: [0.0, 0.0],
            reserved1: [0.0, 0.0],
        };
        let premultiplied_clear = [
            clear_rgba[0] * clear_rgba[3],
            clear_rgba[1] * clear_rgba[3],
            clear_rgba[2] * clear_rgba[3],
            clear_rgba[3],
        ];

        let mut encoder = if partial_scissors.is_some() {
            unsafe {
                Self::begin_color_render_encoder(
                    command_buffer,
                    target_texture,
                    mtl::LOAD_ACTION_LOAD,
                    None,
                )
            }
        } else {
            unsafe {
                Self::begin_color_render_encoder(
                    command_buffer,
                    target_texture,
                    mtl::LOAD_ACTION_CLEAR,
                    Some(MTLClearColor::from_rgba_f32(premultiplied_clear)),
                )
            }
        };

        if !encoder.is_null() {
            if let Some(scissors) = partial_scissors {
                let mut clear_fill = BlurUniforms::default();
                clear_fill.taps[0] = premultiplied_clear;
                let fill_pipeline = if is_bgra {
                    self.pipelines_bgra.fill.as_ptr()
                } else {
                    self.pipelines_rgba.fill.as_ptr()
                };
                for &scissor_rectangle in scissors {
                    if encoder.is_null() {
                        break;
                    }
                    unsafe {
                        msg_metal_scissor(encoder, sel(c"setScissorRect:"), scissor_rectangle);
                        msg_void_1(encoder, sel(c"setRenderPipelineState:"), fill_pipeline);
                        msg_void_3(
                            encoder,
                            sel(c"setFragmentBytes:length:atIndex:"),
                            bytes_of(&clear_fill).as_ptr().cast::<c_void>(),
                            size_of::<BlurUniforms>(),
                            bindings::BUFFER_BLUR_UNIFORMS,
                        );
                        msg_void_3(
                            encoder,
                            sel(c"drawPrimitives:vertexStart:vertexCount:"),
                            mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                            0usize,
                            4usize,
                        );
                    }
                    self.encode_render_pass_batches(
                        command_buffer,
                        &mut encoder,
                        target_texture,
                        surface_rectangle,
                        size.width,
                        size.height,
                        is_bgra,
                        instance_buffer,
                        &layout,
                        &uniforms_zero,
                        plan_zero.batch_start,
                        plan_zero.batch_count,
                        Some(scissor_rectangle),
                    )?;
                }
            } else {
                self.encode_render_pass_batches(
                    command_buffer,
                    &mut encoder,
                    target_texture,
                    surface_rectangle,
                    size.width,
                    size.height,
                    is_bgra,
                    instance_buffer,
                    &layout,
                    &uniforms_zero,
                    plan_zero.batch_start,
                    plan_zero.batch_count,
                    None,
                )?;
            }

            if !encoder.is_null() {
                unsafe { msg_void(encoder, sel(c"endEncoding")) };
            }
        }

        self.release_pooled_targets();
        Ok(command_buffer)
    }

    fn wait_slot(&mut self) -> SemaphorePermit {
        unsafe {
            let _ = dispatch_semaphore_wait(self.in_flight_semaphore, DISPATCH_TIME_FOREVER);
        }
        let permit = SemaphorePermit {
            semaphore: self.in_flight_semaphore,
        };
        if let Some(previous) = self.slots[self.slot_index].last_command_buffer.take() {
            unsafe {
                let status = msg_uint(previous.as_ptr(), sel(c"status"));
                if status < mtl::COMMAND_BUFFER_STATUS_COMPLETED {
                    msg_void(previous.as_ptr(), sel(c"waitUntilCompleted"));
                }
            }
        }
        permit
    }

    fn finish_slot(&mut self, command_buffer: Id, permit: SemaphorePermit) {
        self.slots[self.slot_index].last_command_buffer =
            unsafe { ObjectPtr::retain(command_buffer) };
        self.slot_index = (self.slot_index + 1) % FRAMES_IN_FLIGHT;
        drop(permit);
    }
}

impl Drop for MetalRenderer {
    fn drop(&mut self) {
        for slot in &mut self.slots {
            if let Some(command_buffer) = slot.last_command_buffer.take() {
                unsafe { msg_void(command_buffer.as_ptr(), sel(c"waitUntilCompleted")) };
            }
        }
        if !self.in_flight_semaphore.is_null() {
            unsafe { dispatch_release(self.in_flight_semaphore) };
            self.in_flight_semaphore = ptr::null_mut();
        }
    }
}

unsafe fn copy_pod_slice<T: Pod>(base: *mut u8, offset: usize, slice: &[T]) {
    if slice.is_empty() {
        return;
    }
    let bytes = cast_slice::<T, u8>(slice);
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), base.add(offset), bytes.len());
    }
}

impl Renderer for MetalRenderer {
    fn max_texture_size(&self) -> u32 {
        MAX_TEXTURE_SIZE
    }

    fn supports_mipmaps(&self) -> bool {
        true
    }

    fn resize(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        self.surface_size = size;
        self.damage.reset();
        if let Some(ref metal_layer) = self.layer {
            unsafe {
                msg_void_1(
                    metal_layer.as_ptr(),
                    sel(c"setDrawableSize:"),
                    CGSize::new(f64::from(size.width), f64::from(size.height)),
                );
            }
        }
        Ok(())
    }

    fn render(&mut self, scene: &SceneData, clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        let _pool = AutoreleasePool::new();
        let layer_pointer = self.layer.as_ref().map_or(NIL, ObjectPtr::as_ptr);
        if layer_pointer.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "MetalRenderer has no attached CAMetalLayer",
            )));
        }
        let size = self.surface_size;
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }

        let permit = self.wait_slot();

        let drawable = unsafe { msg_id(layer_pointer, sel(c"nextDrawable")) };
        if drawable.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "CAMetalLayer.nextDrawable returned nil",
            )));
        }
        let texture = unsafe { msg_id(drawable, sel(c"texture")) };
        let texture_key = texture as usize;

        let frame_id = self
            .damage
            .begin_frame(size, clear_rgba, &scene.damage_rectangles);
        let mut damage = core::mem::take(&mut self.scratch_damage);
        let plan = self
            .damage
            .plan_for_drawable(texture_key, size, &scene.layers, &mut damage);
        let scissors = if plan == DamagePlan::Partial {
            Some(DrawableDamageTracker::to_mtl_scissors(&damage, size))
        } else {
            None
        };
        self.scratch_damage = damage;

        if let Some(ref scissor_list) = scissors
            && scissor_list.is_empty()
        {
            // Nothing changed for this drawable; skip redundant GPU work.
            self.damage.mark_drawable_rendered(texture_key, frame_id);
            return Ok(());
        }

        let command_buffer =
            self.render_into_target(scene, texture, size, clear_rgba, true, scissors.as_deref())?;
        unsafe {
            msg_void_1(command_buffer, sel(c"presentDrawable:"), drawable);
            msg_void(command_buffer, sel(c"commit"));
        }
        self.damage.mark_drawable_rendered(texture_key, frame_id);
        self.finish_slot(command_buffer, permit);
        Ok(())
    }

    fn render_to_pixels(
        &mut self,
        scene: &SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        let _pool = AutoreleasePool::new();
        if size.width == 0 || size.height == 0 {
            return Err(PlatformError::InvalidArgument(String::from(
                "offscreen render size must be non-zero",
            )));
        }
        let needed = (size.width as usize)
            .checked_mul(size.height as usize)
            .and_then(|pixel_count| pixel_count.checked_mul(4))
            .ok_or_else(|| {
                PlatformError::InvalidArgument(String::from("offscreen pixel buffer overflow"))
            })?;
        if output_rgba_premultiplied.len() < needed {
            return Err(PlatformError::InvalidArgument(format!(
                "output pixel buffer too small: got {}, need {needed}",
                output_rgba_premultiplied.len()
            )));
        }

        let permit = self.wait_slot();

        let need_target = match self.offscreen_target {
            Some((_, existing_size)) => existing_size != size,
            None => true,
        };
        if need_target {
            let texture = Self::create_2d_texture(
                self.device.as_ptr(),
                size.width,
                size.height,
                mtl::PIXEL_FORMAT_RGBA8_UNORM,
                false,
                mtl::TEXTURE_USAGE_SHADER_READ | mtl::TEXTURE_USAGE_RENDER_TARGET,
                mtl::STORAGE_MODE_PRIVATE,
            )?;
            self.offscreen_target = Some((texture, size));
        }
        let target_texture = self
            .offscreen_target
            .as_ref()
            .expect("offscreen target")
            .0
            .as_ptr();

        let command_buffer =
            self.render_into_target(scene, target_texture, size, clear_rgba, false, None)?;

        let bytes_per_row = align_up_256((size.width as usize) * 4);
        let readback_byte_length = bytes_per_row * (size.height as usize);
        let need_readback = match self.readback_buffer {
            Some((_, capacity)) => capacity < readback_byte_length,
            None => true,
        };
        if need_readback {
            let buffer = unsafe {
                ObjectPtr::from_owned(msg_id_2(
                    self.device.as_ptr(),
                    sel(c"newBufferWithLength:options:"),
                    readback_byte_length as NSUInteger,
                    mtl::RESOURCE_STORAGE_MODE_SHARED,
                ))
            }
            .ok_or_else(|| {
                PlatformError::Backend(String::from("failed to allocate Metal readback buffer"))
            })?;
            self.readback_buffer = Some((buffer, readback_byte_length));
        }
        let readback_buffer = self
            .readback_buffer
            .as_ref()
            .expect("readback buffer")
            .0
            .as_ptr();

        unsafe {
            let blit = msg_id(command_buffer, sel(c"blitCommandEncoder"));
            if !blit.is_null() {
                msg_metal_copy_texture_to_buffer(
                    blit,
                    sel(c"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:"),
                    target_texture,
                    0,
                    0,
                    MTLOrigin { x: 0, y: 0, z: 0 },
                    MTLSize {
                        width: size.width as usize,
                        height: size.height as usize,
                        depth: 1,
                    },
                    readback_buffer,
                    0,
                    bytes_per_row,
                    readback_byte_length,
                );
                msg_void(blit, sel(c"endEncoding"));
            }
            msg_void(command_buffer, sel(c"commit"));
            msg_void(command_buffer, sel(c"waitUntilCompleted"));

            let source_pointer = msg_id(readback_buffer, sel(c"contents")).cast::<u8>();
            let row_bytes = (size.width as usize) * 4;
            for row in 0..(size.height as usize) {
                ptr::copy_nonoverlapping(
                    source_pointer.add(row * bytes_per_row),
                    output_rgba_premultiplied.as_mut_ptr().add(row * row_bytes),
                    row_bytes,
                );
            }
        }

        self.finish_slot(command_buffer, permit);
        Ok(())
    }

    fn create_texture(
        &mut self,
        size: SurfaceSize,
        format: TextureFormat,
        mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        let _pool = AutoreleasePool::new();
        if size.width == 0
            || size.height == 0
            || size.width > MAX_TEXTURE_SIZE
            || size.height > MAX_TEXTURE_SIZE
        {
            return Err(PlatformError::InvalidArgument(format!(
                "invalid Metal texture dimensions {}x{}",
                size.width, size.height
            )));
        }
        let metal_pixel_format = match format {
            TextureFormat::Alpha8 => mtl::PIXEL_FORMAT_R8_UNORM,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => {
                mtl::PIXEL_FORMAT_RGBA8_UNORM
            }
        };
        let handle = Self::create_2d_texture(
            self.device.as_ptr(),
            size.width,
            size.height,
            metal_pixel_format,
            mipmapped,
            mtl::TEXTURE_USAGE_SHADER_READ,
            mtl::STORAGE_MODE_PRIVATE,
        )?;
        let entry = TextureEntry {
            handle,
            width: size.width,
            height: size.height,
            format,
            mipmapped,
        };
        let id = if let Some(reused) = self.free_texture_ids.pop() {
            self.textures[reused as usize] = Some(entry);
            reused
        } else {
            let index = self.textures.len() as u32;
            self.textures.push(Some(entry));
            index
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
        let _pool = AutoreleasePool::new();
        let entry = self
            .textures
            .get(texture.0 as usize)
            .and_then(|option| option.as_ref())
            .ok_or_else(|| {
                PlatformError::InvalidArgument(format!("unknown TextureId({})", texture.0))
            })?;
        if width == 0 || height == 0 {
            return Ok(());
        }
        if x.saturating_add(width) > entry.width || y.saturating_add(height) > entry.height {
            return Err(PlatformError::InvalidArgument(String::from(
                "texture update rect out of bounds",
            )));
        }
        let bytes_per_pixel = match entry.format {
            TextureFormat::Alpha8 => 1usize,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => 4usize,
        };
        let bytes_per_row = (width as usize) * bytes_per_pixel;
        let total = bytes_per_row * (height as usize);
        if pixels.len() < total {
            return Err(PlatformError::InvalidArgument(format!(
                "texture update slice too short: got {}, need {total}",
                pixels.len()
            )));
        }

        let texture_handle = entry.handle.clone();
        let mipmapped = entry.mipmapped;
        let format = entry.format;

        let slot = &mut self.slots[self.slot_index];
        // Wait for any in-flight GPU blit using this ring slot's staging buffer before overwriting.
        if let Some(previous) = slot.last_command_buffer.take() {
            unsafe {
                let status = msg_uint(previous.as_ptr(), sel(c"status"));
                if status < mtl::COMMAND_BUFFER_STATUS_COMPLETED {
                    msg_void(previous.as_ptr(), sel(c"waitUntilCompleted"));
                }
            }
        }
        let aligned = slot
            .staging_used
            .checked_add(15)
            .map(|value| value & !15)
            .ok_or_else(|| {
                PlatformError::InvalidArgument(String::from("staging offset overflow"))
            })?;
        let needed = aligned.checked_add(total).ok_or_else(|| {
            PlatformError::InvalidArgument(String::from("staging buffer size overflow"))
        })?;
        let (staging_buffer, offset, next_used) =
            if slot.staging.is_some() && needed <= slot.staging_capacity {
                let buffer_pointer = slot.staging.as_ref().map_or(NIL, ObjectPtr::as_ptr);
                (buffer_pointer, aligned, needed)
            } else {
                // Allocate a replacement staging buffer; earlier `PendingUpload` entries retain
                // their own `ObjectPtr` to the previous staging buffer until `flush_uploads`.
                let buffer_pointer = Self::ensure_buffer(
                    self.device.as_ptr(),
                    &mut slot.staging,
                    &mut slot.staging_capacity,
                    needed,
                    mtl::RESOURCE_SHARED_WRITE_COMBINED,
                )?;
                (buffer_pointer, 0, total)
            };
        let staging_object =
            slot.staging.as_ref().cloned().ok_or_else(|| {
                PlatformError::Backend(String::from("missing Metal staging buffer"))
            })?;
        unsafe {
            let destination = msg_id(staging_buffer, sel(c"contents"))
                .cast::<u8>()
                .add(offset);
            if format == TextureFormat::Rgba8 {
                let destination_slice = core::slice::from_raw_parts_mut(destination, total);
                premultiply_rgba8_into(&pixels[..total], destination_slice);
            } else {
                ptr::copy_nonoverlapping(pixels.as_ptr(), destination, total);
            }
        }
        slot.staging_used = next_used;

        self.pending_uploads.push(PendingUpload {
            texture: texture_handle,
            staging: staging_object,
            mipmapped,
            staging_offset: offset,
            bytes_per_row,
            x,
            y,
            width,
            height,
        });

        let _ = (MTLRegion::make_2d, msg_metal_replace_region);
        Ok(())
    }

    fn destroy_texture(&mut self, texture: TextureId) -> Result<(), PlatformError> {
        if texture.0 == 0 || (texture.0 as usize) >= self.textures.len() {
            return Err(PlatformError::InvalidArgument(format!(
                "unknown TextureId({})",
                texture.0
            )));
        }
        if self.textures[texture.0 as usize].take().is_some() {
            self.free_texture_ids.push(texture.0);
        }
        Ok(())
    }
}

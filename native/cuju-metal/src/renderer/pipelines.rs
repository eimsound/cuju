//! Metal shader library compilation, sampler state creation, color render pipeline states
//! (including fast-path quad pipelines), and 4x MSAA stencil-then-cover path pipelines.

use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;

use cuju_platform::PlatformError;

use crate::abi::{Id, NSUInteger, mtl};
use crate::objc::{
    NIL, ObjectPtr, YES, get_class, msg_id, msg_id_1, msg_id_2, msg_id_3, msg_void_1,
    nserror_description, nsstring_from_str, sel,
};
use crate::shaders::{GENERATED_METALLIB, GENERATED_MSL, bindings};

unsafe extern "C" {
    fn dispatch_data_create(
        buffer: *const c_void,
        size: usize,
        queue: *mut c_void,
        destructor: *const c_void,
    ) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
}

/// Compiled color-target render pipelines for a specific Metal pixel format (`BGRA8Unorm` or
/// `RGBA8Unorm`), including all fast-path quad variants.
pub(crate) struct TargetPipelines {
    pub(crate) pixel_format: NSUInteger,
    pub(crate) quad: ObjectPtr,
    pub(crate) quad_opaque: ObjectPtr,
    pub(crate) quad_simple: ObjectPtr,
    pub(crate) quad_interior_opaque: ObjectPtr,
    pub(crate) quad_interior_simple: ObjectPtr,
    pub(crate) quad_frame: ObjectPtr,
    pub(crate) mono_sprite: ObjectPtr,
    pub(crate) shadow: ObjectPtr,
    pub(crate) underline: ObjectPtr,
    pub(crate) poly_sprite: ObjectPtr,
    pub(crate) composite: ObjectPtr,
    pub(crate) path: ObjectPtr,
    pub(crate) blur: ObjectPtr,
    pub(crate) downsample: ObjectPtr,
    pub(crate) fill: ObjectPtr,
}

/// Format-independent 4x MSAA `R8Unorm` + `Stencil8` vector path coverage pipelines and states.
pub(crate) struct PathPipelines {
    pub(crate) path_stencil: ObjectPtr,
    pub(crate) path_cover: ObjectPtr,
    pub(crate) depth_stencil_nonzero: ObjectPtr,
    pub(crate) depth_stencil_even_odd: ObjectPtr,
    pub(crate) depth_stencil_cover: ObjectPtr,
}

pub(crate) fn create_shader_library(device: Id) -> Result<ObjectPtr, PlatformError> {
    if let Some(metallib_bytes) = GENERATED_METALLIB {
        unsafe {
            let data = dispatch_data_create(
                metallib_bytes.as_ptr().cast::<c_void>(),
                metallib_bytes.len(),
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

    let source = nsstring_from_str(GENERATED_MSL).ok_or_else(|| {
        PlatformError::InitializationFailed(String::from(
            "failed to allocate NSString for MSL source",
        ))
    })?;

    let options_class = get_class(c"MTLCompileOptions");
    let compile_options = if !options_class.is_null() {
        let option = unsafe {
            let allocated = msg_id(options_class, sel(c"alloc"));
            ObjectPtr::from_owned(msg_id(allocated, sel(c"init")))
        };
        if let Some(ref opts) = option {
            unsafe {
                msg_void_1(
                    opts.as_ptr(),
                    sel(c"setLanguageVersion:"),
                    mtl::LANGUAGE_VERSION_2_3,
                );
            }
        }
        option
    } else {
        None
    };

    unsafe {
        let mut error: Id = NIL;
        let library = msg_id_3(
            device,
            sel(c"newLibraryWithSource:options:error:"),
            source.as_ptr(),
            compile_options.as_ref().map_or(NIL, ObjectPtr::as_ptr),
            &raw mut error,
        );
        ObjectPtr::from_owned(library).ok_or_else(|| {
            let detail = nserror_description(error);
            PlatformError::InitializationFailed(format!("Metal MSL compilation failed: {detail}"))
        })
    }
}

pub(crate) fn create_linear_sampler(device: Id) -> Result<ObjectPtr, PlatformError> {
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
fn make_render_pipeline(
    device: Id,
    library: Id,
    vertex_name: &str,
    fragment_name: &str,
    color_format: NSUInteger,
    blend_premul_over: bool,
    sample_count: NSUInteger,
    stencil_format: NSUInteger,
    color_write_mask: NSUInteger,
    with_path_vertex_descriptor: bool,
) -> Result<ObjectPtr, PlatformError> {
    let vertex_function = load_function(library, vertex_name)?;
    let fragment_function = load_function(library, fragment_name)?;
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
            msg_void_1(attribute_zero, sel(c"setFormat:"), mtl::VERTEX_FORMAT_FLOAT2);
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
            msg_void_1(layout, sel(c"setStepRate:"), 1usize);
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
        if blend_premul_over {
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
            let detail = nserror_description(error);
            PlatformError::InitializationFailed(format!(
                "Metal pipeline ({vertex_name}/{fragment_name}) failed: {detail}"
            ))
        })
    }
}

fn make_depth_stencil_state(
    device: Id,
    compare_function: NSUInteger,
    front_pass_operation: NSUInteger,
    back_pass_operation: NSUInteger,
    mask: u32,
) -> Result<ObjectPtr, PlatformError> {
    unsafe {
        let depth_stencil_class = get_class(c"MTLDepthStencilDescriptor");
        let stencil_class = get_class(c"MTLStencilDescriptor");
        let descriptor = ObjectPtr::from_owned(msg_id(
            msg_id(depth_stencil_class, sel(c"alloc")),
            sel(c"init"),
        ))
        .ok_or_else(|| {
            PlatformError::InitializationFailed(String::from(
                "MTLDepthStencilDescriptor allocation failed",
            ))
        })?;

        let front = ObjectPtr::from_owned(msg_id(msg_id(stencil_class, sel(c"alloc")), sel(c"init")))
            .ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "MTLStencilDescriptor allocation failed",
                ))
            })?;
        let back = ObjectPtr::from_owned(msg_id(msg_id(stencil_class, sel(c"alloc")), sel(c"init")))
            .ok_or_else(|| {
                PlatformError::InitializationFailed(String::from(
                    "MTLStencilDescriptor allocation failed",
                ))
            })?;

        for (face, pass_operation) in [
            (front.as_ptr(), front_pass_operation),
            (back.as_ptr(), back_pass_operation),
        ] {
            msg_void_1(face, sel(c"setStencilCompareFunction:"), compare_function);
            msg_void_1(
                face,
                sel(c"setStencilFailureOperation:"),
                mtl::STENCIL_OPERATION_KEEP,
            );
            msg_void_1(
                face,
                sel(c"setDepthFailureOperation:"),
                mtl::STENCIL_OPERATION_KEEP,
            );
            msg_void_1(face, sel(c"setDepthStencilPassOperation:"), pass_operation);
            msg_void_1(face, sel(c"setReadMask:"), mask);
            msg_void_1(face, sel(c"setWriteMask:"), mask);
        }

        msg_void_1(
            descriptor.as_ptr(),
            sel(c"setFrontFaceStencil:"),
            front.as_ptr(),
        );
        msg_void_1(
            descriptor.as_ptr(),
            sel(c"setBackFaceStencil:"),
            back.as_ptr(),
        );

        ObjectPtr::from_owned(msg_id_1(
            device,
            sel(c"newDepthStencilStateWithDescriptor:"),
            descriptor.as_ptr(),
        ))
        .ok_or_else(|| {
            PlatformError::InitializationFailed(String::from(
                "MTLDevice.newDepthStencilStateWithDescriptor failed",
            ))
        })
    }
}

pub(crate) fn build_target_pipelines(
    device: Id,
    library: Id,
    color_format: NSUInteger,
) -> Result<TargetPipelines, PlatformError> {
    let all = mtl::COLOR_WRITE_MASK_ALL;
    let color = |vertex: &str, fragment: &str, blend: bool| {
        make_render_pipeline(
            device,
            library,
            vertex,
            fragment,
            color_format,
            blend,
            1,
            0,
            all,
            false,
        )
    };
    Ok(TargetPipelines {
        pixel_format: color_format,
        quad: color("quad_vertex", "quad_fragment", true)?,
        quad_opaque: color("simple_quad_vertex", "simple_quad_fragment", false)?,
        quad_simple: color("simple_quad_vertex", "simple_quad_fragment", true)?,
        quad_interior_opaque: color("quad_interior_vertex", "simple_quad_fragment", false)?,
        quad_interior_simple: color("quad_interior_vertex", "simple_quad_fragment", true)?,
        quad_frame: color("quad_frame_vertex", "quad_fragment", true)?,
        mono_sprite: color("mono_sprite_vertex", "mono_sprite_fragment", true)?,
        shadow: color("shadow_vertex", "shadow_fragment", true)?,
        underline: color("underline_vertex", "underline_fragment", true)?,
        poly_sprite: color("poly_sprite_vertex", "poly_sprite_fragment", true)?,
        composite: color("composite_vertex", "composite_fragment", true)?,
        path: color("path_vertex", "path_fragment", true)?,
        blur: color("fullscreen_vertex", "blur_fragment", false)?,
        downsample: color("fullscreen_vertex", "downsample_fragment", false)?,
        fill: color("fullscreen_vertex", "fill_fragment", false)?,
    })
}

pub(crate) fn build_path_msaa_pipelines(
    device: Id,
    library: Id,
) -> Result<PathPipelines, PlatformError> {
    let path_stencil = make_render_pipeline(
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
    )?;
    let path_cover = make_render_pipeline(
        device,
        library,
        "path_cover_vertex",
        "path_cover_fragment",
        mtl::PIXEL_FORMAT_R8_UNORM,
        false,
        4,
        mtl::PIXEL_FORMAT_STENCIL8,
        mtl::COLOR_WRITE_MASK_ALL,
        false,
    )?;
    let depth_stencil_nonzero = make_depth_stencil_state(
        device,
        mtl::COMPARE_FUNCTION_ALWAYS,
        mtl::STENCIL_OPERATION_INCREMENT_WRAP,
        mtl::STENCIL_OPERATION_DECREMENT_WRAP,
        0xFF,
    )?;
    let depth_stencil_even_odd = make_depth_stencil_state(
        device,
        mtl::COMPARE_FUNCTION_ALWAYS,
        mtl::STENCIL_OPERATION_INVERT,
        mtl::STENCIL_OPERATION_INVERT,
        0x01,
    )?;
    let depth_stencil_cover = make_depth_stencil_state(
        device,
        mtl::COMPARE_FUNCTION_NOT_EQUAL,
        mtl::STENCIL_OPERATION_ZERO,
        mtl::STENCIL_OPERATION_ZERO,
        0xFF,
    )?;

    Ok(PathPipelines {
        path_stencil,
        path_cover,
        depth_stencil_nonzero,
        depth_stencil_even_odd,
        depth_stencil_cover,
    })
}

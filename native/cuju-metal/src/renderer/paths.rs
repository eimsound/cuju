//! 4x MSAA stencil-then-cover vector path coverage render passes for [`crate::MetalRenderer`].

use core::ffi::c_void;
use core::mem::size_of;

use bytemuck::bytes_of;
use cuju_platform::PlatformError;

use crate::abi::{Id, MTLClearColor, MTLViewport, NSUInteger, mtl};
use crate::objc::{
    get_class, msg_id, msg_id_1, msg_metal_clear_color, msg_metal_scissor, msg_metal_viewport,
    msg_void, msg_void_1, msg_void_3, sel,
};
use crate::renderer::draw::clamp_scissor;
use crate::renderer::pipelines::PathPipelines;
use crate::renderer::textures::PathTargetCache;
use crate::shaders::{PreparedScene, Uniforms, bindings};

/// Encodes all shelf-packed 4x MSAA stencil-then-cover vector path coverage passes into the
/// cached `R8Unorm` 2D array texture.
pub(crate) fn encode_path_coverage_passes(
    device: Id,
    command_buffer: Id,
    path_vertex_buffer: Id,
    path_pipelines: &PathPipelines,
    prepared: &PreparedScene,
    path_target_cache: &mut PathTargetCache,
) -> Result<(), PlatformError> {
    if prepared.path_draws.is_empty() {
        return Ok(());
    }
    let path_targets = path_target_cache.ensure(
        device,
        prepared.path_texture_width,
        prepared.path_texture_height,
        prepared.path_texture_layers,
    )?;
    let viewport = MTLViewport {
        origin_x: 0.0,
        origin_y: 0.0,
        width: f64::from(path_targets.width),
        height: f64::from(path_targets.height),
        znear: 0.0,
        zfar: 1.0,
    };
    let uniforms = Uniforms {
        viewport: [path_targets.width as f32, path_targets.height as f32],
        clip_count: 1,
        reserved: 0,
        origin: [0.0, 0.0],
        reserved1: [0.0, 0.0],
    };

    for layer_index in 0..prepared.path_texture_layers {
        let has_draws = prepared
            .path_draws
            .iter()
            .any(|draw| draw.layer == layer_index);
        if !has_draws {
            continue;
        }
        unsafe {
            let descriptor = msg_id(
                get_class(c"MTLRenderPassDescriptor"),
                sel(c"renderPassDescriptor"),
            );
            let color_zero = msg_id_1(
                msg_id(descriptor, sel(c"colorAttachments")),
                sel(c"objectAtIndexedSubscript:"),
                0usize,
            );
            msg_void_1(color_zero, sel(c"setTexture:"), path_targets.msaa_r8.as_ptr());
            msg_void_1(
                color_zero,
                sel(c"setResolveTexture:"),
                path_targets.coverage_array.as_ptr(),
            );
            msg_void_1(
                color_zero,
                sel(c"setResolveSlice:"),
                layer_index as NSUInteger,
            );
            msg_void_1(color_zero, sel(c"setLoadAction:"), mtl::LOAD_ACTION_CLEAR);
            msg_void_1(
                color_zero,
                sel(c"setStoreAction:"),
                mtl::STORE_ACTION_MULTISAMPLE_RESOLVE,
            );
            msg_metal_clear_color(
                color_zero,
                sel(c"setClearColor:"),
                MTLClearColor::new(0.0, 0.0, 0.0, 0.0),
            );

            let stencil = msg_id(descriptor, sel(c"stencilAttachment"));
            msg_void_1(
                stencil,
                sel(c"setTexture:"),
                path_targets.msaa_stencil.as_ptr(),
            );
            msg_void_1(stencil, sel(c"setLoadAction:"), mtl::LOAD_ACTION_CLEAR);
            msg_void_1(stencil, sel(c"setStoreAction:"), mtl::STORE_ACTION_DONT_CARE);
            msg_void_1(stencil, sel(c"setClearStencil:"), 0u32);

            let encoder = msg_id_1(
                command_buffer,
                sel(c"renderCommandEncoderWithDescriptor:"),
                descriptor,
            );
            if encoder.is_null() {
                return Err(PlatformError::Backend(String::from(
                    "path coverage renderCommandEncoderWithDescriptor returned nil",
                )));
            }
            msg_metal_viewport(encoder, sel(c"setViewport:"), viewport);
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

            for draw in &prepared.path_draws {
                if draw.layer != layer_index {
                    continue;
                }
                let scissor =
                    clamp_scissor(draw.scissor, path_targets.width, path_targets.height);
                if scissor.width == 0 || scissor.height == 0 {
                    continue;
                }
                msg_metal_scissor(encoder, sel(c"setScissorRect:"), scissor);
                msg_void_1(
                    encoder,
                    sel(c"setRenderPipelineState:"),
                    path_pipelines.path_stencil.as_ptr(),
                );
                msg_void_1(
                    encoder,
                    sel(c"setDepthStencilState:"),
                    if draw.even_odd {
                        path_pipelines.depth_stencil_even_odd.as_ptr()
                    } else {
                        path_pipelines.depth_stencil_nonzero.as_ptr()
                    },
                );
                msg_void_3(
                    encoder,
                    sel(c"drawPrimitives:vertexStart:vertexCount:"),
                    mtl::PRIMITIVE_TYPE_TRIANGLE,
                    draw.vertex_start as NSUInteger,
                    draw.vertex_count as NSUInteger,
                );

                msg_void_1(
                    encoder,
                    sel(c"setRenderPipelineState:"),
                    path_pipelines.path_cover.as_ptr(),
                );
                msg_void_1(
                    encoder,
                    sel(c"setDepthStencilState:"),
                    path_pipelines.depth_stencil_cover.as_ptr(),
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

//! Fast-path quad classification draw encoder (`Skip`, `Opaque`, `Simple`, `Shaped`, and `Split`
//! interior + 10-vertex frame ring) for [`crate::MetalRenderer`].

use crate::abi::{Id, NSUInteger, Sel, mtl};
use crate::damage::PxRect;
use crate::objc::{msg_metal_draw_instanced, msg_metal_scissor, msg_void_1, msg_void_3, sel};
use crate::renderer::draw::clamp_scissor;
use crate::renderer::pipelines::TargetPipelines;
use crate::shaders::{PreparedScene, QuadDrawMode, bindings, classify_quad};

#[allow(clippy::too_many_arguments)]
pub(crate) fn encode_quad_batch(
    encoder: Id,
    prepared: &PreparedScene,
    pipelines: &TargetPipelines,
    instance_buffer: Id,
    quads_offset: usize,
    first_instance: u32,
    count: u32,
    active_rects: &[PxRect],
    target_allocated_width: u32,
    target_allocated_height: u32,
    draw_selector: Sel,
) {
    unsafe {
        msg_void_3(
            encoder,
            sel(c"setVertexBuffer:offset:atIndex:"),
            instance_buffer,
            quads_offset,
            bindings::BUFFER_QUADS,
        );
        msg_void_3(
            encoder,
            sel(c"setFragmentBuffer:offset:atIndex:"),
            instance_buffer,
            quads_offset,
            bindings::BUFFER_QUADS,
        );
    }

    let end_instance = first_instance + count;
    for &rectangle in active_rects {
        let scissor = clamp_scissor(rectangle, target_allocated_width, target_allocated_height);
        if scissor.width == 0 || scissor.height == 0 {
            continue;
        }
        unsafe { msg_metal_scissor(encoder, sel(c"setScissorRect:"), scissor) };

        let mut instance_index = first_instance;
        while instance_index < end_instance {
            let mode = classify_quad(&prepared.quads[instance_index as usize], &prepared.clips);
            match mode {
                QuadDrawMode::Skip => {
                    instance_index += 1;
                }
                QuadDrawMode::Opaque | QuadDrawMode::Simple | QuadDrawMode::Shaped => {
                    let run_start = instance_index;
                    instance_index += 1;
                    while instance_index < end_instance
                        && classify_quad(&prepared.quads[instance_index as usize], &prepared.clips)
                            == mode
                    {
                        instance_index += 1;
                    }
                    let pipeline = match mode {
                        QuadDrawMode::Opaque => pipelines.quad_opaque.as_ptr(),
                        QuadDrawMode::Simple => pipelines.quad_simple.as_ptr(),
                        _ => pipelines.quad.as_ptr(),
                    };
                    unsafe {
                        msg_void_1(encoder, sel(c"setRenderPipelineState:"), pipeline);
                        msg_metal_draw_instanced(
                            encoder,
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
                            msg_void_1(encoder, sel(c"setRenderPipelineState:"), interior_pipeline);
                            msg_metal_draw_instanced(
                                encoder,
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
                            encoder,
                            sel(c"setRenderPipelineState:"),
                            pipelines.quad_frame.as_ptr(),
                        );
                        msg_metal_draw_instanced(
                            encoder,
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
    }
}

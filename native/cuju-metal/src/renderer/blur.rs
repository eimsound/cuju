// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `encode_backdrop_blur_passes` ports the backdrop blur downsample schedule,
// variance-adjusted sigma calculation, and pass setup from `MetalRenderer.EncodeBackdrop` /
// `EncodeBlurredRegion` in `src/Fuju.Apple/Metal/MetalRenderer.cs` of Fuju
// (https://github.com/eimsound/Fuju; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"),
// modified (translated from C# to Rust by the Cuju contributors) and remaining under the Apache
// License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other code in this file is offered under the
// MIT License. See `NOTICE` and section 1.5 of `THIRD-PARTY-NOTICES.md`.

//! Downsampled dual-pass separable Gaussian backdrop blur passes for [`crate::MetalRenderer`].

use core::ffi::c_void;
use core::mem::size_of;

use bytemuck::bytes_of;
use cuju_platform::{LayerComposite, PlatformError};

use crate::abi::{Id, MTLScissorRect, MTLViewport, mtl};
use crate::damage::PxRect;
use crate::objc::{
    msg_metal_scissor, msg_metal_viewport, msg_void, msg_void_1, msg_void_2, msg_void_3, sel,
};
use crate::renderer::draw::begin_color_pass;
use crate::renderer::pipelines::TargetPipelines;
use crate::renderer::textures::TargetPool;
use crate::shaders::{BlurUniforms, CompositeUniforms, bindings, compute_blur_taps};

/// Encodes optional box downsampling followed by horizontal and vertical separable Gaussian blur
/// passes into pooled `RGBA8Unorm` targets, returning the final blurred pool target index and
/// populating `output_composite_uniforms.backdrop_rect` / `backdrop_size`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn encode_backdrop_blur_passes(
    device: Id,
    command_buffer: Id,
    target_pool: &mut TargetPool,
    rgba_pipelines: &TargetPipelines,
    linear_sampler: Id,
    frame_counter: u64,
    source_texture: Id,
    source_rectangle: PxRect,
    source_allocated_width: u32,
    source_allocated_height: u32,
    composite: &LayerComposite,
    clip_bounds: [f32; 4],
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
    let reduced_sigma = if factor == 1 {
        sigma
    } else {
        (sigma * sigma - (factor * factor) as f32 * 0.25)
            .max(0.25)
            .sqrt()
            / (factor as f32)
    };
    let margin = (3.0 * sigma).ceil().clamp(0.0, 1e7) as i32 + factor;
    let extent = region.inflate(margin);
    let work_width = ((extent.width + factor - 1) / factor).max(1) as u32;
    let work_height = ((extent.height + factor - 1) / factor).max(1) as u32;

    let target_a_index = target_pool.acquire(
        device,
        work_width,
        work_height,
        mtl::PIXEL_FORMAT_RGBA8_UNORM,
        frame_counter,
    )?;
    let target_b_index = target_pool.acquire(
        device,
        work_width,
        work_height,
        mtl::PIXEL_FORMAT_RGBA8_UNORM,
        frame_counter,
    )?;

    let (texture_a, width_a, height_a) = {
        let target = target_pool.get(target_a_index);
        (
            target.texture.as_ptr(),
            target.allocated_width,
            target.allocated_height,
        )
    };
    let (texture_b, width_b, height_b) = {
        let target = target_pool.get(target_b_index);
        (
            target.texture.as_ptr(),
            target.allocated_width,
            target.allocated_height,
        )
    };

    let mut horizontal_source_texture = source_texture;
    let mut horizontal_offset = [
        (extent.x - source_rectangle.x) as f32,
        (extent.y - source_rectangle.y) as f32,
    ];
    let mut horizontal_inverse_size = [
        1.0 / (source_allocated_width.max(1) as f32),
        1.0 / (source_allocated_height.max(1) as f32),
    ];

    if factor > 1 {
        let downsample_uniforms = BlurUniforms {
            source_offset: horizontal_offset,
            source_scale: [factor as f32, factor as f32],
            inverse_source_size: horizontal_inverse_size,
            direction: [0.0, 0.0],
            tap_count: (factor / 2).max(1) as u32,
            ..BlurUniforms::default()
        };
        encode_fullscreen_blur_pass(
            command_buffer,
            rgba_pipelines.downsample.as_ptr(),
            linear_sampler,
            source_texture,
            texture_a,
            width_a,
            height_a,
            &downsample_uniforms,
        )?;
        horizontal_source_texture = texture_a;
        horizontal_offset = [0.0, 0.0];
        horizontal_inverse_size = [1.0 / (width_a.max(1) as f32), 1.0 / (height_a.max(1) as f32)];
    }

    // Horizontal separable Gaussian blur: `horizontal_source_texture` -> `texture_b`.
    let mut pass_uniforms = BlurUniforms {
        source_offset: horizontal_offset,
        source_scale: [1.0, 1.0],
        inverse_source_size: horizontal_inverse_size,
        direction: [1.0, 0.0],
        tap_count: 1,
        ..BlurUniforms::default()
    };
    pass_uniforms.tap_count = compute_blur_taps(reduced_sigma, &mut pass_uniforms);
    encode_fullscreen_blur_pass(
        command_buffer,
        rgba_pipelines.blur.as_ptr(),
        linear_sampler,
        horizontal_source_texture,
        texture_b,
        width_b,
        height_b,
        &pass_uniforms,
    )?;

    // Vertical separable Gaussian blur: `texture_b` -> `texture_a`.
    pass_uniforms.source_offset = [0.0, 0.0];
    pass_uniforms.inverse_source_size = [
        1.0 / (width_b.max(1) as f32),
        1.0 / (height_b.max(1) as f32),
    ];
    pass_uniforms.direction = [0.0, 1.0];
    encode_fullscreen_blur_pass(
        command_buffer,
        rgba_pipelines.blur.as_ptr(),
        linear_sampler,
        texture_b,
        texture_a,
        width_a,
        height_a,
        &pass_uniforms,
    )?;

    target_pool.release_one(target_b_index);

    output_composite_uniforms.backdrop_rect =
        [extent.x as f32, extent.y as f32, factor as f32, 0.0];
    output_composite_uniforms.backdrop_size = [width_a as f32, height_a as f32];
    Ok(Some(target_a_index))
}

#[allow(clippy::too_many_arguments)]
fn encode_fullscreen_blur_pass(
    command_buffer: Id,
    pipeline: Id,
    linear_sampler: Id,
    source_texture: Id,
    destination_texture: Id,
    allocated_width: u32,
    allocated_height: u32,
    uniforms: &BlurUniforms,
) -> Result<(), PlatformError> {
    let encoder = begin_color_pass(
        command_buffer,
        destination_texture,
        mtl::LOAD_ACTION_CLEAR,
        [0.0, 0.0, 0.0, 0.0],
    )?;
    let viewport = MTLViewport {
        origin_x: 0.0,
        origin_y: 0.0,
        width: f64::from(allocated_width.max(1)),
        height: f64::from(allocated_height.max(1)),
        znear: 0.0,
        zfar: 1.0,
    };
    let scissor = MTLScissorRect {
        x: 0,
        y: 0,
        width: allocated_width.max(1) as usize,
        height: allocated_height.max(1) as usize,
    };
    unsafe {
        msg_metal_viewport(encoder, sel(c"setViewport:"), viewport);
        msg_metal_scissor(encoder, sel(c"setScissorRect:"), scissor);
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
            linear_sampler,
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
    Ok(())
}

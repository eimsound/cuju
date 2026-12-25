//! Metal render pass encoding: offscreen child layer passes, root swapchain/offscreen pass with
//! explicit `MTLViewport`, fast-path quad classification, split-pass backdrop blur resumption,
//! and partial damage scissor rendering.

use core::ffi::c_void;
use core::mem::size_of;

use bytemuck::bytes_of;
use cuju_platform::{LayerComposite, PlatformError, SurfaceSize};

use crate::abi::{Id, MTLClearColor, MTLScissorRect, MTLViewport, NSUInteger, mtl};
use crate::damage::{DamagePlan, PxRect};
use crate::objc::{
    get_class, msg_id, msg_id_1, msg_metal_clear_color, msg_metal_draw_instanced,
    msg_metal_scissor, msg_metal_viewport, msg_void, msg_void_1, msg_void_2, msg_void_3, sel,
};
use crate::renderer::blur::encode_backdrop_blur_passes;
use crate::renderer::pipelines::TargetPipelines;
use crate::renderer::quads::encode_quad_batch;
use crate::renderer::textures::{PathTargetCache, TargetPool, TextureEntry};
use crate::shaders::{
    BlurUniforms, CompositeUniforms, FrameBufferLayout, MslBufferSizes, PreparedScene,
    PrimitiveKind, Uniforms, bindings,
};

pub(crate) fn clamp_scissor(
    rectangle: PxRect,
    max_width: u32,
    max_height: u32,
) -> MTLScissorRect {
    let x = rectangle.x.max(0) as u32;
    let y = rectangle.y.max(0) as u32;
    if x >= max_width || y >= max_height || rectangle.width <= 0 || rectangle.height <= 0 {
        return MTLScissorRect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    }
    let width = (rectangle.width as u32).min(max_width - x);
    let height = (rectangle.height as u32).min(max_height - y);
    MTLScissorRect {
        x: x as usize,
        y: y as usize,
        width: width as usize,
        height: height as usize,
    }
}

pub(crate) fn begin_color_pass(
    command_buffer: Id,
    target_texture: Id,
    load_action: NSUInteger,
    clear_premultiplied: [f32; 4],
) -> Result<Id, PlatformError> {
    unsafe {
        let descriptor = msg_id(
            get_class(c"MTLRenderPassDescriptor"),
            sel(c"renderPassDescriptor"),
        );
        let color_attachments = msg_id(descriptor, sel(c"colorAttachments"));
        let color_zero = msg_id_1(color_attachments, sel(c"objectAtIndexedSubscript:"), 0usize);
        msg_void_1(color_zero, sel(c"setTexture:"), target_texture);
        msg_void_1(color_zero, sel(c"setLoadAction:"), load_action);
        msg_void_1(
            color_zero,
            sel(c"setStoreAction:"),
            mtl::STORE_ACTION_STORE,
        );
        if load_action == mtl::LOAD_ACTION_CLEAR {
            msg_metal_clear_color(
                color_zero,
                sel(c"setClearColor:"),
                MTLClearColor::from_rgba_f32(clear_premultiplied),
            );
        }
        let encoder = msg_id_1(
            command_buffer,
            sel(c"renderCommandEncoderWithDescriptor:"),
            descriptor,
        );
        if encoder.is_null() {
            return Err(PlatformError::Backend(String::from(
                "MTLCommandBuffer.renderCommandEncoderWithDescriptor returned nil",
            )));
        }
        Ok(encoder)
    }
}

/// Shared immutable draw context borrowed during scene encoding.
pub(crate) struct DrawContext<'a> {
    pub(crate) device: Id,
    pub(crate) linear_sampler: Id,
    pub(crate) pipelines_bgra: &'a TargetPipelines,
    pub(crate) pipelines_rgba: &'a TargetPipelines,
    pub(crate) dummy_2d_rgba: Id,
    pub(crate) dummy_2d_array_r8: Id,
    pub(crate) dummy_2d_array_rgba: Id,
    pub(crate) textures: &'a [Option<TextureEntry>],
    pub(crate) prepared: &'a PreparedScene,
    pub(crate) frame_counter: u64,
}

impl<'a> DrawContext<'a> {
    fn pipelines_for_format(&self, pixel_format: NSUInteger) -> &'a TargetPipelines {
        if pixel_format == self.pipelines_bgra.pixel_format {
            self.pipelines_bgra
        } else {
            debug_assert_eq!(pixel_format, self.pipelines_rgba.pixel_format);
            self.pipelines_rgba
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_scene_into_target(
        &self,
        command_buffer: Id,
        target_texture: Id,
        target_size: SurfaceSize,
        target_format: NSUInteger,
        clear_rgba: [f32; 4],
        damage_plan: DamagePlan,
        damage_rectangles: &[PxRect],
        instance_buffer: Id,
        layout: &FrameBufferLayout,
        target_pool: &mut TargetPool,
        layer_targets: &mut Vec<Option<usize>>,
        path_target_cache: &PathTargetCache,
    ) -> Result<(), PlatformError> {
        let result = self.encode_scene_inner(
            command_buffer,
            target_texture,
            target_size,
            target_format,
            clear_rgba,
            damage_plan,
            damage_rectangles,
            instance_buffer,
            layout,
            target_pool,
            layer_targets,
            path_target_cache,
        );
        target_pool.release_all(self.frame_counter);
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_scene_inner(
        &self,
        command_buffer: Id,
        target_texture: Id,
        target_size: SurfaceSize,
        target_format: NSUInteger,
        clear_rgba: [f32; 4],
        damage_plan: DamagePlan,
        damage_rectangles: &[PxRect],
        instance_buffer: Id,
        layout: &FrameBufferLayout,
        target_pool: &mut TargetPool,
        layer_targets: &mut Vec<Option<usize>>,
        path_target_cache: &PathTargetCache,
    ) -> Result<(), PlatformError> {
        let layer_count = self.prepared.layer_plans.len();
        layer_targets.clear();
        layer_targets.resize(layer_count, None);

        // Render offscreen child layers bottom-up (highest layer index down to 1).
        for layer_index in (1..layer_count).rev() {
            let plan = self.prepared.layer_plans[layer_index];
            if plan.rectangle.is_empty() || plan.batch_count == 0 {
                continue;
            }
            let pool_index = target_pool.acquire(
                self.device,
                plan.rectangle.width as u32,
                plan.rectangle.height as u32,
                mtl::PIXEL_FORMAT_RGBA8_UNORM,
                self.frame_counter,
            )?;
            layer_targets[layer_index] = Some(pool_index);
            let (layer_texture, allocated_width, allocated_height) = {
                let target = target_pool.get(pool_index);
                (
                    target.texture.as_ptr(),
                    target.allocated_width,
                    target.allocated_height,
                )
            };
            self.encode_layer_pass(
                command_buffer,
                layer_index,
                layer_texture,
                allocated_width,
                allocated_height,
                mtl::PIXEL_FORMAT_RGBA8_UNORM,
                plan.rectangle,
                [0.0, 0.0, 0.0, 0.0],
                DamagePlan::Full,
                &[],
                instance_buffer,
                layout,
                target_pool,
                layer_targets,
                path_target_cache,
            )?;
        }

        // Render root layer 0 into the destination target (swapchain drawable or offscreen RGBA8).
        self.encode_layer_pass(
            command_buffer,
            0,
            target_texture,
            target_size.width,
            target_size.height,
            target_format,
            PxRect::from_surface(target_size),
            clear_rgba,
            damage_plan,
            damage_rectangles,
            instance_buffer,
            layout,
            target_pool,
            layer_targets,
            path_target_cache,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_layer_pass(
        &self,
        command_buffer: Id,
        layer_index: usize,
        target_texture: Id,
        target_allocated_width: u32,
        target_allocated_height: u32,
        target_format: NSUInteger,
        layer_rectangle: PxRect,
        clear_rgba: [f32; 4],
        damage_plan: DamagePlan,
        damage_rectangles: &[PxRect],
        instance_buffer: Id,
        layout: &FrameBufferLayout,
        target_pool: &mut TargetPool,
        layer_targets: &[Option<usize>],
        path_target_cache: &PathTargetCache,
    ) -> Result<(), PlatformError> {
        let plan = self.prepared.layer_plans[layer_index];
        let full_rect = [PxRect::new(0, 0, layer_rectangle.width, layer_rectangle.height)];
        let active_rects: &[PxRect] = if damage_plan == DamagePlan::Partial {
            if damage_rectangles.is_empty() {
                return Ok(());
            }
            damage_rectangles
        } else {
            &full_rect
        };

        let clear_premultiplied = [
            clear_rgba[0] * clear_rgba[3],
            clear_rgba[1] * clear_rgba[3],
            clear_rgba[2] * clear_rgba[3],
            clear_rgba[3],
        ];
        let viewport_width =
            (layer_rectangle.width.max(1) as u32).min(target_allocated_width.max(1));
        let viewport_height =
            (layer_rectangle.height.max(1) as u32).min(target_allocated_height.max(1));
        let uniforms = Uniforms {
            viewport: [viewport_width as f32, viewport_height as f32],
            clip_count: self.prepared.clips.len() as u32,
            reserved: 0,
            origin: [layer_rectangle.x as f32, layer_rectangle.y as f32],
            reserved1: [0.0, 0.0],
        };

        let load_action = if damage_plan == DamagePlan::Partial {
            mtl::LOAD_ACTION_LOAD
        } else {
            mtl::LOAD_ACTION_CLEAR
        };
        let mut encoder = begin_color_pass(
            command_buffer,
            target_texture,
            load_action,
            clear_premultiplied,
        )?;
        self.bind_common_pass_state(
            encoder,
            instance_buffer,
            layout,
            &uniforms,
            viewport_width,
            viewport_height,
            path_target_cache,
        );

        let pipelines = self.pipelines_for_format(target_format);

        if damage_plan == DamagePlan::Partial {
            let mut fill_uniforms = BlurUniforms::default();
            fill_uniforms.taps[0] = clear_premultiplied;
            unsafe {
                msg_void_1(
                    encoder,
                    sel(c"setRenderPipelineState:"),
                    pipelines.fill.as_ptr(),
                );
                msg_void_3(
                    encoder,
                    sel(c"setFragmentBytes:length:atIndex:"),
                    bytes_of(&fill_uniforms).as_ptr().cast::<c_void>(),
                    size_of::<BlurUniforms>(),
                    bindings::BUFFER_BLUR_UNIFORMS,
                );
            }
            for &rectangle in active_rects {
                let scissor =
                    clamp_scissor(rectangle, target_allocated_width, target_allocated_height);
                if scissor.width == 0 || scissor.height == 0 {
                    continue;
                }
                unsafe {
                    msg_metal_scissor(encoder, sel(c"setScissorRect:"), scissor);
                    msg_void_3(
                        encoder,
                        sel(c"drawPrimitives:vertexStart:vertexCount:"),
                        mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                        0usize,
                        4usize,
                    );
                }
            }
        }

        let draw_selector =
            sel(c"drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:");

        for batch_index in plan.batch_start..(plan.batch_start + plan.batch_count) {
            let batch = self.prepared.batches[batch_index];

            if batch.kind == PrimitiveKind::Layer {
                let composite = self.prepared.layers[batch.first_instance as usize];
                let source_layer = composite.source as usize;
                let content_pool_index = layer_targets.get(source_layer).copied().flatten();
                let source_rect = self
                    .prepared
                    .layer_plans
                    .get(source_layer)
                    .map_or(PxRect::default(), |layer_plan| layer_plan.rectangle);

                let mut composite_uniforms = CompositeUniforms {
                    content_rect: if content_pool_index.is_some() {
                        [
                            source_rect.x as f32,
                            source_rect.y as f32,
                            source_rect.width.max(0) as f32,
                            source_rect.height.max(0) as f32,
                        ]
                    } else {
                        [0.0; 4]
                    },
                    backdrop_rect: [0.0, 0.0, 1.0, 0.0],
                    backdrop_size: [1.0, 1.0],
                    reserved: [0.0, 0.0],
                };

                let mut backdrop_pool_index: Option<usize> = None;
                if (composite.flags & LayerComposite::BACKDROP_FLAG) != 0 {
                    let clip_index = if (composite.clip as usize) < self.prepared.clips.len() {
                        composite.clip as usize
                    } else {
                        0
                    };
                    let clip_bounds = self.prepared.clips[clip_index].bounds;

                    unsafe { msg_void(encoder, sel(c"endEncoding")) };

                    backdrop_pool_index = encode_backdrop_blur_passes(
                        self.device,
                        command_buffer,
                        target_pool,
                        self.pipelines_rgba,
                        self.linear_sampler,
                        self.frame_counter,
                        target_texture,
                        layer_rectangle,
                        target_allocated_width,
                        target_allocated_height,
                        &composite,
                        clip_bounds,
                        &mut composite_uniforms,
                    )?;

                    encoder = begin_color_pass(
                        command_buffer,
                        target_texture,
                        mtl::LOAD_ACTION_LOAD,
                        clear_premultiplied,
                    )?;
                    self.bind_common_pass_state(
                        encoder,
                        instance_buffer,
                        layout,
                        &uniforms,
                        viewport_width,
                        viewport_height,
                        path_target_cache,
                    );
                }

                if content_pool_index.is_none() && backdrop_pool_index.is_none() {
                    continue;
                }

                let content_texture = content_pool_index.map_or(self.dummy_2d_rgba, |pool_index| {
                    target_pool.get(pool_index).texture.as_ptr()
                });
                let backdrop_texture =
                    backdrop_pool_index.map_or(self.dummy_2d_rgba, |pool_index| {
                        target_pool.get(pool_index).texture.as_ptr()
                    });

                unsafe {
                    msg_void_1(
                        encoder,
                        sel(c"setRenderPipelineState:"),
                        pipelines.composite.as_ptr(),
                    );
                    msg_void_3(
                        encoder,
                        sel(c"setVertexBuffer:offset:atIndex:"),
                        instance_buffer,
                        layout.composites_offset,
                        bindings::BUFFER_COMPOSITES,
                    );
                    msg_void_3(
                        encoder,
                        sel(c"setFragmentBuffer:offset:atIndex:"),
                        instance_buffer,
                        layout.composites_offset,
                        bindings::BUFFER_COMPOSITES,
                    );
                    msg_void_3(
                        encoder,
                        sel(c"setFragmentBytes:length:atIndex:"),
                        bytes_of(&composite_uniforms).as_ptr().cast::<c_void>(),
                        size_of::<CompositeUniforms>(),
                        bindings::BUFFER_COMPOSITE_UNIFORMS,
                    );
                    msg_void_2(
                        encoder,
                        sel(c"setFragmentTexture:atIndex:"),
                        content_texture,
                        bindings::TEXTURE_BOUND,
                    );
                    msg_void_2(
                        encoder,
                        sel(c"setFragmentTexture:atIndex:"),
                        backdrop_texture,
                        bindings::TEXTURE_BACKDROP,
                    );
                    for &rectangle in active_rects {
                        let scissor = clamp_scissor(
                            rectangle,
                            target_allocated_width,
                            target_allocated_height,
                        );
                        if scissor.width == 0 || scissor.height == 0 {
                            continue;
                        }
                        msg_metal_scissor(encoder, sel(c"setScissorRect:"), scissor);
                        msg_metal_draw_instanced(
                            encoder,
                            draw_selector,
                            mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                            0,
                            4,
                            batch.count as NSUInteger,
                            batch.first_instance as NSUInteger,
                        );
                    }
                }
                if let Some(pool_index) = backdrop_pool_index {
                    target_pool.release_one(pool_index);
                }
                continue;
            }

            if batch.kind == PrimitiveKind::Quad {
                encode_quad_batch(
                    encoder,
                    self.prepared,
                    pipelines,
                    instance_buffer,
                    layout.quads_offset,
                    batch.first_instance,
                    batch.count,
                    active_rects,
                    target_allocated_width,
                    target_allocated_height,
                    draw_selector,
                );
                continue;
            }

            let (pipeline, buffer_offset, buffer_slot) = match batch.kind {
                PrimitiveKind::Quad | PrimitiveKind::Layer => unreachable!(),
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
            };

            unsafe {
                msg_void_1(encoder, sel(c"setRenderPipelineState:"), pipeline);
                msg_void_3(
                    encoder,
                    sel(c"setVertexBuffer:offset:atIndex:"),
                    instance_buffer,
                    buffer_offset,
                    buffer_slot,
                );
                msg_void_3(
                    encoder,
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
                        .map_or(self.dummy_2d_rgba, |entry| entry.handle.as_ptr());
                    msg_void_2(
                        encoder,
                        sel(c"setFragmentTexture:atIndex:"),
                        texture,
                        bindings::TEXTURE_BOUND,
                    );
                }
                for &rectangle in active_rects {
                    let scissor =
                        clamp_scissor(rectangle, target_allocated_width, target_allocated_height);
                    if scissor.width == 0 || scissor.height == 0 {
                        continue;
                    }
                    msg_metal_scissor(encoder, sel(c"setScissorRect:"), scissor);
                    msg_metal_draw_instanced(
                        encoder,
                        draw_selector,
                        mtl::PRIMITIVE_TYPE_TRIANGLE_STRIP,
                        0,
                        4,
                        batch.count as NSUInteger,
                        batch.first_instance as NSUInteger,
                    );
                }
            }
        }

        unsafe { msg_void(encoder, sel(c"endEncoding")) };
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn bind_common_pass_state(
        &self,
        encoder: Id,
        instance_buffer: Id,
        layout: &FrameBufferLayout,
        uniforms: &Uniforms,
        viewport_width: u32,
        viewport_height: u32,
        path_target_cache: &PathTargetCache,
    ) {
        let viewport = MTLViewport {
            origin_x: 0.0,
            origin_y: 0.0,
            width: f64::from(viewport_width.max(1)),
            height: f64::from(viewport_height.max(1)),
            znear: 0.0,
            zfar: 1.0,
        };
        let path_coverage = path_target_cache
            .get()
            .map_or(self.dummy_2d_array_r8, |targets| {
                targets.coverage_array.as_ptr()
            });
        unsafe {
            msg_metal_viewport(encoder, sel(c"setViewport:"), viewport);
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
                self.linear_sampler,
                bindings::SAMPLER_LINEAR,
            );
            msg_void_2(
                encoder,
                sel(c"setFragmentTexture:atIndex:"),
                path_coverage,
                bindings::TEXTURE_PATH_COVERAGE,
            );
            msg_void_2(
                encoder,
                sel(c"setFragmentTexture:atIndex:"),
                self.dummy_2d_array_rgba,
                bindings::TEXTURE_PATH_PICTURES,
            );
            msg_void_2(
                encoder,
                sel(c"setFragmentTexture:atIndex:"),
                self.dummy_2d_rgba,
                bindings::TEXTURE_BACKDROP,
            );
        }
    }
}

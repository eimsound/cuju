//! Layer color passes: full and partial layer 0, offscreen layers, and draw batches.

use ash::vk;
use cuju_platform::{PlatformError, Quad, SurfaceSize};

use super::VulkanRenderer;
use crate::batch::PxRect;
use crate::pipelines::{PrimitiveKind, Uniforms};

#[derive(Clone, Copy)]
enum ColorLoadMode {
    Clear([f32; 4]),
    Load,
    DontCare,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuadDrawMode {
    Skip,
    Opaque,
    Simple,
    Shaped,
    Split {
        interior_opaque: bool,
        skip_interior: bool,
    },
}

/// Minimum interior pixel area to split a rounded/bordered quad into a flat interior + 10-vertex ring.
const QUAD_SPLIT_MIN_INTERIOR_AREA: f32 = 2048.0;

/// Color target of one render pass and the surface-space pixels it covers.
#[derive(Clone, Copy)]
pub(super) struct PassTarget {
    pub(super) image: vk::Image,
    pub(super) framebuffer: vk::Framebuffer,
    /// Samples the target itself for backdrop blur; null when the target is not readable.
    pub(super) set1: vk::DescriptorSet,
    pub(super) format: vk::Format,
    pub(super) rectangle: PxRect,
    pub(super) width: u32,
    pub(super) height: u32,
}

impl PassTarget {
    /// Target of layer 0, covering the whole surface.
    pub(super) fn surface(
        image: vk::Image,
        framebuffer: vk::Framebuffer,
        set1: vk::DescriptorSet,
        format: vk::Format,
        size: SurfaceSize,
    ) -> Self {
        Self {
            image,
            framebuffer,
            set1,
            format,
            rectangle: PxRect::from_surface(size),
            width: size.width,
            height: size.height,
        }
    }
}

impl VulkanRenderer {
    pub(super) fn encode_offscreen_layers(&mut self) -> Result<(), PlatformError> {
        let count = self.prepared.layer_plans.len();
        self.layer_target_indices.clear();
        self.layer_target_indices.resize(count, None);
        self.reset_pooled_target_use();

        // Render nested layers bottom-up (highest index down to 1) so every child layer is ready
        // before its parent composites it.
        for layer_index in (1..count).rev() {
            let plan = self.prepared.layer_plans[layer_index];
            if plan.rectangle.is_empty() || plan.batch_count == 0 {
                continue;
            }
            let target_index = self.acquire_pooled_target(
                plan.rectangle.width as u32,
                plan.rectangle.height as u32,
            )?;
            self.layer_target_indices[layer_index] = Some(target_index);

            let target = {
                let pooled = &self.pool_targets[target_index];
                PassTarget {
                    image: pooled.image.image,
                    framebuffer: pooled.framebuffer,
                    set1: pooled.set1,
                    format: vk::Format::R8G8B8A8_UNORM,
                    rectangle: plan.rectangle,
                    width: pooled.image.width,
                    height: pooled.image.height,
                }
            };

            let uniforms = Uniforms {
                viewport: [target.width as f32, target.height as f32],
                clip_count: self.prepared.clips.len() as u32,
                reserved: 0,
                origin: [plan.rectangle.x as f32, plan.rectangle.y as f32],
                reserved1: [0.0, 0.0],
            };
            let uniform_offset = self.push_uniform(&uniforms);

            self.begin_color_pass(
                target.format,
                target.framebuffer,
                target.width,
                target.height,
                Some([0.0, 0.0, 0.0, 0.0]),
            );
            self.encode_batches(
                &target,
                uniform_offset,
                plan.batch_start,
                plan.batch_count,
                None,
                None,
            )?;
            unsafe {
                self.context.device.cmd_end_render_pass(self.command_buffer);
            }

            self.context.transition_image(
                self.command_buffer,
                target.image,
                vk::ImageAspectFlags::COLOR,
                0,
                1,
                0,
                1,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            );
        }
        Ok(())
    }

    /// Encodes layer 0 either fully or only inside the planned `scratch_damage` rectangles.
    pub(super) fn encode_layer0_planned(
        &mut self,
        target: &PassTarget,
        clear_premultiplied: [f32; 4],
        is_partial: bool,
    ) -> Result<(), PlatformError> {
        if !is_partial {
            return self.encode_layer0_full(target, clear_premultiplied);
        }
        let rectangles = std::mem::take(&mut self.scratch_damage);
        let result = self.encode_layer0_partial(target, clear_premultiplied, &rectangles);
        self.scratch_damage = rectangles;
        result
    }

    pub(super) fn encode_layer0_full(
        &mut self,
        target: &PassTarget,
        clear_premultiplied: [f32; 4],
    ) -> Result<(), PlatformError> {
        let plan = self.prepared.layer_plans[0];
        let uniforms = Uniforms {
            viewport: [target.width as f32, target.height as f32],
            clip_count: self.prepared.clips.len() as u32,
            reserved: 0,
            origin: [0.0, 0.0],
            reserved1: [0.0, 0.0],
        };
        let uniform_offset = self.push_uniform(&uniforms);

        let cover_start = if !plan.has_backdrop_blur {
            self.find_opaque_cover_start(plan.batch_start, plan.batch_count, target.rectangle)
        } else {
            None
        };
        let load_mode = if cover_start.is_some() {
            ColorLoadMode::DontCare
        } else {
            ColorLoadMode::Clear(clear_premultiplied)
        };

        self.begin_color_pass_with_load(
            target.format,
            target.framebuffer,
            target.width,
            target.height,
            load_mode,
        );
        self.encode_batches(
            target,
            uniform_offset,
            plan.batch_start,
            plan.batch_count,
            None,
            cover_start,
        )?;
        unsafe {
            self.context.device.cmd_end_render_pass(self.command_buffer);
        }
        Ok(())
    }

    fn encode_layer0_partial(
        &mut self,
        target: &PassTarget,
        clear_premultiplied: [f32; 4],
        rectangles: &[PxRect],
    ) -> Result<(), PlatformError> {
        if rectangles.is_empty() {
            return Ok(());
        }
        let plan = self.prepared.layer_plans[0];
        let uniforms = Uniforms {
            viewport: [target.width as f32, target.height as f32],
            clip_count: self.prepared.clips.len() as u32,
            reserved: 0,
            origin: [0.0, 0.0],
            reserved1: [0.0, 0.0],
        };
        let uniform_offset = self.push_uniform(&uniforms);

        // LOAD_OP_LOAD preserves prior target pixels outside the scissored damage rectangles.
        self.begin_color_pass(
            target.format,
            target.framebuffer,
            target.width,
            target.height,
            None,
        );

        for &raw_rectangle in rectangles {
            let rectangle = raw_rectangle.intersect(target.rectangle);
            if rectangle.is_empty() {
                continue;
            }
            let vulkan_rectangle = vk::Rect2D {
                offset: vk::Offset2D {
                    x: rectangle.x,
                    y: rectangle.y,
                },
                extent: vk::Extent2D {
                    width: rectangle.width as u32,
                    height: rectangle.height as u32,
                },
            };

            let cover_start = if !plan.has_backdrop_blur {
                self.find_opaque_cover_start(plan.batch_start, plan.batch_count, rectangle)
            } else {
                None
            };

            unsafe {
                self.context
                    .device
                    .cmd_set_scissor(self.command_buffer, 0, &[vulkan_rectangle]);
            }

            if cover_start.is_none() {
                let clear_attachment = vk::ClearAttachment {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    color_attachment: 0,
                    clear_value: vk::ClearValue {
                        color: vk::ClearColorValue {
                            float32: clear_premultiplied,
                        },
                    },
                };
                let clear_rectangle = vk::ClearRect {
                    rect: vulkan_rectangle,
                    base_array_layer: 0,
                    layer_count: 1,
                };
                unsafe {
                    self.context.device.cmd_clear_attachments(
                        self.command_buffer,
                        &[clear_attachment],
                        &[clear_rectangle],
                    );
                }
            }

            if plan.batch_count > 0 {
                self.encode_batches(
                    target,
                    uniform_offset,
                    plan.batch_start,
                    plan.batch_count,
                    Some(rectangle),
                    cover_start,
                )?;
            }
        }

        unsafe {
            self.context.device.cmd_end_render_pass(self.command_buffer);
        }
        Ok(())
    }

    pub(super) fn begin_color_pass(
        &self,
        format: vk::Format,
        framebuffer: vk::Framebuffer,
        width: u32,
        height: u32,
        clear_premultiplied: Option<[f32; 4]>,
    ) {
        let mode = match clear_premultiplied {
            Some(color) => ColorLoadMode::Clear(color),
            None => ColorLoadMode::Load,
        };
        self.begin_color_pass_with_load(format, framebuffer, width, height, mode);
    }

    fn begin_color_pass_with_load(
        &self,
        format: vk::Format,
        framebuffer: vk::Framebuffer,
        width: u32,
        height: u32,
        load_mode: ColorLoadMode,
    ) {
        let pipelines = self.pipelines.pipelines_for_format(format);
        let (render_pass, clear_premultiplied) = match load_mode {
            ColorLoadMode::Clear(color) => (pipelines.render_pass_clear, Some(color)),
            ColorLoadMode::Load => (pipelines.render_pass_load, None),
            ColorLoadMode::DontCare => (pipelines.render_pass_dont_care, None),
        };
        let clear_values = [vk::ClearValue {
            color: vk::ClearColorValue {
                float32: clear_premultiplied.unwrap_or([0.0; 4]),
            },
        }];
        let mut render_pass_begin = vk::RenderPassBeginInfo::default()
            .render_pass(render_pass)
            .framebuffer(framebuffer)
            .render_area(vk::Rect2D {
                offset: vk::Offset2D { x: 0, y: 0 },
                extent: vk::Extent2D { width, height },
            });
        if clear_premultiplied.is_some() {
            render_pass_begin = render_pass_begin.clear_values(&clear_values);
        }

        let viewport = vk::Viewport {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        let scissor = vk::Rect2D {
            offset: vk::Offset2D { x: 0, y: 0 },
            extent: vk::Extent2D { width, height },
        };

        unsafe {
            self.context.device.cmd_begin_render_pass(
                self.command_buffer,
                &render_pass_begin,
                vk::SubpassContents::INLINE,
            );
            self.context
                .device
                .cmd_set_viewport(self.command_buffer, 0, &[viewport]);
            self.context
                .device
                .cmd_set_scissor(self.command_buffer, 0, &[scissor]);
        }
    }

    /// Classifies a quad for specialized fast-path pipelines (`quad_opaque`, `quad_simple`,
    /// or interior+ring split) while remaining bit-identical to `quad_vertex`/`quad_fragment`.
    fn classify_quad(&self, quad: &Quad) -> QuadDrawMode {
        let clip_index = if (quad.clip as usize) < self.prepared.clips.len() {
            quad.clip as usize
        } else {
            0
        };
        let clip = &self.prepared.clips[clip_index];
        let scale = clip.transform[0];
        let translate_x = clip.transform[1];
        let translate_y = clip.transform[2];
        if !scale.is_finite()
            || scale <= 0.0
            || !translate_x.is_finite()
            || !translate_y.is_finite()
            || !quad.bounds.iter().all(|value| value.is_finite())
            || !quad.background.iter().all(|value| value.is_finite())
            || !quad.corner_radii.iter().all(|value| value.is_finite())
            || !quad.border_widths.iter().all(|value| value.is_finite())
            || !clip.bounds.iter().all(|value| value.is_finite())
        {
            return QuadDrawMode::Shaped;
        }

        let min_x = quad.bounds[0] * scale + translate_x;
        let min_y = quad.bounds[1] * scale + translate_y;
        let width = quad.bounds[2] * scale;
        let height = quad.bounds[3] * scale;
        let max_x = min_x + width;
        let max_y = min_y + height;
        let rounded_clip = clip.corner_radii.iter().any(|&value| value != 0.0);
        let shaped = quad.corner_radii.iter().any(|&value| value != 0.0)
            || quad.border_widths.iter().any(|&value| value != 0.0);
        let aligned = min_x.floor() == min_x
            && min_y.floor() == min_y
            && max_x.floor() == max_x
            && max_y.floor() == max_y;

        if !shaped && aligned && !rounded_clip {
            if quad.background[3] <= 0.0 {
                return QuadDrawMode::Skip;
            }
            if quad.background[3] == 1.0 {
                return QuadDrawMode::Opaque;
            }
            return QuadDrawMode::Simple;
        }

        if shaped
            && !rounded_clip
            && quad.corner_radii.iter().all(|&value| value >= 0.0)
            && quad.border_widths.iter().all(|&value| value >= 0.0)
        {
            let clip_minimum_x = clip.bounds[0];
            let clip_minimum_y = clip.bounds[1];
            let clip_maximum_x = clip.bounds[0] + clip.bounds[2];
            let clip_maximum_y = clip.bounds[1] + clip.bounds[3];
            let outer_minimum_x = (min_x - 1.0).clamp(clip_minimum_x, clip_maximum_x);
            let outer_minimum_y = (min_y - 1.0).clamp(clip_minimum_y, clip_maximum_y);
            let outer_maximum_x = (max_x + 1.0).clamp(clip_minimum_x, clip_maximum_x);
            let outer_maximum_y = (max_y + 1.0).clamp(clip_minimum_y, clip_maximum_y);

            let radius_top_left = quad.corner_radii[0] * scale;
            let radius_top_right = quad.corner_radii[1] * scale;
            let radius_bottom_right = quad.corner_radii[2] * scale;
            let radius_bottom_left = quad.corner_radii[3] * scale;
            let border_left = quad.border_widths[0] * scale;
            let border_top = quad.border_widths[1] * scale;
            let border_right = quad.border_widths[2] * scale;
            let border_bottom = quad.border_widths[3] * scale;

            let inset_left = radius_top_left.max(radius_bottom_left).max(border_left) + 1.0;
            let inset_top = radius_top_left.max(radius_top_right).max(border_top) + 1.0;
            let inset_right = radius_top_right.max(radius_bottom_right).max(border_right) + 1.0;
            let inset_bottom = radius_bottom_left.max(radius_bottom_right).max(border_bottom) + 1.0;

            let inner_minimum_x = (min_x + inset_left)
                .max(clip_minimum_x)
                .ceil()
                .clamp(outer_minimum_x, outer_maximum_x);
            let inner_minimum_y = (min_y + inset_top)
                .max(clip_minimum_y)
                .ceil()
                .clamp(outer_minimum_y, outer_maximum_y);
            let inner_maximum_x = (max_x - inset_right)
                .min(clip_maximum_x)
                .floor()
                .clamp(inner_minimum_x, outer_maximum_x);
            let inner_maximum_y = (max_y - inset_bottom)
                .min(clip_maximum_y)
                .floor()
                .clamp(inner_minimum_y, outer_maximum_y);

            let interior_area =
                (inner_maximum_x - inner_minimum_x) * (inner_maximum_y - inner_minimum_y);
            if interior_area >= QUAD_SPLIT_MIN_INTERIOR_AREA {
                return QuadDrawMode::Split {
                    interior_opaque: quad.background[3] == 1.0,
                    skip_interior: quad.background[3] <= 0.0,
                };
            }
        }

        QuadDrawMode::Shaped
    }

    /// Returns `(batch_index, first_instance)` of the last fully-opaque unrounded quad covering
    /// `cover_rectangle` completely, allowing earlier batches and clears to be skipped.
    fn find_opaque_cover_start(
        &self,
        batch_start: usize,
        batch_count: usize,
        cover_rectangle: PxRect,
    ) -> Option<(usize, u32)> {
        if cover_rectangle.is_empty() || batch_count == 0 {
            return None;
        }
        let cover_left = cover_rectangle.x as f32;
        let cover_top = cover_rectangle.y as f32;
        let cover_right = (cover_rectangle.x + cover_rectangle.width) as f32;
        let cover_bottom = (cover_rectangle.y + cover_rectangle.height) as f32;

        for batch_index in (batch_start..batch_start + batch_count).rev() {
            let batch = self.prepared.batches[batch_index];
            if batch.kind != PrimitiveKind::Quad || batch.count == 0 {
                continue;
            }
            let end = batch.first_instance + batch.count;
            for instance in (batch.first_instance..end).rev() {
                let quad = &self.prepared.quads[instance as usize];
                if self.classify_quad(quad) != QuadDrawMode::Opaque {
                    continue;
                }
                let clip_index = if (quad.clip as usize) < self.prepared.clips.len() {
                    quad.clip as usize
                } else {
                    0
                };
                let clip = &self.prepared.clips[clip_index];
                let scale = clip.transform[0];
                let translate_x = clip.transform[1];
                let translate_y = clip.transform[2];
                let left = (quad.bounds[0] * scale + translate_x).max(clip.bounds[0]);
                let top = (quad.bounds[1] * scale + translate_y).max(clip.bounds[1]);
                let right = ((quad.bounds[0] + quad.bounds[2]) * scale + translate_x)
                    .min(clip.bounds[0] + clip.bounds[2]);
                let bottom = ((quad.bounds[1] + quad.bounds[3]) * scale + translate_y)
                    .min(clip.bounds[1] + clip.bounds[3]);
                if left <= cover_left
                    && top <= cover_top
                    && right >= cover_right
                    && bottom >= cover_bottom
                {
                    return Some((batch_index, instance));
                }
            }
        }
        None
    }

    fn encode_batches(
        &mut self,
        target: &PassTarget,
        uniform_offset: u32,
        batch_start: usize,
        batch_count: usize,
        scissor_override: Option<PxRect>,
        cover_start: Option<(usize, u32)>,
    ) -> Result<(), PlatformError> {
        let command_buffer = self.command_buffer;
        let first_batch = cover_start.map_or(batch_start, |(batch_index, _)| {
            batch_index.max(batch_start)
        });
        let mut last_pipeline = vk::Pipeline::null();
        let mut last_set0_kind: Option<PrimitiveKind> = None;

        for batch_index in first_batch..batch_start + batch_count {
            let batch = self.prepared.batches[batch_index];
            if batch.count == 0 {
                continue;
            }

            if batch.kind == PrimitiveKind::Layer {
                self.encode_layer_composite(
                    target,
                    uniform_offset,
                    batch.first_instance,
                    scissor_override,
                )?;
                last_pipeline = vk::Pipeline::null();
                last_set0_kind = None;
                continue;
            }

            if let Some(scissor) = scissor_override {
                let batch_bounds = batch.bounds;
                if batch_bounds.width <= 0
                    || batch_bounds.height <= 0
                    || batch_bounds.x >= scissor.x + scissor.width
                    || batch_bounds.x + batch_bounds.width <= scissor.x
                    || batch_bounds.y >= scissor.y + scissor.height
                    || batch_bounds.y + batch_bounds.height <= scissor.y
                {
                    continue;
                }
            }

            if batch.kind == PrimitiveKind::Quad {
                let start_instance = match cover_start {
                    Some((cover_batch, cover_instance)) if cover_batch == batch_index => {
                        cover_instance.max(batch.first_instance)
                    }
                    _ => batch.first_instance,
                };
                let end_instance = batch.first_instance + batch.count;
                let layout = self.pipelines.kind_pipeline_layouts[PrimitiveKind::Quad as usize];
                let set0 = self.kind_set0[PrimitiveKind::Quad as usize];
                let pipelines = self.pipelines.pipelines_for_format(target.format);
                let pipeline_quad = pipelines.quad;
                let pipeline_opaque = pipelines.quad_opaque;
                let pipeline_simple = pipelines.quad_simple;
                let pipeline_interior_opaque = pipelines.quad_interior_opaque;
                let pipeline_interior_simple = pipelines.quad_interior_simple;
                let pipeline_frame = pipelines.quad_frame;

                if last_set0_kind != Some(PrimitiveKind::Quad) {
                    unsafe {
                        self.context.device.cmd_bind_descriptor_sets(
                            command_buffer,
                            vk::PipelineBindPoint::GRAPHICS,
                            layout,
                            0,
                            &[set0],
                            &[uniform_offset],
                        );
                    }
                    last_set0_kind = Some(PrimitiveKind::Quad);
                }

                let mut i = start_instance;
                while i < end_instance {
                    let mode = self.classify_quad(&self.prepared.quads[i as usize]);
                    match mode {
                        QuadDrawMode::Skip => {
                            i += 1;
                        }
                        QuadDrawMode::Opaque | QuadDrawMode::Simple | QuadDrawMode::Shaped => {
                            let run_start = i;
                            i += 1;
                            while i < end_instance
                                && self.classify_quad(&self.prepared.quads[i as usize]) == mode
                            {
                                i += 1;
                            }
                            let pipeline = match mode {
                                QuadDrawMode::Opaque => pipeline_opaque,
                                QuadDrawMode::Simple => pipeline_simple,
                                _ => pipeline_quad,
                            };
                            unsafe {
                                if pipeline != last_pipeline {
                                    self.context.device.cmd_bind_pipeline(
                                        command_buffer,
                                        vk::PipelineBindPoint::GRAPHICS,
                                        pipeline,
                                    );
                                    last_pipeline = pipeline;
                                }
                                self.context.device.cmd_draw(
                                    command_buffer,
                                    4,
                                    i - run_start,
                                    0,
                                    run_start,
                                );
                            }
                        }
                        QuadDrawMode::Split {
                            interior_opaque,
                            skip_interior,
                        } => {
                            if !skip_interior {
                                let interior_pipeline = if interior_opaque {
                                    pipeline_interior_opaque
                                } else {
                                    pipeline_interior_simple
                                };
                                unsafe {
                                    if interior_pipeline != last_pipeline {
                                        self.context.device.cmd_bind_pipeline(
                                            command_buffer,
                                            vk::PipelineBindPoint::GRAPHICS,
                                            interior_pipeline,
                                        );
                                        last_pipeline = interior_pipeline;
                                    }
                                    self.context.device.cmd_draw(command_buffer, 4, 1, 0, i);
                                }
                            }
                            unsafe {
                                if pipeline_frame != last_pipeline {
                                    self.context.device.cmd_bind_pipeline(
                                        command_buffer,
                                        vk::PipelineBindPoint::GRAPHICS,
                                        pipeline_frame,
                                    );
                                    last_pipeline = pipeline_frame;
                                }
                                self.context.device.cmd_draw(command_buffer, 10, 1, 0, i);
                            }
                            i += 1;
                        }
                    }
                }
                continue;
            }

            let pipeline = self
                .pipelines
                .pipelines_for_format(target.format)
                .pipeline_for_kind(batch.kind);
            let layout = self.pipelines.kind_pipeline_layouts[batch.kind as usize];
            let set0 = self.kind_set0[batch.kind as usize];

            unsafe {
                if pipeline != last_pipeline {
                    self.context.device.cmd_bind_pipeline(
                        command_buffer,
                        vk::PipelineBindPoint::GRAPHICS,
                        pipeline,
                    );
                    last_pipeline = pipeline;
                }
                if last_set0_kind != Some(batch.kind) {
                    self.context.device.cmd_bind_descriptor_sets(
                        command_buffer,
                        vk::PipelineBindPoint::GRAPHICS,
                        layout,
                        0,
                        &[set0],
                        &[uniform_offset],
                    );
                    last_set0_kind = Some(batch.kind);
                }
            }

            match batch.kind {
                PrimitiveKind::MonoSprite | PrimitiveKind::PolySprite => {
                    let texture_set1 = self
                        .textures
                        .get(batch.texture_id as usize)
                        .and_then(|slot| slot.as_ref())
                        .map_or(self.dummy_2d_set1, |texture| texture.set1);
                    unsafe {
                        self.context.device.cmd_bind_descriptor_sets(
                            command_buffer,
                            vk::PipelineBindPoint::GRAPHICS,
                            layout,
                            1,
                            &[texture_set1],
                            &[],
                        );
                    }
                }
                PrimitiveKind::Path => unsafe {
                    self.context.device.cmd_bind_descriptor_sets(
                        command_buffer,
                        vk::PipelineBindPoint::GRAPHICS,
                        layout,
                        1,
                        &[self.path_coverage_set1],
                        &[],
                    );
                },
                _ => {}
            }

            unsafe {
                self.context.device.cmd_draw(
                    command_buffer,
                    4,
                    batch.count,
                    0,
                    batch.first_instance,
                );
            }
        }
        Ok(())
    }
}

pub(super) fn premultiply_rgba(rgba: [f32; 4]) -> [f32; 4] {
    [
        rgba[0] * rgba[3],
        rgba[1] * rgba[3],
        rgba[2] * rgba[3],
        rgba[3],
    ]
}

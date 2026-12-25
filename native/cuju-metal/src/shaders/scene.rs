// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `PreparedScene::pack_paths` (`MINIMUM_PATH_TEXTURE_WIDTH`, `MAXIMUM_PATH_LAYERS`,
// from `src/Fuju/Graphics/PathCoverageLayout.cs`) and `PreparedScene::prepare` batching (from
// `src/Fuju/Graphics/Scene.cs`) port logic from Fuju (https://github.com/eimsound/Fuju; Fuju's
// NOTICE reads "Fuju / Copyright 2026 Tryanks"). These ported portions are modified by the Cuju
// contributors and remain under the Apache License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other
// code in this file is offered under the MIT License. See `NOTICE` and section 1.5 of
// `THIRD-PARTY-NOTICES.md`.

//! CPU-side scene batching, layer rectangle planning, fast-path quad classification, and
//! 4x MSAA vector path coverage shelf packing for [`crate::MetalRenderer`].

use cuju_platform::{
    ClipRect, GpuPathFill, LayerComposite, MonoSprite, PATH_FILL_RULE_EVEN_ODD, PathFill,
    PolySprite, Quad, SceneData, Shadow, SurfaceSize, Underline,
};

use crate::damage::PxRect;
use crate::shaders::{FrameBufferLayout, PrimitiveKind};

const MINIMUM_PATH_TEXTURE_WIDTH: u32 = 256;
const MAXIMUM_PATH_LAYERS: u32 = 64;
const MAXIMUM_LAYERS: usize = 1024;
/// Minimum interior pixel area to split a rounded/bordered quad into a flat interior + 10-vertex ring.
const QUAD_SPLIT_MINIMUM_INTERIOR_AREA: f32 = 2048.0;

/// Fast-path draw classification for a [`Quad`], bit-identical to `quad_vertex` / `quad_fragment`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuadDrawMode {
    /// Fully transparent axis-aligned quad; can be skipped.
    Skip,
    /// Axis-aligned opaque quad without rounded clip (`simple_quad_vertex` / `simple_quad_fragment`, no blend).
    Opaque,
    /// Axis-aligned translucent quad without rounded clip (`simple_quad_vertex` / `simple_quad_fragment`, blended).
    Simple,
    /// General rounded/bordered/transformed/rounded-clip quad (`quad_vertex` / `quad_fragment`).
    Shaped,
    /// Large rounded/bordered quad split into flat interior (`quad_interior_vertex`) + 10-vertex ring (`quad_frame_vertex`).
    Split {
        interior_opaque: bool,
        skip_interior: bool,
    },
}

/// Classifies `quad` against `clips` for fast-path Metal pipelines while matching `cuju-vulkan`
/// and `quad_vertex`/`quad_fragment` bit-for-bit.
pub fn classify_quad(quad: &Quad, clips: &[ClipRect]) -> QuadDrawMode {
    let clip_index = if (quad.clip as usize) < clips.len() {
        quad.clip as usize
    } else {
        0
    };
    let Some(clip) = clips.get(clip_index) else {
        return QuadDrawMode::Shaped;
    };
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

    let minimum_x = quad.bounds[0] * scale + translate_x;
    let minimum_y = quad.bounds[1] * scale + translate_y;
    let width = quad.bounds[2] * scale;
    let height = quad.bounds[3] * scale;
    let maximum_x = minimum_x + width;
    let maximum_y = minimum_y + height;
    let rounded_clip = clip.corner_radii.iter().any(|&value| value != 0.0);
    let shaped = quad.corner_radii.iter().any(|&value| value != 0.0)
        || quad.border_widths.iter().any(|&value| value != 0.0);
    let aligned = minimum_x.floor() == minimum_x
        && minimum_y.floor() == minimum_y
        && maximum_x.floor() == maximum_x
        && maximum_y.floor() == maximum_y;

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
        let outer_minimum_x = (minimum_x - 1.0).clamp(clip_minimum_x, clip_maximum_x);
        let outer_minimum_y = (minimum_y - 1.0).clamp(clip_minimum_y, clip_maximum_y);
        let outer_maximum_x = (maximum_x + 1.0).clamp(clip_minimum_x, clip_maximum_x);
        let outer_maximum_y = (maximum_y + 1.0).clamp(clip_minimum_y, clip_maximum_y);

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
        let inset_bottom = radius_bottom_left
            .max(radius_bottom_right)
            .max(border_bottom)
            + 1.0;

        let inner_minimum_x = (minimum_x + inset_left)
            .max(clip_minimum_x)
            .ceil()
            .clamp(outer_minimum_x, outer_maximum_x);
        let inner_minimum_y = (minimum_y + inset_top)
            .max(clip_minimum_y)
            .ceil()
            .clamp(outer_minimum_y, outer_maximum_y);
        let inner_maximum_x = (maximum_x - inset_right)
            .min(clip_maximum_x)
            .floor()
            .clamp(inner_minimum_x, outer_maximum_x);
        let inner_maximum_y = (maximum_y - inset_bottom)
            .min(clip_maximum_y)
            .floor()
            .clamp(inner_minimum_y, outer_maximum_y);

        let interior_area =
            (inner_maximum_x - inner_minimum_x) * (inner_maximum_y - inner_minimum_y);
        if interior_area >= QUAD_SPLIT_MINIMUM_INTERIOR_AREA {
            return QuadDrawMode::Split {
                interior_opaque: quad.background[3] == 1.0,
                skip_interior: quad.background[3] <= 0.0,
            };
        }
    }

    QuadDrawMode::Shaped
}

/// One instanced draw batch within a layer's render pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawBatch {
    pub kind: PrimitiveKind,
    pub first_instance: u32,
    pub count: u32,
    pub texture_id: u32,
}

/// Per-layer batch range and offscreen bounding rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayerPlan {
    pub batch_start: usize,
    pub batch_count: usize,
    pub rectangle: PxRect,
    pub has_backdrop_blur: bool,
}

/// One path draw inside the 4x MSAA coverage render pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathCoverageDraw {
    pub scissor: PxRect,
    pub layer: u32,
    pub vertex_start: u32,
    pub vertex_count: u32,
    pub even_odd: bool,
}

/// Reusable CPU-side scene preparation state (zero steady-state allocations once warm).
#[derive(Default)]
pub struct PreparedScene {
    pub clips: Vec<ClipRect>,
    pub quads: Vec<Quad>,
    pub monochrome_sprites: Vec<MonoSprite>,
    pub shadows: Vec<Shadow>,
    pub underlines: Vec<Underline>,
    pub polychrome_sprites: Vec<PolySprite>,
    pub layers: Vec<LayerComposite>,
    pub gpu_path_fills: Vec<GpuPathFill>,

    pub batches: Vec<DrawBatch>,
    pub layer_plans: Vec<LayerPlan>,

    pub path_vertices_xy: Vec<[f32; 2]>,
    pub path_draws: Vec<PathCoverageDraw>,
    pub path_texture_width: u32,
    pub path_texture_height: u32,
    pub path_texture_layers: u32,

    sorted_wire_path_fills: Vec<PathFill>,
}

impl PreparedScene {
    /// Sorts primitives, computes offscreen layer rectangles, builds per-layer draw batches,
    /// packs 56-byte wire [`PathFill`] records into 64-byte [`GpuPathFill`] records + 4x MSAA
    /// coverage draws, and computes the 256-byte-aligned [`FrameBufferLayout`].
    pub fn prepare(
        &mut self,
        scene: &SceneData,
        surface: SurfaceSize,
        max_texture_size: u32,
    ) -> FrameBufferLayout {
        let surface_rectangle = PxRect::from_surface(surface);

        // 1. Copy & normalize clip table.
        self.clips.clear();
        if scene.clips.is_empty() {
            self.clips.push(ClipRect {
                bounds: [-1e7, -1e7, 2e7, 2e7],
                corner_radii: [0.0; 4],
                transform: [1.0, 0.0, 0.0],
                clip_flags: 0,
            });
        } else {
            self.clips.extend_from_slice(&scene.clips);
            for clip in &mut self.clips {
                if clip.transform[0] == 0.0 && clip.transform[1] == 0.0 && clip.transform[2] == 0.0
                {
                    clip.transform[0] = 1.0;
                }
            }
        }

        // 2. Copy & stably sort each primitive array by (layer, order).
        copy_and_sort(&scene.quads, &mut self.quads, |quad| {
            (quad.layer, quad.order)
        });
        copy_and_sort(
            &scene.monochrome_sprites,
            &mut self.monochrome_sprites,
            |sprite| (sprite.layer, sprite.order),
        );
        copy_and_sort(&scene.shadows, &mut self.shadows, |shadow| {
            (shadow.layer, shadow.order)
        });
        copy_and_sort(&scene.underlines, &mut self.underlines, |underline| {
            (underline.layer, underline.order)
        });
        copy_and_sort(
            &scene.polychrome_sprites,
            &mut self.polychrome_sprites,
            |sprite| (sprite.layer, sprite.order),
        );
        copy_and_sort(&scene.layers, &mut self.layers, |composite| {
            (composite.layer, composite.order)
        });
        copy_and_sort(
            &scene.path_fills,
            &mut self.sorted_wire_path_fills,
            |path| (path.layer, path.order),
        );

        // 3. Determine layer count and compute clipped offscreen layer rectangles.
        let mut maximum_layer: u32 = 0;
        if let Some(quad) = self.quads.last() {
            maximum_layer = maximum_layer.max(quad.layer);
        }
        if let Some(sprite) = self.monochrome_sprites.last() {
            maximum_layer = maximum_layer.max(sprite.layer);
        }
        if let Some(shadow) = self.shadows.last() {
            maximum_layer = maximum_layer.max(shadow.layer);
        }
        if let Some(underline) = self.underlines.last() {
            maximum_layer = maximum_layer.max(underline.layer);
        }
        if let Some(sprite) = self.polychrome_sprites.last() {
            maximum_layer = maximum_layer.max(sprite.layer);
        }
        if let Some(path) = self.sorted_wire_path_fills.last() {
            maximum_layer = maximum_layer.max(path.layer);
        }
        for composite in &self.layers {
            maximum_layer = maximum_layer.max(composite.layer).max(composite.source);
        }
        let layer_count = ((maximum_layer as usize).saturating_add(1)).min(MAXIMUM_LAYERS);

        self.layer_plans.clear();
        self.layer_plans.resize(layer_count, LayerPlan::default());
        self.layer_plans[0].rectangle = surface_rectangle;

        for composite in &self.layers {
            let parent_index = composite.layer as usize;
            if parent_index < layer_count && (composite.flags & LayerComposite::BACKDROP_FLAG) != 0
            {
                self.layer_plans[parent_index].has_backdrop_blur = true;
            }
            let source_index = composite.source as usize;
            if source_index > 0 && source_index < layer_count {
                let parent_rectangle = if parent_index < layer_count
                    && !self.layer_plans[parent_index].rectangle.is_empty()
                {
                    self.layer_plans[parent_index].rectangle
                } else {
                    surface_rectangle
                };
                let clip_index = if (composite.clip as usize) < self.clips.len() {
                    composite.clip as usize
                } else {
                    0
                };
                let clip_rectangle = PxRect::cover(self.clips[clip_index].bounds);
                let mut rectangle = PxRect::cover(composite.bounds)
                    .intersect(clip_rectangle)
                    .intersect(parent_rectangle);
                if composite.content_bounds[2] > 0.0 && composite.content_bounds[3] > 0.0 {
                    rectangle = rectangle.intersect(PxRect::cover(composite.content_bounds));
                }
                self.layer_plans[source_index].rectangle = rectangle;
            }
        }

        // 4. Merge per-layer sorted cursors into instanced batches.
        self.batches.clear();
        let mut cursors = [0usize; PrimitiveKind::COUNT];
        for layer_index in 0..layer_count {
            let layer_id = layer_index as u32;
            let batch_start = self.batches.len();

            loop {
                let mut best: Option<(u32, u8, PrimitiveKind)> = None;
                let consider = |best: &mut Option<(u32, u8, PrimitiveKind)>,
                                kind: PrimitiveKind,
                                order: u32| {
                    let candidate = (order, kind.rank(), kind);
                    if best
                        .is_none_or(|current| (candidate.0, candidate.1) < (current.0, current.1))
                    {
                        *best = Some(candidate);
                    }
                };

                if let Some(quad) = self.quads.get(cursors[PrimitiveKind::Quad as usize])
                    && quad.layer == layer_id
                {
                    consider(&mut best, PrimitiveKind::Quad, quad.order);
                }
                if let Some(sprite) = self
                    .monochrome_sprites
                    .get(cursors[PrimitiveKind::MonoSprite as usize])
                    && sprite.layer == layer_id
                {
                    consider(&mut best, PrimitiveKind::MonoSprite, sprite.order);
                }
                if let Some(shadow) = self.shadows.get(cursors[PrimitiveKind::Shadow as usize])
                    && shadow.layer == layer_id
                {
                    consider(&mut best, PrimitiveKind::Shadow, shadow.order);
                }
                if let Some(underline) = self
                    .underlines
                    .get(cursors[PrimitiveKind::Underline as usize])
                    && underline.layer == layer_id
                {
                    consider(&mut best, PrimitiveKind::Underline, underline.order);
                }
                if let Some(sprite) = self
                    .polychrome_sprites
                    .get(cursors[PrimitiveKind::PolySprite as usize])
                    && sprite.layer == layer_id
                {
                    consider(&mut best, PrimitiveKind::PolySprite, sprite.order);
                }
                if let Some(composite) = self.layers.get(cursors[PrimitiveKind::Layer as usize])
                    && composite.layer == layer_id
                {
                    consider(&mut best, PrimitiveKind::Layer, composite.order);
                }
                if let Some(path) = self
                    .sorted_wire_path_fills
                    .get(cursors[PrimitiveKind::Path as usize])
                    && path.layer == layer_id
                {
                    consider(&mut best, PrimitiveKind::Path, path.order);
                }

                let Some((_, _, kind)) = best else {
                    break;
                };

                let index = cursors[kind as usize];
                let texture_id = match kind {
                    PrimitiveKind::MonoSprite => self.monochrome_sprites[index].texture_id,
                    PrimitiveKind::PolySprite => self.polychrome_sprites[index].texture_id,
                    PrimitiveKind::Layer => self.layers[index].source,
                    _ => 0,
                };
                cursors[kind as usize] += 1;

                let mergeable = kind != PrimitiveKind::Layer
                    && self.batches.last().is_some_and(|last| {
                        self.batches.len() > batch_start
                            && last.kind == kind
                            && last.texture_id == texture_id
                            && last.first_instance + last.count == index as u32
                    });

                if mergeable {
                    if let Some(last) = self.batches.last_mut() {
                        last.count += 1;
                    }
                } else {
                    self.batches.push(DrawBatch {
                        kind,
                        first_instance: index as u32,
                        count: 1,
                        texture_id,
                    });
                }
            }

            self.layer_plans[layer_index].batch_start = batch_start;
            self.layer_plans[layer_index].batch_count = self.batches.len() - batch_start;
        }

        // 5. Pack 56-byte wire `PathFill` records into 64-byte `GpuPathFill` + coverage draws.
        self.pack_paths(scene, surface_rectangle, max_texture_size);

        FrameBufferLayout::for_prepared(self)
    }

    fn pack_paths(&mut self, scene: &SceneData, surface_rectangle: PxRect, max_texture_size: u32) {
        self.gpu_path_fills.clear();
        self.path_vertices_xy.clear();
        self.path_draws.clear();
        self.path_texture_width = 0;
        self.path_texture_height = 0;
        self.path_texture_layers = 0;

        if self.sorted_wire_path_fills.is_empty() {
            return;
        }

        let limit = max_texture_size.max(1);
        let surface_width = surface_rectangle.width.max(0) as u32;
        let mut texture_width = MINIMUM_PATH_TEXTURE_WIDTH;
        while texture_width < surface_width && texture_width < limit {
            texture_width = texture_width.saturating_mul(2);
        }
        texture_width = texture_width.min(limit);

        let mut cursor_x = 0u32;
        let mut cursor_y = 0u32;
        let mut row_height = 0u32;
        let mut maximum_height = 0u32;
        let mut current_layer = 0u32;
        let mut used = false;

        let total_input_vertices = scene.path_vertices.len();
        self.gpu_path_fills
            .reserve(self.sorted_wire_path_fills.len());

        for &wire_path in &self.sorted_wire_path_fills {
            let input_vertex_start = wire_path.vertex_start as usize;
            let raw_vertex_count = wire_path.vertex_count as usize;
            let available_vertices = total_input_vertices.saturating_sub(input_vertex_start);
            let clamped_vertices = raw_vertex_count.min(available_vertices);
            let vertex_count = clamped_vertices - (clamped_vertices % 3);
            let even_odd = (wire_path.fill_rule & PATH_FILL_RULE_EVEN_ODD) != 0;

            if vertex_count == 0 || wire_path.bounds[2] <= 0.0 || wire_path.bounds[3] <= 0.0 {
                self.gpu_path_fills.push(culled_gpu_path_fill(wire_path));
                continue;
            }

            let clip = self
                .clips
                .get(wire_path.clip as usize)
                .copied()
                .unwrap_or(self.clips[0]);
            let transform = clip.transform;
            let mapped = [
                wire_path.bounds[0] * transform[0] + transform[1],
                wire_path.bounds[1] * transform[0] + transform[2],
                wire_path.bounds[2] * transform[0],
                wire_path.bounds[3] * transform[0],
            ];
            let target_rectangle = self
                .layer_plans
                .get(wire_path.layer as usize)
                .map(|plan| plan.rectangle)
                .filter(|rectangle| !rectangle.is_empty())
                .unwrap_or(surface_rectangle);
            let clip_rectangle = PxRect::cover(clip.bounds);
            let region = PxRect::cover(mapped)
                .intersect(clip_rectangle)
                .intersect(target_rectangle);
            if region.is_empty() {
                self.gpu_path_fills.push(culled_gpu_path_fill(wire_path));
                continue;
            }

            let region_width = region.width as u32;
            let region_height = region.height as u32;
            if region_width > texture_width || region_height > limit {
                self.gpu_path_fills.push(culled_gpu_path_fill(wire_path));
                continue;
            }

            if cursor_x.saturating_add(region_width) > texture_width {
                cursor_x = 0;
                cursor_y = cursor_y.saturating_add(row_height).saturating_add(1);
                row_height = 0;
            }
            if cursor_y.saturating_add(region_height) > limit {
                if current_layer + 1 >= MAXIMUM_PATH_LAYERS {
                    self.gpu_path_fills.push(culled_gpu_path_fill(wire_path));
                    continue;
                }
                current_layer += 1;
                cursor_x = 0;
                cursor_y = 0;
                row_height = 0;
            }

            let placement = PxRect::new(
                cursor_x as i32,
                cursor_y as i32,
                region_width as i32,
                region_height as i32,
            );
            let coverage_layer = current_layer;
            cursor_x = cursor_x.saturating_add(region_width).saturating_add(1);
            row_height = row_height.max(region_height);
            maximum_height = maximum_height.max(cursor_y.saturating_add(row_height));
            used = true;

            let offset_x = (placement.x - region.x) as f32;
            let offset_y = (placement.y - region.y) as f32;

            let output_vertex_start = self.path_vertices_xy.len() as u32;
            for vertex in
                &scene.path_vertices[input_vertex_start..input_vertex_start + vertex_count]
            {
                let transformed_x =
                    transform[0] * (wire_path.bounds[0] + vertex.x) + transform[1] + offset_x;
                let transformed_y =
                    transform[0] * (wire_path.bounds[1] + vertex.y) + transform[2] + offset_y;
                self.path_vertices_xy.push([transformed_x, transformed_y]);
            }

            self.path_draws.push(PathCoverageDraw {
                scissor: placement,
                layer: coverage_layer,
                vertex_start: output_vertex_start,
                vertex_count: vertex_count as u32,
                even_odd,
            });
            self.gpu_path_fills.push(GpuPathFill {
                order: wire_path.order,
                clip: wire_path.clip,
                piece_count: vertex_count as u32,
                layer: wire_path.layer,
                bounds: wire_path.bounds,
                color: wire_path.color,
                is_color: 0,
                coverage_layer,
                coverage_offset: [offset_x, offset_y],
            });
        }

        if used {
            self.path_texture_width = texture_width;
            self.path_texture_height = maximum_height.max(1);
            self.path_texture_layers = current_layer + 1;
        }
    }
}

const fn culled_gpu_path_fill(wire_path: PathFill) -> GpuPathFill {
    GpuPathFill {
        order: wire_path.order,
        clip: wire_path.clip,
        piece_count: 0,
        layer: wire_path.layer,
        bounds: [0.0; 4],
        color: [
            wire_path.color[0],
            wire_path.color[1],
            wire_path.color[2],
            0.0,
        ],
        is_color: 0,
        coverage_layer: 0,
        coverage_offset: [0.0, 0.0],
    }
}

fn copy_and_sort<T: Copy, K: Ord>(source: &[T], destination: &mut Vec<T>, key: impl Fn(&T) -> K) {
    destination.clear();
    destination.extend_from_slice(source);
    if !destination.is_sorted_by_key(&key) {
        destination.sort_by_key(key);
    }
}

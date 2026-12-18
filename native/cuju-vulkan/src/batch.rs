//! CPU-side scene sorting, draw batching, layer rectangle planning, path coverage packing,
//! and Gaussian blur kernel generation (delegated to CleverLang `cuju.vulkan.clever`).

use cuju_platform::{
    ClipRect, GpuPathFill, LayerComposite, MonoSprite, PathFill, PolySprite, Quad, SceneData,
    Shadow, SurfaceSize, Underline,
};

use crate::clever_ffi::{self, ffi};
use crate::pipelines::{BlurUniforms, MAX_BLUR_TAPS, PrimitiveKind};

pub use cuju_platform::PATH_FILL_RULE_EVEN_ODD;

const MAX_LAYERS: usize = 1024;

/// Integer device-pixel rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PxRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl PxRect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_surface(size: SurfaceSize) -> Self {
        Self {
            x: 0,
            y: 0,
            width: if size.width > i32::MAX as u32 {
                i32::MAX
            } else {
                size.width as i32
            },
            height: if size.height > i32::MAX as u32 {
                i32::MAX
            } else {
                size.height as i32
            },
        }
    }

    pub const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub(crate) const fn to_ffi(self) -> ffi::FfiPxRect {
        ffi::FfiPxRect {
            xBits: self.x as u32,
            yBits: self.y as u32,
            widthBits: self.width as u32,
            heightBits: self.height as u32,
        }
    }

    pub(crate) const fn from_ffi(rectangle: ffi::FfiPxRect) -> Self {
        Self {
            x: rectangle.xBits as i32,
            y: rectangle.yBits as i32,
            width: rectangle.widthBits as i32,
            height: rectangle.heightBits as i32,
        }
    }

    /// Smallest integer pixel rectangle covering floating-point `[x, y, width, height]`.
    pub fn cover(bounds: [f32; 4]) -> Self {
        Self::from_ffi(clever_ffi::px_rect_cover(bounds))
    }

    pub fn intersect(self, other: Self) -> Self {
        Self::from_ffi(clever_ffi::px_rect_intersect(self.to_ffi(), other.to_ffi()))
    }

    pub fn inflate(self, amount: i32) -> Self {
        Self::from_ffi(clever_ffi::px_rect_inflate(self.to_ffi(), amount))
    }
}

/// One instanced draw batch within a layer's render pass.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DrawBatch {
    pub kind: PrimitiveKind,
    pub first_instance: u32,
    pub count: u32,
    pub texture_id: u32,
    /// Conservative screen-space pixel bounding box for partial-damage culling.
    pub bounds: PxRect,
}

/// Per-layer batch range and offscreen bounding rectangle.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LayerPlan {
    pub batch_start: usize,
    pub batch_count: usize,
    pub rectangle: PxRect,
    pub has_backdrop_blur: bool,
}

/// One path draw inside the 4x MSAA coverage render pass.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PathCoverageDraw {
    pub scissor: PxRect,
    pub layer: u32,
    pub vertex_start: u32,
    pub vertex_count: u32,
    pub even_odd: bool,
    pub alpha: f32,
}

impl PartialEq for PathCoverageDraw {
    fn eq(&self, other: &Self) -> bool {
        self.scissor == other.scissor
            && self.layer == other.layer
            && self.vertex_start == other.vertex_start
            && self.vertex_count == other.vertex_count
            && self.even_odd == other.even_odd
            && self.alpha.to_bits() == other.alpha.to_bits()
    }
}

impl Eq for PathCoverageDraw {}

#[derive(Default)]
struct PrepareScratch {
    sort_keys: Vec<ffi::PrimSortKey>,
    sort_indices: Vec<u32>,
    sort_temporary: Vec<u32>,
    clip_bounds: Vec<ffi::ClipBoundsFfi>,
    clip_transforms: Vec<ffi::ClipTransformFfi>,
    layer_inputs: Vec<ffi::LayerCompPlanInput>,
    ffi_plans: Vec<ffi::LayerPlanFfi>,
    batch_items: Vec<ffi::BatchItemKey>,
    ffi_batches: Vec<ffi::DrawBatchFfi>,
    path_inputs: Vec<ffi::PathPackInput>,
    path_results: Vec<ffi::PathPackResult>,
    path_input_vertices: Vec<ffi::PathVertexInFfi>,
    path_output_vertices: Vec<ffi::PathVertexOutFfi>,
    sorted_path_fills: Vec<PathFill>,
}

/// Reusable CPU-side preparation state (allocates zero memory in steady state once warm).
#[derive(Default)]
pub(crate) struct PreparedScene {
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

    scratch: PrepareScratch,
}

impl PreparedScene {
    /// Sorts primitives, builds per-layer draw batches, computes offscreen layer rectangles,
    /// and packs vector path coverage rectangles and vertices.
    pub fn prepare(&mut self, scene: &SceneData, surface: SurfaceSize, max_texture_size: u32) {
        self.copy_clips(scene);
        self.copy_sorted_primitives(scene);

        let layer_count = self.plan_layers_via_clever(surface);
        self.build_batches_via_clever(layer_count, surface);
        self.layout_paths_via_clever(scene, surface, max_texture_size);
    }

    /// Copies the clip table, normalizing missing clips and default-constructed transforms.
    fn copy_clips(&mut self, scene: &SceneData) {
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
                // Default-constructed transform [0, 0, 0] is treated as identity [1, 0, 0].
                if clip.transform[0] == 0.0 && clip.transform[1] == 0.0 && clip.transform[2] == 0.0
                {
                    clip.transform[0] = 1.0;
                }
            }
        }
    }

    /// Copies and stably sorts each primitive array by `(layer, order)` via Clever.
    fn copy_sorted_primitives(&mut self, scene: &SceneData) {
        copy_and_sort_via_clever(
            &scene.quads,
            &mut self.quads,
            &mut self.scratch,
            |primitive| (primitive.layer, primitive.order),
        );
        copy_and_sort_via_clever(
            &scene.monochrome_sprites,
            &mut self.monochrome_sprites,
            &mut self.scratch,
            |primitive| (primitive.layer, primitive.order),
        );
        copy_and_sort_via_clever(
            &scene.shadows,
            &mut self.shadows,
            &mut self.scratch,
            |primitive| (primitive.layer, primitive.order),
        );
        copy_and_sort_via_clever(
            &scene.underlines,
            &mut self.underlines,
            &mut self.scratch,
            |primitive| (primitive.layer, primitive.order),
        );
        copy_and_sort_via_clever(
            &scene.polychrome_sprites,
            &mut self.polychrome_sprites,
            &mut self.scratch,
            |primitive| (primitive.layer, primitive.order),
        );
        copy_and_sort_via_clever(
            &scene.layers,
            &mut self.layers,
            &mut self.scratch,
            |primitive| (primitive.layer, primitive.order),
        );
        let mut sorted_path_fills = std::mem::take(&mut self.scratch.sorted_path_fills);
        copy_and_sort_via_clever(
            &scene.path_fills,
            &mut sorted_path_fills,
            &mut self.scratch,
            |primitive| (primitive.layer, primitive.order),
        );
        self.scratch.sorted_path_fills = sorted_path_fills;
    }

    fn max_non_composite_layer(&self) -> u32 {
        let mut max_layer: u32 = 0;
        if let Some(primitive) = self.quads.last() {
            max_layer = max_layer.max(primitive.layer);
        }
        if let Some(primitive) = self.monochrome_sprites.last() {
            max_layer = max_layer.max(primitive.layer);
        }
        if let Some(primitive) = self.shadows.last() {
            max_layer = max_layer.max(primitive.layer);
        }
        if let Some(primitive) = self.underlines.last() {
            max_layer = max_layer.max(primitive.layer);
        }
        if let Some(primitive) = self.polychrome_sprites.last() {
            max_layer = max_layer.max(primitive.layer);
        }
        if let Some(primitive) = self.scratch.sorted_path_fills.last() {
            max_layer = max_layer.max(primitive.layer);
        }
        max_layer
    }

    fn plan_layers_via_clever(&mut self, surface: SurfaceSize) -> u32 {
        let max_primitive_layer = self.max_non_composite_layer();

        self.scratch.clip_bounds.clear();
        self.scratch
            .clip_bounds
            .extend(self.clips.iter().map(|clip| ffi::ClipBoundsFfi {
                xBits: clip.bounds[0].to_bits(),
                yBits: clip.bounds[1].to_bits(),
                widthBits: clip.bounds[2].to_bits(),
                heightBits: clip.bounds[3].to_bits(),
            }));

        self.scratch.layer_inputs.clear();
        self.scratch
            .layer_inputs
            .extend(self.layers.iter().map(|composite| ffi::LayerCompPlanInput {
                layer: composite.layer,
                source: composite.source,
                clip: composite.clip,
                flags: composite.flags,
                boundsXBits: composite.bounds[0].to_bits(),
                boundsYBits: composite.bounds[1].to_bits(),
                boundsWidthBits: composite.bounds[2].to_bits(),
                boundsHeightBits: composite.bounds[3].to_bits(),
                contentXBits: composite.content_bounds[0].to_bits(),
                contentYBits: composite.content_bounds[1].to_bits(),
                contentWidthBits: composite.content_bounds[2].to_bits(),
                contentHeightBits: composite.content_bounds[3].to_bits(),
            }));

        let mut max_required_layer = max_primitive_layer as usize;
        for composite in &self.layers {
            max_required_layer = max_required_layer
                .max(composite.layer as usize)
                .max(composite.source as usize);
        }
        let allocated_layers = max_required_layer.saturating_add(1).min(MAX_LAYERS);
        self.scratch
            .ffi_plans
            .resize(allocated_layers, zero_ffi_layer_plan());

        let layer_count = clever_ffi::plan_layer_rects(
            surface.width,
            surface.height,
            max_primitive_layer,
            &self.scratch.clip_bounds,
            &self.scratch.layer_inputs,
            &mut self.scratch.ffi_plans[..allocated_layers],
        );
        self.scratch.ffi_plans.truncate(layer_count as usize);
        layer_count
    }

    fn build_batches_via_clever(&mut self, layer_count: u32, surface: SurfaceSize) {
        let kind_counts = [
            self.quads.len() as u32,
            self.monochrome_sprites.len() as u32,
            self.shadows.len() as u32,
            self.underlines.len() as u32,
            self.polychrome_sprites.len() as u32,
            self.layers.len() as u32,
            self.scratch.sorted_path_fills.len() as u32,
        ];
        let total_items = self.quads.len()
            + self.monochrome_sprites.len()
            + self.shadows.len()
            + self.underlines.len()
            + self.polychrome_sprites.len()
            + self.layers.len()
            + self.scratch.sorted_path_fills.len();

        self.scratch.batch_items.clear();
        self.scratch.batch_items.reserve(total_items);
        self.scratch
            .batch_items
            .extend(self.quads.iter().map(|primitive| ffi::BatchItemKey {
                layer: primitive.layer,
                order: primitive.order,
                textureId: 0,
            }));
        self.scratch
            .batch_items
            .extend(self.monochrome_sprites.iter().map(|primitive| ffi::BatchItemKey {
                layer: primitive.layer,
                order: primitive.order,
                textureId: primitive.texture_id,
            }));
        self.scratch
            .batch_items
            .extend(self.shadows.iter().map(|primitive| ffi::BatchItemKey {
                layer: primitive.layer,
                order: primitive.order,
                textureId: 0,
            }));
        self.scratch
            .batch_items
            .extend(self.underlines.iter().map(|primitive| ffi::BatchItemKey {
                layer: primitive.layer,
                order: primitive.order,
                textureId: 0,
            }));
        self.scratch
            .batch_items
            .extend(self.polychrome_sprites.iter().map(|primitive| ffi::BatchItemKey {
                layer: primitive.layer,
                order: primitive.order,
                textureId: primitive.texture_id,
            }));
        self.scratch
            .batch_items
            .extend(self.layers.iter().map(|primitive| ffi::BatchItemKey {
                layer: primitive.layer,
                order: primitive.order,
                textureId: 0,
            }));
        self.scratch.batch_items.extend(
            self.scratch
                .sorted_path_fills
                .iter()
                .map(|primitive| ffi::BatchItemKey {
                    layer: primitive.layer,
                    order: primitive.order,
                    textureId: 0,
                }),
        );

        self.scratch.ffi_batches.resize(
            total_items,
            ffi::DrawBatchFfi {
                kind: 0,
                firstInstance: 0,
                count: 0,
                textureId: 0,
            },
        );

        let batch_count = clever_ffi::build_draw_batches(
            layer_count,
            &kind_counts,
            &self.scratch.batch_items,
            &mut self.scratch.ffi_batches,
            &mut self.scratch.ffi_plans,
        ) as usize;

        let surface_rectangle = PxRect::from_surface(surface);
        self.batches.clear();
        self.batches.reserve(batch_count);
        for batch in &self.scratch.ffi_batches[..batch_count] {
            let kind = primitive_kind_from_code(batch.kind);
            let bounds = self.compute_batch_bounds(
                kind,
                batch.firstInstance,
                batch.count,
                surface_rectangle,
            );
            self.batches.push(DrawBatch {
                kind,
                first_instance: batch.firstInstance,
                count: batch.count,
                texture_id: batch.textureId,
                bounds,
            });
        }

        self.layer_plans.clear();
        self.layer_plans
            .extend(self.scratch.ffi_plans.iter().map(|plan| LayerPlan {
                batch_start: plan.batchStart as usize,
                batch_count: plan.batchCount as usize,
                rectangle: PxRect::new(
                    plan.rectangleXBits as i32,
                    plan.rectangleYBits as i32,
                    plan.rectangleWidthBits as i32,
                    plan.rectangleHeightBits as i32,
                ),
                has_backdrop_blur: plan.hasBackdropBlur != 0,
            }));
    }

    fn compute_batch_bounds(
        &self,
        kind: PrimitiveKind,
        first_instance: u32,
        count: u32,
        surface_rectangle: PxRect,
    ) -> PxRect {
        if count == 0 || kind == PrimitiveKind::Layer {
            return surface_rectangle;
        }
        let start = first_instance as usize;
        let end = start.saturating_add(count as usize);
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;

        let mut include = |clip_index: u32, bounds: [f32; 4], extra_local: f32| -> bool {
            let clip = self
                .clips
                .get(clip_index as usize)
                .unwrap_or(&self.clips[0]);
            let scale = clip.transform[0];
            let translate_x = clip.transform[1];
            let translate_y = clip.transform[2];
            if !scale.is_finite()
                || scale <= 0.0
                || !translate_x.is_finite()
                || !translate_y.is_finite()
                || !bounds[0].is_finite()
                || !bounds[1].is_finite()
                || !bounds[2].is_finite()
                || !bounds[3].is_finite()
                || !extra_local.is_finite()
            {
                return false;
            }
            let padding = extra_local.max(0.0) * scale + 2.0;
            let left = bounds[0] * scale + translate_x - padding;
            let top = bounds[1] * scale + translate_y - padding;
            let right = (bounds[0] + bounds[2].max(0.0)) * scale + translate_x + padding;
            let bottom = (bounds[1] + bounds[3].max(0.0)) * scale + translate_y + padding;
            if left < min_x {
                min_x = left;
            }
            if top < min_y {
                min_y = top;
            }
            if right > max_x {
                max_x = right;
            }
            if bottom > max_y {
                max_y = bottom;
            }
            true
        };

        let valid = match kind {
            PrimitiveKind::Quad => self.quads.get(start..end).is_some_and(|slice| {
                slice
                    .iter()
                    .all(|primitive| include(primitive.clip, primitive.bounds, 0.0))
            }),
            PrimitiveKind::MonoSprite => {
                self.monochrome_sprites.get(start..end).is_some_and(|slice| {
                    slice
                        .iter()
                        .all(|primitive| include(primitive.clip, primitive.bounds, 0.0))
                })
            }
            PrimitiveKind::Shadow => self.shadows.get(start..end).is_some_and(|slice| {
                slice.iter().all(|primitive| {
                    let spread = primitive.sigma.abs() * 3.5 + 4.0;
                    include(primitive.clip, primitive.bounds, spread)
                        && include(primitive.clip, primitive.shape_bounds, spread)
                })
            }),
            PrimitiveKind::Underline => self.underlines.get(start..end).is_some_and(|slice| {
                slice.iter().all(|primitive| {
                    include(
                        primitive.clip,
                        primitive.bounds,
                        primitive.thickness.abs() + primitive.amplitude.abs() + 2.0,
                    )
                })
            }),
            PrimitiveKind::PolySprite => {
                self.polychrome_sprites.get(start..end).is_some_and(|slice| {
                    slice
                        .iter()
                        .all(|primitive| include(primitive.clip, primitive.bounds, 0.0))
                })
            }
            PrimitiveKind::Path => self
                .scratch
                .sorted_path_fills
                .get(start..end)
                .is_some_and(|slice| {
                    slice
                        .iter()
                        .all(|primitive| include(primitive.clip, primitive.bounds, 2.0))
                }),
            PrimitiveKind::Layer => false,
        };

        if !valid
            || !(min_x.is_finite()
                && min_y.is_finite()
                && max_x.is_finite()
                && max_y.is_finite())
        {
            return surface_rectangle;
        }
        let left = (min_x.floor() as i32).clamp(0, surface_rectangle.width);
        let top = (min_y.floor() as i32).clamp(0, surface_rectangle.height);
        let right = (max_x.ceil() as i32).clamp(0, surface_rectangle.width);
        let bottom = (max_y.ceil() as i32).clamp(0, surface_rectangle.height);
        PxRect::new(left, top, (right - left).max(0), (bottom - top).max(0))
    }

    fn layout_paths_via_clever(
        &mut self,
        scene: &SceneData,
        surface: SurfaceSize,
        max_texture_size: u32,
    ) {
        self.gpu_path_fills.clear();
        self.path_vertices_xy.clear();
        self.path_draws.clear();
        self.path_texture_width = 0;
        self.path_texture_height = 0;
        self.path_texture_layers = 0;

        if self.scratch.sorted_path_fills.is_empty() {
            return;
        }

        self.scratch.clip_transforms.clear();
        self.scratch
            .clip_transforms
            .extend(self.clips.iter().map(|clip| ffi::ClipTransformFfi {
                boundsXBits: clip.bounds[0].to_bits(),
                boundsYBits: clip.bounds[1].to_bits(),
                boundsWidthBits: clip.bounds[2].to_bits(),
                boundsHeightBits: clip.bounds[3].to_bits(),
                transform0Bits: clip.transform[0].to_bits(),
                transform1Bits: clip.transform[1].to_bits(),
                transform2Bits: clip.transform[2].to_bits(),
                padding: 0,
            }));

        self.scratch.path_inputs.clear();
        self.scratch.path_inputs.extend(
            self.scratch
                .sorted_path_fills
                .iter()
                .map(|path| ffi::PathPackInput {
                    clip: path.clip,
                    layer: path.layer,
                    inputVertexStart: path.vertex_start,
                    rawVertexCount: path.vertex_count,
                    fillRule: path.fill_rule,
                    boundsXBits: path.bounds[0].to_bits(),
                    boundsYBits: path.bounds[1].to_bits(),
                    boundsWidthBits: path.bounds[2].to_bits(),
                    boundsHeightBits: path.bounds[3].to_bits(),
                    padding: 0,
                }),
        );

        self.scratch
            .path_results
            .resize(self.scratch.sorted_path_fills.len(), zero_ffi_path_result());

        let summary = clever_ffi::pack_path_coverage(
            surface.width,
            surface.height,
            max_texture_size,
            scene.path_vertices.len() as u32,
            &self.scratch.clip_transforms,
            &self.scratch.ffi_plans,
            &self.scratch.path_inputs,
            &mut self.scratch.path_results,
        );

        self.gpu_path_fills
            .reserve(self.scratch.sorted_path_fills.len());
        for (wire_path, result) in self
            .scratch
            .sorted_path_fills
            .iter()
            .zip(self.scratch.path_results.iter())
        {
            if result.visible == 0 {
                self.gpu_path_fills.push(GpuPathFill {
                    order: wire_path.order,
                    clip: wire_path.clip,
                    piece_count: 0,
                    layer: wire_path.layer,
                    bounds: [0.0; 4],
                    color: [wire_path.color[0], wire_path.color[1], wire_path.color[2], 0.0],
                    is_color: 0,
                    coverage_layer: 0,
                    coverage_offset: [0.0, 0.0],
                });
            } else {
                self.gpu_path_fills.push(GpuPathFill {
                    order: wire_path.order,
                    clip: wire_path.clip,
                    piece_count: result.vertexCount,
                    layer: wire_path.layer,
                    bounds: wire_path.bounds,
                    color: wire_path.color,
                    is_color: 0,
                    coverage_layer: result.coverageLayer,
                    coverage_offset: [
                        f32::from_bits(result.dxBits),
                        f32::from_bits(result.dyBits),
                    ],
                });
                self.path_draws.push(PathCoverageDraw {
                    scissor: PxRect::new(
                        result.scissorXBits as i32,
                        result.scissorYBits as i32,
                        result.scissorWidthBits as i32,
                        result.scissorHeightBits as i32,
                    ),
                    layer: result.coverageLayer,
                    vertex_start: result.outputVertexStart,
                    vertex_count: result.vertexCount,
                    even_odd: result.evenOdd != 0,
                    alpha: 1.0,
                });
            }
        }

        let total_output = summary.totalOutputVertices as usize;
        if total_output > 0 {
            self.scratch.path_input_vertices.clear();
            self.scratch
                .path_input_vertices
                .extend(scene.path_vertices.iter().map(|vertex| ffi::PathVertexInFfi {
                    xBits: vertex.x.to_bits(),
                    yBits: vertex.y.to_bits(),
                    uBits: vertex.u.to_bits(),
                    vBits: vertex.v.to_bits(),
                }));
            self.scratch
                .path_output_vertices
                .resize(total_output, ffi::PathVertexOutFfi { xBits: 0, yBits: 0 });

            let written = clever_ffi::transform_path_vertices(
                &self.scratch.path_inputs,
                &self.scratch.path_results,
                &self.scratch.clip_transforms,
                &self.scratch.path_input_vertices,
                &mut self.scratch.path_output_vertices,
            ) as usize;
            self.path_vertices_xy.extend(
                self.scratch.path_output_vertices[..written]
                    .iter()
                    .map(|vertex| [f32::from_bits(vertex.xBits), f32::from_bits(vertex.yBits)]),
            );
        }

        self.path_texture_width = summary.textureWidth;
        self.path_texture_height = summary.textureHeight;
        self.path_texture_layers = summary.textureLayers;
    }
}

fn copy_and_sort_via_clever<T: Copy>(
    source: &[T],
    destination: &mut Vec<T>,
    scratch: &mut PrepareScratch,
    key: impl Fn(&T) -> (u32, u32),
) {
    destination.clear();
    if source.is_empty() {
        return;
    }
    scratch.sort_keys.clear();
    scratch.sort_keys.extend(source.iter().map(|item| {
        let (layer, order) = key(item);
        ffi::PrimSortKey { layer, order }
    }));
    scratch.sort_indices.resize(source.len(), 0);
    scratch.sort_temporary.resize(source.len(), 0);

    let reordered = clever_ffi::sort_prim_indices(
        &scratch.sort_keys,
        &mut scratch.sort_indices,
        &mut scratch.sort_temporary,
    );
    if !reordered {
        destination.extend_from_slice(source);
    } else {
        destination.reserve(source.len());
        for &index in &scratch.sort_indices {
            destination.push(source[index as usize]);
        }
    }
}

fn primitive_kind_from_code(code: u32) -> PrimitiveKind {
    match code {
        0 => PrimitiveKind::Quad,
        1 => PrimitiveKind::MonoSprite,
        2 => PrimitiveKind::Shadow,
        3 => PrimitiveKind::Underline,
        4 => PrimitiveKind::PolySprite,
        5 => PrimitiveKind::Layer,
        _ => PrimitiveKind::Path,
    }
}

const fn zero_ffi_layer_plan() -> ffi::LayerPlanFfi {
    ffi::LayerPlanFfi {
        rectangleXBits: 0,
        rectangleYBits: 0,
        rectangleWidthBits: 0,
        rectangleHeightBits: 0,
        batchStart: 0,
        batchCount: 0,
        hasBackdropBlur: 0,
        padding: 0,
    }
}

const fn zero_ffi_path_result() -> ffi::PathPackResult {
    ffi::PathPackResult {
        visible: 0,
        coverageLayer: 0,
        dxBits: 0,
        dyBits: 0,
        scissorXBits: 0,
        scissorYBits: 0,
        scissorWidthBits: 0,
        scissorHeightBits: 0,
        inputVertexStart: 0,
        outputVertexStart: 0,
        vertexCount: 0,
        evenOdd: 0,
    }
}

/// Fills linear-sampling Gaussian blur taps for `sigma` (cut at 3 sigma, normalized).
/// Delegates computation to CleverLang `vk_compute_blur_taps`.
pub(crate) fn compute_blur_taps(sigma: f32, uniforms: &mut BlurUniforms) -> u32 {
    let mut ffi_taps = [ffi::BlurTapFfi {
        offsetBits: 0,
        weightBits: 0,
        padding0: 0,
        padding1: 0,
    }; MAX_BLUR_TAPS];
    let count = clever_ffi::compute_blur_taps(sigma, &mut ffi_taps);
    for (destination, source) in uniforms
        .taps
        .iter_mut()
        .zip(ffi_taps.iter())
        .take(count as usize)
    {
        *destination = [
            f32::from_bits(source.offsetBits),
            f32::from_bits(source.weightBits),
            0.0,
            0.0,
        ];
    }
    count
}

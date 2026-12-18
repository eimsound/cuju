//! Host-owned scene scratch buffers delegating clip normalization, primitive sorting,
//! layer rect planning, draw batching, and path atlas layout to CleverLang.

use cuju_platform::{
    ClipRect, GpuPathFill, LayerComposite, MonoSprite, PathFill, PolySprite, Quad, SceneData,
    Shadow, SurfaceSize, Underline,
};

use crate::clever_ffi;
use crate::software_renderer::geometry::PxRect;

pub(super) const KIND_QUAD: u32 = 0;
pub(super) const KIND_MONO_SPRITE: u32 = 1;
pub(super) const KIND_SHADOW: u32 = 2;
pub(super) const KIND_UNDERLINE: u32 = 3;
pub(super) const KIND_POLY_SPRITE: u32 = 4;
pub(super) const KIND_LAYER: u32 = 5;
pub(super) const KIND_PATH: u32 = 6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DrawBatch {
    pub(crate) kind: u32,
    pub(crate) first_instance: u32,
    pub(crate) count: u32,
    pub(crate) texture_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LayerPlan {
    pub(crate) batch_start: u32,
    pub(crate) batch_count: u32,
    pub(crate) bounds: PxRect,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PathCoverageDraw {
    pub(crate) scissor: PxRect,
    pub(crate) layer: u32,
    pub(crate) vertex_start: u32,
    pub(crate) vertex_count: u32,
    pub(crate) even_odd: u32,
}

#[derive(Default)]
pub(super) struct PreparedScene {
    pub(super) clips: Vec<ClipRect>,
    pub(super) quads: Vec<Quad>,
    pub(super) monochrome_sprites: Vec<MonoSprite>,
    pub(super) shadows: Vec<Shadow>,
    pub(super) underlines: Vec<Underline>,
    pub(super) polychrome_sprites: Vec<PolySprite>,
    pub(super) layers: Vec<LayerComposite>,
    pub(super) path_fills: Vec<PathFill>,
    pub(super) gpu_path_fills: Vec<GpuPathFill>,

    pub(super) batches: Vec<DrawBatch>,
    pub(super) layer_plans: Vec<LayerPlan>,

    pub(super) path_vertices: Vec<[f32; 2]>,
    pub(super) path_draws: Vec<PathCoverageDraw>,
    pub(super) path_texture_width: u32,
    pub(super) path_texture_height: u32,
    pub(super) path_texture_layers: u32,

    sort_scratch: Vec<u32>,
}

impl PreparedScene {
    pub(super) fn prepare(
        &mut self,
        scene: &SceneData,
        surface: SurfaceSize,
        max_texture_size: u32,
    ) {
        // 1. Copy and normalize clips in Clever.
        self.clips.clear();
        let clips_empty = scene.clips.is_empty();
        if clips_empty {
            self.clips.push(ClipRect::default());
        } else {
            self.clips.extend_from_slice(&scene.clips);
        }
        clever_ffi::sw_normalize_clips(&mut self.clips, clips_empty);

        // 2. Copy and stable-sort all 7 primitive arrays by `(layer, order)` in Clever.
        sort_prim(&scene.quads, &mut self.quads, &mut self.sort_scratch, 2, 0);
        sort_prim(
            &scene.monochrome_sprites,
            &mut self.monochrome_sprites,
            &mut self.sort_scratch,
            3,
            0,
        );
        sort_prim(
            &scene.shadows,
            &mut self.shadows,
            &mut self.sort_scratch,
            2,
            0,
        );
        sort_prim(
            &scene.underlines,
            &mut self.underlines,
            &mut self.sort_scratch,
            3,
            0,
        );
        sort_prim(
            &scene.polychrome_sprites,
            &mut self.polychrome_sprites,
            &mut self.sort_scratch,
            3,
            0,
        );
        sort_prim(
            &scene.layers,
            &mut self.layers,
            &mut self.sort_scratch,
            2,
            0,
        );
        sort_prim(
            &scene.path_fills,
            &mut self.path_fills,
            &mut self.sort_scratch,
            3,
            0,
        );

        // 3. Plan offscreen layer rects in Clever.
        let layer_count = self.referenced_layer_count();
        self.layer_plans.resize(layer_count, LayerPlan::default());
        clever_ffi::sw_plan_layer_rects(
            &self.layers,
            &self.clips,
            surface.width,
            surface.height,
            &mut self.layer_plans,
        );

        // 4. Build per-layer draw batches ordered by `(order, kind_rank)` in Clever.
        let total_primitives = self.quads.len()
            + self.monochrome_sprites.len()
            + self.shadows.len()
            + self.underlines.len()
            + self.polychrome_sprites.len()
            + self.layers.len()
            + self.path_fills.len();
        self.batches.resize(total_primitives, DrawBatch::default());
        let batch_count = clever_ffi::sw_build_batches(
            &self.quads,
            &self.monochrome_sprites,
            &self.shadows,
            &self.underlines,
            &self.polychrome_sprites,
            &self.layers,
            &self.path_fills,
            &mut self.layer_plans,
            &mut self.batches,
        ) as usize;
        self.batches.truncate(batch_count);

        // 5. Shelf-allocate 4x MSAA path coverage atlas & transform vertices in Clever.
        self.gpu_path_fills.clear();
        self.path_vertices.clear();
        self.path_draws.clear();
        self.path_texture_width = 0;
        self.path_texture_height = 0;
        self.path_texture_layers = 0;

        if !self.path_fills.is_empty() {
            let max_output_vertices: usize = self
                .path_fills
                .iter()
                .map(|path_fill| {
                    let available = scene
                        .path_vertices
                        .len()
                        .saturating_sub(path_fill.vertex_start as usize);
                    (path_fill.vertex_count as usize).min(available)
                })
                .sum();
            self.gpu_path_fills
                .resize(self.path_fills.len(), GpuPathFill::default());
            self.path_vertices.resize(max_output_vertices, [0.0, 0.0]);
            self.path_draws
                .resize(self.path_fills.len(), PathCoverageDraw::default());

            let result = clever_ffi::sw_layout_paths(
                &self.path_fills,
                &mut self.gpu_path_fills,
                &scene.path_vertices,
                &self.clips,
                &self.layer_plans,
                surface.width,
                surface.height,
                max_texture_size,
                &mut self.path_vertices,
                &mut self.path_draws,
            );
            self.path_texture_width = result.textureWidth;
            self.path_texture_height = result.textureHeight;
            self.path_texture_layers = result.textureLayers;
            self.path_vertices
                .truncate(result.outputVertexCount as usize);
            self.path_draws.truncate(result.outputDrawCount as usize);
        }
    }

    fn referenced_layer_count(&self) -> usize {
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
        for composite in &self.layers {
            max_layer = max_layer.max(composite.layer).max(composite.source);
        }
        if let Some(primitive) = self.path_fills.last() {
            max_layer = max_layer.max(primitive.layer);
        }
        (max_layer as usize + 1).min(1024)
    }
}

fn sort_prim<T: Copy + Default>(
    source: &[T],
    destination: &mut Vec<T>,
    scratch: &mut Vec<u32>,
    layer_offset: u32,
    order_offset: u32,
) {
    destination.resize(source.len(), T::default());
    if source.is_empty() {
        return;
    }
    let words = source.len() * (core::mem::size_of::<T>() / 4);
    if scratch.len() < words {
        scratch.resize(words, 0);
    }
    clever_ffi::sw_stable_sort_records(
        source,
        destination,
        &mut scratch[..words],
        layer_offset,
        order_offset,
    );
}

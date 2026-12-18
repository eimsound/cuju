// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: this file embeds MSL generated from the Fuju-derived WGSL shaders
// (`shaders/wgsl/cuju.wgsl` and `storage.wgsl`) and ports `compute_blur_taps`,
// `TARGET_GRANULARITY`, `TARGET_IDLE_FRAMES`, and `align_target_dim` (from
// `MetalRenderer.BlurTaps`, `TargetGranularity`, `TargetIdleFrames`, and `AcquireTarget` in
// `src/Fuju.Apple/Metal/MetalRenderer.cs`),
// `PreparedScene::layout_paths` (`MIN_PATH_TEXTURE_WIDTH`, `MAX_PATH_LAYERS`, from
// `src/Fuju/Graphics/PathCoverageLayout.cs`), and `PrimitiveKind::rank` / batching (from
// `src/Fuju/Graphics/Scene.cs`) of Fuju (https://github.com/eimsound/Fuju; Fuju's NOTICE reads
// "Fuju / Copyright 2026 Tryanks"). These derived and ported portions are modified by the Cuju
// contributors and remain under the Apache License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other
// code in this file is offered under the MIT License. See `NOTICE` and sections 1.1 and 1.5 of
// `THIRD-PARTY-NOTICES.md`.

//! Build-time generated Metal 2.3+ MSL shader source, deterministic binding map, uniform & ring
//! buffer layouts, Gaussian blur taps, CPU scene batching / layer planning, and premultiplication.

use core::mem::size_of;

use bytemuck::{Pod, Zeroable};
use cuju_platform::{
    ClipRect, GpuPathFill, LayerComposite, MonoSprite, PathFill, PolySprite, Quad, SceneData,
    Shadow, SurfaceSize, Underline,
};

pub use cuju_platform::{PATH_FILL_RULE_EVEN_ODD, PATH_FILL_RULE_NONZERO};

use crate::damage::PxRect;

/// Metal 2.3+ MSL shader source compiled at build time from `shaders/wgsl/{cuju,storage}.wgsl`.
pub const GENERATED_MSL: &str = include_str!(concat!(env!("OUT_DIR"), "/cuju.metal"));

/// Precompiled iOS `.metallib` bytecode when built on a macOS host with `xcrun metal`/`metallib`.
#[cfg(cuju_has_metallib)]
pub const GENERATED_METALLIB: Option<&[u8]> =
    Some(include_bytes!(concat!(env!("OUT_DIR"), "/cuju.metallib")));

/// Precompiled `.metallib` is absent on non-macOS hosts; runtime compiles [`GENERATED_MSL`].
#[cfg(not(cuju_has_metallib))]
pub const GENERATED_METALLIB: Option<&[u8]> = None;

// ---- Deterministic Metal resource binding indices (must match `build.rs` and `metal.rs`) ----

pub const BUFFER_INDEX_UNIFORMS: usize = 0;
pub const BUFFER_INDEX_QUADS: usize = 1;
pub const BUFFER_INDEX_MONO_SPRITES: usize = 2;
pub const BUFFER_INDEX_CLIPS: usize = 3;
pub const BUFFER_INDEX_SHADOWS: usize = 4;
pub const BUFFER_INDEX_UNDERLINES: usize = 5;
pub const BUFFER_INDEX_POLY_SPRITES: usize = 6;
pub const BUFFER_INDEX_COMPOSITES: usize = 7;
pub const BUFFER_INDEX_COMPOSITE_UNIFORMS: usize = 8;
pub const BUFFER_INDEX_BLUR_UNIFORMS: usize = 9;
pub const BUFFER_INDEX_PATHS: usize = 10;
pub const BUFFER_INDEX_PATH_VERTICES: usize = 11;
pub const BUFFER_INDEX_SIZES: usize = 30;

pub const TEXTURE_INDEX_BOUND: usize = 0;
pub const TEXTURE_INDEX_PATH_COVERAGE: usize = 1;
pub const TEXTURE_INDEX_PATH_PICTURES: usize = 2;
pub const TEXTURE_INDEX_BACKDROP: usize = 3;

pub const SAMPLER_INDEX_LINEAR: usize = 0;

/// Complete 26-entry-point inventory exported by `cuju.wgsl` / [`GENERATED_MSL`].
pub const ENTRY_POINTS: [&str; 26] = [
    "quad_vertex",
    "quad_fragment",
    "simple_quad_vertex",
    "quad_interior_vertex",
    "quad_frame_vertex",
    "simple_quad_fragment",
    "mono_sprite_vertex",
    "mono_sprite_fragment",
    "path_coverage_vertex",
    "path_stencil_fragment",
    "path_cover_vertex",
    "path_cover_fragment",
    "path_vertex",
    "path_fragment",
    "shadow_vertex",
    "shadow_fragment",
    "underline_vertex",
    "underline_fragment",
    "poly_sprite_vertex",
    "poly_sprite_fragment",
    "composite_vertex",
    "composite_fragment",
    "fullscreen_vertex",
    "blur_fragment",
    "fill_fragment",
    "downsample_fragment",
];

// ---- Ring buffer, alignment, and target pool constants ----

/// Number of in-flight frames paced by `dispatch_semaphore_t` in the 3-frame ring buffer.
pub const FRAMES_IN_FLIGHT: usize = 3;

/// Constant/storage buffer offset alignment required by Metal (256 bytes).
pub const BUFFER_ALIGNMENT: usize = 256;

/// Staging upload alignment for `copyFromBuffer:toTexture:` (16 bytes).
pub const STAGING_ALIGNMENT: usize = 16;

/// Minimum initial Metal ring buffer capacity (64 KiB).
pub const MIN_BUFFER_CAPACITY: usize = 64 * 1024;

/// Offscreen layer & blur pool texture dimensions round up to multiples of 64 pixels.
pub const TARGET_GRANULARITY: u32 = 64;

/// Idle frame threshold before unused pooled offscreen targets are reclaimed.
pub const TARGET_IDLE_FRAMES: u64 = 120;

/// Maximum bilinear taps supported by `BlurUniforms` (matches `max_blur_taps` in `cuju.wgsl`).
pub const MAX_BLUR_TAPS: usize = 32;

const MIN_PATH_TEXTURE_WIDTH: u32 = 256;
const MAX_PATH_LAYERS: u32 = 64;

/// Rounds `value` up to the next multiple of `align` (power of two).
#[inline]
pub const fn align_up(value: usize, align: usize) -> usize {
    let mask = align - 1;
    (value + mask) & !mask
}

/// Rounds `value` up to Metal's 256-byte buffer offset alignment.
#[inline]
pub const fn align_up_256(value: usize) -> usize {
    align_up(value, BUFFER_ALIGNMENT)
}

/// Rounds a target texture dimension up to [`TARGET_GRANULARITY`] (64 pixels), clamped to `max_dim`.
#[inline]
pub fn align_target_dim(dim: u32, max_dim: u32) -> u32 {
    let clamped_max = max_dim.max(1);
    let wanted = dim.max(1);
    let rounded = wanted
        .saturating_add(TARGET_GRANULARITY - 1)
        / TARGET_GRANULARITY
        * TARGET_GRANULARITY;
    rounded.min(clamped_max).max(1)
}

/// Per-pass uniform block matching `struct Uniforms` in `cuju.wgsl` (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Uniforms {
    pub viewport: [f32; 2],
    pub clip_count: u32,
    pub reserved: u32,
    pub origin: [f32; 2],
    pub reserved1: [f32; 2],
}

/// Per-composite uniform block matching `struct CompositeUniforms` in `cuju.wgsl` (48 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct CompositeUniforms {
    pub content_rect: [f32; 4],
    pub backdrop_rect: [f32; 4],
    pub backdrop_size: [f32; 2],
    pub reserved: [f32; 2],
}

/// Blur / downsample / solid fill uniform block matching `struct BlurUniforms` in `cuju.wgsl` (560 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct BlurUniforms {
    pub source_offset: [f32; 2],
    pub source_scale: [f32; 2],
    pub inverse_source_size: [f32; 2],
    pub direction: [f32; 2],
    pub tap_count: u32,
    pub reserved0: u32,
    pub reserved1: u32,
    pub reserved2: u32,
    pub taps: [[f32; 4]; MAX_BLUR_TAPS],
}

impl Default for BlurUniforms {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// Runtime storage buffer byte sizes passed to Naga's `_buffer_sizes [[buffer(30)]]`.
///
/// Field order matches the 8 storage globals in `storage.wgsl` (`quads`, `sprites`, `clips`,
/// `shadows`, `underlines`, `poly_sprites`, `composites`, `paths`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct MslBufferSizes {
    pub quads_bytes: u32,
    pub mono_sprites_bytes: u32,
    pub clips_bytes: u32,
    pub shadows_bytes: u32,
    pub underlines_bytes: u32,
    pub poly_sprites_bytes: u32,
    pub composites_bytes: u32,
    pub paths_bytes: u32,
}

// Compile-time layout assertions for all 11 GPU structs matching `cuju.wgsl`.
const _: () = {
    use core::mem::offset_of;

    assert!(size_of::<ClipRect>() == 48);
    assert!(size_of::<Quad>() == 96);
    assert!(size_of::<Shadow>() == 112);
    assert!(size_of::<Underline>() == 64);
    assert!(size_of::<MonoSprite>() == 64);
    assert!(size_of::<PolySprite>() == 96);
    assert!(size_of::<LayerComposite>() == 80);
    assert!(size_of::<PathFill>() == 56);
    assert!(size_of::<GpuPathFill>() == 64);

    assert!(size_of::<Uniforms>() == 32);
    assert!(offset_of!(Uniforms, viewport) == 0);
    assert!(offset_of!(Uniforms, clip_count) == 8);
    assert!(offset_of!(Uniforms, origin) == 16);

    assert!(size_of::<CompositeUniforms>() == 48);
    assert!(offset_of!(CompositeUniforms, content_rect) == 0);
    assert!(offset_of!(CompositeUniforms, backdrop_rect) == 16);
    assert!(offset_of!(CompositeUniforms, backdrop_size) == 32);

    assert!(size_of::<BlurUniforms>() == 560);
    assert!(offset_of!(BlurUniforms, source_offset) == 0);
    assert!(offset_of!(BlurUniforms, source_scale) == 8);
    assert!(offset_of!(BlurUniforms, inverse_source_size) == 16);
    assert!(offset_of!(BlurUniforms, direction) == 24);
    assert!(offset_of!(BlurUniforms, tap_count) == 32);
    assert!(offset_of!(BlurUniforms, taps) == 48);

    assert!(size_of::<MslBufferSizes>() == 32);
};

/// 256-byte-aligned byte offsets of all primitive & clip arrays inside one frame's Metal buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameBufferLayout {
    pub clips_offset: usize,
    pub quads_offset: usize,
    pub mono_sprites_offset: usize,
    pub shadows_offset: usize,
    pub underlines_offset: usize,
    pub poly_sprites_offset: usize,
    pub composites_offset: usize,
    pub paths_offset: usize,
    pub total_bytes: usize,
    pub sizes: MslBufferSizes,
}

impl FrameBufferLayout {
    /// Computes 256B-aligned offsets inside a single shared Metal buffer for `prepared`.
    /// Empty arrays still reserve one zeroed sentinel element so every Metal binding is valid.
    pub fn compute(prepared: &PreparedScene) -> Self {
        let mut cursor = 0usize;
        let mut alloc = |count: usize, elem_size: usize| -> (usize, u32) {
            let offset = cursor;
            let bytes = count.max(1) * elem_size;
            cursor = align_up_256(cursor + bytes);
            (offset, u32::try_from(bytes).unwrap_or(u32::MAX))
        };

        let (clips_offset, clips_bytes) = alloc(prepared.clips.len(), size_of::<ClipRect>());
        let (quads_offset, quads_bytes) = alloc(prepared.quads.len(), size_of::<Quad>());
        let (mono_sprites_offset, mono_sprites_bytes) =
            alloc(prepared.monochrome_sprites.len(), size_of::<MonoSprite>());
        let (shadows_offset, shadows_bytes) = alloc(prepared.shadows.len(), size_of::<Shadow>());
        let (underlines_offset, underlines_bytes) =
            alloc(prepared.underlines.len(), size_of::<Underline>());
        let (poly_sprites_offset, poly_sprites_bytes) =
            alloc(prepared.polychrome_sprites.len(), size_of::<PolySprite>());
        let (composites_offset, composites_bytes) =
            alloc(prepared.layers.len(), size_of::<LayerComposite>());
        let (paths_offset, paths_bytes) =
            alloc(prepared.gpu_path_fills.len(), size_of::<GpuPathFill>());

        Self {
            clips_offset,
            quads_offset,
            mono_sprites_offset,
            shadows_offset,
            underlines_offset,
            poly_sprites_offset,
            composites_offset,
            paths_offset,
            total_bytes: cursor,
            sizes: MslBufferSizes {
                quads_bytes,
                mono_sprites_bytes,
                clips_bytes,
                shadows_bytes,
                underlines_bytes,
                poly_sprites_bytes,
                composites_bytes,
                paths_bytes,
            },
        }
    }

    /// Returns the buffer offset for `kind`.
    pub const fn offset_for_kind(&self, kind: PrimitiveKind) -> usize {
        match kind {
            PrimitiveKind::Quad => self.quads_offset,
            PrimitiveKind::MonoSprite => self.mono_sprites_offset,
            PrimitiveKind::Shadow => self.shadows_offset,
            PrimitiveKind::Underline => self.underlines_offset,
            PrimitiveKind::PolySprite => self.poly_sprites_offset,
            PrimitiveKind::Layer => self.composites_offset,
            PrimitiveKind::Path => self.paths_offset,
        }
    }
}

/// Primitive kinds matching Metal buffer bindings in `storage.wgsl`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum PrimitiveKind {
    Quad = 0,
    MonoSprite = 1,
    Shadow = 2,
    Underline = 3,
    PolySprite = 4,
    Layer = 5,
    Path = 6,
}

impl PrimitiveKind {
    pub const COUNT: usize = 7;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Quad,
        Self::MonoSprite,
        Self::Shadow,
        Self::Underline,
        Self::PolySprite,
        Self::Layer,
        Self::Path,
    ];

    /// Metal buffer slot index for this primitive kind's storage array.
    pub const fn metal_buffer_index(self) -> usize {
        match self {
            Self::Quad => BUFFER_INDEX_QUADS,
            Self::MonoSprite => BUFFER_INDEX_MONO_SPRITES,
            Self::Shadow => BUFFER_INDEX_SHADOWS,
            Self::Underline => BUFFER_INDEX_UNDERLINES,
            Self::PolySprite => BUFFER_INDEX_POLY_SPRITES,
            Self::Layer => BUFFER_INDEX_COMPOSITES,
            Self::Path => BUFFER_INDEX_PATHS,
        }
    }

    /// Draw rank within identical `(layer, order)` matching Cuju/Fuju ordering rules.
    pub const fn rank(self) -> u8 {
        match self {
            Self::Shadow => 0,
            Self::Quad => 1,
            Self::Underline => 2,
            Self::MonoSprite => 3,
            Self::PolySprite => 4,
            Self::Layer => 5,
            Self::Path => 6,
        }
    }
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
    pub rect: PxRect,
    pub has_backdrop_blur: bool,
}

/// One path draw inside the 4x MSAA stencil-then-cover coverage render pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathCoverageDraw {
    pub scissor: PxRect,
    pub layer: u32,
    pub vertex_start: u32,
    pub vertex_count: u32,
    pub even_odd: bool,
}

/// Reusable CPU-side scene preparation state (zero steady-state heap allocations once warm).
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

    sorted_path_fills: Vec<PathFill>,
}

impl PreparedScene {
    /// Sorts primitives, builds per-layer draw batches, computes offscreen layer rects,
    /// and packs vector path coverage rectangles and vertices.
    pub fn prepare(&mut self, scene: &SceneData, surface: SurfaceSize, max_texture_size: u32) {
        let surface_rect = PxRect::from_surface(surface);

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
            for c in &mut self.clips {
                if c.transform[0] == 0.0 && c.transform[1] == 0.0 && c.transform[2] == 0.0 {
                    c.transform[0] = 1.0;
                }
            }
        }

        // 2. Copy and stably sort each primitive array by (layer, order).
        copy_and_sort(&scene.quads, &mut self.quads, |primitive| {
            (primitive.layer, primitive.order)
        });
        copy_and_sort(
            &scene.monochrome_sprites,
            &mut self.monochrome_sprites,
            |primitive| (primitive.layer, primitive.order),
        );
        copy_and_sort(&scene.shadows, &mut self.shadows, |primitive| {
            (primitive.layer, primitive.order)
        });
        copy_and_sort(&scene.underlines, &mut self.underlines, |primitive| {
            (primitive.layer, primitive.order)
        });
        copy_and_sort(
            &scene.polychrome_sprites,
            &mut self.polychrome_sprites,
            |primitive| (primitive.layer, primitive.order),
        );
        copy_and_sort(&scene.layers, &mut self.layers, |primitive| {
            (primitive.layer, primitive.order)
        });
        copy_and_sort(
            &scene.path_fills,
            &mut self.sorted_path_fills,
            |primitive| (primitive.layer, primitive.order),
        );

        // 3. Determine maximum layer index referenced by any primitive or composite.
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
        if let Some(primitive) = self.sorted_path_fills.last() {
            max_layer = max_layer.max(primitive.layer);
        }
        let layer_count = (max_layer as usize + 1).min(1024);

        self.layer_plans.clear();
        self.layer_plans.resize(layer_count, LayerPlan::default());
        self.layer_plans[0].rect = surface_rect;

        // 4. Compute offscreen layer rectangles from composites.
        for comp in &self.layers {
            let parent = comp.layer as usize;
            let src = comp.source as usize;
            if parent < layer_count && (comp.flags & LayerComposite::BACKDROP_FLAG) != 0 {
                self.layer_plans[parent].has_backdrop_blur = true;
            }
            if src == 0 || src >= layer_count {
                continue;
            }
            let parent_rect = if parent < layer_count && !self.layer_plans[parent].rect.is_empty() {
                self.layer_plans[parent].rect
            } else {
                surface_rect
            };
            let clip_idx = if (comp.clip as usize) < self.clips.len() {
                comp.clip as usize
            } else {
                0
            };
            let clip_rect = PxRect::cover(self.clips[clip_idx].bounds);
            let mut rect = PxRect::cover(comp.bounds)
                .intersect(clip_rect)
                .intersect(parent_rect);
            if comp.content_bounds[2] > 0.0 && comp.content_bounds[3] > 0.0 {
                rect = rect.intersect(PxRect::cover(comp.content_bounds));
            }
            self.layer_plans[src].rect = rect;
        }

        // 5. Build draw batches per layer ordered by (order, kind_rank).
        self.batches.clear();
        let mut cursors = [0usize; PrimitiveKind::COUNT];
        for layer_idx in 0..layer_count {
            let l = layer_idx as u32;
            let batch_start = self.batches.len();

            loop {
                let mut best: Option<(PrimitiveKind, u32, u8)> = None;
                for kind in PrimitiveKind::ALL {
                    if let Some((item_layer, item_order)) =
                        self.peek_layer_order(kind, cursors[kind as usize])
                        && item_layer == l
                    {
                        let key = (item_order, kind.rank());
                        if best.is_none_or(|(_, bo, br)| key < (bo, br)) {
                            best = Some((kind, item_order, kind.rank()));
                        }
                    }
                }

                let Some((chosen_kind, _, chosen_rank)) = best else {
                    break;
                };

                let mut next_other: Option<(u32, u8)> = None;
                for other in PrimitiveKind::ALL {
                    if other == chosen_kind {
                        continue;
                    }
                    if let Some((item_layer, item_order)) =
                        self.peek_layer_order(other, cursors[other as usize])
                        && item_layer == l
                    {
                        let key = (item_order, other.rank());
                        if next_other.is_none_or(|no| key < no) {
                            next_other = Some(key);
                        }
                    }
                }

                let first = cursors[chosen_kind as usize];
                let first_tex = self.texture_id_at(chosen_kind, first);
                let mut end = first + 1;

                if chosen_kind != PrimitiveKind::Layer {
                    while let Some((item_layer, item_order)) =
                        self.peek_layer_order(chosen_kind, end)
                    {
                        if item_layer != l {
                            break;
                        }
                        if matches!(
                            chosen_kind,
                            PrimitiveKind::MonoSprite | PrimitiveKind::PolySprite
                        ) && self.texture_id_at(chosen_kind, end) != first_tex
                        {
                            break;
                        }
                        if let Some(limit) = next_other
                            && (item_order, chosen_rank) >= limit
                        {
                            break;
                        }
                        end += 1;
                    }
                }

                cursors[chosen_kind as usize] = end;
                self.batches.push(DrawBatch {
                    kind: chosen_kind,
                    first_instance: first as u32,
                    count: (end - first) as u32,
                    texture_id: first_tex,
                });
            }

            self.layer_plans[layer_idx].batch_start = batch_start;
            self.layer_plans[layer_idx].batch_count = self.batches.len() - batch_start;
        }

        // 6. Lay out 4x MSAA coverage rectangles and transformed triangle vertices for all PathFills.
        self.layout_paths(scene, surface_rect, max_texture_size);
    }

    fn peek_layer_order(&self, kind: PrimitiveKind, index: usize) -> Option<(u32, u32)> {
        match kind {
            PrimitiveKind::Quad => self.quads.get(index).map(|item| (item.layer, item.order)),
            PrimitiveKind::MonoSprite => self
                .monochrome_sprites
                .get(index)
                .map(|item| (item.layer, item.order)),
            PrimitiveKind::Shadow => self.shadows.get(index).map(|item| (item.layer, item.order)),
            PrimitiveKind::Underline => self
                .underlines
                .get(index)
                .map(|item| (item.layer, item.order)),
            PrimitiveKind::PolySprite => self
                .polychrome_sprites
                .get(index)
                .map(|item| (item.layer, item.order)),
            PrimitiveKind::Layer => self.layers.get(index).map(|item| (item.layer, item.order)),
            PrimitiveKind::Path => self
                .sorted_path_fills
                .get(index)
                .map(|item| (item.layer, item.order)),
        }
    }

    fn texture_id_at(&self, kind: PrimitiveKind, index: usize) -> u32 {
        match kind {
            PrimitiveKind::MonoSprite => self.monochrome_sprites[index].texture_id,
            PrimitiveKind::PolySprite => self.polychrome_sprites[index].texture_id,
            _ => 0,
        }
    }

    fn layout_paths(&mut self, scene: &SceneData, surface_rect: PxRect, max_texture_size: u32) {
        self.gpu_path_fills.clear();
        self.path_vertices_xy.clear();
        self.path_draws.clear();
        self.path_texture_width = 0;
        self.path_texture_height = 0;
        self.path_texture_layers = 0;

        if self.sorted_path_fills.is_empty() {
            return;
        }

        let limit = max_texture_size.max(1);
        let mut texture_width = MIN_PATH_TEXTURE_WIDTH;
        while texture_width < surface_rect.width.max(0) as u32 && texture_width < limit {
            texture_width = texture_width.saturating_mul(2);
        }
        texture_width = texture_width.min(limit);

        let mut cursor_x: u32 = 0;
        let mut cursor_y: u32 = 0;
        let mut row_height: u32 = 0;
        let mut current_layer: u32 = 0;
        let mut maximum_height: u32 = 0;
        let mut used = false;

        self.gpu_path_fills.reserve(self.sorted_path_fills.len());

        for &wire_path in &self.sorted_path_fills {
            let input_vertex_start = wire_path.vertex_start as usize;
            let raw_vertex_count = wire_path.vertex_count as usize;
            let even_odd = (wire_path.fill_rule & PATH_FILL_RULE_EVEN_ODD) != 0;

            let available_vertices = scene
                .path_vertices
                .len()
                .saturating_sub(input_vertex_start);
            let mut vertex_count = raw_vertex_count.min(available_vertices);
            vertex_count -= vertex_count % 3;
            if vertex_count == 0 {
                self.gpu_path_fills.push(culled_gpu_path_fill(wire_path));
                continue;
            }

            let clip_index = if (wire_path.clip as usize) < self.clips.len() {
                wire_path.clip as usize
            } else {
                0
            };
            let clip = self.clips[clip_index];
            let transform = clip.transform;
            let mapped_bounds = [
                wire_path.bounds[0] * transform[0] + transform[1],
                wire_path.bounds[1] * transform[0] + transform[2],
                wire_path.bounds[2] * transform[0],
                wire_path.bounds[3] * transform[0],
            ];

            let target_rectangle = if (wire_path.layer as usize) < self.layer_plans.len()
                && !self.layer_plans[wire_path.layer as usize].rect.is_empty()
            {
                self.layer_plans[wire_path.layer as usize].rect
            } else {
                surface_rect
            };
            let region = PxRect::cover(mapped_bounds)
                .intersect(PxRect::cover(clip.bounds))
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
                if current_layer + 1 >= MAX_PATH_LAYERS {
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
            cursor_x += region_width + 1;
            row_height = row_height.max(region_height);
            maximum_height = maximum_height.max(cursor_y + row_height);
            used = true;

            let offset_x = (placement.x - region.x) as f32;
            let offset_y = (placement.y - region.y) as f32;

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
        }

        if used {
            self.path_texture_width = texture_width;
            self.path_texture_height = align_target_dim(maximum_height.max(1), limit);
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

fn copy_and_sort<T: Copy, K: Ord>(src: &[T], dst: &mut Vec<T>, key: impl Fn(&T) -> K) {
    dst.clear();
    dst.extend_from_slice(src);
    if !dst.is_sorted_by_key(&key) {
        dst.sort_by_key(key);
    }
}

/// Fills linear-sampling Gaussian blur taps for `sigma` (cut at 3 sigma, normalized).
pub fn compute_blur_taps(sigma: f32, uniforms: &mut BlurUniforms) -> u32 {
    if !sigma.is_finite() || sigma <= 1e-4 {
        uniforms.taps[0] = [0.0, 1.0, 0.0, 0.0];
        return 1;
    }
    let radius = ((3.0 * sigma).ceil() as usize).min(2 * (MAX_BLUR_TAPS - 1));
    let two_sigma_sq = 2.0 * sigma * sigma;
    let mut total = 1.0f32;
    for i in 1..=radius {
        let fi = i as f32;
        total += 2.0 * (-fi * fi / two_sigma_sq).exp();
    }

    uniforms.taps[0] = [0.0, 1.0 / total, 0.0, 0.0];
    let mut count = 1usize;
    let mut i = 1usize;
    while i <= radius {
        let fi = i as f32;
        let a = (-fi * fi / two_sigma_sq).exp() / total;
        let b = if i < radius {
            let fi1 = (i + 1) as f32;
            (-fi1 * fi1 / two_sigma_sq).exp() / total
        } else {
            0.0
        };
        let ab = a + b;
        let offset = if ab > 0.0 {
            (fi * a + (i + 1) as f32 * b) / ab
        } else {
            fi
        };
        uniforms.taps[count] = [offset, ab, 0.0, 0.0];
        count += 1;
        i += 2;
    }
    count as u32
}

/// Premultiplies straight-alpha RGBA8 pixels from `src` into `dst` using exact rounding
/// `(c * a + 127) / 255`.
///
/// Processes `min(src.len(), dst.len()) / 4` complete RGBA pixels.
pub fn premultiply_rgba8_into(src: &[u8], dst: &mut [u8]) {
    let px_count = src.len().min(dst.len()) / 4;
    let byte_len = px_count * 4;
    for (s, d) in src[..byte_len]
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst[..byte_len].as_chunks_mut::<4>().0.iter_mut())
    {
        let a = s[3];
        if a == 255 {
            *d = *s;
        } else if a == 0 {
            *d = [0, 0, 0, 0];
        } else {
            let a16 = u16::from(a);
            d[0] = ((u16::from(s[0]) * a16 + 127) / 255) as u8;
            d[1] = ((u16::from(s[1]) * a16 + 127) / 255) as u8;
            d[2] = ((u16::from(s[2]) * a16 + 127) / 255) as u8;
            d[3] = a;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_msl_contains_all_26_entry_points_and_deterministic_bindings() {
        assert!(
            GENERATED_MSL.starts_with("// language: metal2.3"),
            "GENERATED_MSL must target Metal 2.3+"
        );
        for entry_point in ENTRY_POINTS {
            assert!(
                GENERATED_MSL.contains(&format!("{entry_point}(")),
                "GENERATED_MSL missing entry point `{entry_point}`"
            );
        }

        // Verify all deterministic buffer, texture, and sampler bindings match `metal.rs`.
        for slot in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, BUFFER_INDEX_SIZES] {
            assert!(
                GENERATED_MSL.contains(&format!("[[buffer({slot})]]")),
                "GENERATED_MSL missing [[buffer({slot})]]"
            );
        }
        for texture_slot in [
            TEXTURE_INDEX_BOUND,
            TEXTURE_INDEX_PATH_COVERAGE,
            TEXTURE_INDEX_PATH_PICTURES,
            TEXTURE_INDEX_BACKDROP,
        ] {
            assert!(
                GENERATED_MSL.contains(&format!("[[texture({texture_slot})]]")),
                "GENERATED_MSL missing [[texture({texture_slot})]]"
            );
        }
        assert!(GENERATED_MSL.contains(&format!("[[sampler({SAMPLER_INDEX_LINEAR})]]")));
    }

    #[test]
    fn all_11_gpu_struct_sizes_and_ring_buffer_alignment() {
        assert_eq!(size_of::<ClipRect>(), 48);
        assert_eq!(size_of::<Quad>(), 96);
        assert_eq!(size_of::<Shadow>(), 112);
        assert_eq!(size_of::<Underline>(), 64);
        assert_eq!(size_of::<MonoSprite>(), 64);
        assert_eq!(size_of::<PolySprite>(), 96);
        assert_eq!(size_of::<LayerComposite>(), 80);
        assert_eq!(size_of::<PathFill>(), 56);
        assert_eq!(size_of::<GpuPathFill>(), 64);
        assert_eq!(size_of::<Uniforms>(), 32);
        assert_eq!(size_of::<CompositeUniforms>(), 48);
        assert_eq!(size_of::<BlurUniforms>(), 560);
        assert_eq!(FRAMES_IN_FLIGHT, 3);
        assert_eq!(align_up_256(1), 256);
        assert_eq!(align_up_256(256), 256);
        assert_eq!(align_up_256(257), 512);
        assert_eq!(align_target_dim(1, 4096), 64);
        assert_eq!(align_target_dim(65, 4096), 128);
        assert_eq!(align_target_dim(5000, 4096), 4096);

        let mut prepared = PreparedScene::default();
        let scene = SceneData {
            quads: vec![
                Quad {
                    order: 2,
                    layer: 0,
                    ..Quad::default()
                },
                Quad {
                    order: 0,
                    layer: 0,
                    ..Quad::default()
                },
            ],
            shadows: vec![Shadow {
                order: 0,
                layer: 0,
                ..Shadow::default()
            }],
            ..SceneData::default()
        };
        prepared.prepare(
            &scene,
            SurfaceSize {
                width: 400,
                height: 300,
            },
            4096,
        );
        // Shadow has rank 0 < Quad rank 1 at identical order 0
        assert_eq!(prepared.batches.len(), 2);
        assert_eq!(prepared.batches[0].kind, PrimitiveKind::Shadow);
        assert_eq!(prepared.batches[1].kind, PrimitiveKind::Quad);
        assert_eq!(prepared.batches[1].count, 2);

        let layout = FrameBufferLayout::compute(&prepared);
        assert_eq!(layout.clips_offset % BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.quads_offset % BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.mono_sprites_offset % BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.shadows_offset % BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.underlines_offset % BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.poly_sprites_offset % BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.composites_offset % BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.paths_offset % BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.total_bytes % BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.sizes.quads_bytes, 2 * 96);
    }

    #[test]
    fn blur_taps_normalize_to_unit_weight() {
        let mut uniforms = BlurUniforms::default();
        let count = compute_blur_taps(8.0, &mut uniforms);
        assert!(count > 1 && (count as usize) <= MAX_BLUR_TAPS);
        let mut sum = uniforms.taps[0][1];
        for i in 1..count as usize {
            sum += 2.0 * uniforms.taps[i][1];
        }
        assert!(
            (sum - 1.0).abs() < 1e-4,
            "Gaussian blur taps must sum to 1.0, got {sum}"
        );
    }

    #[test]
    fn premultiply_rgba8_into_matches_exact_rounding() {
        let src = [
            255, 128, 64, 0, // fully transparent -> zeroes RGB
            255, 128, 64, 255, // fully opaque -> unchanged
            200, 100, 50, 128, // half alpha -> (c * 128 + 127) / 255
            1, 254, 127, 1, // low alpha edge
        ];
        let mut dst = [0xAAu8; 16];
        premultiply_rgba8_into(&src, &mut dst);

        let premul = |c: u8, a: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        assert_eq!(&dst[0..4], &[0, 0, 0, 0]);
        assert_eq!(&dst[4..8], &[255, 128, 64, 255]);
        assert_eq!(
            &dst[8..12],
            &[premul(200, 128), premul(100, 128), premul(50, 128), 128]
        );
        assert_eq!(
            &dst[12..16],
            &[premul(1, 1), premul(254, 1), premul(127, 1), 1]
        );
    }

    #[test]
    fn prepared_scene_plans_offscreen_layers_and_msaa_path_packing() {
        use cuju_platform::PathVertex;

        let mut prepared = PreparedScene::default();
        let scene = SceneData {
            layers: vec![LayerComposite {
                order: 5,
                clip: 0,
                layer: 0,
                source: 1,
                bounds: [10.0, 20.0, 100.0, 80.0],
                content_bounds: [10.0, 20.0, 100.0, 80.0],
                opacity: 0.9,
                backdrop_sigma: 10.0,
                flags: LayerComposite::BACKDROP_FLAG | LayerComposite::SHAPE_FLAG,
                ..LayerComposite::default()
            }],
            quads: vec![Quad {
                order: 1,
                clip: 0,
                layer: 1,
                bounds: [10.0, 20.0, 50.0, 40.0],
                ..Quad::default()
            }],
            path_fills: vec![
                PathFill {
                    order: 2,
                    clip: 0,
                    vertex_count: 3,
                    layer: 0,
                    bounds: [5.0, 5.0, 30.0, 30.0],
                    color: [1.0, 0.0, 0.0, 1.0],
                    fill_rule: PATH_FILL_RULE_EVEN_ODD,
                    vertex_start: 0,
                },
                PathFill {
                    order: 3,
                    clip: 0,
                    vertex_count: 0,
                    layer: 0,
                    bounds: [10.0, 10.0, 20.0, 20.0],
                    color: [0.0, 1.0, 0.0, 1.0],
                    fill_rule: PATH_FILL_RULE_NONZERO,
                    vertex_start: 3,
                },
            ],
            path_vertices: vec![
                PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
                PathVertex { x: 30.0, y: 0.0, u: 1.0, v: 0.0 },
                PathVertex { x: 15.0, y: 30.0, u: 0.5, v: 1.0 },
            ],
            ..SceneData::default()
        };

        prepared.prepare(
            &scene,
            SurfaceSize {
                width: 320,
                height: 240,
            },
            4096,
        );
        assert_eq!(prepared.layer_plans.len(), 2);
        assert!(prepared.layer_plans[0].has_backdrop_blur);
        assert_eq!(prepared.layer_plans[1].rect, PxRect::new(10, 20, 100, 80));
        assert_eq!(prepared.gpu_path_fills.len(), 2);
        assert_eq!(prepared.gpu_path_fills[0].piece_count, 3);
        assert_eq!(prepared.gpu_path_fills[0].is_color, 0);
        assert_eq!(prepared.gpu_path_fills[0].coverage_layer, 0);
        assert_eq!(prepared.gpu_path_fills[0].coverage_offset, [-5.0, -5.0]);
        assert_eq!(prepared.gpu_path_fills[1].piece_count, 0);
        assert_eq!(prepared.gpu_path_fills[1].color[3], 0.0);
        assert_eq!(prepared.path_draws.len(), 1);
        assert!(prepared.path_draws[0].even_odd);
        assert_eq!(prepared.path_vertices_xy.len(), 3);
        assert!(prepared.path_texture_width >= MIN_PATH_TEXTURE_WIDTH);
        assert_eq!(prepared.path_texture_height % TARGET_GRANULARITY, 0);
        assert_eq!(prepared.path_texture_layers, 1);

        let buffer_layout = FrameBufferLayout::compute(&prepared);
        assert_eq!(
            buffer_layout.sizes.paths_bytes,
            (2 * size_of::<GpuPathFill>()) as u32
        );
    }
}

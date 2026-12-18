// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: this file embeds HLSL generated from the Fuju-derived WGSL shaders
// (`shaders/wgsl/cuju.wgsl` and `storage.wgsl`) and ports `BlurUniforms::gaussian_taps`,
// `TARGET_GRANULARITY`, and `round_up_granularity` (from `D3D11Renderer.BlurTaps`,
// `TargetGranularity`, and `AcquireTarget` in `src/Fuju.Windows/Direct3D/D3D11Renderer.cs`),
// `PreparedScene::layout_paths` (`MINIMUM_PATH_TEXTURE_WIDTH`, `MAXIMUM_PATH_LAYERS`, from
// `src/Fuju/Graphics/PathCoverageLayout.cs`), and `PrimitiveKind::rank` / batching (from
// `src/Fuju/Graphics/Scene.cs`) of Fuju (https://github.com/eimsound/Fuju; Fuju's NOTICE reads
// "Fuju / Copyright 2026 Tryanks"). These derived and ported portions are modified by the Cuju
// contributors and remain under the Apache License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other
// code in this file is offered under the MIT License. See `NOTICE` and sections 1.1 and 1.5 of
// `THIRD-PARTY-NOTICES.md`.

//! Build-time generated HLSL Shader Model 5.0 source, D3D11 register/slot constants,
//! entry point descriptors, and constant-buffer alignment / Gaussian blur helpers.

use bytemuck::{Pod, Zeroable};
use cuju_platform::{
    ClipRect, GpuPathFill, LayerComposite, MonoSprite, PathFill, PolySprite, Quad, SceneData,
    Shadow, SurfaceSize, Underline,
};
pub use cuju_platform::{PATH_FILL_RULE_EVEN_ODD, PATH_FILL_RULE_NONZERO};

/// HLSL Shader Model 5.0 source generated at build time from `shaders/wgsl/cuju.wgsl`
/// + `shaders/wgsl/storage.wgsl` by `build.rs`.
pub const GENERATED_HLSL: &str = include_str!(concat!(env!("OUT_DIR"), "/cuju.hlsl"));

/// D3D11 constant buffer register slots (`cbuffer ... : register(bN)`).
pub mod cbv_slot {
    pub const UNIFORMS: u32 = 0;
    pub const LAYER_COMPOSITE: u32 = 1;
    pub const BLUR: u32 = 2;
    pub const SPECIAL_CONSTANTS: u32 = 3;
}

/// D3D11 shader resource view register slots (`ByteAddressBuffer` & `Texture2D* : register(tN)`).
pub mod srv_slot {
    pub const QUADS: u32 = 0;
    pub const MONO_SPRITES: u32 = 1;
    pub const CLIPS: u32 = 2;
    pub const SHADOWS: u32 = 3;
    pub const UNDERLINES: u32 = 4;
    pub const POLY_SPRITES: u32 = 5;
    pub const COMPOSITES: u32 = 6;
    pub const PATHS: u32 = 7;
    pub const BOUND_TEXTURE: u32 = 8;
    pub const PATH_COVERAGE: u32 = 9;
    pub const PATH_PICTURES: u32 = 10;
    pub const BACKDROP: u32 = 11;
}

/// D3D11 sampler register slots (`SamplerState ... : register(sN)`).
pub mod sampler_slot {
    pub const LINEAR: u32 = 0;
}

/// Expected byte sizes of the GPU and wire structs shared between WGSL, HLSL, and Rust POD types.
pub mod gpu_struct_size {
    use core::mem::size_of;

    use cuju_platform::{
        ClipRect, GpuPathFill, LayerComposite, MonoSprite, PathFill, PolySprite, Quad, Shadow,
        Underline,
    };

    use super::{BlurUniforms, CompositeUniforms, Uniforms};

    pub const CLIP_RECT: usize = size_of::<ClipRect>();
    pub const QUAD: usize = size_of::<Quad>();
    pub const SHADOW: usize = size_of::<Shadow>();
    pub const UNDERLINE: usize = size_of::<Underline>();
    pub const MONO_SPRITE: usize = size_of::<MonoSprite>();
    pub const POLY_SPRITE: usize = size_of::<PolySprite>();
    pub const LAYER_COMPOSITE: usize = size_of::<LayerComposite>();
    pub const WIRE_PATH_FILL: usize = size_of::<PathFill>();
    pub const GPU_PATH_FILL: usize = size_of::<GpuPathFill>();
    pub const PATH_FILL: usize = GPU_PATH_FILL;
    pub const UNIFORMS: usize = size_of::<Uniforms>();
    pub const COMPOSITE_UNIFORMS: usize = size_of::<CompositeUniforms>();
    pub const BLUR_UNIFORMS: usize = size_of::<BlurUniforms>();
}

/// Maximum number of separable Gaussian blur taps supported by `BlurUniforms::taps`.
pub const MAX_BLUR_TAPS: usize = 32;

/// Maximum integer Gaussian blur kernel radius (`(MAX_BLUR_TAPS - 1) * 2 = 62`, matching
/// `native/cuju-vulkan/clever/src/blur.clvr::MAX_BLUR_RADIUS`).
pub const MAXIMUM_BLUR_RADIUS: usize = (MAX_BLUR_TAPS - 1) * 2;

/// Degeneracy threshold below or equal to which Gaussian blur collapses to a single identity tap
/// (matching `native/cuju-vulkan/clever/src/blur.clvr::computeBlurTaps`).
pub const BLUR_DEGENERACY_THRESHOLD: f32 = 1.0e-4;

/// Vertex input semantic name emitted by `naga` for `@location(0)` on `path_coverage_vertex`.
pub const PATH_VERTEX_SEMANTIC: &str = "LOC";

/// Shader stage for an HLSL entry point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShaderStage {
    Vertex,
    Pixel,
}

impl ShaderStage {
    /// Returns the D3D11 Shader Model 5.0 target profile (`"vs_5_0"` or `"ps_5_0"`).
    pub const fn profile_sm50(self) -> &'static str {
        match self {
            Self::Vertex => "vs_5_0",
            Self::Pixel => "ps_5_0",
        }
    }
}

/// Descriptor for one HLSL entry point in [`GENERATED_HLSL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShaderEntryPoint {
    pub name: &'static str,
    pub stage: ShaderStage,
    pub profile: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/entry_points.rs"));

/// Rounds a constant-buffer byte size up to D3D11's required 16-byte alignment (minimum 16 bytes).
#[inline]
pub const fn align_cbuffer_size(size: usize) -> usize {
    if size == 0 { 16 } else { (size + 15) & !15 }
}

/// Per-pass uniform block matching `Uniforms` in `cuju.wgsl` / `cuju.hlsl` (32 bytes, 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Uniforms {
    pub viewport: [f32; 2],
    pub clip_count: u32,
    pub reserved: u32,
    pub origin: [f32; 2],
    pub reserved1: [f32; 2],
}

/// Per-layer composite uniform block matching `CompositeUniforms` (48 bytes, 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct CompositeUniforms {
    pub content_rect: [f32; 4],
    pub backdrop_rect: [f32; 4],
    pub backdrop_size: [f32; 2],
    pub reserved: [f32; 2],
}

/// Separable Gaussian blur / downsample / solid-fill uniform block matching `BlurUniforms` (560 bytes).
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

impl BlurUniforms {
    /// Constructs a solid-fill uniform block used by `fill_fragment` to clear a scissored dirty rect.
    pub fn solid_fill(premul_rgba: [f32; 4]) -> Self {
        let mut out = Self::zeroed();
        out.tap_count = 1;
        out.taps[0] = premul_rgba;
        out
    }

    /// Computes linearly-sampled symmetric Gaussian blur taps for `sigma` (in source texels),
    /// matching `native/cuju-vulkan/clever/src/blur.clvr::computeBlurTaps`.
    ///
    /// Each entry stores `[offset_in_texels, weight, 0.0, 0.0]`, with `taps[0]` being the center
    /// sample (`offset = 0`) and `taps[1..tap_count]` being paired `+offset` / `-offset` bilinear
    /// taps whose combined weights sum to `1.0`.
    pub fn gaussian_taps(sigma: f32) -> (u32, [[f32; 4]; MAX_BLUR_TAPS]) {
        let mut taps = [[0.0f32; 4]; MAX_BLUR_TAPS];
        if !sigma.is_finite() || sigma <= BLUR_DEGENERACY_THRESHOLD {
            taps[0] = [0.0, 1.0, 0.0, 0.0];
            return (1, taps);
        }

        let radius = ((3.0 * sigma).ceil() as i32).clamp(0, MAXIMUM_BLUR_RADIUS as i32) as usize;
        let two_sigma_squared = 2.0 * sigma * sigma;

        let mut total = 1.0f32;
        for index in 1..=radius {
            let float_index = index as f32;
            total += 2.0 * (-(float_index * float_index) / two_sigma_squared).exp();
        }

        taps[0] = [0.0, 1.0 / total, 0.0, 0.0];
        let mut count = 1usize;
        for pair in 0..(MAX_BLUR_TAPS - 1) {
            let index = pair * 2 + 1;
            if index <= radius && count < MAX_BLUR_TAPS {
                let first_offset = index as f32;
                let first_weight =
                    (-(first_offset * first_offset) / two_sigma_squared).exp() / total;
                let second_offset = (index + 1) as f32;
                let second_weight = if index < radius {
                    (-(second_offset * second_offset) / two_sigma_squared).exp() / total
                } else {
                    0.0
                };
                let combined_weight = first_weight + second_weight;
                let offset = if combined_weight > 0.0 {
                    (first_offset * first_weight + second_offset * second_weight) / combined_weight
                } else {
                    first_offset
                };
                taps[count] = [offset, combined_weight, 0.0, 0.0];
                count += 1;
            }
        }

        (count as u32, taps)
    }
}

/// D3D11 special constants block bound at VS `register(b3)` (`NagaConstants` in `cuju.hlsl`).
///
/// D3D11's `SV_InstanceID` starts at `0` regardless of `DrawInstanced`'s `StartInstanceLocation`;
/// Naga adds `_NagaConstants.first_instance` to `SV_InstanceID` (and `first_vertex` to
/// `SV_VertexID`) so instanced batch draws index the exact storage-buffer slice.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct SpecialConstants {
    pub first_vertex: i32,
    pub first_instance: u32,
    pub other: u32,
    pub _pad: u32,
}

/// Premultiplies straight-alpha RGBA8 pixel bytes using rounded integer arithmetic
/// `((c * a + 127) / 255)`, matching Cuju's GPU premultiplied-alpha pipeline.
pub fn premultiply_rgba8(pixels: &[u8]) -> Vec<u8> {
    let mut out = pixels.to_vec();
    let (chunks, _) = out.as_chunks_mut::<4>();
    for px in chunks {
        let a = u16::from(px[3]);
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
            px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
            px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
        }
    }
    out
}

/// Granularity in pixels for pooled offscreen layer and blur render targets (`64 px`).
pub const TARGET_GRANULARITY: u32 = 64;

const _: () = {
    use core::mem::{offset_of, size_of};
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

    assert!(size_of::<PathFill>() == 56);
    assert!(size_of::<GpuPathFill>() == 64);
};

/// Minimum width (in pixels) of the 4x MSAA path coverage atlas, matching
/// `native/cuju-vulkan/clever/src/batch.clvr::MIN_PATH_TEX_WIDTH`.
pub const MINIMUM_PATH_TEXTURE_WIDTH: u32 = 256;

/// Maximum number of array layers in the 4x MSAA path coverage atlas, matching
/// `native/cuju-vulkan/clever/src/batch.clvr::MAX_PATH_LAYERS`.
pub const MAXIMUM_PATH_LAYERS: u32 = 64;

/// Maximum number of scene compositing layers planned per frame, matching
/// `native/cuju-vulkan/clever/src/batch.clvr::MAX_LAYERS`.
pub const MAXIMUM_LAYERS: usize = 1024;

/// Rounds `value` up to the next multiple of `granularity` (minimum `granularity`).
#[inline]
pub const fn round_up_granularity(value: u32, granularity: u32) -> u32 {
    if granularity <= 1 {
        return if value == 0 { 1 } else { value };
    }
    if value == 0 {
        return granularity;
    }
    let rem = value % granularity;
    if rem == 0 {
        value
    } else {
        value.saturating_add(granularity - rem)
    }
}

/// Primitive kinds sorted and batched per layer in [`PreparedScene`].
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

    /// Draw rank within identical `(layer, order)` matching `cuju-vulkan` / Fuju ordering rules.
    #[inline]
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

/// Integer device-pixel rectangle used for offscreen layer, blur, and path coverage planning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PxRect {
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

    /// Smallest integer pixel rectangle covering floating-point `[x, y, w, h]`.
    pub fn cover(bounds: [f32; 4]) -> Self {
        if bounds[2] <= 0.0 || bounds[3] <= 0.0 {
            return Self::default();
        }
        let left = bounds[0].floor().clamp(-1e7, 1e7) as i32;
        let top = bounds[1].floor().clamp(-1e7, 1e7) as i32;
        let right = (bounds[0] + bounds[2]).ceil().clamp(-1e7, 1e7) as i32;
        let bottom = (bounds[1] + bounds[3]).ceil().clamp(-1e7, 1e7) as i32;
        if right <= left || bottom <= top {
            Self::default()
        } else {
            Self::new(left, top, right - left, bottom - top)
        }
    }

    pub fn intersect(self, other: Self) -> Self {
        if self.is_empty() || other.is_empty() {
            return Self::default();
        }
        let left = i64::from(self.x).max(i64::from(other.x));
        let top = i64::from(self.y).max(i64::from(other.y));
        let right = (i64::from(self.x) + i64::from(self.width))
            .min(i64::from(other.x) + i64::from(other.width));
        let bottom = (i64::from(self.y) + i64::from(self.height))
            .min(i64::from(other.y) + i64::from(other.height));
        if right > left && bottom > top {
            Self::new(
                left.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                top.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                (right - left).min(i64::from(i32::MAX)) as i32,
                (bottom - top).min(i64::from(i32::MAX)) as i32,
            )
        } else {
            Self::default()
        }
    }

    pub fn inflate(self, amount: i32) -> Self {
        if self.is_empty() {
            return Self::default();
        }
        let amount = i64::from(amount);
        let mut left = (i64::from(self.x) - amount).clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let mut top = (i64::from(self.y) - amount).clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let mut right = (i64::from(self.x) + i64::from(self.width) + amount)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let mut bottom = (i64::from(self.y) + i64::from(self.height) + amount)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX));

        const HALF_MAX: i64 = (i32::MAX / 2) as i64;
        if right - left > i64::from(i32::MAX) {
            left = left.max(-HALF_MAX);
            right = right.min(HALF_MAX);
        }
        if bottom - top > i64::from(i32::MAX) {
            top = top.max(-HALF_MAX);
            bottom = bottom.min(HALF_MAX);
        }

        if right > left && bottom > top {
            Self::new(
                left as i32,
                top as i32,
                (right - left) as i32,
                (bottom - top) as i32,
            )
        } else {
            Self::default()
        }
    }
}

/// One contiguous instanced draw batch within a layer's render pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawBatch {
    pub kind: PrimitiveKind,
    pub first_instance: u32,
    pub count: u32,
    pub texture_id: u32,
}

/// Per-layer batch range, logical content rectangle, and 64px-aligned pooled target dimensions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayerPlan {
    pub batch_start: usize,
    pub batch_count: usize,
    pub rect: PxRect,
    pub pooled_width: u32,
    pub pooled_height: u32,
    pub has_backdrop_blur: bool,
}

/// One vector path draw inside the 4x MSAA coverage pre-pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathCoverageDraw {
    pub scissor: PxRect,
    pub layer: u32,
    pub vertex_start: u32,
    pub vertex_count: u32,
    pub even_odd: bool,
    pub alpha: f32,
}

/// Reusable cross-platform CPU scene sorter, batch planner, offscreen layer planner, and path
/// coverage packer mirroring `cuju-vulkan`'s CleverLang scene planner
/// (`native/cuju-vulkan/clever/src/batch.clvr`).
///
/// This planner intentionally stays decoupled from `cuju-vulkan` rather than depending on it on
/// Windows: `cuju-vulkan::batch` is crate-private and pulls in Vulkan (`ash`) plus the
/// `cuju-clever-build` C static library, whereas `cuju-windows` is a self-contained pure-Rust
/// D3D11 backend. Host unit tests in `lib.rs` assert exact constant and behavioral parity against
/// `native/cuju-vulkan/clever/src/{batch,blur}.clvr`.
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
    /// Sorts all primitives by `(layer, order)`, merges contiguous runs per layer by
    /// `(order, kind.rank())`, computes 64px-aligned offscreen layer plans (`source = N..1`),
    /// and packs 4x MSAA vector path coverage rectangles and vertices.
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
            for clip in &mut self.clips {
                if clip.transform[0] == 0.0 && clip.transform[1] == 0.0 && clip.transform[2] == 0.0
                {
                    clip.transform[0] = 1.0;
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
        let layer_count = (max_layer as usize + 1).min(MAXIMUM_LAYERS);

        self.layer_plans.clear();
        self.layer_plans.resize(layer_count, LayerPlan::default());
        self.layer_plans[0].rect = surface_rect;
        self.layer_plans[0].pooled_width = surface.width.max(1);
        self.layer_plans[0].pooled_height = surface.height.max(1);

        // 4. Compute offscreen layer rectangles and 64px-aligned target sizes from composites.
        for composite in &self.layers {
            let parent = composite.layer as usize;
            let source_layer = composite.source as usize;
            if parent < layer_count && (composite.flags & LayerComposite::BACKDROP_FLAG) != 0 {
                self.layer_plans[parent].has_backdrop_blur = true;
            }
            if source_layer == 0 || source_layer >= layer_count {
                continue;
            }
            let parent_rect = if parent < layer_count && !self.layer_plans[parent].rect.is_empty() {
                self.layer_plans[parent].rect
            } else {
                surface_rect
            };
            let clip_index = if (composite.clip as usize) < self.clips.len() {
                composite.clip as usize
            } else {
                0
            };
            let clip_rect = PxRect::cover(self.clips[clip_index].bounds);
            let mut rect = PxRect::cover(composite.bounds)
                .intersect(clip_rect)
                .intersect(parent_rect);
            if composite.content_bounds[2] > 0.0 && composite.content_bounds[3] > 0.0 {
                rect = rect.intersect(PxRect::cover(composite.content_bounds));
            }
            self.layer_plans[source_layer].rect = rect;
            if !rect.is_empty() {
                self.layer_plans[source_layer].pooled_width =
                    round_up_granularity(rect.width as u32, TARGET_GRANULARITY)
                        .min(max_texture_size.max(1));
                self.layer_plans[source_layer].pooled_height =
                    round_up_granularity(rect.height as u32, TARGET_GRANULARITY)
                        .min(max_texture_size.max(1));
            } else {
                self.layer_plans[source_layer].pooled_width = 0;
                self.layer_plans[source_layer].pooled_height = 0;
            }
        }

        // 5. Build draw batches per layer ordered by (order, kind.rank()).
        self.batches.clear();
        let mut cursors = [0usize; PrimitiveKind::COUNT];
        for layer_index in 0..layer_count {
            let layer_id = layer_index as u32;
            let batch_start = self.batches.len();

            loop {
                let mut best: Option<(PrimitiveKind, u32, u8)> = None;
                for kind in PrimitiveKind::ALL {
                    if let Some((item_layer, item_order)) =
                        self.peek_layer_order(kind, cursors[kind as usize])
                        && item_layer == layer_id
                    {
                        let key = (item_order, kind.rank());
                        if best
                            .is_none_or(|(_, best_order, best_rank)| key < (best_order, best_rank))
                        {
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
                        && item_layer == layer_id
                    {
                        let key = (item_order, other.rank());
                        if next_other.is_none_or(|other_key| key < other_key) {
                            next_other = Some(key);
                        }
                    }
                }

                let first = cursors[chosen_kind as usize];
                let first_texture_id = self.texture_id_at(chosen_kind, first);
                let mut end = first + 1;

                if chosen_kind != PrimitiveKind::Layer {
                    while let Some((item_layer, item_order)) =
                        self.peek_layer_order(chosen_kind, end)
                    {
                        if item_layer != layer_id {
                            break;
                        }
                        if matches!(
                            chosen_kind,
                            PrimitiveKind::MonoSprite | PrimitiveKind::PolySprite
                        ) && self.texture_id_at(chosen_kind, end) != first_texture_id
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
                    texture_id: first_texture_id,
                });
            }

            self.layer_plans[layer_index].batch_start = batch_start;
            self.layer_plans[layer_index].batch_count = self.batches.len() - batch_start;
        }

        // 6. Lay out 4x MSAA coverage rectangles and transformed triangle vertices for all PathFills,
        // translating 56-byte wire `PathFill` records into 64-byte `GpuPathFill` SSBO records.
        self.layout_paths(scene, surface_rect, max_texture_size);
    }

    fn peek_layer_order(&self, kind: PrimitiveKind, index: usize) -> Option<(u32, u32)> {
        match kind {
            PrimitiveKind::Quad => self
                .quads
                .get(index)
                .map(|primitive| (primitive.layer, primitive.order)),
            PrimitiveKind::MonoSprite => self
                .monochrome_sprites
                .get(index)
                .map(|primitive| (primitive.layer, primitive.order)),
            PrimitiveKind::Shadow => self
                .shadows
                .get(index)
                .map(|primitive| (primitive.layer, primitive.order)),
            PrimitiveKind::Underline => self
                .underlines
                .get(index)
                .map(|primitive| (primitive.layer, primitive.order)),
            PrimitiveKind::PolySprite => self
                .polychrome_sprites
                .get(index)
                .map(|primitive| (primitive.layer, primitive.order)),
            PrimitiveKind::Layer => self
                .layers
                .get(index)
                .map(|primitive| (primitive.layer, primitive.order)),
            PrimitiveKind::Path => self
                .sorted_path_fills
                .get(index)
                .map(|primitive| (primitive.layer, primitive.order)),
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
        let mut texture_width = MINIMUM_PATH_TEXTURE_WIDTH;
        while texture_width < surface_rect.width.max(0) as u32 && texture_width < limit {
            texture_width = texture_width.saturating_mul(2);
        }
        texture_width = texture_width.min(limit);

        let mut cursor_x: u32 = 0;
        let mut cursor_y: u32 = 0;
        let mut row_height: u32 = 0;
        let mut current_layer: u32 = 0;
        let mut max_height: u32 = 0;
        let mut used = false;

        self.gpu_path_fills.reserve(self.sorted_path_fills.len());
        for wire_path in &self.sorted_path_fills {
            let vertex_start_input = wire_path.vertex_start as usize;
            let raw_vertex_count = wire_path.vertex_count as usize;
            let even_odd = (wire_path.fill_rule & PATH_FILL_RULE_EVEN_ODD) != 0;

            let culled = GpuPathFill {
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
            };

            let available_vertices = scene.path_vertices.len().saturating_sub(vertex_start_input);
            let mut vertex_count = raw_vertex_count.min(available_vertices);
            vertex_count -= vertex_count % 3;
            if vertex_count == 0 {
                self.gpu_path_fills.push(culled);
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

            let target_rect = if (wire_path.layer as usize) < self.layer_plans.len()
                && !self.layer_plans[wire_path.layer as usize].rect.is_empty()
            {
                self.layer_plans[wire_path.layer as usize].rect
            } else {
                surface_rect
            };
            let region = PxRect::cover(mapped_bounds)
                .intersect(PxRect::cover(clip.bounds))
                .intersect(target_rect);
            if region.is_empty() {
                self.gpu_path_fills.push(culled);
                continue;
            }

            let region_width = region.width as u32;
            let region_height = region.height as u32;
            if region_width > texture_width || region_height > limit {
                self.gpu_path_fills.push(culled);
                continue;
            }

            if cursor_x.saturating_add(region_width) > texture_width {
                cursor_x = 0;
                cursor_y = cursor_y.saturating_add(row_height).saturating_add(1);
                row_height = 0;
            }
            if cursor_y.saturating_add(region_height) > limit {
                if current_layer + 1 >= MAXIMUM_PATH_LAYERS {
                    self.gpu_path_fills.push(culled);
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
            max_height = max_height.max(cursor_y + row_height);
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
                &scene.path_vertices[vertex_start_input..vertex_start_input + vertex_count]
            {
                let pixel_x =
                    transform[0] * (wire_path.bounds[0] + vertex.x) + transform[1] + offset_x;
                let pixel_y =
                    transform[0] * (wire_path.bounds[1] + vertex.y) + transform[2] + offset_y;
                self.path_vertices_xy.push([pixel_x, pixel_y]);
            }

            self.path_draws.push(PathCoverageDraw {
                scissor: placement,
                layer: coverage_layer,
                vertex_start: output_vertex_start,
                vertex_count: vertex_count as u32,
                even_odd,
                alpha: 1.0,
            });
        }

        if used {
            self.path_texture_width = texture_width;
            self.path_texture_height = max_height.max(1);
            self.path_texture_layers = current_layer + 1;
        }
    }
}

fn copy_and_sort<T: Copy, K: Ord>(src: &[T], dst: &mut Vec<T>, key: impl Fn(&T) -> K) {
    dst.clear();
    dst.extend_from_slice(src);
    if !dst.is_sorted_by_key(&key) {
        dst.sort_by_key(key);
    }
}

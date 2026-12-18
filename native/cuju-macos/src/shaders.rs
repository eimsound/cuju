// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: this file embeds MSL generated from the Fuju-derived WGSL shaders
// (`shaders/wgsl/cuju.wgsl` and `storage.wgsl`) and ports `compute_blur_taps` (from
// `MetalRenderer.BlurTaps` in `src/Fuju.Apple/Metal/MetalRenderer.cs`),
// `PreparedScene::pack_paths` (`MINIMUM_PATH_TEXTURE_WIDTH`, `MAXIMUM_PATH_LAYERS`, from
// `src/Fuju/Graphics/PathCoverageLayout.cs`), and `PrimitiveKind::rank` / batching (from
// `src/Fuju/Graphics/Scene.cs`) of Fuju (https://github.com/eimsound/Fuju; Fuju's NOTICE reads
// "Fuju / Copyright 2026 Tryanks"). These derived and ported portions are modified by the Cuju
// contributors and remain under the Apache License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other
// code in this file is offered under the MIT License. See `NOTICE` and sections 1.1 and 1.5 of
// `THIRD-PARTY-NOTICES.md`.

//! Build-time generated Metal Shading Language (MSL) shader source, deterministic resource
//! binding table, uniform layouts, 256-byte Metal buffer alignment & 3-frame ring helpers,
//! Gaussian blur tap generator, and CPU-side scene batching shared by `MetalRenderer`.

use core::mem::{offset_of, size_of};

use bytemuck::{Pod, Zeroable};
use cuju_platform::{
    ClipRect, GpuPathFill, LayerComposite, MonoSprite, PathFill, PolySprite, Quad, SceneData,
    Shadow, SurfaceSize, Underline,
};

pub use cuju_platform::{PATH_FILL_RULE_EVEN_ODD, PATH_FILL_RULE_NONZERO};

use crate::damage::PxRect;

/// Build-time generated Metal 2.3+ shading language source translated from
/// `shaders/wgsl/cuju.wgsl` + `shaders/wgsl/storage.wgsl` via `naga`.
pub const GENERATED_MSL: &str = include_str!(concat!(env!("OUT_DIR"), "/cuju.metal"));

/// Precompiled `.metallib` bytecode when built on a macOS host with `xcrun metal` / `metallib`.
#[cfg(cuju_has_metallib)]
pub const GENERATED_METALLIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cuju.metallib"));

/// Maximum bilinear taps supported by `BlurUniforms` (matches `max_blur_taps` in `cuju.wgsl`).
pub const MAX_BLUR_TAPS: usize = 32;

/// Metal constant/storage buffer offset alignment requirement (256 bytes on macOS).
pub const METAL_BUFFER_ALIGNMENT: usize = 256;

/// Number of frames allowed in flight simultaneously in the Metal ring buffer.
pub const FRAMES_IN_FLIGHT: usize = 3;

/// Minimum initial allocation size for a per-frame Metal instance or staging buffer (64 KiB).
pub const MIN_FRAME_BUFFER_BYTES: usize = 64 * 1024;

const MINIMUM_PATH_TEXTURE_WIDTH: u32 = 256;
const MAXIMUM_PATH_LAYERS: u32 = 64;
const MAXIMUM_LAYERS: usize = 1024;
/// Minimum interior pixel area to split a rounded/bordered quad into a flat interior + 10-vertex ring.
const QUAD_SPLIT_MINIMUM_INTERIOR_AREA: f32 = 2048.0;

/// Deterministic Metal resource slot assignments matching `native/cuju-macos/build.rs`.
pub mod bindings {
    pub const BUFFER_UNIFORMS: usize = 0;
    pub const BUFFER_QUADS: usize = 1;
    pub const BUFFER_MONO_SPRITES: usize = 2;
    pub const BUFFER_CLIPS: usize = 3;
    pub const BUFFER_SHADOWS: usize = 4;
    pub const BUFFER_UNDERLINES: usize = 5;
    pub const BUFFER_POLY_SPRITES: usize = 6;
    pub const BUFFER_COMPOSITES: usize = 7;
    pub const BUFFER_COMPOSITE_UNIFORMS: usize = 8;
    pub const BUFFER_BLUR_UNIFORMS: usize = 9;
    pub const BUFFER_PATHS: usize = 10;
    /// Vertex buffer slot used by `MTLVertexDescriptor` for `path_coverage_vertex` `[[attribute(0)]]`.
    pub const BUFFER_PATH_VERTICES: usize = 11;
    /// Naga runtime-sized storage array byte-length table (`_mslBufferSizes`).
    pub const BUFFER_MSL_SIZES: usize = 30;

    pub const TEXTURE_BOUND: usize = 0;
    pub const TEXTURE_PATH_COVERAGE: usize = 1;
    pub const TEXTURE_PATH_PICTURES: usize = 2;
    pub const TEXTURE_BACKDROP: usize = 3;

    pub const SAMPLER_LINEAR: usize = 0;
}

/// Complete inventory of all 26 vertex and fragment entry points emitted into [`GENERATED_MSL`].
pub const ENTRY_POINTS: &[&str] = &[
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

/// Expected byte sizes of all 11 WGSL/MSL GPU structs verified at build time.
pub const GPU_STRUCT_SIZES: &[(&str, usize)] = &[
    ("ClipRect", 48),
    ("Quad", 96),
    ("Shadow", 112),
    ("Underline", 64),
    ("MonoSprite", 64),
    ("PolySprite", 96),
    ("LayerComposite", 80),
    ("PathFill", 64),
    ("Uniforms", 32),
    ("CompositeUniforms", 48),
    ("BlurUniforms", 560),
];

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

/// Blur / downsample / fill uniform block matching `struct BlurUniforms` in `cuju.wgsl` (560 bytes).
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

/// Naga `_mslBufferSizes` table bound at [`bindings::BUFFER_MSL_SIZES`] (32 bytes).
///
/// Field order matches the storage buffer global declaration order in `storage.wgsl`:
/// `quads`, `sprites`, `clips`, `shadows`, `underlines`, `poly_sprites`, `composites`, `paths`.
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

const _: () = {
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

/// Rounds `size` up to the next multiple of [`METAL_BUFFER_ALIGNMENT`] (256 bytes).
#[inline]
pub const fn align_up_256(size: usize) -> usize {
    let mask = METAL_BUFFER_ALIGNMENT - 1;
    (size + mask) & !mask
}

/// Computes the 256-byte-aligned packed byte offsets for all 8 primitive/clip arrays inside one
/// per-frame Metal instance buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameBufferLayout {
    pub quads_offset: usize,
    pub mono_sprites_offset: usize,
    pub clips_offset: usize,
    pub shadows_offset: usize,
    pub underlines_offset: usize,
    pub poly_sprites_offset: usize,
    pub composites_offset: usize,
    pub paths_offset: usize,
    pub total_bytes: usize,
    pub sizes: MslBufferSizes,
}

impl FrameBufferLayout {
    /// Computes packed 256-byte-aligned offsets for the prepared scene's primitive arrays.
    /// Each section reserves at least one element's worth of bytes so Metal never binds a
    /// zero-length buffer offset past the end of the allocation.
    #[allow(clippy::too_many_arguments)]
    pub fn compute(
        quad_count: usize,
        mono_sprite_count: usize,
        clip_count: usize,
        shadow_count: usize,
        underline_count: usize,
        poly_sprite_count: usize,
        composite_count: usize,
        path_count: usize,
    ) -> Self {
        let mut cursor = 0usize;
        let mut allocate = |count: usize, element_size: usize| -> (usize, u32) {
            let offset = cursor;
            let logical_bytes = count.max(1).saturating_mul(element_size);
            cursor = align_up_256(cursor.saturating_add(logical_bytes));
            let reported = count.saturating_mul(element_size).min(u32::MAX as usize) as u32;
            (offset, reported)
        };

        let (quads_offset, quads_bytes) = allocate(quad_count, size_of::<Quad>());
        let (mono_sprites_offset, mono_sprites_bytes) =
            allocate(mono_sprite_count, size_of::<MonoSprite>());
        let (clips_offset, clips_bytes) = allocate(clip_count, size_of::<ClipRect>());
        let (shadows_offset, shadows_bytes) = allocate(shadow_count, size_of::<Shadow>());
        let (underlines_offset, underlines_bytes) =
            allocate(underline_count, size_of::<Underline>());
        let (poly_sprites_offset, poly_sprites_bytes) =
            allocate(poly_sprite_count, size_of::<PolySprite>());
        let (composites_offset, composites_bytes) =
            allocate(composite_count, size_of::<LayerComposite>());
        let (paths_offset, paths_bytes) = allocate(path_count, size_of::<GpuPathFill>());

        Self {
            quads_offset,
            mono_sprites_offset,
            clips_offset,
            shadows_offset,
            underlines_offset,
            poly_sprites_offset,
            composites_offset,
            paths_offset,
            total_bytes: cursor.max(MIN_FRAME_BUFFER_BYTES),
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

    /// Computes a power-of-two/aligned capacity growth target for a 3-frames-in-flight ring slot.
    pub fn ring_slot_capacity(current: usize, required: usize) -> usize {
        if required <= current {
            return current;
        }
        let doubled = current.saturating_mul(2).max(MIN_FRAME_BUFFER_BYTES);
        align_up_256(required.max(doubled))
    }
}

/// Fills linear-sampling Gaussian blur taps for `sigma` (cut at 3 sigma, normalized).
/// Matches `cuju-vulkan`'s `compute_blur_taps` and Fuju's `BlurTaps` identically.
pub fn compute_blur_taps(sigma: f32, uniforms: &mut BlurUniforms) -> u32 {
    if sigma <= 1e-4 {
        uniforms.taps[0] = [0.0, 1.0, 0.0, 0.0];
        return 1;
    }
    let radius = ((3.0 * sigma).ceil() as usize).min(2 * (MAX_BLUR_TAPS - 1));
    let two_sigma_squared = 2.0 * sigma * sigma;
    let mut total_weight = 1.0f32;
    for sample_index in 1..=radius {
        let tap_distance = sample_index as f32;
        total_weight += 2.0 * (-tap_distance * tap_distance / two_sigma_squared).exp();
    }

    uniforms.taps[0] = [0.0, 1.0 / total_weight, 0.0, 0.0];
    let mut tap_count = 1usize;
    let mut sample_index = 1usize;
    while sample_index <= radius {
        let tap_distance = sample_index as f32;
        let primary_weight =
            (-tap_distance * tap_distance / two_sigma_squared).exp() / total_weight;
        let secondary_weight = if sample_index < radius {
            let next_tap_distance = (sample_index + 1) as f32;
            (-next_tap_distance * next_tap_distance / two_sigma_squared).exp() / total_weight
        } else {
            0.0
        };
        let combined_weight = primary_weight + secondary_weight;
        let offset = if combined_weight > 0.0 {
            (tap_distance * primary_weight + (sample_index + 1) as f32 * secondary_weight)
                / combined_weight
        } else {
            tap_distance
        };
        uniforms.taps[tap_count] = [offset, combined_weight, 0.0, 0.0];
        tap_count += 1;
        sample_index += 2;
    }
    tap_count as u32
}

/// Primitive kinds matching Metal buffer slots in [`bindings`].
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

    /// Metal buffer slot for this primitive's read-only instance storage array.
    pub const fn metal_buffer_index(self) -> usize {
        match self {
            Self::Quad => bindings::BUFFER_QUADS,
            Self::MonoSprite => bindings::BUFFER_MONO_SPRITES,
            Self::Shadow => bindings::BUFFER_SHADOWS,
            Self::Underline => bindings::BUFFER_UNDERLINES,
            Self::PolySprite => bindings::BUFFER_POLY_SPRITES,
            Self::Layer => bindings::BUFFER_COMPOSITES,
            Self::Path => bindings::BUFFER_PATHS,
        }
    }

    /// Draw rank within identical `(layer, order)` matching `protocol/schema.toml` `[enums.prim_rank]`.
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
///
/// The authoritative reference implementation lives in
/// `native/cuju-vulkan/src/renderer/scene_pass.rs` (alongside `native/cuju-vulkan/clever/src/batch.clvr`
/// for scene batching). Sharing a single cross-backend Clever batch/classification module across
/// Metal, D3D11, and Vulkan is tracked as a follow-up.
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
#[derive(Clone, Copy, Debug, PartialEq)]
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

        FrameBufferLayout::compute(
            self.quads.len(),
            self.monochrome_sprites.len(),
            self.clips.len(),
            self.shadows.len(),
            self.underlines.len(),
            self.polychrome_sprites.len(),
            self.layers.len(),
            self.gpu_path_fills.len(),
        )
    }

    /// Packs visible 56-byte wire [`PathFill`] records into 64-byte [`GpuPathFill`] records and
    /// shelf-packed 4x MSAA coverage draws, transforming local path vertices into coverage-atlas
    /// pixel coordinates.
    ///
    /// The authoritative reference implementations live in
    /// `native/cuju-vulkan/clever/src/batch.clvr` (`packPathCoverage` / `transformPathVertices`)
    /// and `native/cuju-vulkan/src/renderer/scene_pass.rs`. Sharing a common Clever batch module
    /// across Metal, D3D11, and Vulkan is tracked as a follow-up.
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

            let hidden_gpu_path = || GpuPathFill {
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

            if vertex_count == 0 || wire_path.bounds[2] <= 0.0 || wire_path.bounds[3] <= 0.0 {
                self.gpu_path_fills.push(hidden_gpu_path());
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
                self.gpu_path_fills.push(hidden_gpu_path());
                continue;
            }

            let region_width = region.width as u32;
            let region_height = region.height as u32;
            if region_width > texture_width || region_height > limit {
                self.gpu_path_fills.push(hidden_gpu_path());
                continue;
            }

            if cursor_x.saturating_add(region_width) > texture_width {
                cursor_x = 0;
                cursor_y = cursor_y.saturating_add(row_height).saturating_add(1);
                row_height = 0;
            }
            if cursor_y.saturating_add(region_height) > limit {
                if current_layer + 1 >= MAXIMUM_PATH_LAYERS {
                    self.gpu_path_fills.push(hidden_gpu_path());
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

/// Copies straight-alpha `RGBA8` pixels from `source` into `destination` as premultiplied `RGBA8`,
/// using integer rounding `((channel as u16 * alpha as u16 + 127) / 255) as u8` matching
/// `VulkanRenderer` and `SoftwareRenderer`.
pub fn premultiply_rgba8_into(source: &[u8], destination: &mut [u8]) {
    debug_assert_eq!(source.len(), destination.len());
    debug_assert_eq!(source.len() % 4, 0);
    let (source_pixels, _) = source.as_chunks::<4>();
    let (destination_pixels, _) = destination.as_chunks_mut::<4>();
    for (source_pixel, destination_pixel) in source_pixels.iter().zip(destination_pixels.iter_mut())
    {
        let alpha = u16::from(source_pixel[3]);
        destination_pixel[0] = ((u16::from(source_pixel[0]) * alpha + 127) / 255) as u8;
        destination_pixel[1] = ((u16::from(source_pixel[1]) * alpha + 127) / 255) as u8;
        destination_pixel[2] = ((u16::from(source_pixel[2]) * alpha + 127) / 255) as u8;
        destination_pixel[3] = source_pixel[3];
    }
}

fn copy_and_sort<T: Copy, K: Ord>(source: &[T], destination: &mut Vec<T>, key: impl Fn(&T) -> K) {
    destination.clear();
    destination.extend_from_slice(source);
    if !destination.is_sorted_by_key(&key) {
        destination.sort_by_key(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_msl_contains_all_entry_points_structs_and_bindings() {
        assert!(
            GENERATED_MSL.contains("// language: metal2.3"),
            "generated MSL must target Metal 2.3+"
        );
        assert!(
            !GENERATED_MSL.contains("fake"),
            "generated MSL must not contain fake missing bindings"
        );

        for entry_point in ENTRY_POINTS {
            assert!(
                GENERATED_MSL.contains(entry_point),
                "generated MSL is missing entry point `{entry_point}`"
            );
        }

        for &(struct_name, _) in GPU_STRUCT_SIZES {
            let declaration = format!("struct {struct_name} {{");
            assert!(
                GENERATED_MSL.contains(&declaration),
                "generated MSL is missing struct `{struct_name}`"
            );
        }

        assert!(GENERATED_MSL.contains("[[buffer(0)]]"));
        assert!(GENERATED_MSL.contains("[[buffer(1)]]"));
        assert!(GENERATED_MSL.contains("[[buffer(3)]]"));
        assert!(GENERATED_MSL.contains("[[buffer(8)]]"));
        assert!(GENERATED_MSL.contains("[[buffer(9)]]"));
        assert!(GENERATED_MSL.contains("[[buffer(30)]]"));
        assert!(GENERATED_MSL.contains("[[texture(0)]]"));
        assert!(GENERATED_MSL.contains("[[texture(1)]]"));
        assert!(GENERATED_MSL.contains("[[texture(2)]]"));
        assert!(GENERATED_MSL.contains("[[texture(3)]]"));
        assert!(GENERATED_MSL.contains("[[sampler(0)]]"));
    }

    #[test]
    fn metal_buffer_alignment_ring_sizing_and_blur_taps() {
        assert_eq!(align_up_256(0), 0);
        assert_eq!(align_up_256(1), 256);
        assert_eq!(align_up_256(256), 256);
        assert_eq!(align_up_256(257), 512);

        let layout = FrameBufferLayout::compute(10, 5, 4, 2, 1, 3, 2, 1);
        assert_eq!(layout.quads_offset % METAL_BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.mono_sprites_offset % METAL_BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.clips_offset % METAL_BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.shadows_offset % METAL_BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.underlines_offset % METAL_BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.poly_sprites_offset % METAL_BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.composites_offset % METAL_BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.paths_offset % METAL_BUFFER_ALIGNMENT, 0);
        assert_eq!(layout.sizes.quads_bytes, 10 * 96);
        assert_eq!(layout.sizes.clips_bytes, 4 * 48);
        assert!(layout.total_bytes >= MIN_FRAME_BUFFER_BYTES);
        assert_eq!(FRAMES_IN_FLIGHT, 3);

        assert_eq!(FrameBufferLayout::ring_slot_capacity(65536, 32768), 65536);
        assert_eq!(FrameBufferLayout::ring_slot_capacity(65536, 70000), 131072);

        let mut blur = BlurUniforms::default();
        let taps = compute_blur_taps(4.0, &mut blur);
        assert!(taps >= 2 && (taps as usize) <= MAX_BLUR_TAPS);
        let mut weight_sum = blur.taps[0][1];
        for tap_index in 1..(taps as usize) {
            weight_sum += 2.0 * blur.taps[tap_index][1];
        }
        assert!(
            (weight_sum - 1.0).abs() < 1e-4,
            "Gaussian weights must sum to 1, got {weight_sum}"
        );
    }

    #[test]
    fn all_eleven_gpu_struct_sizes_and_prepared_scene_batching() {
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
        assert_eq!(GPU_STRUCT_SIZES.len(), 11);
        assert_eq!(ENTRY_POINTS.len(), 26);

        let scene = SceneData {
            quads: vec![
                Quad {
                    order: 2,
                    layer: 0,
                    bounds: [0.0, 0.0, 100.0, 100.0],
                    ..Quad::default()
                },
                Quad {
                    order: 1,
                    layer: 0,
                    bounds: [10.0, 10.0, 50.0, 50.0],
                    ..Quad::default()
                },
            ],
            shadows: vec![Shadow {
                order: 1,
                layer: 0,
                bounds: [10.0, 10.0, 50.0, 50.0],
                ..Shadow::default()
            }],
            ..SceneData::default()
        };
        let mut prepared = PreparedScene::default();
        let layout = prepared.prepare(
            &scene,
            SurfaceSize {
                width: 800,
                height: 600,
            },
            16_384,
        );
        assert_eq!(prepared.clips.len(), 1);
        assert_eq!(prepared.quads[0].order, 1);
        assert_eq!(prepared.quads[1].order, 2);
        // Shadow (rank 0) at order 1 comes before merged Quad batch (count 2)
        assert_eq!(prepared.batches.len(), 2);
        assert_eq!(prepared.batches[0].kind, PrimitiveKind::Shadow);
        assert_eq!(prepared.batches[1].kind, PrimitiveKind::Quad);
        assert_eq!(prepared.batches[1].count, 2);
        assert_eq!(layout.sizes.quads_bytes, 2 * 96);
        assert_eq!(layout.sizes.shadows_bytes, 112);
    }

    #[test]
    fn wire_path_fill_converts_to_gpu_path_fill_with_vertex_start_and_fill_rule() {
        use cuju_platform::PathVertex;

        let scene = SceneData {
            path_fills: vec![
                PathFill {
                    order: 10,
                    clip: 0,
                    vertex_count: 5, // must round down to multiple of 3 -> 3
                    layer: 0,
                    bounds: [20.0, 30.0, 40.0, 20.0],
                    color: [1.0, 0.0, 0.0, 1.0],
                    fill_rule: PATH_FILL_RULE_EVEN_ODD,
                    vertex_start: 3,
                },
                PathFill {
                    order: 5,
                    clip: 0,
                    vertex_count: 3,
                    layer: 0,
                    bounds: [5.0, 5.0, 10.0, 10.0],
                    color: [0.0, 1.0, 0.0, 1.0],
                    fill_rule: PATH_FILL_RULE_NONZERO,
                    vertex_start: 0,
                },
                // Culled path outside surface: must emit zeroed bounds & zero alpha.
                PathFill {
                    order: 20,
                    clip: 0,
                    vertex_count: 3,
                    layer: 0,
                    bounds: [500.0, 500.0, 20.0, 20.0],
                    color: [0.0, 0.0, 1.0, 1.0],
                    fill_rule: PATH_FILL_RULE_NONZERO,
                    vertex_start: 0,
                },
            ],
            path_vertices: vec![
                PathVertex {
                    x: 0.0,
                    y: 0.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 10.0,
                    y: 0.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 5.0,
                    y: 10.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 0.0,
                    y: 0.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 40.0,
                    y: 0.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 20.0,
                    y: 20.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 1.0,
                    y: 1.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 2.0,
                    y: 2.0,
                    u: 0.0,
                    v: 0.0,
                },
            ],
            ..SceneData::default()
        };

        let mut prepared = PreparedScene::default();
        let layout = prepared.prepare(
            &scene,
            SurfaceSize {
                width: 200,
                height: 200,
            },
            4096,
        );
        assert_eq!(prepared.gpu_path_fills.len(), 3);
        assert_eq!(layout.sizes.paths_bytes, 3 * 64);

        // Sorted by order: 5 (nonzero), 10 (even-odd, rounded to 3 verts), 20 (culled).
        // Path 0 (order 5): bounds [5, 5, 10, 10] -> region (5, 5, 10, 10), placed at (0, 0, 10, 10)
        //   coverage_offset = (0 - 5, 0 - 5) = [-5.0, -5.0], coverage_layer = 0.
        assert_eq!(prepared.gpu_path_fills[0].order, 5);
        assert_eq!(prepared.gpu_path_fills[0].piece_count, 3);
        assert_eq!(prepared.gpu_path_fills[0].is_color, 0);
        assert_eq!(prepared.gpu_path_fills[0].coverage_layer, 0);
        assert_eq!(prepared.gpu_path_fills[0].coverage_offset, [-5.0, -5.0]);

        // Path 1 (order 10): bounds [20, 30, 40, 20] -> region (20, 30, 40, 20), placed at (11, 0, 40, 20)
        //   coverage_offset = (11 - 20, 0 - 30) = [-9.0, -30.0], coverage_layer = 0.
        assert_eq!(prepared.gpu_path_fills[1].order, 10);
        assert_eq!(prepared.gpu_path_fills[1].piece_count, 3);
        assert_eq!(prepared.gpu_path_fills[1].is_color, 0);
        assert_eq!(prepared.gpu_path_fills[1].coverage_layer, 0);
        assert_eq!(prepared.gpu_path_fills[1].coverage_offset, [-9.0, -30.0]);

        // Path 2 (order 20): culled outside surface.
        assert_eq!(prepared.gpu_path_fills[2].order, 20);
        assert_eq!(prepared.gpu_path_fills[2].piece_count, 0);
        assert_eq!(prepared.gpu_path_fills[2].bounds, [0.0; 4]);
        assert_eq!(prepared.gpu_path_fills[2].color[3], 0.0);
        assert_eq!(prepared.gpu_path_fills[2].coverage_layer, 0);
        assert_eq!(prepared.gpu_path_fills[2].coverage_offset, [0.0, 0.0]);

        assert_eq!(prepared.path_draws.len(), 2);
        assert!(!prepared.path_draws[0].even_odd);
        assert_eq!(prepared.path_draws[0].layer, 0);
        assert_eq!(prepared.path_draws[0].scissor, PxRect::new(0, 0, 10, 10));
        assert_eq!(prepared.path_draws[0].vertex_start, 0);
        assert_eq!(prepared.path_draws[0].vertex_count, 3);
        assert!(prepared.path_draws[1].even_odd);
        assert_eq!(prepared.path_draws[1].layer, 0);
        assert_eq!(prepared.path_draws[1].scissor, PxRect::new(11, 0, 40, 20));
        assert_eq!(prepared.path_draws[1].vertex_start, 3);
        assert_eq!(prepared.path_draws[1].vertex_count, 3);

        assert_eq!(
            prepared.path_vertices_xy,
            vec![
                // Path 0 vertices: (bounds + vertex) + [-5, -5]
                [0.0, 0.0],
                [10.0, 0.0],
                [5.0, 10.0],
                // Path 1 vertices: (bounds + vertex) + [-9, -30]
                [11.0, 0.0],
                [51.0, 0.0],
                [31.0, 20.0],
            ]
        );
        assert_eq!(prepared.path_texture_width, 256);
        assert_eq!(prepared.path_texture_height, 20);
        assert_eq!(prepared.path_texture_layers, 1);
    }

    #[test]
    fn wire_path_fill_applies_clip_scale_and_origin_offset() {
        use cuju_platform::PathVertex;

        // Matches `native/cuju-vulkan/clever/src/batch.clvr::transformPathVertices`:
        //   transformed_x = scale * (bounds_x + vertex_x) + translate_x + offset_x
        //   transformed_y = scale * (bounds_y + vertex_y) + translate_y + offset_y
        let scene = SceneData {
            clips: vec![ClipRect {
                bounds: [30.0, 40.0, 100.0, 80.0],
                corner_radii: [0.0; 4],
                transform: [2.0, 10.0, 15.0],
                clip_flags: 0,
            }],
            path_fills: vec![
                // Unclipped inside clip: mapped = [12*2+10, 14*2+15, 25*2, 20*2] = [34, 43, 50, 40].
                // Placed at (0, 0, 50, 40), coverage_offset = [-34.0, -43.0].
                PathFill {
                    order: 1,
                    clip: 0,
                    vertex_count: 3,
                    layer: 0,
                    bounds: [12.0, 14.0, 25.0, 20.0],
                    color: [1.0, 0.5, 0.25, 1.0],
                    fill_rule: PATH_FILL_RULE_NONZERO,
                    vertex_start: 0,
                },
                // Clipped by non-zero clip origin (30, 40):
                // mapped = [5*2+10, 10*2+15, 30*2, 25*2] = [20, 35, 60, 50] -> x:[20..80], y:[35..85]
                // intersected with clip [30..130, 40..120] -> region (30, 40, 50, 45).
                // Placed at (51, 0, 50, 45), coverage_offset = [51 - 30, 0 - 40] = [21.0, -40.0].
                PathFill {
                    order: 2,
                    clip: 0,
                    vertex_count: 3,
                    layer: 0,
                    bounds: [5.0, 10.0, 30.0, 25.0],
                    color: [0.25, 0.5, 1.0, 1.0],
                    fill_rule: PATH_FILL_RULE_EVEN_ODD,
                    vertex_start: 3,
                },
            ],
            path_vertices: vec![
                PathVertex {
                    x: 0.0,
                    y: 0.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 25.0,
                    y: 5.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 10.0,
                    y: 20.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 0.0,
                    y: 0.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 30.0,
                    y: 0.0,
                    u: 0.0,
                    v: 0.0,
                },
                PathVertex {
                    x: 15.0,
                    y: 25.0,
                    u: 0.0,
                    v: 0.0,
                },
            ],
            ..SceneData::default()
        };

        let mut prepared = PreparedScene::default();
        let _layout = prepared.prepare(
            &scene,
            SurfaceSize {
                width: 400,
                height: 300,
            },
            4096,
        );

        assert_eq!(prepared.path_texture_width, 512);
        assert_eq!(prepared.path_texture_height, 45);
        assert_eq!(prepared.path_texture_layers, 1);

        assert_eq!(prepared.gpu_path_fills.len(), 2);
        assert_eq!(prepared.gpu_path_fills[0].coverage_layer, 0);
        assert_eq!(prepared.gpu_path_fills[0].coverage_offset, [-34.0, -43.0]);
        assert_eq!(prepared.gpu_path_fills[1].coverage_layer, 0);
        assert_eq!(prepared.gpu_path_fills[1].coverage_offset, [21.0, -40.0]);

        assert_eq!(prepared.path_draws.len(), 2);
        assert_eq!(prepared.path_draws[0].scissor, PxRect::new(0, 0, 50, 40));
        assert!(!prepared.path_draws[0].even_odd);
        assert_eq!(prepared.path_draws[1].scissor, PxRect::new(51, 0, 50, 45));
        assert!(prepared.path_draws[1].even_odd);

        assert_eq!(
            prepared.path_vertices_xy,
            vec![
                // Path 0: 2.0 * (12 + x) + 10 - 34 = 2x; 2.0 * (14 + y) + 15 - 43 = 2y
                [0.0, 0.0],
                [50.0, 10.0],
                [20.0, 40.0],
                // Path 1: 2.0 * (5 + x) + 10 + 21 = 41 + 2x; 2.0 * (10 + y) + 15 - 40 = -5 + 2y
                [41.0, -5.0],
                [101.0, -5.0],
                [71.0, 45.0],
            ]
        );
    }

    #[test]
    fn quad_classification_and_primitive_rank_match_protocol_schema() {
        let clips = [ClipRect {
            bounds: [0.0, 0.0, 800.0, 600.0],
            corner_radii: [0.0; 4],
            transform: [1.0, 0.0, 0.0],
            clip_flags: 0,
        }];
        let opaque_quad = Quad {
            bounds: [10.0, 20.0, 100.0, 50.0],
            background: [0.2, 0.4, 0.6, 1.0],
            ..Quad::default()
        };
        assert_eq!(classify_quad(&opaque_quad, &clips), QuadDrawMode::Opaque);

        let translucent_quad = Quad {
            background: [0.2, 0.4, 0.6, 0.5],
            ..opaque_quad
        };
        assert_eq!(
            classify_quad(&translucent_quad, &clips),
            QuadDrawMode::Simple
        );

        let transparent_quad = Quad {
            background: [0.0, 0.0, 0.0, 0.0],
            ..opaque_quad
        };
        assert_eq!(classify_quad(&transparent_quad, &clips), QuadDrawMode::Skip);

        let large_rounded_quad = Quad {
            bounds: [0.0, 0.0, 200.0, 200.0],
            background: [1.0, 1.0, 1.0, 1.0],
            corner_radii: [8.0; 4],
            ..Quad::default()
        };
        assert_eq!(
            classify_quad(&large_rounded_quad, &clips),
            QuadDrawMode::Split {
                interior_opaque: true,
                skip_interior: false,
            }
        );

        use std::collections::BTreeMap;

        let schema = include_str!("../../../protocol/schema.toml");
        let section_start = schema
            .find("[enums.prim_rank]")
            .expect("schema.toml must define [enums.prim_rank]");
        let section = &schema[section_start..];
        let section_end = section[1..]
            .find("\n[")
            .map_or(section.len(), |offset| offset + 1);
        let prim_rank_block = &section[..section_end];

        let mut schema_ranks = BTreeMap::new();
        for raw_line in prim_rank_block.lines().skip(1) {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (key, raw_value) = line
                .split_once('=')
                .unwrap_or_else(|| panic!("invalid [enums.prim_rank] entry: `{raw_line}`"));
            let parsed_value: u64 = raw_value.trim().parse().unwrap_or_else(|error| {
                panic!("invalid [enums.prim_rank] integer in `{raw_line}`: {error}")
            });
            let previous = schema_ranks.insert(key.trim().to_string(), parsed_value);
            assert!(
                previous.is_none(),
                "duplicate key `{}` in [enums.prim_rank]",
                key.trim()
            );
        }

        let rust_ranks: BTreeMap<String, u64> = [
            ("Shadow", PrimitiveKind::Shadow),
            ("Quad", PrimitiveKind::Quad),
            ("Underline", PrimitiveKind::Underline),
            ("MonoSprite", PrimitiveKind::MonoSprite),
            ("PolySprite", PrimitiveKind::PolySprite),
            ("Layer", PrimitiveKind::Layer),
            ("PathFill", PrimitiveKind::Path),
        ]
        .into_iter()
        .map(|(name, kind)| (String::from(name), u64::from(kind.rank())))
        .collect();
        assert_eq!(rust_ranks.len(), PrimitiveKind::COUNT);
        assert_eq!(
            rust_ranks, schema_ranks,
            "PrimitiveKind::rank() must bidirectionally match protocol/schema.toml [enums.prim_rank]"
        );
    }

    #[test]
    fn premultiply_rgba8_matches_rounded_alpha_convention() {
        let source: [u8; 20] = [
            255, 128, 64, 0, // alpha = 0 -> zeroed RGB
            255, 128, 64, 255, // alpha = 255 -> exact identity
            200, 100, 50, 128, // ~50% alpha with +127 rounding
            127, 128, 255, 1, // low-alpha rounding threshold: 127->0, 128->1, 255->1
            255, 255, 255, 127, // 127/255 white -> 127
        ];
        let mut destination = [0xAAu8; 20];
        premultiply_rgba8_into(&source, &mut destination);

        assert_eq!(&destination[0..4], &[0, 0, 0, 0]);
        assert_eq!(&destination[4..8], &[255, 128, 64, 255]);
        assert_eq!(
            &destination[8..12],
            &[
                ((200u16 * 128 + 127) / 255) as u8, // 100
                ((100u16 * 128 + 127) / 255) as u8, // 50
                ((50u16 * 128 + 127) / 255) as u8,  // 25
                128,
            ]
        );
        assert_eq!(&destination[12..16], &[0, 1, 1, 1]);
        assert_eq!(&destination[16..20], &[127, 127, 127, 127]);
    }
}

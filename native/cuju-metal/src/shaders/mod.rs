// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: this module embeds MSL generated from the Fuju-derived WGSL shaders
// (`shaders/wgsl/cuju.wgsl` and `storage.wgsl`) and ports `compute_blur_taps`,
// `TARGET_GRANULARITY`, `TARGET_IDLE_FRAMES`, and `align_target_dim` (from
// `MetalRenderer.BlurTaps`, `TargetGranularity`, `TargetIdleFrames`, and `AcquireTarget` in
// `src/Fuju.Apple/Metal/MetalRenderer.cs`), and `PrimitiveKind::rank` (from
// `src/Fuju/Graphics/Scene.cs`) of Fuju (https://github.com/eimsound/Fuju; Fuju's NOTICE reads
// "Fuju / Copyright 2026 Tryanks"). These derived and ported portions are modified by the Cuju
// contributors and remain under the Apache License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other
// code in this module is offered under the MIT License. See `NOTICE` and sections 1.1 and 1.5 of
// `THIRD-PARTY-NOTICES.md`.

//! Build-time generated Metal 2.3+ MSL shader source, deterministic resource binding table,
//! uniform & 256-byte-aligned ring buffer layouts, Gaussian blur tap generator, CPU-side scene
//! batching & quad fast-path classification, and RGBA8 premultiplication shared by `cuju-macos`
//! and `cuju-ios`.

mod scene;
#[cfg(test)]
mod tests;

use core::mem::{offset_of, size_of};

use bytemuck::{Pod, Zeroable};
use cuju_platform::{
    ClipRect, GpuPathFill, LayerComposite, MonoSprite, PathFill, PolySprite, Quad, Shadow,
    Underline,
};

pub use cuju_platform::{PATH_FILL_RULE_EVEN_ODD, PATH_FILL_RULE_NONZERO};
pub use scene::{
    DrawBatch, LayerPlan, PathCoverageDraw, PreparedScene, QuadDrawMode, classify_quad,
};

/// Build-time generated Metal 2.3+ shading language source translated from
/// `shaders/wgsl/cuju.wgsl` + `shaders/wgsl/storage.wgsl` via `naga`.
pub const GENERATED_MSL: &str = include_str!(concat!(env!("OUT_DIR"), "/cuju.metal"));

/// Precompiled `.metallib` bytecode when built on a macOS host with `xcrun metal` / `metallib`.
#[cfg(cuju_has_metallib)]
pub const GENERATED_METALLIB: Option<&[u8]> =
    Some(include_bytes!(concat!(env!("OUT_DIR"), "/cuju.metallib")));

/// Precompiled `.metallib` is absent on non-macOS hosts; runtime compiles [`GENERATED_MSL`].
#[cfg(not(cuju_has_metallib))]
pub const GENERATED_METALLIB: Option<&[u8]> = None;

/// Maximum bilinear taps supported by `BlurUniforms` (matches `max_blur_taps` in `cuju.wgsl`).
pub const MAX_BLUR_TAPS: usize = 32;

/// Metal constant/storage buffer offset alignment requirement (256 bytes).
pub const METAL_BUFFER_ALIGNMENT: usize = 256;

/// Alias for [`METAL_BUFFER_ALIGNMENT`] used by `cuju-ios`.
pub const BUFFER_ALIGNMENT: usize = METAL_BUFFER_ALIGNMENT;

/// Staging upload alignment for `copyFromBuffer:toTexture:` (16 bytes).
pub const STAGING_ALIGNMENT: usize = 16;

/// Number of frames allowed in flight simultaneously in the Metal ring buffer.
pub const FRAMES_IN_FLIGHT: usize = 3;

/// Minimum initial allocation size for a per-frame Metal instance or staging buffer (64 KiB).
pub const MIN_FRAME_BUFFER_BYTES: usize = 64 * 1024;

/// Alias for [`MIN_FRAME_BUFFER_BYTES`] used by `cuju-ios`.
pub const MIN_BUFFER_CAPACITY: usize = MIN_FRAME_BUFFER_BYTES;

/// Offscreen layer & blur pool texture dimensions round up to multiples of 64 pixels.
pub const TARGET_GRANULARITY: u32 = 64;

/// Idle frame threshold before unused pooled offscreen targets are reclaimed.
pub const TARGET_IDLE_FRAMES: u64 = 120;

/// Deterministic Metal resource slot assignments matching `native/cuju-metal/build.rs`.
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

// Flat binding constants preserved for downstream compatibility.
pub const BUFFER_INDEX_UNIFORMS: usize = bindings::BUFFER_UNIFORMS;
pub const BUFFER_INDEX_QUADS: usize = bindings::BUFFER_QUADS;
pub const BUFFER_INDEX_MONO_SPRITES: usize = bindings::BUFFER_MONO_SPRITES;
pub const BUFFER_INDEX_CLIPS: usize = bindings::BUFFER_CLIPS;
pub const BUFFER_INDEX_SHADOWS: usize = bindings::BUFFER_SHADOWS;
pub const BUFFER_INDEX_UNDERLINES: usize = bindings::BUFFER_UNDERLINES;
pub const BUFFER_INDEX_POLY_SPRITES: usize = bindings::BUFFER_POLY_SPRITES;
pub const BUFFER_INDEX_COMPOSITES: usize = bindings::BUFFER_COMPOSITES;
pub const BUFFER_INDEX_COMPOSITE_UNIFORMS: usize = bindings::BUFFER_COMPOSITE_UNIFORMS;
pub const BUFFER_INDEX_BLUR_UNIFORMS: usize = bindings::BUFFER_BLUR_UNIFORMS;
pub const BUFFER_INDEX_PATHS: usize = bindings::BUFFER_PATHS;
pub const BUFFER_INDEX_PATH_VERTICES: usize = bindings::BUFFER_PATH_VERTICES;
pub const BUFFER_INDEX_SIZES: usize = bindings::BUFFER_MSL_SIZES;

pub const TEXTURE_INDEX_BOUND: usize = bindings::TEXTURE_BOUND;
pub const TEXTURE_INDEX_PATH_COVERAGE: usize = bindings::TEXTURE_PATH_COVERAGE;
pub const TEXTURE_INDEX_PATH_PICTURES: usize = bindings::TEXTURE_PATH_PICTURES;
pub const TEXTURE_INDEX_BACKDROP: usize = bindings::TEXTURE_BACKDROP;

pub const SAMPLER_INDEX_LINEAR: usize = bindings::SAMPLER_LINEAR;

/// Complete inventory of all 26 vertex and fragment entry points emitted into [`GENERATED_MSL`].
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

/// Rounds `value` up to the next multiple of `alignment` (power of two).
#[inline]
pub const fn align_up(value: usize, alignment: usize) -> usize {
    let mask = alignment - 1;
    (value + mask) & !mask
}

/// Rounds `size` up to the next multiple of [`METAL_BUFFER_ALIGNMENT`] (256 bytes).
#[inline]
pub const fn align_up_256(size: usize) -> usize {
    align_up(size, METAL_BUFFER_ALIGNMENT)
}

/// Rounds a target texture dimension up to [`TARGET_GRANULARITY`] (64 pixels), clamped to
/// `max_dimension`.
#[inline]
pub fn align_target_dim(dimension: u32, max_dimension: u32) -> u32 {
    let clamped_max = max_dimension.max(1);
    let wanted = dimension.max(1);
    let rounded = wanted.saturating_add(TARGET_GRANULARITY - 1) / TARGET_GRANULARITY
        * TARGET_GRANULARITY;
    rounded.min(clamped_max).max(1)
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

    pub const ALL: [Self; Self::COUNT] = [
        Self::Quad,
        Self::MonoSprite,
        Self::Shadow,
        Self::Underline,
        Self::PolySprite,
        Self::Layer,
        Self::Path,
    ];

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
            let reserved_bytes = count.max(1).saturating_mul(element_size);
            cursor = align_up_256(cursor.saturating_add(reserved_bytes));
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

    /// Computes a [`FrameBufferLayout`] directly from a [`PreparedScene`].
    pub fn for_prepared(prepared: &PreparedScene) -> Self {
        Self::compute(
            prepared.quads.len(),
            prepared.monochrome_sprites.len(),
            prepared.clips.len(),
            prepared.shadows.len(),
            prepared.underlines.len(),
            prepared.polychrome_sprites.len(),
            prepared.layers.len(),
            prepared.gpu_path_fills.len(),
        )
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

    /// Computes a power-of-two / 256B-aligned capacity growth target for a ring buffer slot.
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
    if !sigma.is_finite() || sigma <= 1e-4 {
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

/// Copies straight-alpha `RGBA8` pixels from `source` into `destination` as premultiplied `RGBA8`,
/// using exact integer rounding `((channel * alpha + 127) / 255) as u8` matching `VulkanRenderer`
/// and `SoftwareRenderer`.
pub fn premultiply_rgba8_into(source: &[u8], destination: &mut [u8]) {
    let pixel_count = source.len().min(destination.len()) / 4;
    let byte_length = pixel_count * 4;
    let (source_pixels, _) = source[..byte_length].as_chunks::<4>();
    let (destination_pixels, _) = destination[..byte_length].as_chunks_mut::<4>();
    for (source_pixel, destination_pixel) in source_pixels.iter().zip(destination_pixels.iter_mut())
    {
        let alpha = source_pixel[3];
        if alpha == 255 {
            *destination_pixel = *source_pixel;
        } else if alpha == 0 {
            *destination_pixel = [0, 0, 0, 0];
        } else {
            let alpha_u16 = u16::from(alpha);
            destination_pixel[0] = ((u16::from(source_pixel[0]) * alpha_u16 + 127) / 255) as u8;
            destination_pixel[1] = ((u16::from(source_pixel[1]) * alpha_u16 + 127) / 255) as u8;
            destination_pixel[2] = ((u16::from(source_pixel[2]) * alpha_u16 + 127) / 255) as u8;
            destination_pixel[3] = alpha;
        }
    }
}

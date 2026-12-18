//! Uniform blocks shared with `cuju.wgsl` and their layout assertions.

use bytemuck::{Pod, Zeroable};

/// Maximum bilinear taps supported by `BlurUniforms` (matches `max_blur_taps` in `cuju.wgsl`).
pub const MAX_BLUR_TAPS: usize = 32;

/// Per-pass uniform block matching `struct Uniforms` in `cuju.wgsl` (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Uniforms {
    pub viewport: [f32; 2],
    pub clip_count: u32,
    pub reserved: u32,
    pub origin: [f32; 2],
    pub reserved1: [f32; 2],
}

/// Per-composite uniform block matching `struct CompositeUniforms` in `cuju.wgsl` (48 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct CompositeUniforms {
    pub content_rect: [f32; 4],
    pub backdrop_rect: [f32; 4],
    pub backdrop_size: [f32; 2],
    pub reserved: [f32; 2],
}

/// Blur / downsample / fill uniform block matching `struct BlurUniforms` in `cuju.wgsl` (560 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct BlurUniforms {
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
};

//! POD GPU primitive structs uploaded verbatim to the shaders.

use bytemuck::{Pod, Zeroable};

/// Virtual font texture sentinel for regular-weight (`400`) glyph runs emitted by Clever core.
///
/// Never returned by [`crate::Renderer::create_texture`] (which allocates sequential IDs from `1`).
pub const VIRTUAL_FONT_TEX_REGULAR: u32 = 0xFFFF_0001;

/// Virtual font texture sentinel for bold-weight (`700`) glyph runs emitted by Clever core.
///
/// Never returned by [`crate::Renderer::create_texture`] (which allocates sequential IDs from `1`).
pub const VIRTUAL_FONT_TEX_BOLD: u32 = 0xFFFF_0002;

/// Virtual font texture sentinel for regular-weight (`400`) monospace glyph runs emitted by Clever core.
///
/// Never returned by [`crate::Renderer::create_texture`] (which allocates sequential IDs from `1`).
pub const VIRTUAL_FONT_TEX_MONO_REGULAR: u32 = 0xFFFF_0003;

/// Virtual font texture sentinel for bold-weight (`700`) monospace glyph runs emitted by Clever core.
///
/// Never returned by [`crate::Renderer::create_texture`] (which allocates sequential IDs from `1`).
pub const VIRTUAL_FONT_TEX_MONO_BOLD: u32 = 0xFFFF_0004;

/// Wire [`PathFill::fill_rule`] value selecting the non-zero winding fill rule (default).
pub const PATH_FILL_RULE_NONZERO: u32 = 0;

/// Wire [`PathFill::fill_rule`] bit flag selecting the even-odd fill rule.
pub const PATH_FILL_RULE_EVEN_ODD: u32 = 1 << 1;

/// 48-byte GPU clip entry matching `ClipRect` in `Fuju.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ClipRect {
    pub bounds: [f32; 4],
    pub corner_radii: [f32; 4],
    pub transform: [f32; 3],
    pub clip_flags: u32,
}

/// 96-byte GPU filled/bordered rounded rectangle matching `Quad` in `Fuju.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Quad {
    pub order: u32,
    pub clip: u32,
    pub layer: u32,
    pub reserved1: u32,
    pub bounds: [f32; 4],
    pub background: [f32; 4],
    pub border_color: [f32; 4],
    pub corner_radii: [f32; 4],
    pub border_widths: [f32; 4],
}

/// 112-byte GPU Gaussian drop/inset shadow primitive matching `Shadow` in `Fuju.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Shadow {
    pub order: u32,
    pub clip: u32,
    pub layer: u32,
    pub inset: u32,
    pub bounds: [f32; 4],
    pub corner_radii: [f32; 4],
    pub shape_bounds: [f32; 4],
    pub shape_radii: [f32; 4],
    pub color: [f32; 4],
    pub sigma: f32,
    pub reserved0: u32,
    pub reserved1: u32,
    pub reserved2: u32,
}

/// 64-byte GPU straight or wavy underline primitive matching `Underline` in `Fuju.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Underline {
    pub order: u32,
    pub clip: u32,
    pub wavy: u32,
    pub layer: u32,
    pub bounds: [f32; 4],
    pub color: [f32; 4],
    pub thickness: f32,
    pub amplitude: f32,
    pub wavelength: f32,
    pub reserved0: u32,
}

/// 64-byte GPU single-channel coverage mask sprite matching `MonoSprite` in `Fuju.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct MonoSprite {
    pub order: u32,
    pub clip: u32,
    pub texture_id: u32,
    pub layer: u32,
    pub bounds: [f32; 4],
    pub color: [f32; 4],
    pub source: [f32; 4],
}

/// 96-byte GPU full-color premultiplied sprite matching `PolySprite` in `Fuju.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct PolySprite {
    pub order: u32,
    pub clip: u32,
    pub texture_id: u32,
    pub layer: u32,
    pub bounds: [f32; 4],
    pub source: [f32; 4],
    pub corner_radii: [f32; 4],
    pub tint: [f32; 4],
    pub nearest: u32,
    pub reserved0: u32,
    pub reserved1: u32,
    pub reserved2: u32,
}

/// 80-byte GPU offscreen layer composite matching `LayerComposite` in `Fuju.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct LayerComposite {
    pub order: u32,
    pub clip: u32,
    pub layer: u32,
    pub source: u32,
    pub bounds: [f32; 4],
    pub corner_radii: [f32; 4],
    pub content_bounds: [f32; 4],
    pub opacity: f32,
    pub backdrop_sigma: f32,
    pub flags: u32,
    pub reserved0: u32,
}

impl LayerComposite {
    /// Confines the composited output to `bounds` and `corner_radii`.
    pub const SHAPE_FLAG: u32 = 1;
    /// Reads and optionally blurs the enclosing layer's backdrop.
    pub const BACKDROP_FLAG: u32 = 2;
}

/// 56-byte CPU-to-host vector path fill wire record (`PathFillCmd` in Clever).
///
/// The renderer transforms this into a dedicated 64-byte GPU SSBO struct ([`GpuPathFill`],
/// matching `struct PathFill` in `shaders/wgsl/cuju.wgsl`) after coverage packing.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct PathFill {
    pub order: u32,
    pub clip: u32,
    pub vertex_count: u32,
    pub layer: u32,
    pub bounds: [f32; 4],
    pub color: [f32; 4],
    pub fill_rule: u32,
    pub vertex_start: u32,
}

/// 64-byte GPU SSBO vector path fill primitive matching `struct PathFill` in `shaders/wgsl/cuju.wgsl`.
///
/// Produced during scene preparation from read-only wire [`PathFill`] records plus coverage atlas
/// packing results; never transmitted over the CPU-to-host scene wire stream.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuPathFill {
    pub order: u32,
    pub clip: u32,
    /// Packed output vertex count (`0` when culled/invisible); unused by `shaders/wgsl/cuju.wgsl`.
    pub piece_count: u32,
    pub layer: u32,
    pub bounds: [f32; 4],
    pub color: [f32; 4],
    pub is_color: u32,
    pub coverage_layer: u32,
    pub coverage_offset: [f32; 2],
}

/// 16-byte triangle vertex used by vector path coverage passes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct PathVertex {
    pub x: f32,
    pub y: f32,
    pub u: f32,
    pub v: f32,
}

/// 16-byte device-pixel damage rectangle for incremental presentation.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct DamageRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

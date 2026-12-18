//! Compile-time size, alignment, and offset assertions for the scene structs.

use super::codec::SceneHeader;
use super::frame::FrameHeader;
use super::primitives::{
    ClipRect, DamageRect, GpuPathFill, LayerComposite, MonoSprite, PathFill, PathVertex,
    PolySprite, Quad, Shadow, Underline,
};

// Compile-time layout assertions matching the frozen binary wire contract and `Fuju.wgsl`.
const _: () = {
    use core::mem::{align_of, offset_of, size_of};

    assert!(size_of::<FrameHeader>() == 64);
    assert!(align_of::<FrameHeader>() == 8);
    assert!(offset_of!(FrameHeader, frame_id) == 0);
    assert!(offset_of!(FrameHeader, next_frame_delay_ms) == 8);
    assert!(offset_of!(FrameHeader, protocol_version) == 16);
    assert!(offset_of!(FrameHeader, render_mode) == 20);
    assert!(offset_of!(FrameHeader, flags) == 24);
    assert!(offset_of!(FrameHeader, clear_color_rgba8) == 28);
    assert!(offset_of!(FrameHeader, clip_count) == 32);
    assert!(offset_of!(FrameHeader, quad_count) == 36);
    assert!(offset_of!(FrameHeader, shadow_count) == 40);
    assert!(offset_of!(FrameHeader, underline_count) == 44);
    assert!(offset_of!(FrameHeader, mono_sprite_count) == 48);
    assert!(offset_of!(FrameHeader, poly_sprite_count) == 52);
    assert!(offset_of!(FrameHeader, layer_count) == 56);
    assert!(offset_of!(FrameHeader, path_fill_count) == 60);

    assert!(size_of::<SceneHeader>() == 64);
    assert!(align_of::<SceneHeader>() == 4);
    assert!(offset_of!(SceneHeader, magic) == 0);
    assert!(offset_of!(SceneHeader, version) == 4);
    assert!(offset_of!(SceneHeader, clip_count) == 8);
    assert!(offset_of!(SceneHeader, quad_count) == 12);
    assert!(offset_of!(SceneHeader, shadow_count) == 16);
    assert!(offset_of!(SceneHeader, underline_count) == 20);
    assert!(offset_of!(SceneHeader, mono_sprite_count) == 24);
    assert!(offset_of!(SceneHeader, poly_sprite_count) == 28);
    assert!(offset_of!(SceneHeader, layer_count) == 32);
    assert!(offset_of!(SceneHeader, path_fill_count) == 36);
    assert!(offset_of!(SceneHeader, path_vertex_count) == 40);
    assert!(offset_of!(SceneHeader, damage_rect_count) == 44);
    assert!(offset_of!(SceneHeader, reserved) == 48);

    assert!(size_of::<ClipRect>() == 48);
    assert!(align_of::<ClipRect>() == 4);
    assert!(offset_of!(ClipRect, bounds) == 0);
    assert!(offset_of!(ClipRect, corner_radii) == 16);
    assert!(offset_of!(ClipRect, transform) == 32);
    assert!(offset_of!(ClipRect, clip_flags) == 44);

    assert!(size_of::<Quad>() == 96);
    assert!(align_of::<Quad>() == 4);
    assert!(offset_of!(Quad, order) == 0);
    assert!(offset_of!(Quad, clip) == 4);
    assert!(offset_of!(Quad, layer) == 8);
    assert!(offset_of!(Quad, reserved1) == 12);
    assert!(offset_of!(Quad, bounds) == 16);
    assert!(offset_of!(Quad, background) == 32);
    assert!(offset_of!(Quad, border_color) == 48);
    assert!(offset_of!(Quad, corner_radii) == 64);
    assert!(offset_of!(Quad, border_widths) == 80);

    assert!(size_of::<Shadow>() == 112);
    assert!(align_of::<Shadow>() == 4);
    assert!(offset_of!(Shadow, order) == 0);
    assert!(offset_of!(Shadow, clip) == 4);
    assert!(offset_of!(Shadow, layer) == 8);
    assert!(offset_of!(Shadow, inset) == 12);
    assert!(offset_of!(Shadow, bounds) == 16);
    assert!(offset_of!(Shadow, corner_radii) == 32);
    assert!(offset_of!(Shadow, shape_bounds) == 48);
    assert!(offset_of!(Shadow, shape_radii) == 64);
    assert!(offset_of!(Shadow, color) == 80);
    assert!(offset_of!(Shadow, sigma) == 96);
    assert!(offset_of!(Shadow, reserved0) == 100);
    assert!(offset_of!(Shadow, reserved1) == 104);
    assert!(offset_of!(Shadow, reserved2) == 108);

    assert!(size_of::<Underline>() == 64);
    assert!(align_of::<Underline>() == 4);
    assert!(offset_of!(Underline, order) == 0);
    assert!(offset_of!(Underline, clip) == 4);
    assert!(offset_of!(Underline, wavy) == 8);
    assert!(offset_of!(Underline, layer) == 12);
    assert!(offset_of!(Underline, bounds) == 16);
    assert!(offset_of!(Underline, color) == 32);
    assert!(offset_of!(Underline, thickness) == 48);
    assert!(offset_of!(Underline, amplitude) == 52);
    assert!(offset_of!(Underline, wavelength) == 56);
    assert!(offset_of!(Underline, reserved0) == 60);

    assert!(size_of::<MonoSprite>() == 64);
    assert!(align_of::<MonoSprite>() == 4);
    assert!(offset_of!(MonoSprite, order) == 0);
    assert!(offset_of!(MonoSprite, clip) == 4);
    assert!(offset_of!(MonoSprite, texture_id) == 8);
    assert!(offset_of!(MonoSprite, layer) == 12);
    assert!(offset_of!(MonoSprite, bounds) == 16);
    assert!(offset_of!(MonoSprite, color) == 32);
    assert!(offset_of!(MonoSprite, source) == 48);

    assert!(size_of::<PolySprite>() == 96);
    assert!(align_of::<PolySprite>() == 4);
    assert!(offset_of!(PolySprite, order) == 0);
    assert!(offset_of!(PolySprite, clip) == 4);
    assert!(offset_of!(PolySprite, texture_id) == 8);
    assert!(offset_of!(PolySprite, layer) == 12);
    assert!(offset_of!(PolySprite, bounds) == 16);
    assert!(offset_of!(PolySprite, source) == 32);
    assert!(offset_of!(PolySprite, corner_radii) == 48);
    assert!(offset_of!(PolySprite, tint) == 64);
    assert!(offset_of!(PolySprite, nearest) == 80);
    assert!(offset_of!(PolySprite, reserved0) == 84);
    assert!(offset_of!(PolySprite, reserved1) == 88);
    assert!(offset_of!(PolySprite, reserved2) == 92);

    assert!(size_of::<LayerComposite>() == 80);
    assert!(align_of::<LayerComposite>() == 4);
    assert!(offset_of!(LayerComposite, order) == 0);
    assert!(offset_of!(LayerComposite, clip) == 4);
    assert!(offset_of!(LayerComposite, layer) == 8);
    assert!(offset_of!(LayerComposite, source) == 12);
    assert!(offset_of!(LayerComposite, bounds) == 16);
    assert!(offset_of!(LayerComposite, corner_radii) == 32);
    assert!(offset_of!(LayerComposite, content_bounds) == 48);
    assert!(offset_of!(LayerComposite, opacity) == 64);
    assert!(offset_of!(LayerComposite, backdrop_sigma) == 68);
    assert!(offset_of!(LayerComposite, flags) == 72);
    assert!(offset_of!(LayerComposite, reserved0) == 76);

    assert!(size_of::<PathFill>() == 56);
    assert!(align_of::<PathFill>() == 4);
    assert!(offset_of!(PathFill, order) == 0);
    assert!(offset_of!(PathFill, clip) == 4);
    assert!(offset_of!(PathFill, vertex_count) == 8);
    assert!(offset_of!(PathFill, layer) == 12);
    assert!(offset_of!(PathFill, bounds) == 16);
    assert!(offset_of!(PathFill, color) == 32);
    assert!(offset_of!(PathFill, fill_rule) == 48);
    assert!(offset_of!(PathFill, vertex_start) == 52);

    assert!(size_of::<GpuPathFill>() == 64);
    assert!(align_of::<GpuPathFill>() == 4);
    assert!(offset_of!(GpuPathFill, order) == 0);
    assert!(offset_of!(GpuPathFill, clip) == 4);
    assert!(offset_of!(GpuPathFill, piece_count) == 8);
    assert!(offset_of!(GpuPathFill, layer) == 12);
    assert!(offset_of!(GpuPathFill, bounds) == 16);
    assert!(offset_of!(GpuPathFill, color) == 32);
    assert!(offset_of!(GpuPathFill, is_color) == 48);
    assert!(offset_of!(GpuPathFill, coverage_layer) == 52);
    assert!(offset_of!(GpuPathFill, coverage_offset) == 56);

    assert!(size_of::<PathVertex>() == 16);
    assert!(align_of::<PathVertex>() == 4);
    assert!(offset_of!(PathVertex, x) == 0);
    assert!(offset_of!(PathVertex, y) == 4);
    assert!(offset_of!(PathVertex, u) == 8);
    assert!(offset_of!(PathVertex, v) == 12);

    assert!(size_of::<DamageRect>() == 16);
    assert!(align_of::<DamageRect>() == 4);
    assert!(offset_of!(DamageRect, x) == 0);
    assert!(offset_of!(DamageRect, y) == 4);
    assert!(offset_of!(DamageRect, width) == 8);
    assert!(offset_of!(DamageRect, height) == 12);
};

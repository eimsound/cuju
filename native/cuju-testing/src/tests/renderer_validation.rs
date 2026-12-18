//! Software renderer input validation, texture lifecycle, and layer isolation.

use cuju_platform::{
    ClipRect, LayerComposite, MonoSprite, PathFill, PathVertex, PlatformError, PolySprite, Quad,
    Renderer, SceneData, Shadow, SurfaceSize, TextureFormat, TextureId, Underline,
};

use crate::SoftwareRenderer;
use crate::tests::support::identity_clip;

#[test]
fn software_renderer_texture_validation_and_id_reuse() {
    let mut software = SoftwareRenderer::new(64);
    assert_eq!(software.max_texture_size(), 64);
    assert!(!software.supports_mipmaps());

    // Invalid dimensions rejected
    assert!(
        software
            .create_texture(
                SurfaceSize {
                    width: 0,
                    height: 8
                },
                TextureFormat::Alpha8,
                false
            )
            .is_err()
    );
    assert!(
        software
            .create_texture(
                SurfaceSize {
                    width: 128,
                    height: 8,
                },
                TextureFormat::Alpha8,
                false,
            )
            .is_err()
    );

    let first_texture = software
        .create_texture(
            SurfaceSize {
                width: 4,
                height: 4,
            },
            TextureFormat::Rgba8Premultiplied,
            false,
        )
        .unwrap();
    // Out-of-bounds update rejected
    assert!(
        software
            .update_texture(first_texture, 3, 0, 2, 2, &[0u8; 16])
            .is_err()
    );
    // Too-small pixel slice rejected
    assert!(
        software
            .update_texture(first_texture, 0, 0, 2, 2, &[0u8; 8])
            .is_err()
    );
    // Destroy & double-destroy check
    software.destroy_texture(first_texture).unwrap();
    assert!(software.destroy_texture(first_texture).is_err());
    // Reuse freed slot
    let second_texture = software
        .create_texture(
            SurfaceSize {
                width: 4,
                height: 4,
            },
            TextureFormat::Alpha8,
            false,
        )
        .unwrap();
    assert_eq!(first_texture, second_texture);
}

#[test]
fn software_renderer_malformed_inputs_and_edge_cases() {
    let mut software = SoftwareRenderer::default();
    let size = SurfaceSize {
        width: 48,
        height: 48,
    };
    let clear = [0.0, 0.0, 0.0, 1.0];

    let (alpha_texture, mut pixels) =
        assert_alpha8_poly_sprite_samples_red_only(&mut software, size, clear);
    assert_malformed_primitives_paint_nothing(
        &mut software,
        alpha_texture,
        size,
        clear,
        &mut pixels,
    );
    assert_huge_viewport_spanning_triangle_rasterizes(&mut software, size, clear, &mut pixels);
    assert_resize_byte_length_overflow_is_rejected();
}

fn assert_alpha8_poly_sprite_samples_red_only(
    software: &mut SoftwareRenderer,
    size: SurfaceSize,
    clear: [f32; 4],
) -> (TextureId, Vec<u8>) {
    // 1. PolySprite sampling an Alpha8 texture (nearest + linear) must not OOB-panic
    //    and must match Vulkan R8_UNORM semantics: (r, 0.0, 0.0, 1.0).
    let alpha_texture = software
        .create_texture(
            SurfaceSize {
                width: 4,
                height: 4,
            },
            TextureFormat::Alpha8,
            false,
        )
        .unwrap();
    software
        .update_texture(alpha_texture, 0, 0, 4, 4, &[200u8; 16])
        .unwrap();

    let alpha_polychrome_scene = SceneData {
        clips: vec![identity_clip(48.0, 48.0)],
        polychrome_sprites: vec![
            PolySprite {
                order: 1,
                clip: 0,
                texture_id: alpha_texture.0,
                layer: 0,
                bounds: [4.0, 4.0, 16.0, 16.0],
                source: [0.0, 0.0, 4.0, 4.0],
                corner_radii: [0.0; 4],
                tint: [1.0, 1.0, 1.0, 1.0],
                nearest: 1,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
            PolySprite {
                order: 2,
                clip: 0,
                texture_id: alpha_texture.0,
                layer: 0,
                bounds: [24.0, 4.0, 16.0, 16.0],
                source: [0.0, 0.0, 4.0, 4.0],
                corner_radii: [0.0; 4],
                tint: [1.0, 1.0, 1.0, 1.0],
                nearest: 0,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
        ],
        ..Default::default()
    };
    let mut pixels = vec![0u8; (size.width * size.height * 4) as usize];
    software
        .render_to_pixels(&alpha_polychrome_scene, size, clear, &mut pixels)
        .unwrap();
    let sample_nearest = ((10 * size.width + 10) * 4) as usize;
    let sample_linear = ((10 * size.width + 30) * 4) as usize;
    assert_eq!(
        &pixels[sample_nearest..sample_nearest + 4],
        &[200, 0, 0, 255]
    );
    assert_eq!(&pixels[sample_linear..sample_linear + 4], &[200, 0, 0, 255]);
    (alpha_texture, pixels)
}

fn assert_malformed_primitives_paint_nothing(
    software: &mut SoftwareRenderer,
    alpha_texture: TextureId,
    size: SurfaceSize,
    clear: [f32; 4],
    pixels: &mut [u8],
) {
    let clear_pixel = [0u8, 0, 0, 255];

    // 2. Non-finite bounds, source, clip.bounds, clip.transform, backdrop_sigma, and
    //    huge/non-finite PathVertex coordinates must all be skipped cleanly without panicking
    //    or corrupting the framebuffer.
    let rgba_texture = software
        .create_texture(
            SurfaceSize {
                width: 4,
                height: 4,
            },
            TextureFormat::Rgba8Premultiplied,
            false,
        )
        .unwrap();
    software
        .update_texture(rgba_texture, 0, 0, 4, 4, &[255u8; 64])
        .unwrap();

    let malformed_scene = malformed_scene(alpha_texture, rgba_texture);

    software
        .render_to_pixels(&malformed_scene, size, clear, pixels)
        .unwrap();
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| *pixel == clear_pixel),
        "malformed primitives must not paint over the clear background"
    );
}

/// Every primitive here is non-finite, out of range, or off-viewport.
fn malformed_scene(alpha_texture: TextureId, rgba_texture: TextureId) -> SceneData {
    SceneData {
        clips: malformed_clips(),
        quads: malformed_quads(),
        shadows: vec![Shadow {
            order: 4,
            clip: 0,
            layer: 0,
            inset: 0,
            bounds: [4.0, 4.0, f32::INFINITY, 20.0],
            corner_radii: [0.0; 4],
            shape_bounds: [4.0, 4.0, 20.0, 20.0],
            shape_radii: [0.0; 4],
            color: [1.0, 1.0, 1.0, 1.0],
            sigma: f32::NAN,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        underlines: vec![Underline {
            order: 5,
            clip: 0,
            wavy: 1,
            layer: 0,
            bounds: [0.0, f32::NEG_INFINITY, 20.0, 4.0],
            color: [1.0, 1.0, 0.0, 1.0],
            thickness: 2.0,
            amplitude: 1.0,
            wavelength: 8.0,
            reserved0: 0,
        }],
        monochrome_sprites: vec![MonoSprite {
            order: 6,
            clip: 0,
            texture_id: alpha_texture.0,
            layer: 0,
            bounds: [4.0, 4.0, 16.0, 16.0],
            color: [1.0, 1.0, 1.0, 1.0],
            source: [f32::NAN, 0.0, 4.0, 4.0],
        }],
        polychrome_sprites: vec![PolySprite {
            order: 7,
            clip: 0,
            texture_id: rgba_texture.0,
            layer: 0,
            bounds: [4.0, 4.0, 16.0, 16.0],
            source: [0.0, f32::INFINITY, 4.0, 4.0],
            corner_radii: [0.0; 4],
            tint: [1.0; 4],
            nearest: 0,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        path_fills: malformed_path_fills(),
        path_vertices: malformed_path_vertices(),
        layers: malformed_backdrop_layers(),
        ..Default::default()
    }
}

fn malformed_backdrop_layers() -> Vec<LayerComposite> {
    vec![
        LayerComposite {
            order: 11,
            clip: 0,
            layer: 0,
            source: 1,
            bounds: [4.0, 4.0, 20.0, 20.0],
            corner_radii: [0.0; 4],
            content_bounds: [0.0; 4],
            opacity: 1.0,
            backdrop_sigma: f32::INFINITY,
            flags: LayerComposite::BACKDROP_FLAG,
            reserved0: 0,
        },
        LayerComposite {
            order: 12,
            clip: 0,
            layer: 0,
            source: 2,
            bounds: [4.0, 4.0, 20.0, 20.0],
            corner_radii: [0.0; 4],
            content_bounds: [0.0; 4],
            opacity: 1.0,
            backdrop_sigma: f32::NAN,
            flags: LayerComposite::BACKDROP_FLAG,
            reserved0: 0,
        },
        LayerComposite {
            order: 13,
            clip: 0,
            layer: 0,
            source: 3,
            bounds: [4.0, 4.0, 20.0, 20.0],
            corner_radii: [0.0; 4],
            content_bounds: [0.0; 4],
            opacity: 1.0,
            backdrop_sigma: 1e30,
            flags: LayerComposite::BACKDROP_FLAG,
            reserved0: 0,
        },
    ]
}

fn malformed_path_vertices() -> Vec<PathVertex> {
    vec![
        // Triangle 0: NaN vertex
        PathVertex { x: f32::NAN, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 20.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 10.0, y: 20.0, u: 0.0, v: 0.0 },
        // Triangle 1: Huge finite vertices outside the viewport (zero intersection)
        PathVertex { x: 1e20, y: 1e20, u: 0.0, v: 0.0 },
        PathVertex { x: 2e20, y: 1e20, u: 0.0, v: 0.0 },
        PathVertex { x: 1e20, y: 2e20, u: 0.0, v: 0.0 },
    ]
}

fn malformed_path_fills() -> Vec<PathFill> {
    vec![
        // Path with NaN triangle (must produce zero ghost pixels)
        PathFill {
            order: 8,
            clip: 0,
            vertex_count: 3,
            layer: 0,
            bounds: [4.0, 4.0, 20.0, 20.0],
            color: [1.0, 0.0, 1.0, 1.0],
            fill_rule: 0,
            vertex_start: 0,
        },
        // Path with huge finite vertex coords (must not overflow i64 cross product)
        PathFill {
            order: 9,
            clip: 0,
            vertex_count: 3,
            layer: 0,
            bounds: [4.0, 4.0, 20.0, 20.0],
            color: [0.0, 1.0, 1.0, 1.0],
            fill_rule: 0,
            vertex_start: 3,
        },
        // Invalid PathFill (out-of-range vertex start / vertex_count < 3)
        PathFill {
            order: 10,
            clip: 0,
            vertex_count: 2,
            layer: 0,
            bounds: [4.0, 4.0, 20.0, 20.0],
            color: [1.0, 1.0, 1.0, 1.0],
            fill_rule: 0,
            vertex_start: 99,
        },
    ]
}

fn malformed_quads() -> Vec<Quad> {
    vec![
        Quad {
            order: 1,
            clip: 0,
            layer: 0,
            reserved1: 0,
            bounds: [f32::NAN, 0.0, 20.0, 20.0],
            background: [1.0, 0.0, 0.0, 1.0],
            border_color: [0.0; 4],
            corner_radii: [0.0; 4],
            border_widths: [0.0; 4],
        },
        Quad {
            order: 2,
            clip: 1,
            layer: 0,
            reserved1: 0,
            bounds: [4.0, 4.0, 20.0, 20.0],
            background: [0.0, 1.0, 0.0, 1.0],
            border_color: [0.0; 4],
            corner_radii: [0.0; 4],
            border_widths: [0.0; 4],
        },
        Quad {
            order: 3,
            clip: 2,
            layer: 0,
            reserved1: 0,
            bounds: [4.0, 4.0, 20.0, 20.0],
            background: [0.0, 0.0, 1.0, 1.0],
            border_color: [0.0; 4],
            corner_radii: [0.0; 4],
            border_widths: [0.0; 4],
        },
    ]
}

fn malformed_clips() -> Vec<ClipRect> {
    vec![
        identity_clip(48.0, 48.0),
        ClipRect {
            bounds: [f32::NAN, 0.0, 48.0, 48.0],
            corner_radii: [0.0; 4],
            transform: [1.0, 0.0, 0.0],
            clip_flags: 0,
        },
        ClipRect {
            bounds: [0.0, 0.0, 48.0, 48.0],
            corner_radii: [0.0; 4],
            transform: [f32::INFINITY, 0.0, 0.0],
            clip_flags: 0,
        },
    ]
}

fn assert_huge_viewport_spanning_triangle_rasterizes(
    software: &mut SoftwareRenderer,
    size: SurfaceSize,
    clear: [f32; 4],
    pixels: &mut [u8],
) {
    // 3. Huge vertices spanning across viewport must rasterize cleanly in i128 without overflow panic.
    let huge_triangle_scene = SceneData {
        clips: vec![identity_clip(48.0, 48.0)],
        path_fills: vec![PathFill {
            order: 1,
            clip: 0,
            vertex_count: 3,
            layer: 0,
            bounds: [8.0, 8.0, 16.0, 16.0],
            color: [0.0, 1.0, 0.0, 1.0],
            fill_rule: 0,
            vertex_start: 0,
        }],
        path_vertices: vec![
            PathVertex { x: -1e20, y: -1e20, u: 0.0, v: 0.0 },
            PathVertex { x: 1e20, y: -1e20, u: 0.0, v: 0.0 },
            PathVertex { x: 0.0, y: 1e20, u: 0.0, v: 0.0 },
        ],
        ..Default::default()
    };
    software
        .render_to_pixels(&huge_triangle_scene, size, clear, pixels)
        .unwrap();
    let center = ((16 * size.width + 16) * 4) as usize;
    assert_eq!(&pixels[center..center + 4], &[0, 255, 0, 255]);
}

fn assert_resize_byte_length_overflow_is_rejected() {
    // 4. Resize byte-length checked_mul overflow guard
    let mut unbounded = SoftwareRenderer::new(u32::MAX);
    assert!(matches!(
        unbounded.resize(SurfaceSize {
            width: u32::MAX,
            height: u32::MAX,
        }),
        Err(PlatformError::InvalidArgument(_))
    ));
}

#[test]
fn software_renderer_multi_layer_path_fill_isolation() {
    // Use small max_texture_size = 64 so three 40x40 paths spill across multiple coverage layers!
    let mut software = SoftwareRenderer::new(64);
    let size = SurfaceSize {
        width: 64,
        height: 64,
    };
    let clear = [0.0, 0.0, 0.0, 1.0];

    let mut vertices = Vec::new();
    // Square 0 (0..6): 40x40
    for &(x, y) in &[
        (0.0, 0.0),
        (40.0, 0.0),
        (40.0, 40.0),
        (0.0, 0.0),
        (40.0, 40.0),
        (0.0, 40.0),
    ] {
        vertices.push(PathVertex { x, y, u: 0.0, v: 0.0 });
    }
    // Square 1 (6..12): 40x40
    for &(x, y) in &[
        (0.0, 0.0),
        (40.0, 0.0),
        (40.0, 40.0),
        (0.0, 0.0),
        (40.0, 40.0),
        (0.0, 40.0),
    ] {
        vertices.push(PathVertex { x, y, u: 0.0, v: 0.0 });
    }

    let scene = SceneData {
        clips: vec![identity_clip(64.0, 64.0)],
        path_fills: vec![
            // Layer 0 path at top-left (red)
            PathFill {
                order: 1,
                clip: 0,
                vertex_count: 6,
                layer: 0,
                bounds: [0.0, 0.0, 40.0, 40.0],
                color: [1.0, 0.0, 0.0, 1.0],
                fill_rule: 0,
                vertex_start: 0,
            },
            // Spills to coverage layer 1 (40 + 40 > 64 in width and height): bottom-right (blue)
            PathFill {
                order: 2,
                clip: 0,
                vertex_count: 6,
                layer: 0,
                bounds: [24.0, 24.0, 40.0, 40.0],
                color: [0.0, 0.0, 1.0, 1.0],
                fill_rule: 0,
                vertex_start: 6,
            },
        ],
        path_vertices: vertices,
        ..Default::default()
    };

    let mut pixels = vec![0u8; (size.width * size.height * 4) as usize];
    software
        .render_to_pixels(&scene, size, clear, &mut pixels)
        .unwrap();

    // (10, 10) is exclusively in path 0 (red)
    let first_pixel_offset = ((10 * size.width + 10) * 4) as usize;
    assert_eq!(
        &pixels[first_pixel_offset..first_pixel_offset + 4],
        &[255, 0, 0, 255]
    );
    // (50, 50) is exclusively in path 1 (blue)
    let second_pixel_offset = ((50 * size.width + 50) * 4) as usize;
    assert_eq!(
        &pixels[second_pixel_offset..second_pixel_offset + 4],
        &[0, 0, 255, 255]
    );
    // (55, 10) is outside both paths (clear black)
    let background_pixel_offset = ((10 * size.width + 55) * 4) as usize;
    assert_eq!(
        &pixels[background_pixel_offset..background_pixel_offset + 4],
        &[0, 0, 0, 255]
    );
}

#[test]
fn software_renderer_mono_sprite_exact_alpha_division_all_256_values() {
    let mut software = SoftwareRenderer::default();
    let size = SurfaceSize {
        width: 256,
        height: 1,
    };
    let texture = software
        .create_texture(size, TextureFormat::Alpha8, false)
        .unwrap();
    let mask: Vec<u8> = (0u8..=255u8).collect();
    software
        .update_texture(texture, 0, 0, 256, 1, &mask)
        .unwrap();

    let scene = SceneData {
        clips: vec![identity_clip(256.0, 1.0)],
        monochrome_sprites: vec![MonoSprite {
            order: 1,
            clip: 0,
            texture_id: texture.0,
            layer: 0,
            bounds: [0.0, 0.0, 256.0, 1.0],
            color: [1.0, 1.0, 1.0, 0.5],
            source: [0.0, 0.0, 256.0, 1.0],
        }],
        ..Default::default()
    };

    let mut pixels = vec![0u8; 256 * 4];
    software
        .render_to_pixels(&scene, size, [0.0, 0.0, 0.0, 0.0], &mut pixels)
        .unwrap();

    for byte_value in 0u16..=255u16 {
        let coverage = (byte_value as f32) / 255.0_f32;
        let expected = ((0.5_f32 * coverage).clamp(0.0, 1.0) * 255.0_f32).round_ties_even() as u8;
        let base = (byte_value as usize) * 4;
        assert_eq!(
            &pixels[base..base + 4],
            &[expected, expected, expected, expected],
            "coverage byte {byte_value} mismatch"
        );
    }
}

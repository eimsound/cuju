//! Software/Vulkan parity per primitive.

use cuju_platform::{
    ClipRect, MonoSprite, PathFill, PathVertex, PolySprite, Quad, Renderer, SceneData, Shadow,
    SurfaceSize, TextSystem, TextureFormat, Underline,
};
use cuju_vulkan::VulkanRenderer;

use crate::{MonospaceTextSystem, SoftwareRenderer, PATH_FILL_RULE_EVEN_ODD};
use crate::tests::support::{assert_backend_parity, identity_clip};

#[test]
fn parity_quad_rounded_four_side_borders_and_fractional_bounds() {
    let mut software = SoftwareRenderer::default();
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan");

    let scene = SceneData {
        clips: vec![identity_clip(96.0, 96.0)],
        quads: vec![
            // Rounded quad with 4 distinct corner radii and 4 distinct border widths
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [8.0, 8.0, 56.0, 48.0],
                background: [0.15, 0.35, 0.8, 1.0],
                border_color: [0.95, 0.25, 0.2, 0.9],
                corner_radii: [4.0, 10.0, 16.0, 8.0],
                border_widths: [2.0, 4.0, 6.0, 3.0],
            },
            // Fractional-pixel translucent quad overlapping
            Quad {
                order: 2,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [40.25, 36.75, 44.5, 44.5],
                background: [0.2, 0.9, 0.4, 0.65],
                border_color: [1.0, 1.0, 1.0, 0.85],
                corner_radii: [12.0; 4],
                border_widths: [1.5, 0.0, 1.5, 2.5],
            },
        ],
        ..Default::default()
    };

    assert_backend_parity(
        "quad",
        &mut software,
        &mut vulkan,
        &scene,
        96,
        96,
        [0.08, 0.1, 0.14, 1.0],
        1,
    );
}

#[test]
fn parity_hidpi_root_clip_zero_transform() {
    let mut software = SoftwareRenderer::default();
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan");

    let polychrome_size = SurfaceSize {
        width: 4,
        height: 4,
    };
    let texture_pixels = [240u8, 120, 40, 255].repeat(16);
    let software_texture = software
        .create_texture(polychrome_size, TextureFormat::Rgba8, false)
        .unwrap();
    let vulkan_texture = vulkan
        .create_texture(polychrome_size, TextureFormat::Rgba8, false)
        .unwrap();
    assert_eq!(software_texture, vulkan_texture);
    software
        .update_texture(software_texture, 0, 0, 4, 4, &texture_pixels)
        .unwrap();
    vulkan
        .update_texture(vulkan_texture, 0, 0, 4, 4, &texture_pixels)
        .unwrap();

    // HiDPI root clip (clip index 0) with scale = 1.5.
    // Regression test for WGSL `transform_clip` sentinel `0u` bug where clip 0's non-identity
    // transform was skipped in quad/shadow/underline/poly_sprite fragment shaders.
    let width = 480u32;
    let height = 240u32;
    let scale = 1.5f32;
    let clear = [0.08, 0.1, 0.14, 1.0];

    let scene = SceneData {
        clips: vec![ClipRect {
            bounds: [0.0, 0.0, width as f32, height as f32],
            corner_radii: [0.0; 4],
            transform: [scale, 0.0, 0.0],
            clip_flags: 0,
        }],
        quads: vec![Quad {
            order: 2,
            clip: 0,
            layer: 0,
            reserved1: 0,
            // Logical (120, 60, 100, 40) -> physical [180..330] x [90..150].
            // Pixel (260, 120) is well inside the scaled quad and outside unscaled [120..220] x [60..100].
            bounds: [120.0, 60.0, 100.0, 40.0],
            background: [0.2, 0.55, 0.9, 1.0],
            border_color: [0.95, 0.85, 0.25, 1.0],
            corner_radii: [8.0; 4],
            border_widths: [2.0; 4],
        }],
        shadows: vec![Shadow {
            order: 1,
            clip: 0,
            layer: 0,
            inset: 0,
            bounds: [120.0, 60.0, 100.0, 40.0],
            corner_radii: [8.0; 4],
            shape_bounds: [120.0, 64.0, 100.0, 40.0],
            shape_radii: [8.0; 4],
            color: [0.0, 0.0, 0.0, 0.65],
            sigma: 4.0,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        underlines: vec![Underline {
            order: 3,
            clip: 0,
            wavy: 1,
            layer: 0,
            bounds: [120.0, 118.0, 100.0, 12.0],
            color: [0.95, 0.25, 0.35, 1.0],
            thickness: 2.0,
            amplitude: 2.5,
            wavelength: 12.0,
            reserved0: 0,
        }],
        polychrome_sprites: vec![PolySprite {
            order: 4,
            clip: 0,
            texture_id: software_texture.0,
            layer: 0,
            bounds: [240.0, 60.0, 40.0, 40.0],
            source: [0.0, 0.0, 4.0, 4.0],
            corner_radii: [6.0; 4],
            tint: [1.0, 1.0, 1.0, 1.0],
            nearest: 1,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        ..Default::default()
    };

    assert_backend_parity(
        "hidpi_clip0",
        &mut software,
        &mut vulkan,
        &scene,
        width,
        height,
        clear,
        1,
    );

    // Explicitly verify Vulkan rendered the scaled quad fill at physical (260, 120),
    // which would have been skipped (background color) under the old sentinel-0 bug.
    let mut vulkan_pixels = vec![0u8; (width * height * 4) as usize];
    vulkan
        .render_to_pixels(&scene, SurfaceSize { width, height }, clear, &mut vulkan_pixels)
        .expect("vk render_to_pixels");
    let index = ((120 * width + 260) * 4) as usize;
    let pixel = &vulkan_pixels[index..index + 4];
    assert!(
        pixel[2] > 200 && pixel[1] > 120 && pixel[0] < 80,
        "expected scaled quad fill RGB ~(51, 140, 230) at physical (260, 120), got {pixel:?}"
    );
}

#[test]
fn parity_shadow_outer_inset_and_zero_sigma() {
    let mut software = SoftwareRenderer::default();
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan");

    let scene = SceneData {
        clips: vec![identity_clip(128.0, 96.0)],
        shadows: vec![
            // Outer Gaussian drop shadow
            Shadow {
                order: 1,
                clip: 0,
                layer: 0,
                inset: 0,
                bounds: [14.0, 18.0, 40.0, 44.0],
                corner_radii: [8.0, 12.0, 6.0, 10.0],
                shape_bounds: [14.0, 22.0, 40.0, 44.0],
                shape_radii: [8.0, 12.0, 6.0, 10.0],
                color: [0.05, 0.08, 0.15, 0.75],
                sigma: 5.5,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
            // Inset Gaussian shadow
            Shadow {
                order: 2,
                clip: 0,
                layer: 0,
                inset: 1,
                bounds: [68.0, 16.0, 46.0, 48.0],
                corner_radii: [10.0; 4],
                shape_bounds: [72.0, 21.0, 38.0, 38.0],
                shape_radii: [8.0; 4],
                color: [0.1, 0.0, 0.2, 0.8],
                sigma: 4.0,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
            // Sharp zero-sigma outer shadow
            Shadow {
                order: 3,
                clip: 0,
                layer: 0,
                inset: 0,
                bounds: [14.0, 72.0, 32.0, 14.0],
                corner_radii: [3.0; 4],
                shape_bounds: [16.0, 74.0, 32.0, 14.0],
                shape_radii: [3.0; 4],
                color: [0.0, 0.0, 0.0, 0.6],
                sigma: 0.0,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
        ],
        ..Default::default()
    };

    assert_backend_parity(
        "shadow",
        &mut software,
        &mut vulkan,
        &scene,
        128,
        96,
        [0.96, 0.96, 0.98, 1.0],
        1,
    );
}

#[test]
fn parity_underline_straight_and_wavy() {
    let mut software = SoftwareRenderer::default();
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan");

    let scene = SceneData {
        clips: vec![identity_clip(96.0, 48.0)],
        underlines: vec![
            Underline {
                order: 1,
                clip: 0,
                wavy: 0,
                layer: 0,
                bounds: [8.0, 10.0, 80.0, 3.0],
                color: [0.1, 0.85, 0.35, 1.0],
                thickness: 3.0,
                amplitude: 0.0,
                wavelength: 0.0,
                reserved0: 0,
            },
            Underline {
                order: 2,
                clip: 0,
                wavy: 1,
                layer: 0,
                bounds: [8.0, 22.0, 80.0, 16.0],
                color: [1.0, 0.2, 0.3, 0.9],
                thickness: 1.75,
                amplitude: 3.5,
                wavelength: 14.0,
                reserved0: 0,
            },
        ],
        ..Default::default()
    };

    assert_backend_parity(
        "underline",
        &mut software,
        &mut vulkan,
        &scene,
        96,
        48,
        [0.1, 0.1, 0.12, 1.0],
        1,
    );
}

#[test]
fn parity_mono_sprite_and_poly_sprite_nearest_linear_and_rgba8_premul() {
    let mut software = SoftwareRenderer::default();
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan");

    // 1. Alpha8 glyph mask built from MonospaceTextSystem
    let mut text_system = MonospaceTextSystem::new();
    let font = text_system.resolve_font("mono", 400, false).unwrap();
    let glyph = text_system.rasterize_glyph(font, 16.0, 'A' as u32).unwrap();
    let monochrome_size = SurfaceSize {
        width: glyph.width + 4,
        height: glyph.height + 4,
    };
    let software_monochrome = software
        .create_texture(monochrome_size, TextureFormat::Alpha8, false)
        .unwrap();
    let vulkan_monochrome = vulkan
        .create_texture(monochrome_size, TextureFormat::Alpha8, false)
        .unwrap();
    assert_eq!(software_monochrome, vulkan_monochrome);
    software
        .update_texture(
            software_monochrome,
            2,
            2,
            glyph.width,
            glyph.height,
            &glyph.pixels,
        )
        .unwrap();
    vulkan
        .update_texture(
            vulkan_monochrome,
            2,
            2,
            glyph.width,
            glyph.height,
            &glyph.pixels,
        )
        .unwrap();

    // 2. Straight-alpha Rgba8 texture (tests upload premultiplication parity!)
    let mut straight_pixels = vec![0u8; 8 * 8 * 4];
    for y in 0..8u32 {
        for x in 0..8u32 {
            let byte_offset = ((y * 8 + x) * 4) as usize;
            straight_pixels[byte_offset] = (x * 32) as u8;
            straight_pixels[byte_offset + 1] = (y * 32) as u8;
            straight_pixels[byte_offset + 2] = 220;
            straight_pixels[byte_offset + 3] = if (x + y) % 2 == 0 { 255 } else { 140 };
        }
    }
    let polychrome_size = SurfaceSize {
        width: 8,
        height: 8,
    };
    let software_polychrome = software
        .create_texture(polychrome_size, TextureFormat::Rgba8, false)
        .unwrap();
    let vulkan_polychrome = vulkan
        .create_texture(polychrome_size, TextureFormat::Rgba8, false)
        .unwrap();
    assert_eq!(software_polychrome, vulkan_polychrome);
    software
        .update_texture(software_polychrome, 0, 0, 8, 8, &straight_pixels)
        .unwrap();
    vulkan
        .update_texture(vulkan_polychrome, 0, 0, 8, 8, &straight_pixels)
        .unwrap();

    let scene = SceneData {
        clips: vec![identity_clip(128.0, 64.0)],
        monochrome_sprites: vec![
            // Exact 1:1 pixel-aligned glyph
            MonoSprite {
                order: 1,
                clip: 0,
                texture_id: software_monochrome.0,
                layer: 0,
                bounds: [8.0, 8.0, glyph.width as f32, glyph.height as f32],
                color: [1.0, 0.9, 0.2, 1.0],
                source: [2.0, 2.0, glyph.width as f32, glyph.height as f32],
            },
            // 2.25x scaled fractional glyph (bilinear filtered)
            MonoSprite {
                order: 2,
                clip: 0,
                texture_id: software_monochrome.0,
                layer: 0,
                bounds: [
                    24.5,
                    6.25,
                    glyph.width as f32 * 2.25,
                    glyph.height as f32 * 2.25,
                ],
                color: [0.3, 0.9, 1.0, 0.85],
                source: [2.0, 2.0, glyph.width as f32, glyph.height as f32],
            },
        ],
        polychrome_sprites: vec![
            // Nearest sampling + rounded corners + tint
            PolySprite {
                order: 3,
                clip: 0,
                texture_id: software_polychrome.0,
                layer: 0,
                bounds: [56.0, 8.0, 24.0, 24.0],
                source: [0.0, 0.0, 8.0, 8.0],
                corner_radii: [6.0; 4],
                tint: [1.0, 0.85, 0.7, 0.9],
                nearest: 1,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
            // Linear sampling + rounded corners
            PolySprite {
                order: 4,
                clip: 0,
                texture_id: software_polychrome.0,
                layer: 0,
                bounds: [88.0, 8.0, 32.0, 32.0],
                source: [0.0, 0.0, 8.0, 8.0],
                corner_radii: [8.0, 4.0, 8.0, 4.0],
                tint: [0.9, 1.0, 0.95, 1.0],
                nearest: 0,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
        ],
        ..Default::default()
    };

    assert_backend_parity(
        "mono_and_poly_sprites",
        &mut software,
        &mut vulkan,
        &scene,
        128,
        64,
        [0.12, 0.14, 0.18, 1.0],
        1,
    );
}

#[test]
fn parity_path_fill_4x_msaa_nonzero_evenodd_and_rounded_clip_transform() {
    let mut software = SoftwareRenderer::default();
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan");

    let vertices = vec![
        // Path 0: Non-zero triangle (0..3)
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 36.0, y: 4.0, u: 0.0, v: 0.0 },
        PathVertex { x: 14.0, y: 38.0, u: 0.0, v: 0.0 },
        // Path 1: Even-odd hollow square (3..15)
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 32.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 32.0, y: 32.0, u: 0.0, v: 0.0 },
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 32.0, y: 32.0, u: 0.0, v: 0.0 },
        PathVertex { x: 0.0, y: 32.0, u: 0.0, v: 0.0 },
        PathVertex { x: 8.0, y: 8.0, u: 0.0, v: 0.0 },
        PathVertex { x: 24.0, y: 8.0, u: 0.0, v: 0.0 },
        PathVertex { x: 24.0, y: 24.0, u: 0.0, v: 0.0 },
        PathVertex { x: 8.0, y: 8.0, u: 0.0, v: 0.0 },
        PathVertex { x: 24.0, y: 24.0, u: 0.0, v: 0.0 },
        PathVertex { x: 8.0, y: 24.0, u: 0.0, v: 0.0 },
    ];

    let scene = SceneData {
        clips: vec![
            identity_clip(112.0, 64.0),
            ClipRect {
                bounds: [52.0, 8.0, 48.0, 48.0],
                corner_radii: [14.0; 4],
                transform: [1.25, 4.0, 2.0],
                clip_flags: 0,
            },
        ],
        path_fills: vec![
            PathFill {
                order: 1,
                clip: 0,
                vertex_count: 3,
                layer: 0,
                bounds: [8.0, 10.0, 36.0, 38.0],
                color: [0.2, 0.85, 0.95, 0.9],
                fill_rule: 0,
                vertex_start: 0,
            },
            PathFill {
                order: 2,
                clip: 1,
                vertex_count: 12,
                layer: 0,
                bounds: [44.0, 10.0, 32.0, 32.0],
                color: [1.0, 0.8, 0.15, 1.0],
                fill_rule: PATH_FILL_RULE_EVEN_ODD,
                vertex_start: 3,
            },
        ],
        path_vertices: vertices,
        ..Default::default()
    };

    assert_backend_parity(
        "path_fill_and_clip_transform",
        &mut software,
        &mut vulkan,
        &scene,
        112,
        64,
        [0.05, 0.07, 0.1, 1.0],
        1,
    );
}

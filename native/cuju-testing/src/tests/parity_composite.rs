//! Software/Vulkan parity for layering, blur, ordering, and composite scenes.

use cuju_platform::{
    ClipRect, LayerComposite, MonoSprite, PathFill, PathVertex, PolySprite, Quad, Renderer,
    SceneData, Shadow, SurfaceSize, TextSystem, TextureFormat, TextureId, Underline,
};
use cuju_vulkan::VulkanRenderer;

use crate::{MonospaceTextSystem, SoftwareRenderer, PATH_FILL_RULE_EVEN_ODD};
use crate::tests::support::{assert_backend_parity, identity_clip};

#[test]
fn parity_layer_composite_opacity_and_backdrop_blur() {
    let mut software = SoftwareRenderer::default();
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan");

    let scene = SceneData {
        clips: vec![identity_clip(128.0, 80.0)],
        quads: vec![
            // High-contrast vertical stripes on Layer 0
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [0.0, 0.0, 64.0, 80.0],
                background: [0.9, 0.15, 0.2, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [64.0, 0.0, 64.0, 80.0],
                background: [0.95, 0.95, 0.98, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            // Offscreen Layer 1 content
            Quad {
                order: 1,
                clip: 0,
                layer: 1,
                reserved1: 0,
                bounds: [12.0, 12.0, 32.0, 32.0],
                background: [0.1, 0.2, 0.95, 1.0],
                border_color: [1.0, 1.0, 0.2, 1.0],
                corner_radii: [8.0; 4],
                border_widths: [2.0; 4],
            },
            // Offscreen Layer 2 frosted glass tint overlay
            Quad {
                order: 1,
                clip: 0,
                layer: 2,
                reserved1: 0,
                bounds: [46.0, 14.0, 36.0, 48.0],
                background: [1.0, 1.0, 1.0, 0.2],
                border_color: [1.0, 1.0, 1.0, 0.5],
                corner_radii: [10.0; 4],
                border_widths: [1.0; 4],
            },
        ],
        layers: vec![
            // Opacity group composite
            LayerComposite {
                order: 2,
                clip: 0,
                layer: 0,
                source: 1,
                bounds: [12.0, 12.0, 32.0, 32.0],
                corner_radii: [8.0; 4],
                content_bounds: [12.0, 12.0, 32.0, 32.0],
                opacity: 0.6,
                backdrop_sigma: 0.0,
                flags: LayerComposite::SHAPE_FLAG,
                reserved0: 0,
            },
            // Backdrop blur sigma=4.5 (factor 1) with translucent content layer 2
            LayerComposite {
                order: 3,
                clip: 0,
                layer: 0,
                source: 2,
                bounds: [46.0, 14.0, 36.0, 48.0],
                corner_radii: [10.0; 4],
                content_bounds: [46.0, 14.0, 36.0, 48.0],
                opacity: 1.0,
                backdrop_sigma: 4.5,
                flags: LayerComposite::SHAPE_FLAG | LayerComposite::BACKDROP_FLAG,
                reserved0: 0,
            },
            // Larger backdrop blur sigma=12.0 (downsampled factor 2!)
            LayerComposite {
                order: 4,
                clip: 0,
                layer: 0,
                source: 3,
                bounds: [88.0, 16.0, 28.0, 44.0],
                corner_radii: [8.0; 4],
                content_bounds: [0.0; 4],
                opacity: 0.9,
                backdrop_sigma: 12.0,
                flags: LayerComposite::SHAPE_FLAG | LayerComposite::BACKDROP_FLAG,
                reserved0: 0,
            },
        ],
        ..Default::default()
    };

    assert_backend_parity(
        "layer_composite_and_backdrop_blur",
        &mut software,
        &mut vulkan,
        &scene,
        128,
        80,
        [0.0, 0.0, 0.0, 1.0],
        1,
    );
}

#[test]
fn parity_full_composite_benchmark_scene_all_primitives() {
    let mut software = SoftwareRenderer::default();
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan");

    let (software_monochrome, letter_h_size, letter_i_size) =
        upload_glyph_mask_hi(&mut software, &mut vulkan);
    let software_polychrome = upload_gradient_image(&mut software, &mut vulkan);
    let scene = SceneData {
        clips: composite_clips(),
        shadows: composite_shadows(),
        quads: composite_quads(),
        underlines: composite_underlines(),
        monochrome_sprites: composite_glyph_sprites(
            software_monochrome,
            letter_h_size,
            letter_i_size,
        ),
        polychrome_sprites: vec![PolySprite {
            order: 6,
            clip: 1,
            texture_id: software_polychrome.0,
            layer: 0,
            bounds: [126.0, 22.0, 32.0, 32.0],
            source: [0.0, 0.0, 16.0, 16.0],
            corner_radii: [8.0; 4],
            tint: [1.0, 0.95, 0.9, 0.95],
            nearest: 0,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        path_fills: composite_path_fills(),
        path_vertices: composite_path_vertices(),
        layers: vec![LayerComposite {
            order: 8,
            clip: 0,
            layer: 0,
            source: 1,
            bounds: [92.0, 80.0, 84.0, 80.0],
            corner_radii: [12.0; 4],
            content_bounds: [92.0, 80.0, 84.0, 80.0],
            opacity: 0.92,
            backdrop_sigma: 4.0,
            flags: LayerComposite::SHAPE_FLAG | LayerComposite::BACKDROP_FLAG,
            reserved0: 0,
        }],
        damage_rectangles: Vec::new(),
    };

    assert_backend_parity(
        "composite_benchmark_all_primitives",
        &mut software,
        &mut vulkan,
        &scene,
        256,
        192,
        [0.10, 0.12, 0.16, 1.0],
        1,
    );
}

fn composite_path_vertices() -> Vec<PathVertex> {
    vec![
        // Triangle (0..3)
        PathVertex { x: 22.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 44.0, y: 36.0, u: 0.0, v: 0.0 },
        PathVertex { x: 0.0, y: 36.0, u: 0.0, v: 0.0 },
        // Even-odd hollow square (3..15)
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 36.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 36.0, y: 36.0, u: 0.0, v: 0.0 },
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 36.0, y: 36.0, u: 0.0, v: 0.0 },
        PathVertex { x: 0.0, y: 36.0, u: 0.0, v: 0.0 },
        PathVertex { x: 10.0, y: 10.0, u: 0.0, v: 0.0 },
        PathVertex { x: 26.0, y: 10.0, u: 0.0, v: 0.0 },
        PathVertex { x: 26.0, y: 26.0, u: 0.0, v: 0.0 },
        PathVertex { x: 10.0, y: 10.0, u: 0.0, v: 0.0 },
        PathVertex { x: 26.0, y: 26.0, u: 0.0, v: 0.0 },
        PathVertex { x: 10.0, y: 26.0, u: 0.0, v: 0.0 },
    ]
}

fn composite_path_fills() -> Vec<PathFill> {
    vec![
        // Non-zero vector badge on bottom-left
        PathFill {
            order: 7,
            clip: 0,
            vertex_count: 3,
            layer: 0,
            bounds: [24.0, 140.0, 44.0, 36.0],
            color: [0.25, 0.85, 0.95, 1.0],
            fill_rule: 0,
            vertex_start: 0,
        },
        // Even-odd hollow vector ring on bottom-right
        PathFill {
            order: 7,
            clip: 0,
            vertex_count: 12,
            layer: 0,
            bounds: [196.0, 132.0, 36.0, 36.0],
            color: [0.95, 0.75, 0.2, 1.0],
            fill_rule: PATH_FILL_RULE_EVEN_ODD,
            vertex_start: 3,
        },
    ]
}

fn composite_glyph_sprites(
    atlas: TextureId,
    letter_h_size: [f32; 2],
    letter_i_size: [f32; 2],
) -> Vec<MonoSprite> {
    vec![
        MonoSprite {
            order: 5,
            clip: 0,
            texture_id: atlas.0,
            layer: 0,
            bounds: [28.0, 26.0, letter_h_size[0], letter_h_size[1]],
            color: [0.95, 0.97, 1.0, 1.0],
            source: [2.0, 2.0, letter_h_size[0], letter_h_size[1]],
        },
        MonoSprite {
            order: 5,
            clip: 0,
            texture_id: atlas.0,
            layer: 0,
            bounds: [40.0, 26.0, letter_i_size[0], letter_i_size[1]],
            color: [0.95, 0.97, 1.0, 1.0],
            source: [14.0, 2.0, letter_i_size[0], letter_i_size[1]],
        },
    ]
}

fn composite_underlines() -> Vec<Underline> {
    vec![
        Underline {
            order: 4,
            clip: 0,
            wavy: 0,
            layer: 0,
            bounds: [26.0, 48.0, 72.0, 2.0],
            color: [0.3, 0.9, 0.5, 1.0],
            thickness: 2.0,
            amplitude: 0.0,
            wavelength: 0.0,
            reserved0: 0,
        },
        Underline {
            order: 4,
            clip: 0,
            wavy: 1,
            layer: 0,
            bounds: [26.0, 54.0, 72.0, 10.0],
            color: [1.0, 0.35, 0.25, 1.0],
            thickness: 1.5,
            amplitude: 2.5,
            wavelength: 12.0,
            reserved0: 0,
        },
    ]
}

fn composite_quads() -> Vec<Quad> {
    vec![
        // Left card with rounded corners & 4-side borders
        Quad {
            order: 2,
            clip: 0,
            layer: 0,
            reserved1: 0,
            bounds: [16.0, 16.0, 96.0, 112.0],
            background: [0.18, 0.22, 0.30, 1.0],
            border_color: [0.45, 0.65, 0.95, 1.0],
            corner_radii: [12.0, 12.0, 12.0, 12.0],
            border_widths: [2.0, 3.0, 2.0, 4.0],
        },
        // Clipped & transformed accent tile inside right panel
        Quad {
            order: 2,
            clip: 1,
            layer: 0,
            reserved1: 0,
            bounds: [96.0, 6.0, 104.0, 76.0],
            background: [0.85, 0.25, 0.35, 1.0],
            border_color: [1.0, 0.95, 0.7, 1.0],
            corner_radii: [6.0; 4],
            border_widths: [2.0; 4],
        },
        // Layer 1 content (frosted card composited with opacity + backdrop blur)
        Quad {
            order: 1,
            clip: 0,
            layer: 1,
            reserved1: 0,
            bounds: [92.0, 80.0, 84.0, 80.0],
            background: [1.0, 1.0, 1.0, 0.22],
            border_color: [1.0, 1.0, 1.0, 0.65],
            corner_radii: [12.0; 4],
            border_widths: [1.5; 4],
        },
    ]
}

fn composite_shadows() -> Vec<Shadow> {
    vec![
        // Outer drop shadow behind left card
        Shadow {
            order: 1,
            clip: 0,
            layer: 0,
            inset: 0,
            bounds: [16.0, 16.0, 96.0, 112.0],
            corner_radii: [12.0; 4],
            shape_bounds: [16.0, 20.0, 96.0, 112.0],
            shape_radii: [12.0; 4],
            color: [0.0, 0.0, 0.0, 0.55],
            sigma: 6.0,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        },
        // Inset shadow inside left card
        Shadow {
            order: 3,
            clip: 0,
            layer: 0,
            inset: 1,
            bounds: [22.0, 74.0, 84.0, 44.0],
            corner_radii: [8.0; 4],
            shape_bounds: [24.0, 77.0, 80.0, 38.0],
            shape_radii: [6.0; 4],
            color: [0.0, 0.0, 0.0, 0.45],
            sigma: 3.0,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        },
    ]
}

fn composite_clips() -> Vec<ClipRect> {
    vec![
        identity_clip(256.0, 192.0),
        // Nested rounded clip with uniform transform (1.2x scale + offset)
        ClipRect {
            bounds: [128.0, 16.0, 112.0, 84.0],
            corner_radii: [14.0; 4],
            transform: [1.2, 8.0, 4.0],
            clip_flags: 0,
        },
    ]
}

fn upload_glyph_mask_hi(
    software: &mut SoftwareRenderer,
    vulkan: &mut VulkanRenderer,
) -> (TextureId, [f32; 2], [f32; 2]) {
    // Upload deterministic MonoSprite glyph mask (text "HI")
    let mut text_system = MonospaceTextSystem::new();
    let font = text_system.resolve_font("mono", 600, false).unwrap();
    let glyph_letter_h = text_system.rasterize_glyph(font, 16.0, 'H' as u32).unwrap();
    let glyph_letter_i = text_system.rasterize_glyph(font, 16.0, 'I' as u32).unwrap();
    let atlas_size = SurfaceSize {
        width: 32,
        height: 24,
    };
    let software_monochrome = software
        .create_texture(atlas_size, TextureFormat::Alpha8, false)
        .unwrap();
    let vulkan_monochrome = vulkan
        .create_texture(atlas_size, TextureFormat::Alpha8, false)
        .unwrap();
    assert_eq!(software_monochrome, vulkan_monochrome);
    software
        .update_texture(
            software_monochrome,
            2,
            2,
            glyph_letter_h.width,
            glyph_letter_h.height,
            &glyph_letter_h.pixels,
        )
        .unwrap();
    vulkan
        .update_texture(
            vulkan_monochrome,
            2,
            2,
            glyph_letter_h.width,
            glyph_letter_h.height,
            &glyph_letter_h.pixels,
        )
        .unwrap();
    software
        .update_texture(
            software_monochrome,
            14,
            2,
            glyph_letter_i.width,
            glyph_letter_i.height,
            &glyph_letter_i.pixels,
        )
        .unwrap();
    vulkan
        .update_texture(
            vulkan_monochrome,
            14,
            2,
            glyph_letter_i.width,
            glyph_letter_i.height,
            &glyph_letter_i.pixels,
        )
        .unwrap();
    (
        software_monochrome,
        [glyph_letter_h.width as f32, glyph_letter_h.height as f32],
        [glyph_letter_i.width as f32, glyph_letter_i.height as f32],
    )
}

fn upload_gradient_image(
    software: &mut SoftwareRenderer,
    vulkan: &mut VulkanRenderer,
) -> TextureId {
    // Upload PolySprite premultiplied gradient image
    let image_size = SurfaceSize {
        width: 16,
        height: 16,
    };
    let mut image_pixels = vec![0u8; 16 * 16 * 4];
    for y in 0..16u32 {
        for x in 0..16u32 {
            let byte_offset = ((y * 16 + x) * 4) as usize;
            image_pixels[byte_offset] = (x * 16) as u8;
            image_pixels[byte_offset + 1] = (y * 16) as u8;
            image_pixels[byte_offset + 2] = 200;
            image_pixels[byte_offset + 3] = 255;
        }
    }
    let software_polychrome = software
        .create_texture(image_size, TextureFormat::Rgba8Premultiplied, false)
        .unwrap();
    let vulkan_polychrome = vulkan
        .create_texture(image_size, TextureFormat::Rgba8Premultiplied, false)
        .unwrap();
    assert_eq!(software_polychrome, vulkan_polychrome);
    software
        .update_texture(software_polychrome, 0, 0, 16, 16, &image_pixels)
        .unwrap();
    vulkan
        .update_texture(vulkan_polychrome, 0, 0, 16, 16, &image_pixels)
        .unwrap();
    software_polychrome
}

#[test]
fn parity_draw_ordering_layer_order_and_kind_rank() {
    let mut software = SoftwareRenderer::default();
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan");

    // Supply out-of-order primitives sharing identical (layer=0, order=5):
    // Rank must be Shadow(0) -> Quad(1) -> Underline(2) -> Path(6), with order=10 on top.
    let scene = SceneData {
        clips: vec![identity_clip(80.0, 80.0)],
        quads: vec![
            Quad {
                order: 10,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [36.0, 36.0, 28.0, 28.0],
                background: [0.1, 0.9, 0.2, 0.65],
                border_color: [0.0; 4],
                corner_radii: [4.0; 4],
                border_widths: [0.0; 4],
            },
            Quad {
                order: 5,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [16.0, 16.0, 40.0, 40.0],
                background: [0.2, 0.3, 0.85, 0.8],
                border_color: [0.0; 4],
                corner_radii: [4.0; 4],
                border_widths: [0.0; 4],
            },
        ],
        shadows: vec![Shadow {
            order: 5,
            clip: 0,
            layer: 0,
            inset: 0,
            bounds: [16.0, 16.0, 40.0, 40.0],
            corner_radii: [4.0; 4],
            shape_bounds: [16.0, 20.0, 40.0, 40.0],
            shape_radii: [4.0; 4],
            color: [0.0, 0.0, 0.0, 0.6],
            sigma: 4.0,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        underlines: vec![Underline {
            order: 5,
            clip: 0,
            wavy: 0,
            layer: 0,
            bounds: [12.0, 30.0, 52.0, 6.0],
            color: [1.0, 0.2, 0.2, 0.75],
            thickness: 6.0,
            amplitude: 0.0,
            wavelength: 0.0,
            reserved0: 0,
        }],
        path_fills: vec![PathFill {
            order: 5,
            clip: 0,
            vertex_count: 3,
            layer: 0,
            bounds: [20.0, 20.0, 36.0, 36.0],
            color: [1.0, 0.85, 0.1, 0.7],
            fill_rule: 0,
            vertex_start: 0,
        }],
        path_vertices: vec![
            PathVertex { x: 18.0, y: 0.0, u: 0.0, v: 0.0 },
            PathVertex { x: 36.0, y: 36.0, u: 0.0, v: 0.0 },
            PathVertex { x: 0.0, y: 36.0, u: 0.0, v: 0.0 },
        ],
        ..Default::default()
    };

    assert_backend_parity(
        "draw_order_and_kind_rank",
        &mut software,
        &mut vulkan,
        &scene,
        80,
        80,
        [0.95, 0.95, 0.95, 1.0],
        1,
    );
}

#[test]
fn fluent2_split_border_curved_bottom_accent_vulkan_software_parity_hidpi() {
    let mut vulkan = VulkanRenderer::new_headless().expect("headless vulkan init");
    let mut software = SoftwareRenderer::new(vulkan.max_texture_size());

    let clear = [0.95, 0.95, 0.95, 1.0];

    for &scale in &[1.0_f32, 1.5_f32] {
        let logical_width = 120.0_f32;
        let logical_height = 52.0_f32;
        let width = (logical_width * scale).round() as u32;
        let height = (logical_height * scale).round() as u32;

        let scene = fluent2_split_border_scene(scale, width, height);

        let label = format!("fluent2_split_border_scale_{scale}");
        assert_backend_parity(
            &label,
            &mut software,
            &mut vulkan,
            &scene,
            width,
            height,
            clear,
            1,
        );

        // Render both backends and verify curved upward arc + vertical taper geometrically on both.
        let size = SurfaceSize { width, height };
        let byte_length = (width as usize) * (height as usize) * 4;
        let mut software_pixels = vec![0u8; byte_length];
        let mut vulkan_pixels = vec![0u8; byte_length];
        software
            .render_to_pixels(&scene, size, clear, &mut software_pixels)
            .expect("SoftwareRenderer render");
        vulkan
            .render_to_pixels(&scene, size, clear, &mut vulkan_pixels)
            .expect("VulkanRenderer render");

        for (backend_name, buffer) in [
            ("SoftwareRenderer", &software_pixels),
            ("VulkanRenderer", &vulkan_pixels),
        ] {
            assert_curved_bottom_accent(backend_name, buffer, scale, width);
        }
    }
}

/// Exact Fluent 2 split-stroke control:
///   - Background quad deflated inside 1px border
///   - Quad 1 (main 3-side border): border_widths = (1, 1, 1, 0), corner_radii = (4, 4, 4, 4)
///   - Quad 2 (focused bottom accent): border_widths = (0, 0, 0, 2), corner_radii = (4, 4, 4, 4)
fn fluent2_split_border_scene(scale: f32, width: u32, height: u32) -> SceneData {
    SceneData {
        clips: vec![ClipRect {
            bounds: [0.0, 0.0, width as f32, height as f32],
            corner_radii: [0.0; 4],
            transform: [scale, 0.0, 0.0],
            clip_flags: 0,
        }],
        quads: vec![
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [11.0, 11.0, 98.0, 30.0],
                background: [1.0, 1.0, 1.0, 1.0],
                border_color: [0.0; 4],
                corner_radii: [3.0; 4],
                border_widths: [0.0; 4],
            },
            Quad {
                order: 2,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [10.0, 10.0, 100.0, 32.0],
                background: [0.0; 4],
                border_color: [0.55, 0.55, 0.55, 1.0],
                corner_radii: [4.0; 4],
                border_widths: [1.0, 1.0, 1.0, 0.0],
            },
            Quad {
                order: 3,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [10.0, 10.0, 100.0, 32.0],
                background: [0.0; 4],
                border_color: [0.0, 0.404, 0.753, 1.0],
                corner_radii: [4.0; 4],
                border_widths: [0.0, 0.0, 0.0, 2.0],
            },
        ],
        ..Default::default()
    }
}

/// Geometric check of the bottom accent: upward arc plus thickness taper at both corners.
fn assert_curved_bottom_accent(backend_name: &str, buffer: &[u8], scale: f32, width: u32) {
    let left_x = (10.0 * scale).round() as u32;
    let right_x = (110.0 * scale).round() as u32;
    let top_y = (10.0 * scale).round() as u32;
    let bottom_y = (42.0 * scale).round() as u32;
    let radius_pixels = (4.0 * scale).round() as u32;
    let accent_height = (2.0 * scale).round() as u32;
    let middle_x = (left_x + right_x) / 2;
    let middle_y = (top_y + bottom_y) / 2;

    let blue_excess = |x: u32, y: u32| -> f32 {
        let index = ((y * width + x) * 4) as usize;
        buffer[index + 2].saturating_sub(buffer[index]) as f32 / 192.0
    };
    let column_statistics = |x: u32| -> (f32, f32, u32) {
        let mut mass = 0.0_f32;
        let mut y_numerator = 0.0_f32;
        let mut topmost = bottom_y;
        for y in (bottom_y - radius_pixels - 2)..(bottom_y + 1) {
            let coverage = blue_excess(x, y);
            if coverage > 0.08 {
                topmost = topmost.min(y);
            }
            mass += coverage;
            y_numerator += coverage * (y as f32 + 0.5);
        }
        let centroid = if mass > 1e-4 {
            y_numerator / mass
        } else {
            bottom_y as f32
        };
        (mass, centroid, topmost)
    };

    let (center_mass, center_centroid_y, _) = column_statistics(middle_x);
    assert!(
        (center_mass - accent_height as f32).abs() < 0.25,
        "[{backend_name} scale={scale}] straight bottom thickness should be ~{accent_height}px, got {center_mass:.3}"
    );

    // Top / left / right borders remain neutral gray with zero accent blue bleed.
    assert!(blue_excess(middle_x, top_y) < 0.02);
    assert!(blue_excess(left_x, middle_y) < 0.02);
    assert!(blue_excess(right_x - 1, middle_y) < 0.02);

    // Left and right rounded corners must curve upward and taper smoothly in thickness.
    let left_columns: Vec<u32> = (0..radius_pixels).map(|delta| left_x + delta).collect();
    let right_columns: Vec<u32> = (0..radius_pixels)
        .map(|delta| right_x - 1 - delta)
        .collect();

    for (side, columns) in [
        ("bottom-left", left_columns),
        ("bottom-right", right_columns),
    ] {
        // Extreme bounding-box corner pixel is outside the quarter-circle arc.
        let outer_x = columns[0];
        assert!(
            blue_excess(outer_x, bottom_y - 1) < 0.15,
            "[{backend_name} scale={scale} {side}] corner pixel ({outer_x}, {}) should be rounded off",
            bottom_y - 1
        );

        // Near vertical edge (1px inward from outer edge): curved upward AND thinner than center.
        let (near_mass, near_centroid_y, near_top) = column_statistics(columns[1]);
        // Mid-corner column: strictly thicker than near-edge and still curving upward or tapering.
        let middle_corner_index = (columns.len() / 2).max(2).min(columns.len() - 1);
        let (middle_corner_mass, middle_corner_centroid_y, _) =
            column_statistics(columns[middle_corner_index]);

        assert!(
            near_mass > 0.15,
            "[{backend_name} scale={scale} {side}] expected visible curved accent near vertical edge, got mass={near_mass:.3}"
        );
        assert!(
            near_centroid_y < center_centroid_y - 0.5 && near_top < bottom_y - accent_height,
            "[{backend_name} scale={scale} {side}] accent must curve UPWARD along r=4 arc: near_cy={near_centroid_y:.3} center_cy={center_centroid_y:.3} near_top={near_top} strip_top={}",
            bottom_y - accent_height
        );
        assert!(
            near_mass < middle_corner_mass && middle_corner_mass < center_mass,
            "[{backend_name} scale={scale} {side}] accent thickness must taper monotonically toward vertical edge: near={near_mass:.3} < mid={middle_corner_mass:.3} < center={center_mass:.3}"
        );
        assert!(
            near_centroid_y < middle_corner_centroid_y
                && middle_corner_centroid_y <= center_centroid_y,
            "[{backend_name} scale={scale} {side}] accent vertical centroid must rise monotonically toward vertical edge: near={near_centroid_y:.3} < mid={middle_corner_centroid_y:.3} <= center={center_centroid_y:.3}"
        );

        // Above the corner arc (y <= bottom_y - radius_pixels - 2) along the vertical edge: zero accent bleed.
        assert!(
            blue_excess(columns[0], bottom_y - radius_pixels - 2) < 0.02
                && blue_excess(columns[1], bottom_y - radius_pixels - 2) < 0.02,
            "[{backend_name} scale={scale} {side}] accent must not bleed above corner arc"
        );
    }
}

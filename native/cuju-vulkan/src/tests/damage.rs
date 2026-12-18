//! Partial redraw equivalence and damage bounds tests.

use cuju_platform::{
    DamageRect, LayerComposite, MonoSprite, PolySprite, Quad, Renderer, SceneData, Shadow,
    SurfaceSize, Underline,
};

use super::support::{identity_clip, pixel_at};
use crate::*;

/// Two static rounded cards and a mutable status badge on the right (`quads[1]`).
fn cards_and_badge_scene() -> SceneData {
    SceneData {
        clips: vec![identity_clip(128.0, 96.0)],
        shadows: vec![Shadow {
            order: 1,
            clip: 0,
            layer: 0,
            inset: 0,
            bounds: [10.0, 10.0, 44.0, 76.0],
            corner_radii: [8.0; 4],
            shape_bounds: [10.0, 12.0, 44.0, 76.0],
            shape_radii: [8.0; 4],
            color: [0.0, 0.0, 0.0, 0.5],
            sigma: 3.0,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        quads: vec![
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [10.0, 10.0, 44.0, 76.0],
                background: [0.22, 0.35, 0.65, 1.0],
                border_color: [0.8, 0.85, 0.95, 1.0],
                corner_radii: [8.0; 4],
                border_widths: [2.0; 4],
            },
            // Badge that will change in Frame 2 (inside [72, 20, 40, 24])
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [74.0, 22.0, 36.0, 20.0],
                background: [0.9, 0.2, 0.2, 1.0],
                border_color: [1.0, 1.0, 1.0, 1.0],
                corner_radii: [6.0; 4],
                border_widths: [1.0; 4],
            },
        ],
        underlines: vec![Underline {
            order: 2,
            clip: 0,
            wavy: 1,
            layer: 0,
            bounds: [16.0, 56.0, 32.0, 8.0],
            color: [1.0, 0.9, 0.2, 1.0],
            thickness: 1.5,
            amplitude: 2.0,
            wavelength: 8.0,
            reserved0: 0,
        }],
        ..Default::default()
    }
}

#[test]
fn damage_rect_partial_redraw_matches_full_redraw_byte_for_byte() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");
    let size = SurfaceSize {
        width: 128,
        height: 96,
    };
    let clear = [0.12, 0.14, 0.18, 1.0];

    let frame1 = cards_and_badge_scene();
    let mut incremental_buffer = vec![0u8; (size.width * size.height * 4) as usize];
    let mut full_buffer = vec![0u8; (size.width * size.height * 4) as usize];

    // Frame 1 on persistent target must be a full redraw
    let partial1 = renderer
        .render_incremental_offscreen(&frame1, size, clear, &mut incremental_buffer)
        .expect("frame 1 incremental");
    assert!(!partial1, "first frame must perform full redraw");

    renderer
        .render_to_pixels(&frame1, size, clear, &mut full_buffer)
        .expect("frame 1 full");
    assert_eq!(
        incremental_buffer, full_buffer,
        "frame 1 pixels must match full redraw"
    );

    // Frame 2: mutate only the right badge color + shrink it slightly, with explicit DamageRect
    let mut frame2 = frame1.clone();
    frame2.quads[1].bounds = [78.0, 24.0, 28.0, 16.0];
    frame2.quads[1].background = [0.15, 0.85, 0.45, 1.0];
    frame2.damage_rectangles = vec![DamageRect {
        x: 72,
        y: 20,
        width: 40,
        height: 24,
    }];

    let partial2 = renderer
        .render_incremental_offscreen(&frame2, size, clear, &mut incremental_buffer)
        .expect("frame 2 incremental");
    assert!(partial2, "frame 2 should use partial damage-rect redraw");

    renderer
        .render_to_pixels(&frame2, size, clear, &mut full_buffer)
        .expect("frame 2 full");
    assert_eq!(
        incremental_buffer, full_buffer,
        "frame 2 partial damage-rect redraw MUST be byte-for-byte identical to full redraw"
    );

    // Frame 3: mutate a second region at bottom-right (add a new quad) with explicit DamageRect
    let mut frame3 = frame2.clone();
    frame3.quads.push(Quad {
        order: 2,
        clip: 0,
        layer: 0,
        reserved1: 0,
        bounds: [80.0, 60.0, 30.0, 20.0],
        background: [0.95, 0.6, 0.1, 0.75],
        border_color: [0.0; 4],
        corner_radii: [4.0; 4],
        border_widths: [0.0; 4],
    });
    frame3.damage_rectangles = vec![DamageRect {
        x: 78,
        y: 58,
        width: 34,
        height: 24,
    }];

    let partial3 = renderer
        .render_incremental_offscreen(&frame3, size, clear, &mut incremental_buffer)
        .expect("frame 3 incremental");
    assert!(partial3, "frame 3 should use partial damage-rect redraw");

    renderer
        .render_to_pixels(&frame3, size, clear, &mut full_buffer)
        .expect("frame 3 full");
    assert_eq!(
        incremental_buffer, full_buffer,
        "frame 3 partial damage-rect redraw MUST be byte-for-byte identical to full redraw"
    );

    // Frame 4: damage > 85% of viewport must automatically fall back to full redraw
    let mut frame4 = frame3.clone();
    frame4.damage_rectangles = vec![DamageRect {
        x: 0,
        y: 0,
        width: 124,
        height: 92,
    }];
    let partial4 = renderer
        .render_incremental_offscreen(&frame4, size, clear, &mut incremental_buffer)
        .expect("frame 4 incremental");
    assert!(
        !partial4,
        "damage > 85% of viewport must fall back to full redraw"
    );
    assert_eq!(incremental_buffer, full_buffer);
}

#[test]
fn damage_rect_partial_redraw_with_backdrop_blur_matches_full() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");
    let size = SurfaceSize {
        width: 128,
        height: 96,
    };
    let clear = [0.05, 0.08, 0.12, 1.0];

    let mut scene = SceneData {
        clips: vec![identity_clip(128.0, 96.0)],
        quads: vec![
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [8.0, 8.0, 48.0, 80.0],
                background: [1.0, 0.2, 0.2, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [56.0, 8.0, 48.0, 80.0],
                background: [0.2, 0.2, 1.0, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
        ],
        layers: vec![LayerComposite {
            order: 2,
            clip: 0,
            layer: 0,
            source: 1,
            bounds: [36.0, 24.0, 40.0, 40.0],
            corner_radii: [8.0; 4],
            content_bounds: [0.0; 4],
            opacity: 1.0,
            backdrop_sigma: 4.0,
            flags: LayerComposite::SHAPE_FLAG | LayerComposite::BACKDROP_FLAG,
            reserved0: 0,
        }],
        ..Default::default()
    };

    let mut incremental_buffer = vec![0u8; (size.width * size.height * 4) as usize];
    let mut full_buffer = vec![0u8; (size.width * size.height * 4) as usize];

    let first_partial = renderer
        .render_incremental_offscreen(&scene, size, clear, &mut incremental_buffer)
        .expect("frame 1");
    assert!(!first_partial);

    // Mutate a small indicator quad at top-right far from blur, with tight damage rectangle
    scene.quads.push(Quad {
        order: 3,
        clip: 0,
        layer: 0,
        reserved1: 0,
        bounds: [108.0, 10.0, 12.0, 12.0],
        background: [0.0, 1.0, 0.5, 1.0],
        border_color: [0.0; 4],
        corner_radii: [3.0; 4],
        border_widths: [0.0; 4],
    });
    scene.damage_rectangles = vec![DamageRect {
        x: 106,
        y: 8,
        width: 16,
        height: 16,
    }];

    let second_partial = renderer
        .render_incremental_offscreen(&scene, size, clear, &mut incremental_buffer)
        .expect("frame 2");
    assert!(second_partial);
    renderer
        .render_to_pixels(&scene, size, clear, &mut full_buffer)
        .expect("frame 2 full");
    assert_eq!(
        incremental_buffer, full_buffer,
        "partial redraw alongside backdrop blur must match full"
    );

    // Now mutate a region overlapping the blur panel -> blur reach expansion keeps parity exact
    scene.quads[0].background = [0.2, 0.9, 0.2, 1.0];
    scene.damage_rectangles = vec![DamageRect {
        x: 8,
        y: 8,
        width: 48,
        height: 80,
    }];
    let _third_partial = renderer
        .render_incremental_offscreen(&scene, size, clear, &mut incremental_buffer)
        .expect("frame 3");
    renderer
        .render_to_pixels(&scene, size, clear, &mut full_buffer)
        .expect("frame 3 full");
    assert_eq!(
        incremental_buffer, full_buffer,
        "partial redraw touching backdrop blur must match full byte-for-byte"
    );
}

#[test]
fn invalid_texture_clip_and_overflow_damage_rect_do_not_crash() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");
    let size = SurfaceSize {
        width: 64,
        height: 64,
    };

    let scene = SceneData {
        clips: vec![identity_clip(64.0, 64.0)],
        quads: vec![Quad {
            order: 1,
            clip: 9999, // out-of-bounds clip falls back to clip 0
            layer: 0,
            reserved1: 0,
            bounds: [4.0, 4.0, 12.0, 12.0],
            background: [0.2, 0.6, 0.8, 1.0],
            border_color: [0.0; 4],
            corner_radii: [0.0; 4],
            border_widths: [0.0; 4],
        }],
        monochrome_sprites: vec![
            // Missing texture_id + exact texels (unfiltered textureLoad) + huge OOB source
            MonoSprite {
                order: 2,
                clip: 9999,
                texture_id: 4242,
                layer: 0,
                bounds: [20.0, 4.0, 16.0, 16.0],
                color: [1.0, 1.0, 1.0, 1.0],
                source: [50.0, 50.0, 16.0, 16.0],
            },
            // Missing texture_id + filtered sample_mask + negative/OOB source
            MonoSprite {
                order: 3,
                clip: 9999,
                texture_id: 0,
                layer: 0,
                bounds: [20.0, 24.0, 20.0, 20.0],
                color: [1.0, 1.0, 1.0, 1.0],
                source: [-10.0, -10.0, 32.0, 32.0],
            },
        ],
        polychrome_sprites: vec![
            // Missing texture_id + nearest=1 (textureLoad) + OOB source
            PolySprite {
                order: 4,
                clip: 9999,
                texture_id: 9999,
                layer: 0,
                bounds: [40.0, 4.0, 16.0, 16.0],
                source: [100.0, 100.0, 16.0, 16.0],
                corner_radii: [0.0; 4],
                tint: [1.0; 4],
                nearest: 1,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
            // Missing texture_id + linear sampling + OOB source
            PolySprite {
                order: 5,
                clip: 9999,
                texture_id: 9999,
                layer: 0,
                bounds: [40.0, 24.0, 16.0, 16.0],
                source: [100.0, 100.0, 16.0, 16.0],
                corner_radii: [0.0; 4],
                tint: [1.0; 4],
                nearest: 0,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
            },
        ],
        damage_rectangles: vec![
            DamageRect {
                x: -5,
                y: -5,
                width: u32::MAX,
                height: u32::MAX,
            },
            DamageRect {
                x: i32::MAX,
                y: i32::MAX,
                width: u32::MAX,
                height: u32::MAX,
            },
        ],
        ..Default::default()
    };

    let mut buffer = vec![0u8; (size.width * size.height * 4) as usize];
    let first_partial = renderer
        .render_incremental_offscreen(&scene, size, [0.0, 0.0, 0.0, 1.0], &mut buffer)
        .expect("frame 1 with extreme damage/invalid texture");
    assert!(!first_partial);

    // Second frame with width=u32::MAX damage must NOT wrap to empty partial; it must redraw full!
    let mut second_scene = scene.clone();
    second_scene.quads[0].background = [0.9, 0.1, 0.1, 1.0];
    let second_partial = renderer
        .render_incremental_offscreen(&second_scene, size, [0.0, 0.0, 0.0, 1.0], &mut buffer)
        .expect("frame 2 with overflow damage rect");
    assert!(
        !second_partial,
        "u32::MAX damage rect covers full viewport and must trigger full redraw"
    );

    let quad_pixel = pixel_at(&buffer, 64, 10, 10);
    assert!(
        quad_pixel[0] >= 225 && quad_pixel[1] <= 30 && quad_pixel[2] <= 30,
        "updated quad should render: {quad_pixel:?}"
    );
    // Missing 1x1 transparent dummy texture should leave background untouched (black)
    assert_eq!(pixel_at(&buffer, 64, 48, 12), [0, 0, 0, 255]);
}

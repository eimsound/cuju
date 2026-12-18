//! Clip rectangle and root transform tests.

use cuju_platform::{ClipRect, Quad, SceneData};

use super::support::{identity_clip, pixel_at, render_offscreen};
use crate::*;

#[test]
fn clip_rect_rectangular_rounded_and_transform() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    let scene = SceneData {
        clips: vec![
            identity_clip(64.0, 64.0),
            // Rounded clip at [16, 16, 32, 32] with radius 12 and uniform scale 2x + offset (0, 0)
            ClipRect {
                bounds: [16.0, 16.0, 32.0, 32.0],
                corner_radii: [12.0; 4],
                transform: [2.0, 0.0, 0.0],
                clip_flags: 0,
            },
        ],
        quads: vec![Quad {
            order: 1,
            clip: 1,
            layer: 0,
            reserved1: 0,
            // Pre-transform [0, 0, 32, 32] -> post-transform [0, 0, 64, 64] filling whole surface
            bounds: [0.0, 0.0, 32.0, 32.0],
            background: [0.0, 1.0, 0.0, 1.0],
            border_color: [0.0; 4],
            corner_radii: [0.0; 4],
            border_widths: [0.0; 4],
        }],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, 64, 64, [0.0, 0.0, 0.0, 1.0]);

    // Outside clip rectangle -> black
    assert_eq!(pixel_at(&pixels, 64, 8, 8), [0, 0, 0, 255]);
    // Inside clip bounding box but outside rounded corner (16, 16) -> masked to black
    assert_eq!(pixel_at(&pixels, 64, 16, 16), [0, 0, 0, 255]);
    // Center of rounded clip (32, 32) -> solid green
    assert_eq!(pixel_at(&pixels, 64, 32, 32), [0, 255, 0, 255]);
}

#[test]
fn root_clip_zero_hidpi_scale_transform_quad() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    let width = 480u32;
    let height = 240u32;
    let scene = SceneData {
        clips: vec![ClipRect {
            bounds: [0.0, 0.0, width as f32, height as f32],
            corner_radii: [0.0; 4],
            transform: [1.5, 0.0, 0.0],
            clip_flags: 0,
        }],
        quads: vec![Quad {
            order: 1,
            clip: 0,
            layer: 0,
            reserved1: 0,
            // Logical (120, 60, 100, 40) -> physical [180..330] x [90..150] at scale 1.5.
            bounds: [120.0, 60.0, 100.0, 40.0],
            background: [0.0, 0.5, 1.0, 1.0],
            border_color: [1.0, 0.0, 0.0, 1.0],
            corner_radii: [6.0; 4],
            border_widths: [2.0; 4],
        }],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, width, height, [0.0, 0.0, 0.0, 1.0]);

    // Unscaled logical center (170, 80) is outside physical [180..330] x [90..150] -> black
    assert_eq!(pixel_at(&pixels, width, 170, 80), [0, 0, 0, 255]);
    // Scaled center (255, 120) is well outside unscaled [120..220] x [60..100] -> blue fill
    let center = pixel_at(&pixels, width, 255, 120);
    assert!(
        center[0] < 5 && (124..=132).contains(&center[1]) && center[2] > 250 && center[3] == 255,
        "expected blue fill at scaled center (255, 120), got {center:?}"
    );
    // Scaled top border at (255, 91) (border width 2 * 1.5 = 3px -> y in [90..93]) -> red border
    let border = pixel_at(&pixels, width, 255, 91);
    assert!(
        border[0] > 250 && border[1] < 5 && border[2] < 5 && border[3] == 255,
        "expected red border at scaled top edge (255, 91), got {border:?}"
    );
}

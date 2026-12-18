//! Embedded shader, quad, shadow, underline, border, and draw-order tests.

use cuju_platform::{ClipRect, Quad, Renderer, SceneData, Shadow, Underline};

use super::support::{identity_clip, pixel_at, render_offscreen};
use crate::*;

#[test]
fn embedded_spirv_is_valid_header() {
    assert!(!CUJU_SHADER_SPV.is_empty());
    assert!(
        CUJU_SHADER_SPV.len().is_multiple_of(4),
        "SPIR-V bytecode length must be 4-byte aligned, got {}",
        CUJU_SHADER_SPV.len()
    );
    let magic = u32::from_le_bytes(CUJU_SHADER_SPV[0..4].try_into().expect("at least 4 bytes"));
    assert_eq!(magic, SPIRV_MAGIC);
}

#[test]
fn quad_solid_rounded_and_four_side_borders() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");
    assert!(renderer.max_texture_size() >= 256);
    assert!(renderer.supports_mipmaps());

    let scene = SceneData {
        clips: vec![identity_clip(64.0, 64.0)],
        quads: vec![Quad {
            order: 1,
            clip: 0,
            layer: 0,
            reserved1: 0,
            bounds: [8.0, 8.0, 48.0, 48.0],
            background: [0.0, 0.0, 1.0, 1.0],    // blue interior
            border_color: [1.0, 0.0, 0.0, 1.0],  // red border
            corner_radii: [12.0, 12.0, 12.0, 12.0],
            border_widths: [4.0, 2.0, 6.0, 8.0], // L=4, T=2, R=6, B=8
        }],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, 64, 64, [0.0, 0.0, 0.0, 1.0]);

    // Outside quad -> black clear
    assert_eq!(pixel_at(&pixels, 64, 2, 2), [0, 0, 0, 255]);
    // Rounded corner outside arc (8, 8 is corner of bounding box, radius 12 cuts it off)
    assert_eq!(pixel_at(&pixels, 64, 8, 8), [0, 0, 0, 255]);
    // Center interior -> pure blue
    assert_eq!(pixel_at(&pixels, 64, 32, 32), [0, 0, 255, 255]);
    // Left border (x=10 is 2px inside left edge 8, width=4) -> red
    assert_eq!(pixel_at(&pixels, 64, 10, 32), [255, 0, 0, 255]);
    // Right border (x=53 is 3px inside right edge 56, width=6) -> red
    assert_eq!(pixel_at(&pixels, 64, 53, 32), [255, 0, 0, 255]);
    // Bottom border (y=52 is 4px inside bottom edge 56, width=8) -> red
    assert_eq!(pixel_at(&pixels, 64, 32, 52), [255, 0, 0, 255]);
    // Top interior just past 2px top border (y=12 is 4px below top edge 8, border=2) -> blue
    assert_eq!(pixel_at(&pixels, 64, 32, 12), [0, 0, 255, 255]);
    // Rounded arc anti-aliased edge pixel should have intermediate color (neither pure black nor pure red)
    let mut saw_antialiased = false;
    for y in 8..20 {
        for x in 8..20 {
            let pixel = pixel_at(&pixels, 64, x, y);
            if pixel[0] > 10 && pixel[0] < 245 && pixel[2] == 0 {
                saw_antialiased = true;
            }
        }
    }
    assert!(saw_antialiased, "expected anti-aliased corner pixels on rounded quad");
}

#[test]
fn shadow_outer_drop_and_inset() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    // 1. Outer drop shadow on white background
    let outer_scene = SceneData {
        clips: vec![identity_clip(96.0, 96.0)],
        shadows: vec![Shadow {
            order: 1,
            clip: 0,
            layer: 0,
            inset: 0,
            bounds: [28.0, 28.0, 40.0, 40.0],
            corner_radii: [6.0; 4],
            shape_bounds: [28.0, 32.0, 40.0, 40.0], // shifted down 4px
            shape_radii: [6.0; 4],
            color: [0.0, 0.0, 0.0, 0.8],
            sigma: 5.0,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        ..Default::default()
    };
    let outer_pixels = render_offscreen(&mut renderer, &outer_scene, 96, 96, [1.0, 1.0, 1.0, 1.0]);

    // Inside casting box -> outer drop shadow is cut out -> stays white
    assert_eq!(pixel_at(&outer_pixels, 96, 48, 48), [255, 255, 255, 255]);
    // Just below casting box (y=70) -> darkened by shadow
    let near_shadow = pixel_at(&outer_pixels, 96, 48, 70);
    // Farther below casting box (y=78) -> lighter than near_shadow, darker than white
    let far_shadow = pixel_at(&outer_pixels, 96, 48, 78);
    // Far away corner (2, 2) -> untouched white
    let far_corner = pixel_at(&outer_pixels, 96, 2, 2);
    assert_eq!(far_corner, [255, 255, 255, 255]);
    assert!(
        near_shadow[0] < far_shadow[0] && far_shadow[0] < 255,
        "outer shadow monotonic falloff failed: near={near_shadow:?} far={far_shadow:?}"
    );

    // 2. Inset shadow inside box
    let inset_scene = SceneData {
        clips: vec![identity_clip(96.0, 96.0)],
        shadows: vec![Shadow {
            order: 1,
            clip: 0,
            layer: 0,
            inset: 1,
            bounds: [20.0, 20.0, 56.0, 56.0],
            corner_radii: [4.0; 4],
            shape_bounds: [24.0, 26.0, 48.0, 46.0],
            shape_radii: [4.0; 4],
            color: [0.0, 0.0, 0.0, 0.8],
            sigma: 4.0,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        ..Default::default()
    };
    let inset_pixels = render_offscreen(&mut renderer, &inset_scene, 96, 96, [1.0, 1.0, 1.0, 1.0]);

    // Outside box -> untouched white
    assert_eq!(pixel_at(&inset_pixels, 96, 10, 48), [255, 255, 255, 255]);
    // Near inner top edge (y=22) -> darkened by inset shadow
    let inner_edge = pixel_at(&inset_pixels, 96, 48, 22);
    // Deep center (48, 48) -> much lighter than inner edge
    let inner_center = pixel_at(&inset_pixels, 96, 48, 48);
    assert!(
        inner_edge[0] < inner_center[0],
        "inset shadow should darken near inner edge more than center: edge={inner_edge:?} center={inner_center:?}"
    );
}

#[test]
fn underline_straight_and_wavy() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    let scene = SceneData {
        clips: vec![identity_clip(80.0, 40.0)],
        underlines: vec![
            // Straight green underline at y=8..10
            Underline {
                order: 1,
                clip: 0,
                wavy: 0,
                layer: 0,
                bounds: [8.0, 8.0, 64.0, 2.0],
                color: [0.0, 1.0, 0.0, 1.0],
                thickness: 2.0,
                amplitude: 0.0,
                wavelength: 0.0,
                reserved0: 0,
            },
            // Wavy red underline at y=20..32 (center=26, amp=3, wavelength=16)
            Underline {
                order: 2,
                clip: 0,
                wavy: 1,
                layer: 0,
                bounds: [8.0, 20.0, 64.0, 12.0],
                color: [1.0, 0.0, 0.0, 1.0],
                thickness: 2.0,
                amplitude: 3.0,
                wavelength: 16.0,
                reserved0: 0,
            },
        ],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, 80, 40, [0.0, 0.0, 0.0, 1.0]);

    // Straight underline pixels
    assert_eq!(pixel_at(&pixels, 80, 40, 8), [0, 255, 0, 255]);
    assert_eq!(pixel_at(&pixels, 80, 40, 9), [0, 255, 0, 255]);
    assert_eq!(pixel_at(&pixels, 80, 40, 11), [0, 0, 0, 255]);

    // Wavy underline: at x=8+4=12 (quarter wavelength, sin(pi/2)=+1) crest is near y=29,
    // while at x=8+12=20 (3/4 wavelength, sin(3pi/2)=-1) trough is near y=23.
    let crest_bottom = pixel_at(&pixels, 80, 12, 29);
    let crest_top = pixel_at(&pixels, 80, 12, 23);
    let trough_top = pixel_at(&pixels, 80, 20, 23);
    let trough_bottom = pixel_at(&pixels, 80, 20, 29);
    assert!(
        crest_bottom[0] > 180 && crest_top[0] < 30,
        "wavy crest check failed: bottom={crest_bottom:?} top={crest_top:?}"
    );
    assert!(
        trough_top[0] > 180 && trough_bottom[0] < 30,
        "wavy trough check failed: top={trough_top:?} bottom={trough_bottom:?}"
    );
}

#[test]
fn draw_order_and_kind_rank_respected() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    // Submit Quad at order 2 BEFORE Quad at order 1 in input Vec -> order 2 must still draw ON TOP!
    let scene = SceneData {
        clips: vec![identity_clip(32.0, 32.0)],
        quads: vec![
            Quad {
                order: 2,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [8.0, 8.0, 16.0, 16.0],
                background: [0.0, 1.0, 0.0, 1.0], // green on top
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [4.0, 4.0, 24.0, 24.0],
                background: [1.0, 0.0, 0.0, 1.0], // red underneath
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
        ],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, 32, 32, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(pixel_at(&pixels, 32, 16, 16), [0, 255, 0, 255]);
    assert_eq!(pixel_at(&pixels, 32, 5, 5), [255, 0, 0, 255]);
}

#[test]
fn fluent2_split_border_curved_bottom_accent_hidpi() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    for &scale in &[1.0_f32, 1.5_f32] {
        let logical_width = 120.0_f32;
        let logical_height = 52.0_f32;
        let width = (logical_width * scale).round() as u32;
        let height = (logical_height * scale).round() as u32;

        // Fluent 2 split-stroke control geometry in logical pixels:
        //   outer bounds = [10, 10, 100, 32], r = 4
        //   - Background deflated inside 1px border: [11, 11, 98, 30], r = 3
        //   - Quad 1 (main 3-side border): border_widths = (1, 1, 1, 0), r = (4, 4, 4, 4)
        //   - Quad 2 (focused bottom accent): border_widths = (0, 0, 0, 2), r = (4, 4, 4, 4)
        let scene = SceneData {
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
        };

        let pixels = render_offscreen(&mut renderer, &scene, width, height, [0.95, 0.95, 0.95, 1.0]);

        let x0 = (10.0 * scale).round() as u32;
        let x1 = (110.0 * scale).round() as u32;
        let y0 = (10.0 * scale).round() as u32;
        let y1 = (42.0 * scale).round() as u32;
        let radius_pixels = (4.0 * scale).round() as u32;
        let accent_height = (2.0 * scale).round() as u32;
        let middle_x = (x0 + x1) / 2;
        let middle_y = (y0 + y1) / 2;

        // Blue excess isolates the accent border cleanly against neutral white/gray pixels.
        let blue_excess = |x: u32, y: u32| -> f32 {
            let pixel = pixel_at(&pixels, width, x, y);
            pixel[2].saturating_sub(pixel[0]) as f32 / 192.0
        };

        // 1. Straight bottom center has full accent thickness (~2px at 1x, ~3px at 1.5x).
        let mut center_mass = 0.0_f32;
        let mut center_y_numerator = 0.0_f32;
        for y in (y1 - radius_pixels - 2)..(y1 + 1) {
            let coverage = blue_excess(middle_x, y);
            center_mass += coverage;
            center_y_numerator += coverage * (y as f32 + 0.5);
        }
        let center_centroid_y = center_y_numerator / center_mass;
        assert!(
            (center_mass - accent_height as f32).abs() < 0.25,
            "[scale={scale}] center accent thickness should be ~{accent_height}px, got {center_mass:.3}"
        );

        // 2. Top, left, and right midpoints are neutral gray border (zero blue accent bleed).
        assert!(blue_excess(middle_x, y0) < 0.02, "[scale={scale}] top border must not have accent");
        assert!(blue_excess(x0, middle_y) < 0.02, "[scale={scale}] left border must not have accent");
        assert!(
            blue_excess(x1 - 1, middle_y) < 0.02,
            "[scale={scale}] right border must not have accent"
        );

        // 3. Both bottom-left and bottom-right rounded corners curve UPWARD and taper smoothly
        //    toward the vertical edges (not a flat rectangle!).
        for (side, corner_column_near_edge, outer_box_corner_x) in [
            ("bottom-left", x0 + 1, x0),
            ("bottom-right", x1 - 2, x1 - 1),
        ] {
            // Extreme bounding-box corner pixel is outside the r=4 arc -> zero accent.
            assert!(
                blue_excess(outer_box_corner_x, y1 - 1) < 0.15,
                "[scale={scale} {side}] extreme box corner ({outer_box_corner_x}, {}) must be rounded off, coverage={:.3}",
                y1 - 1,
                blue_excess(outer_box_corner_x, y1 - 1)
            );

            let mut edge_mass = 0.0_f32;
            let mut edge_y_numerator = 0.0_f32;
            let mut topmost_accent_y = y1;
            for y in (y1 - radius_pixels - 2)..(y1 + 1) {
                let coverage = blue_excess(corner_column_near_edge, y);
                if coverage > 0.08 {
                    topmost_accent_y = topmost_accent_y.min(y);
                }
                edge_mass += coverage;
                edge_y_numerator += coverage * (y as f32 + 0.5);
            }
            assert!(
                edge_mass > 0.15,
                "[scale={scale} {side}] expected visible curved accent at x={corner_column_near_edge}, mass={edge_mass:.3}"
            );
            let edge_centroid_y = edge_y_numerator / edge_mass;
            assert!(
                edge_centroid_y < center_centroid_y - 0.5,
                "[scale={scale} {side}] accent must curve UPWARD at corner: edge_centroid_y={edge_centroid_y:.3} vs center_centroid_y={center_centroid_y:.3}"
            );
            assert!(
                topmost_accent_y < y1 - accent_height,
                "[scale={scale} {side}] accent arc must rise above straight bottom strip: topmost_y={topmost_accent_y} vs strip_top={}",
                y1 - accent_height
            );
            assert!(
                edge_mass < center_mass * 0.8,
                "[scale={scale} {side}] accent thickness must taper near vertical edge: edge_mass={edge_mass:.3} vs center_mass={center_mass:.3}"
            );
        }
    }
}

#[test]
fn split_rounded_quad_has_no_seams_and_opaque_cover_skips_occluded() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");
    let width = 160u32;
    let height = 160u32;

    // Large rounded+bordered quads (> 2048px interior -> exercises split interior + 10-vert ring)
    // layered over an opaque fullscreen background covering an occluded red quad underneath.
    let scene = SceneData {
        clips: vec![ClipRect {
            bounds: [0.0, 0.0, width as f32, height as f32],
            corner_radii: [0.0; 4],
            transform: [1.0, 0.0, 0.0],
            clip_flags: 0,
        }],
        quads: vec![
            // Occluded red quad underneath opaque fullscreen cover
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [0.0, 0.0, width as f32, height as f32],
                background: [1.0, 0.0, 0.0, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            // Opaque fullscreen cover (white) -> exercises occluded-batch & clear skipping
            Quad {
                order: 2,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [0.0, 0.0, width as f32, height as f32],
                background: [1.0, 1.0, 1.0, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            // Translucent rounded card with border (120x120, r=8, bw=2 -> ~100x100 split interior)
            Quad {
                order: 3,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [20.0, 20.0, 120.0, 120.0],
                background: [0.0, 0.4, 0.8, 0.5],
                border_color: [0.0, 0.0, 0.0, 1.0],
                corner_radii: [8.0; 4],
                border_widths: [2.0; 4],
            },
        ],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, width, height, [1.0, 0.0, 1.0, 1.0]);

    // Outside card: exact opaque white cover (no magenta clear, no occluded red bleed)
    assert_eq!(pixel_at(&pixels, width, 4, 4), [255, 255, 255, 255]);
    assert_eq!(pixel_at(&pixels, width, 20, 20), [255, 255, 255, 255]); // rounded-off corner

    // Border midpoint: solid black border
    assert_eq!(pixel_at(&pixels, width, 80, 21), [0, 0, 0, 255]);
    assert_eq!(pixel_at(&pixels, width, 21, 80), [0, 0, 0, 255]);

    // Every single pixel inside the interior (including along the split seam at x=29, 30, 130, 131
    // and y=29, 30, 130, 131) must be identical premul 50% blue over white — zero seam or double-blend!
    let expected = pixel_at(&pixels, width, 80, 80);
    assert!(
        expected[0] >= 125 && expected[0] <= 130 && expected[2] >= 225 && expected[2] <= 232,
        "unexpected blended interior pixel: {expected:?}"
    );
    for y in 26..134 {
        for x in 26..134 {
            let got = pixel_at(&pixels, width, x, y);
            assert_eq!(
                got, expected,
                "seam or double-blend mismatch at ({x}, {y}): got {got:?}, expected {expected:?}"
            );
        }
    }
}

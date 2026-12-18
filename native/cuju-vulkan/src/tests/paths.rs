//! Path fill coverage tests.

use cuju_platform::{PathFill, PathVertex, SceneData};

use super::support::{identity_clip, pixel_at, render_offscreen};
use crate::*;

#[test]
fn path_fill_4x_msaa_nonzero_and_evenodd() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    // Triangle 1 (non-zero, cyan) inside bounds [8, 8, 40, 40]:
    // vertices relative to bounds.xy: (0, 0), (40, 0), (20, 40)
    let triangle_vertices = vec![
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 40.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 20.0, y: 40.0, u: 0.0, v: 0.0 },
        // Two overlapping squares for even-odd punch-out test inside [56, 8, 32, 32]:
        // Outer 32x32 square
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 32.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 32.0, y: 32.0, u: 0.0, v: 0.0 },
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 32.0, y: 32.0, u: 0.0, v: 0.0 },
        PathVertex { x: 0.0, y: 32.0, u: 0.0, v: 0.0 },
        // Inner 16x16 square (same winding -> even-odd cancels center to 0!)
        PathVertex { x: 8.0, y: 8.0, u: 0.0, v: 0.0 },
        PathVertex { x: 24.0, y: 8.0, u: 0.0, v: 0.0 },
        PathVertex { x: 24.0, y: 24.0, u: 0.0, v: 0.0 },
        PathVertex { x: 8.0, y: 8.0, u: 0.0, v: 0.0 },
        PathVertex { x: 24.0, y: 24.0, u: 0.0, v: 0.0 },
        PathVertex { x: 8.0, y: 24.0, u: 0.0, v: 0.0 },
    ];

    let scene = SceneData {
        clips: vec![identity_clip(96.0, 56.0)],
        path_fills: vec![
            PathFill {
                order: 1,
                clip: 0,
                vertex_count: 3,
                layer: 0,
                bounds: [8.0, 8.0, 40.0, 40.0],
                color: [0.0, 1.0, 1.0, 1.0],
                fill_rule: 0,
                vertex_start: 0,
            },
            PathFill {
                order: 2,
                clip: 0,
                vertex_count: 12,
                layer: 0,
                bounds: [56.0, 8.0, 32.0, 32.0],
                color: [1.0, 1.0, 0.0, 1.0],
                fill_rule: PATH_FILL_RULE_EVEN_ODD,
                vertex_start: 3,
            },
        ],
        path_vertices: triangle_vertices,
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, 96, 56, [0.0, 0.0, 0.0, 1.0]);

    // Inside triangle (28, 16) -> solid cyan
    assert_eq!(pixel_at(&pixels, 96, 28, 16), [0, 255, 255, 255]);
    // Outside triangle bottom-left corner (10, 44) -> background black
    assert_eq!(pixel_at(&pixels, 96, 10, 44), [0, 0, 0, 255]);
    // Diagonal edge of triangle should have 4x MSAA partial coverage (e.g. 64, 128, or 191)
    let mut saw_msaa = false;
    for y in 8..48 {
        for x in 8..48 {
            let pixel = pixel_at(&pixels, 96, x, y);
            if pixel[1] > 10 && pixel[1] < 245 {
                saw_msaa = true;
            }
        }
    }
    assert!(saw_msaa, "expected 4x MSAA partial coverage along diagonal path edge");

    // Even-odd hollow square: ring (60, 12) is yellow, hole center (72, 24) is black!
    assert_eq!(pixel_at(&pixels, 96, 60, 12), [255, 255, 0, 255]);
    assert_eq!(pixel_at(&pixels, 96, 72, 24), [0, 0, 0, 255]);
}

#[test]
fn skipped_and_invalid_path_fills_produce_zero_ghost_pixels() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    // Valid right triangle covering [8..32, 8..32]
    let vertices = vec![
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 24.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 24.0, y: 24.0, u: 0.0, v: 0.0 },
    ];

    let first_scene = SceneData {
        clips: vec![identity_clip(64.0, 64.0)],
        path_vertices: vertices.clone(),
        path_fills: vec![
            // Valid path rendered into Layer 0 at (8, 8, 24, 24)
            PathFill {
                order: 1,
                clip: 0,
                vertex_count: 3,
                layer: 0,
                bounds: [8.0, 8.0, 24.0, 24.0],
                color: [1.0, 0.0, 0.0, 1.0],
                fill_rule: 0,
                vertex_start: 0,
            },
            // Skipped: vertex_count == 0 (must NOT sample stale Layer 0 coverage!)
            PathFill {
                order: 2,
                clip: 0,
                vertex_count: 0,
                layer: 0,
                bounds: [8.0, 8.0, 24.0, 24.0],
                color: [0.0, 1.0, 0.0, 1.0],
                fill_rule: 0,
                vertex_start: 0,
            },
            // Skipped: out-of-range vertex start (must NOT sample Layer 0 coverage!)
            PathFill {
                order: 3,
                clip: 0,
                vertex_count: 3,
                layer: 0,
                bounds: [0.0, 0.0, 64.0, 64.0],
                color: [0.0, 0.0, 1.0, 1.0],
                fill_rule: 0,
                vertex_start: 999,
            },
        ],
        ..Default::default()
    };

    let first_pixels = render_offscreen(&mut renderer, &first_scene, 64, 64, [0.0, 0.0, 0.0, 1.0]);
    // Inside valid triangle (26, 12): pure red, no green or blue ghost overlay
    let inside = pixel_at(&first_pixels, 64, 26, 12);
    assert_eq!(inside, [255, 0, 0, 255], "valid path corrupted by skipped paths: {inside:?}");
    // Outside valid triangle (e.g. (2, 2) and (48, 48)): pure black
    assert_eq!(pixel_at(&first_pixels, 64, 2, 2), [0, 0, 0, 255]);
    assert_eq!(pixel_at(&first_pixels, 64, 48, 48), [0, 0, 0, 255]);

    // Frame 2: ONLY invalid paths at the exact same coordinates as Frame 1's valid path
    // (path_targets still holds Frame 1's Layer 0 coverage texture!)
    let second_scene = SceneData {
        clips: vec![identity_clip(64.0, 64.0)],
        path_vertices: vertices,
        path_fills: vec![
            PathFill {
                order: 1,
                clip: 0,
                vertex_count: 0,
                layer: 0,
                bounds: [8.0, 8.0, 24.0, 24.0],
                color: [0.0, 1.0, 0.0, 1.0],
                fill_rule: 0,
                vertex_start: 0,
            },
            PathFill {
                order: 2,
                clip: 0,
                vertex_count: 3,
                layer: 0,
                bounds: [0.0, 0.0, 64.0, 64.0],
                color: [0.0, 1.0, 1.0, 1.0],
                fill_rule: 0,
                vertex_start: 500,
            },
        ],
        ..Default::default()
    };

    let second_pixels = render_offscreen(&mut renderer, &second_scene, 64, 64, [0.0, 0.0, 0.0, 1.0]);
    for y in 0..64 {
        for x in 0..64 {
            assert_eq!(
                pixel_at(&second_pixels, 64, x, y),
                [0, 0, 0, 255],
                "ghost pixel detected at ({x}, {y}) from skipped PathFill"
            );
        }
    }
}

#[test]
fn path_coverage_cache_reuses_unchanged_paths_and_invalidates_on_change() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");
    let size = cuju_platform::SurfaceSize {
        width: 64,
        height: 64,
    };
    let clear = [0.0, 0.0, 0.0, 1.0];

    let initial_scene = SceneData {
        clips: vec![identity_clip(64.0, 64.0)],
        path_vertices: vec![
            PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
            PathVertex { x: 20.0, y: 0.0, u: 0.0, v: 0.0 },
            PathVertex { x: 0.0, y: 20.0, u: 0.0, v: 0.0 },
        ],
        path_fills: vec![PathFill {
            order: 1,
            clip: 0,
            vertex_count: 3,
            layer: 0,
            bounds: [8.0, 8.0, 20.0, 20.0],
            color: [1.0, 0.2, 0.2, 1.0],
            fill_rule: 0,
            vertex_start: 0,
        }],
        quads: vec![cuju_platform::Quad {
            order: 2,
            clip: 0,
            layer: 0,
            reserved1: 0,
            bounds: [40.0, 40.0, 16.0, 16.0],
            background: [0.2, 0.8, 0.2, 1.0],
            border_color: [0.0; 4],
            corner_radii: [0.0; 4],
            border_widths: [0.0; 4],
        }],
        ..Default::default()
    };

    let mut frame_one_output = vec![0u8; 64 * 64 * 4];
    let _ = renderer
        .render_incremental_offscreen(&initial_scene, size, clear, &mut frame_one_output)
        .expect("frame 1");
    assert!(
        pixel_at(&frame_one_output, 64, 12, 12)[0] > 200,
        "initial path triangle must rasterize"
    );

    // Frame 2: same path, quad color changes inside partial damage rect -> path coverage reused
    let mut partial_scene = initial_scene.clone();
    partial_scene.quads[0].background = [0.2, 0.3, 0.9, 1.0];
    partial_scene.damage_rectangles = vec![cuju_platform::DamageRect {
        x: 38,
        y: 38,
        width: 20,
        height: 20,
    }];
    let mut frame_two_partial_output = vec![0u8; 64 * 64 * 4];
    let was_partial = renderer
        .render_incremental_offscreen(&partial_scene, size, clear, &mut frame_two_partial_output)
        .expect("frame 2 partial");
    assert!(was_partial, "expected partial redraw on quad-only update");

    let mut full_scene = partial_scene.clone();
    full_scene.damage_rectangles.clear();
    let frame_two_full_output = render_offscreen(&mut renderer, &full_scene, 64, 64, clear);
    assert_eq!(
        frame_two_partial_output, frame_two_full_output,
        "cached path + culled partial frame must match full redraw"
    );

    // Frame 3: move & flip path triangle (vertices relative to bounds.xy) -> cache must invalidate
    let mut moved_scene = initial_scene.clone();
    moved_scene.path_vertices = vec![
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 24.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 24.0, y: 20.0, u: 0.0, v: 0.0 },
    ];
    moved_scene.path_fills[0].bounds = [32.0, 8.0, 24.0, 20.0];
    let frame_three_output = render_offscreen(&mut renderer, &moved_scene, 64, 64, clear);
    assert_eq!(
        pixel_at(&frame_three_output, 64, 12, 12),
        [0, 0, 0, 255],
        "old path location must be cleared"
    );
    assert!(
        pixel_at(&frame_three_output, 64, 52, 12)[0] > 200,
        "new path location must be rasterized"
    );
    assert_eq!(
        pixel_at(&frame_three_output, 64, 34, 24),
        [0, 0, 0, 255],
        "outside flipped triangle must stay black"
    );
}

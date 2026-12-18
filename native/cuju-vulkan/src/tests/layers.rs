//! Offscreen layer, compositing, and backdrop blur tests.

use cuju_platform::{LayerComposite, PathFill, PathVertex, Quad, SceneData, SurfaceSize};

use super::support::{identity_clip, pixel_at, render_offscreen};
use crate::batch::{PreparedScene, PxRect};
use crate::*;

#[test]
fn layer_composite_opacity_and_backdrop_blur() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    let scene = SceneData {
        clips: vec![identity_clip(96.0, 64.0)],
        quads: vec![
            // Layer 0 background: left half red, right half white (creates a sharp vertical edge at x=48)
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [0.0, 0.0, 48.0, 64.0],
                background: [1.0, 0.0, 0.0, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [48.0, 0.0, 48.0, 64.0],
                background: [1.0, 1.0, 1.0, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            // Layer 1 child content: solid blue quad inside [8, 8, 24, 24]
            Quad {
                order: 1,
                clip: 0,
                layer: 1,
                reserved1: 0,
                bounds: [8.0, 8.0, 24.0, 24.0],
                background: [0.0, 0.0, 1.0, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
        ],
        layers: vec![
            // Composite Layer 1 onto Layer 0 at 50% opacity (blue 0.5 over red 1.0 -> (128, 0, 128, 255))
            LayerComposite {
                order: 2,
                clip: 0,
                layer: 0,
                source: 1,
                bounds: [8.0, 8.0, 24.0, 24.0],
                corner_radii: [0.0; 4],
                content_bounds: [8.0, 8.0, 24.0, 24.0],
                opacity: 0.5,
                backdrop_sigma: 0.0,
                flags: LayerComposite::SHAPE_FLAG,
                reserved0: 0,
            },
            // Backdrop blur panel spanning the red/white seam at x=36..60, y=16..48
            LayerComposite {
                order: 3,
                clip: 0,
                layer: 0,
                source: 2,
                bounds: [36.0, 16.0, 24.0, 32.0],
                corner_radii: [6.0; 4],
                content_bounds: [0.0; 4],
                opacity: 1.0,
                backdrop_sigma: 4.0,
                flags: LayerComposite::SHAPE_FLAG | LayerComposite::BACKDROP_FLAG,
                reserved0: 0,
            },
        ],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &scene, 96, 64, [0.0, 0.0, 0.0, 1.0]);

    // Layer 1 opacity composite at (20, 20): 0.5*blue over 1.0*red -> R≈128, G=0, B≈128
    let opacity_pixel = pixel_at(&pixels, 96, 20, 20);
    assert!(
        (opacity_pixel[0] as i32 - 128).abs() <= 2
            && opacity_pixel[1] == 0
            && (opacity_pixel[2] as i32 - 128).abs() <= 2,
        "layer opacity composite mismatch: {opacity_pixel:?}"
    );

    // Backdrop blur seam: just left of x=48 (x=47, y=32) was pure red (255,0,0), now blurred
    // with white on the right -> G and B channels must rise significantly!
    let blurred_left = pixel_at(&pixels, 96, 47, 32);
    let unblurred_left = pixel_at(&pixels, 96, 47, 4);
    assert_eq!(unblurred_left, [255, 0, 0, 255]);
    assert!(
        blurred_left[1] > 40 && blurred_left[1] < 200,
        "expected Gaussian backdrop blur across seam, got {blurred_left:?}"
    );
}

#[test]
fn nested_offscreen_layers_and_ssbo_growth_steady_state() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");

    // Nested layers: Layer 2 (white quad) -> composited at 0.5 into Layer 1 -> composited at 0.5 into Layer 0 (black)
    // Expected resulting gray ~= 0.25 * 255 = 64
    let nested_scene = SceneData {
        clips: vec![identity_clip(64.0, 64.0)],
        quads: vec![Quad {
            order: 1,
            clip: 0,
            layer: 2,
            reserved1: 0,
            bounds: [16.0, 16.0, 32.0, 32.0],
            background: [1.0, 1.0, 1.0, 1.0],
            border_color: [0.0; 4],
            corner_radii: [0.0; 4],
            border_widths: [0.0; 4],
        }],
        layers: vec![
            LayerComposite {
                order: 1,
                clip: 0,
                layer: 0,
                source: 1,
                bounds: [16.0, 16.0, 32.0, 32.0],
                corner_radii: [0.0; 4],
                content_bounds: [16.0, 16.0, 32.0, 32.0],
                opacity: 0.5,
                backdrop_sigma: 0.0,
                flags: LayerComposite::SHAPE_FLAG,
                reserved0: 0,
            },
            LayerComposite {
                order: 1,
                clip: 0,
                layer: 1,
                source: 2,
                bounds: [16.0, 16.0, 32.0, 32.0],
                corner_radii: [0.0; 4],
                content_bounds: [16.0, 16.0, 32.0, 32.0],
                opacity: 0.5,
                backdrop_sigma: 0.0,
                flags: LayerComposite::SHAPE_FLAG,
                reserved0: 0,
            },
        ],
        ..Default::default()
    };

    let nested_pixels = render_offscreen(&mut renderer, &nested_scene, 64, 64, [0.0, 0.0, 0.0, 1.0]);
    let center = pixel_at(&nested_pixels, 64, 32, 32);
    assert!(
        (center[0] as i32 - 64).abs() <= 2
            && (center[1] as i32 - 64).abs() <= 2
            && (center[2] as i32 - 64).abs() <= 2,
        "nested 0.5 * 0.5 opacity should produce ~64 gray, got {center:?}"
    );

    // Exceed initial 256-quad SSBO capacity to verify dynamic growth + descriptor rebind + steady-state reuse
    let mut many_quads = Vec::with_capacity(400);
    for i in 0..400u32 {
        let x = (i % 20) * 3;
        let y = (i / 20) * 3;
        many_quads.push(Quad {
            order: 1,
            clip: 0,
            layer: 0,
            reserved1: 0,
            bounds: [x as f32, y as f32, 2.0, 2.0],
            background: [0.0, 0.8, 1.0, 1.0],
            border_color: [0.0; 4],
            corner_radii: [0.0; 4],
            border_widths: [0.0; 4],
        });
    }
    let big_scene = SceneData {
        clips: vec![identity_clip(64.0, 64.0)],
        quads: many_quads,
        ..Default::default()
    };

    let (_, initial_capacity) = renderer.quad_buffer_info();
    let first_pixels = render_offscreen(&mut renderer, &big_scene, 64, 64, [0.0, 0.0, 0.0, 1.0]);
    let (grown_handle, grown_capacity) = renderer.quad_buffer_info();
    assert!(
        grown_capacity > initial_capacity,
        "quad SSBO should have grown for 400 quads"
    );
    // Verify quad #399 at (19*3, 19*3) = (57, 57) rendered
    let last_quad_pixel = pixel_at(&first_pixels, 64, 57, 57);
    assert_eq!(last_quad_pixel[0], 0);
    assert!(last_quad_pixel[1] >= 200 && last_quad_pixel[2] == 255);

    // Second frame at same size must reuse the exact same VkBuffer handle (zero reallocation)
    let second_pixels = render_offscreen(&mut renderer, &big_scene, 64, 64, [0.0, 0.0, 0.0, 1.0]);
    let (steady_handle, steady_capacity) = renderer.quad_buffer_info();
    assert_eq!(steady_handle, grown_handle);
    assert_eq!(steady_capacity, grown_capacity);
    assert_eq!(first_pixels, second_pixels);
}

#[test]
fn non_64px_aligned_backdrop_blur_and_multilayer_path_fill() {
    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");
    let size = SurfaceSize {
        width: 100,
        height: 70,
    };

    // Verify exact-size intermediate target allocation (NOT rounded up to 128x128)
    let (intermediate_width, intermediate_height) = renderer
        .ensure_swapchain_intermediate_dims(size)
        .expect("exact-size intermediate");
    assert_eq!((intermediate_width, intermediate_height), (100, 70));

    // 1. Non-64px-aligned backdrop blur reaching the right/bottom window edges
    let blur_scene = SceneData {
        clips: vec![identity_clip(100.0, 70.0)],
        quads: vec![
            // Left half: pure red
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [0.0, 0.0, 50.0, 70.0],
                background: [1.0, 0.0, 0.0, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            // Right half: pure green all the way to (100, 70)
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [50.0, 0.0, 50.0, 70.0],
                background: [0.0, 1.0, 0.0, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
        ],
        layers: vec![
            // Backdrop blur panel flush with right/bottom edges (76..100, 46..70) over solid green
            LayerComposite {
                order: 2,
                clip: 0,
                layer: 0,
                source: 1,
                bounds: [76.0, 46.0, 24.0, 24.0],
                corner_radii: [0.0; 4],
                content_bounds: [0.0; 4],
                opacity: 1.0,
                backdrop_sigma: 5.0,
                flags: LayerComposite::BACKDROP_FLAG,
                reserved0: 0,
            },
            // Backdrop blur panel straddling the red/green seam with sigma=10 (factor=2 downsample)
            LayerComposite {
                order: 3,
                clip: 0,
                layer: 0,
                source: 2,
                bounds: [40.0, 10.0, 20.0, 24.0],
                corner_radii: [0.0; 4],
                content_bounds: [0.0; 4],
                opacity: 1.0,
                backdrop_sigma: 10.0,
                flags: LayerComposite::BACKDROP_FLAG,
                reserved0: 0,
            },
        ],
        ..Default::default()
    };

    let pixels = render_offscreen(&mut renderer, &blur_scene, 100, 70, [0.0, 0.0, 0.0, 1.0]);
    // Bottom-right corner (99, 69) inside backdrop blur over solid green must remain pure green
    // (no dark padding bleed from non-64px-aligned edges!).
    let corner = pixel_at(&pixels, 100, 99, 69);
    assert!(
        corner[0] <= 2 && corner[1] >= 252 && corner[2] <= 2 && corner[3] == 255,
        "edge backdrop blur sampled outside exact viewport at (99, 69): {corner:?}"
    );
    // Seam pixel (50, 22) inside sigma=10 blur panel must blend red + green cleanly
    let seam = pixel_at(&pixels, 100, 50, 22);
    assert!(
        seam[0] > 70 && seam[0] < 190 && seam[1] > 70 && seam[1] < 190,
        "expected balanced red+green blur across seam at (50, 22), got {seam:?}"
    );

    // 2. Multi-layer 4x MSAA PathFill (forces >= 2 coverage array layers so sequential
    //    path_coverage_render_pass instances share msaa_color & stencil_image).
    renderer.set_max_texture_size_for_test(256);
    let rectangle_vertices = vec![
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 40.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 40.0, y: 60.0, u: 0.0, v: 0.0 },
        PathVertex { x: 0.0, y: 0.0, u: 0.0, v: 0.0 },
        PathVertex { x: 40.0, y: 60.0, u: 0.0, v: 0.0 },
        PathVertex { x: 0.0, y: 60.0, u: 0.0, v: 0.0 },
    ];
    // Each 40x60 path fills 6 per row (width 256 -> floor(257/41)=6) and 4 rows per 256px height
    // -> 24 paths fill Layer 0, 25th+ paths spill onto Layer 1.
    let mut path_fills = Vec::new();
    for i in 0..24u32 {
        path_fills.push(PathFill {
            order: 1 + i,
            clip: 0,
            vertex_count: 6,
            layer: 0,
            bounds: [4.0, 5.0, 40.0, 60.0],
            color: [1.0, 0.0, 0.0, 1.0], // red on left half (Layer 0)
            fill_rule: 0,
            vertex_start: 0,
        });
    }
    // Final path lands in Layer 1 on the right half in pure blue
    path_fills.push(PathFill {
        order: 30,
        clip: 0,
        vertex_count: 6,
        layer: 0,
        bounds: [56.0, 5.0, 40.0, 60.0],
        color: [0.0, 0.0, 1.0, 1.0],
        fill_rule: 0,
        vertex_start: 0,
    });

    let path_scene = SceneData {
        clips: vec![identity_clip(100.0, 70.0)],
        path_vertices: rectangle_vertices,
        path_fills,
        ..Default::default()
    };

    let path_pixels = render_offscreen(&mut renderer, &path_scene, 100, 70, [0.0, 0.0, 0.0, 1.0]);
    assert!(
        renderer.prepared_path_tex_layers() >= 2,
        "expected multi-layer path packing (>=2 layers), got {}",
        renderer.prepared_path_tex_layers()
    );
    // Layer 0 path on left half
    assert_eq!(pixel_at(&path_pixels, 100, 24, 35), [255, 0, 0, 255]);
    // Layer 1 path on right half
    assert_eq!(pixel_at(&path_pixels, 100, 76, 35), [0, 0, 255, 255]);
    // Gap between left and right paths stays clean black
    assert_eq!(pixel_at(&path_pixels, 100, 50, 35), [0, 0, 0, 255]);
}

/// The Clever scene emits the composite of an inner layer before that of its outer layer; the inner
/// one must still be planned and clipped inside the outer one.
#[test]
fn inner_layer_composited_first_is_clipped_to_outer_layer() {
    let surface = [0.0, 0.0, 64.0, 64.0];
    let outer_bounds = [8.0, 8.0, 20.0, 20.0];
    let composite = |source, layer, bounds| LayerComposite {
        order: 2,
        layer,
        source,
        bounds,
        content_bounds: bounds,
        opacity: 1.0,
        ..LayerComposite::default()
    };
    let scene = SceneData {
        clips: vec![identity_clip(64.0, 64.0)],
        quads: vec![Quad {
            order: 1,
            layer: 2,
            bounds: surface,
            background: [0.0, 1.0, 0.0, 1.0],
            ..Quad::default()
        }],
        layers: vec![composite(2, 1, surface), composite(1, 0, outer_bounds)],
        ..SceneData::default()
    };

    let mut prepared = PreparedScene::default();
    let size = SurfaceSize {
        width: 64,
        height: 64,
    };
    prepared.prepare(&scene, size, 4096);
    assert_eq!(prepared.layer_plans[1].rectangle, PxRect::new(8, 8, 20, 20));
    assert_eq!(prepared.layer_plans[2].rectangle, PxRect::new(8, 8, 20, 20));

    let mut renderer = VulkanRenderer::new_headless().expect("headless vulkan init");
    let pixels = render_offscreen(&mut renderer, &scene, 64, 64, [0.0; 4]);
    for (x, y) in (0..64).flat_map(|y| (0..64).map(move |x| (x, y))) {
        let inside = (8..28).contains(&x) && (8..28).contains(&y);
        let expected = if inside { [0, 255, 0, 255] } else { [0; 4] };
        assert_eq!(pixel_at(&pixels, 64, x, y), expected, "pixel ({x},{y})");
    }
}

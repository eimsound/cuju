//! Software renderer incremental damage redraw.

use cuju_platform::{
    DamageRect, LayerComposite, Quad, Renderer, SceneData, Shadow, SurfaceSize, Underline,
};

use crate::{compare_images, SoftwareRenderer};
use crate::tests::support::identity_clip;

#[test]
fn software_renderer_incremental_damage_redraw_matches_full_frame_zero_diff() {
    let size = SurfaceSize {
        width: 160,
        height: 120,
    };
    let clear = [0.11, 0.13, 0.17, 1.0];

    let mut software = SoftwareRenderer::default();
    software.resize(size).expect("resize");

    let frame1 = SceneData {
        clips: vec![identity_clip(160.0, 120.0)],
        shadows: vec![Shadow {
            order: 1,
            clip: 0,
            layer: 0,
            inset: 0,
            bounds: [12.0, 12.0, 56.0, 88.0],
            corner_radii: [8.0; 4],
            shape_bounds: [12.0, 15.0, 56.0, 88.0],
            shape_radii: [8.0; 4],
            color: [0.0, 0.0, 0.0, 0.5],
            sigma: 3.5,
            reserved0: 0,
            reserved1: 0,
            reserved2: 0,
        }],
        quads: vec![
            Quad {
                order: 2,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [12.0, 12.0, 56.0, 88.0],
                background: [0.22, 0.35, 0.65, 1.0],
                border_color: [0.85, 0.9, 1.0, 1.0],
                corner_radii: [8.0; 4],
                border_widths: [2.0; 4],
            },
            // Mutable badge on right
            Quad {
                order: 2,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [96.0, 20.0, 44.0, 24.0],
                background: [0.9, 0.25, 0.25, 1.0],
                border_color: [1.0, 1.0, 1.0, 1.0],
                corner_radii: [6.0; 4],
                border_widths: [1.5; 4],
            },
        ],
        underlines: vec![Underline {
            order: 3,
            clip: 0,
            wavy: 1,
            layer: 0,
            bounds: [18.0, 64.0, 42.0, 8.0],
            color: [1.0, 0.9, 0.2, 1.0],
            thickness: 1.5,
            amplitude: 2.0,
            wavelength: 10.0,
            reserved0: 0,
        }],
        ..Default::default()
    };

    let mut full_buffer = vec![0u8; (size.width * size.height * 4) as usize];

    // Frame 1: initial render must be full redraw
    assert!(!software.render_incremental(&frame1, clear).unwrap());
    software
        .render_to_pixels(&frame1, size, clear, &mut full_buffer)
        .unwrap();
    let report1 = compare_images(
        &full_buffer,
        software.surface_pixels(),
        size.width,
        size.height,
        0,
    );
    assert!(report1.is_match(), "frame 1 mismatch: {report1}");

    // Frame 2: mutate only right badge + provide tight DamageRect
    let mut frame2 = frame1.clone();
    frame2.quads[1].bounds = [100.0, 22.0, 36.0, 20.0];
    frame2.quads[1].background = [0.15, 0.85, 0.45, 1.0];
    frame2.damage_rectangles = vec![DamageRect {
        x: 94,
        y: 18,
        width: 48,
        height: 28,
    }];
    assert!(
        software.render_incremental(&frame2, clear).unwrap(),
        "frame 2 should use partial damage-rect redraw"
    );
    assert_eq!(software.partial_render_count(), 1);
    software
        .render_to_pixels(&frame2, size, clear, &mut full_buffer)
        .unwrap();
    let report2 = compare_images(
        &full_buffer,
        software.surface_pixels(),
        size.width,
        size.height,
        0,
    );
    assert!(
        report2.is_match(),
        "frame 2 incremental vs full must have 0-pixel diff: {report2}"
    );

    // Frame 3: add translucent pill at bottom-right with DamageRect
    let mut frame3 = frame2.clone();
    frame3.quads.push(Quad {
        order: 3,
        clip: 0,
        layer: 0,
        reserved1: 0,
        bounds: [92.0, 70.0, 48.0, 28.0],
        background: [0.95, 0.55, 0.15, 0.8],
        border_color: [1.0, 0.9, 0.6, 1.0],
        corner_radii: [10.0; 4],
        border_widths: [1.0; 4],
    });
    frame3.damage_rectangles = vec![DamageRect {
        x: 90,
        y: 68,
        width: 52,
        height: 32,
    }];
    assert!(software.render_incremental(&frame3, clear).unwrap());
    assert_eq!(software.partial_render_count(), 2);
    software
        .render_to_pixels(&frame3, size, clear, &mut full_buffer)
        .unwrap();
    let report3 = compare_images(
        &full_buffer,
        software.surface_pixels(),
        size.width,
        size.height,
        0,
    );
    assert!(
        report3.is_match(),
        "frame 3 incremental vs full must have 0-pixel diff: {report3}"
    );
}

#[test]
fn software_renderer_incremental_damage_with_backdrop_blur_zero_diff() {
    let size = SurfaceSize {
        width: 160,
        height: 120,
    };
    let clear = [0.08, 0.1, 0.12, 1.0];

    let mut software = SoftwareRenderer::default();
    software.resize(size).unwrap();

    let mut scene = SceneData {
        clips: vec![identity_clip(160.0, 120.0)],
        quads: vec![
            // Background quad partially behind backdrop blur
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [20.0, 20.0, 50.0, 60.0],
                background: [0.9, 0.2, 0.2, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            // Offscreen frosted layer overlay
            Quad {
                order: 1,
                clip: 0,
                layer: 1,
                reserved1: 0,
                bounds: [50.0, 30.0, 44.0, 44.0],
                background: [1.0, 1.0, 1.0, 0.2],
                border_color: [0.0; 4],
                corner_radii: [6.0; 4],
                border_widths: [0.0; 4],
            },
        ],
        layers: vec![LayerComposite {
            order: 2,
            clip: 0,
            layer: 0,
            source: 1,
            bounds: [50.0, 30.0, 44.0, 44.0],
            corner_radii: [6.0; 4],
            content_bounds: [50.0, 30.0, 44.0, 44.0],
            opacity: 1.0,
            backdrop_sigma: 4.0,
            flags: LayerComposite::SHAPE_FLAG | LayerComposite::BACKDROP_FLAG,
            reserved0: 0,
        }],
        ..Default::default()
    };

    assert!(!software.render_incremental(&scene, clear).unwrap());

    // Mutate the red background quad near the blur panel with a tight damage rect;
    // blur reach expansion must keep the result 0-pixel-diff identical to a full redraw!
    scene.quads[0].background = [0.2, 0.85, 0.35, 1.0];
    scene.damage_rectangles = vec![DamageRect {
        x: 20,
        y: 20,
        width: 50,
        height: 60,
    }];
    assert!(software.render_incremental(&scene, clear).unwrap());

    let mut full_buffer = vec![0u8; (size.width * size.height * 4) as usize];
    software
        .render_to_pixels(&scene, size, clear, &mut full_buffer)
        .unwrap();
    let report = compare_images(
        &full_buffer,
        software.surface_pixels(),
        size.width,
        size.height,
        0,
    );
    assert!(
        report.is_match(),
        "incremental redraw touching backdrop blur must match full redraw byte-for-byte: {report}"
    );
}

#[test]
fn software_renderer_incremental_damage_fallback_and_invalidation() {
    let size = SurfaceSize {
        width: 100,
        height: 100,
    };
    let clear1 = [0.1, 0.1, 0.1, 1.0];
    let clear2 = [0.2, 0.2, 0.2, 1.0];

    let mut software = SoftwareRenderer::default();
    software.resize(size).unwrap();

    let mut scene = SceneData {
        clips: vec![identity_clip(100.0, 100.0)],
        quads: vec![
            Quad {
                order: 1,
                clip: 0,
                layer: 0,
                reserved1: 0,
                bounds: [4.0, 4.0, 20.0, 20.0],
                background: [0.9, 0.2, 0.2, 1.0],
                border_color: [0.0; 4],
                corner_radii: [0.0; 4],
                border_widths: [0.0; 4],
            },
            Quad {
                order: 1,
                clip: 0,
                layer: 1,
                reserved1: 0,
                bounds: [60.0, 60.0, 30.0, 30.0],
                background: [1.0, 1.0, 1.0, 0.25],
                border_color: [0.0; 4],
                corner_radii: [4.0; 4],
                border_widths: [0.0; 4],
            },
        ],
        layers: vec![LayerComposite {
            order: 2,
            clip: 0,
            layer: 0,
            source: 1,
            bounds: [60.0, 60.0, 30.0, 30.0],
            corner_radii: [4.0; 4],
            content_bounds: [60.0, 60.0, 30.0, 30.0],
            opacity: 1.0,
            backdrop_sigma: 4.0,
            flags: LayerComposite::SHAPE_FLAG | LayerComposite::BACKDROP_FLAG,
            reserved0: 0,
        }],
        ..Default::default()
    };

    // Frame 1: initial render must be full
    assert!(!software.render_incremental(&scene, clear1).unwrap());
    assert_eq!(software.partial_render_count(), 0);

    // Frame 2: damage > 85% (90x96 = 8640 / 10000 = 86.4%) must fall back to full redraw
    scene.damage_rectangles = vec![DamageRect {
        x: 0,
        y: 0,
        width: 90,
        height: 96,
    }];
    assert!(
        !software.render_incremental(&scene, clear1).unwrap(),
        ">85% damage must fall back to full redraw"
    );
    assert_eq!(software.partial_render_count(), 0);

    // Frame 3: tight off-scissor damage rect away from backdrop blur panel -> partial redraw
    scene.quads[0].background = [0.2, 0.9, 0.3, 1.0];
    scene.damage_rectangles = vec![DamageRect {
        x: 2,
        y: 2,
        width: 24,
        height: 24,
    }];
    assert!(software.render_incremental(&scene, clear1).unwrap());
    assert_eq!(software.partial_render_count(), 1);
    let mut full = vec![0u8; (size.width * size.height * 4) as usize];
    software
        .render_to_pixels(&scene, size, clear1, &mut full)
        .unwrap();
    assert!(
        compare_images(&full, software.surface_pixels(), size.width, size.height, 0).is_match()
    );

    // Frame 4: clear color change invalidates incremental history -> full redraw
    assert!(
        !software.render_incremental(&scene, clear2).unwrap(),
        "clear color change must trigger full redraw"
    );
    assert_eq!(software.partial_render_count(), 1);

    // Frame 5: resize invalidates incremental history -> full redraw
    let size2 = SurfaceSize {
        width: 80,
        height: 80,
    };
    software.resize(size2).unwrap();
    assert!(!software.has_frame());
    assert!(
        !software.render_incremental(&scene, clear2).unwrap(),
        "resize must invalidate incremental history"
    );
    assert_eq!(software.partial_render_count(), 1);
}

#[test]
fn software_renderer_partial_redraw_missing_backdrop_blur_skips_blur_and_pool() {
    let size = SurfaceSize {
        width: 160,
        height: 120,
    };
    let clear = [0.08, 0.1, 0.12, 1.0];

    // Case 1: Fresh renderer with empty pool renders Frame 1 (no backdrop blur), then Frame 2
    // introduces a layer-0 backdrop blur far outside the damage rect; pool must stay empty and
    // backdrop blur must not execute.
    let mut fresh = SoftwareRenderer::default();
    fresh.resize(size).unwrap();

    let base_scene = SceneData {
        clips: vec![identity_clip(160.0, 120.0)],
        quads: vec![Quad {
            order: 1,
            clip: 0,
            layer: 0,
            reserved1: 0,
            bounds: [4.0, 4.0, 20.0, 20.0],
            background: [0.9, 0.2, 0.2, 1.0],
            border_color: [0.0; 4],
            corner_radii: [0.0; 4],
            border_widths: [0.0; 4],
        }],
        ..Default::default()
    };
    assert!(!fresh.render_incremental(&base_scene, clear).unwrap());
    assert_eq!(fresh.pool_len(), 0);
    assert_eq!(fresh.backdrop_blur_count(), 0);

    let mut off_scissor_blur = base_scene.clone();
    off_scissor_blur.quads[0].background = [0.2, 0.8, 0.3, 1.0];
    off_scissor_blur.layers.push(LayerComposite {
        order: 2,
        clip: 0,
        layer: 0,
        source: 0,
        bounds: [100.0, 70.0, 48.0, 40.0],
        corner_radii: [8.0; 4],
        content_bounds: [100.0, 70.0, 48.0, 40.0],
        opacity: 1.0,
        backdrop_sigma: 8.0,
        flags: LayerComposite::SHAPE_FLAG | LayerComposite::BACKDROP_FLAG,
        reserved0: 0,
    });
    off_scissor_blur.damage_rectangles = vec![DamageRect {
        x: 2,
        y: 2,
        width: 24,
        height: 24,
    }];
    assert!(fresh.render_incremental(&off_scissor_blur, clear).unwrap());
    assert_eq!(fresh.partial_render_count(), 1);
    assert_eq!(
        fresh.backdrop_blur_count(),
        0,
        "off-scissor layer-0 backdrop blur must be culled before executing blur"
    );
    assert_eq!(
        fresh.pool_len(),
        0,
        "culled backdrop blur must not allocate pooled targets"
    );

    // Case 2: Frame 1 renders a layer-0 backdrop blur (blur count = 1). Frame 2 mutates a
    // distant quad with a tight damage rect that misses the blur panel -> blur count stays 1,
    // and output matches a full redraw byte-for-byte.
    let mut software = SoftwareRenderer::default();
    software.resize(size).unwrap();

    let mut scene = off_scissor_blur;
    scene.damage_rectangles.clear();
    assert!(!software.render_incremental(&scene, clear).unwrap());
    assert_eq!(software.backdrop_blur_count(), 1);
    let pool_after_full = software.pool_len();
    assert!(pool_after_full > 0);

    scene.quads[0].background = [0.15, 0.4, 0.95, 1.0];
    scene.damage_rectangles = vec![DamageRect {
        x: 2,
        y: 2,
        width: 24,
        height: 24,
    }];
    assert!(software.render_incremental(&scene, clear).unwrap());
    assert_eq!(software.partial_render_count(), 1);
    assert_eq!(
        software.backdrop_blur_count(),
        1,
        "partial redraw missing backdrop blur must not re-run backdrop blur"
    );
    assert_eq!(software.pool_len(), pool_after_full);

    let mut full_buffer = vec![0u8; (size.width * size.height * 4) as usize];
    software
        .render_to_pixels(&scene, size, clear, &mut full_buffer)
        .unwrap();
    let report = compare_images(
        &full_buffer,
        software.surface_pixels(),
        size.width,
        size.height,
        0,
    );
    assert!(
        report.is_match(),
        "partial redraw with culled backdrop blur must match full redraw byte-for-byte: {report}"
    );
}

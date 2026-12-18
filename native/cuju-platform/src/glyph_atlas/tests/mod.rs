//! Glyph atlas resolution, packing, caching, and damage tests.

mod mono_cells;
mod support;

use support::{MockRenderer, MockTextSystem, emit_virtual_mono_run, emit_virtual_run};

use crate::glyph_atlas::{ATLAS_PAGE_BUDGET, GlyphAtlas, is_virtual_font_texture};
use crate::scene::{
    ClipRect, DamageRect, MonoSprite, SceneData, VIRTUAL_FONT_TEX_BOLD, VIRTUAL_FONT_TEX_MONO_BOLD,
    VIRTUAL_FONT_TEX_MONO_REGULAR, VIRTUAL_FONT_TEX_REGULAR,
};

#[test]
fn non_virtual_sprites_fast_path_and_mixed_passthrough() {
    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(1024);

    let raw = MonoSprite {
        order: 5,
        clip: 0,
        texture_id: 42,
        layer: 0,
        bounds: [10.0, 20.0, 8.0, 8.0],
        color: [1.0; 4],
        source: [0.0, 0.0, 8.0, 8.0],
    };
    let mut scene = SceneData {
        monochrome_sprites: vec![raw],
        ..Default::default()
    };
    atlas
        .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
        .expect("fast path");
    assert_eq!(scene.monochrome_sprites, vec![raw]);
    assert_eq!(text_system.shaped_inputs.len(), 0);
    assert_eq!(atlas.mono_page_count(), 0);

    // Mixed virtual + non-virtual preserves the non-virtual sprite untouched.
    emit_virtual_run(
        &mut scene,
        10,
        0,
        30.0,
        20.0,
        "Hi",
        14.0,
        1.0,
        false,
        [1.0, 1.0, 1.0, 1.0],
    );
    atlas
        .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
        .expect("mixed resolve");
    assert_eq!(scene.monochrome_sprites[0], raw);
    assert_eq!(scene.monochrome_sprites.len(), 3); // raw + 'H' + 'i'
    assert!(
        scene.monochrome_sprites[1..]
            .iter()
            .all(|sprite| !is_virtual_font_texture(sprite.texture_id))
    );
}

#[test]
fn unicode_cjk_bold_multisize_and_cache_reuse() {
    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(1024);

    let mut scene = SceneData {
        clips: vec![ClipRect {
            bounds: [0.0, 0.0, 800.0, 600.0],
            corner_radii: [0.0; 4],
            transform: [1.0, 0.0, 0.0],
            clip_flags: 0,
        }],
        ..Default::default()
    };
    emit_virtual_run(
        &mut scene,
        1,
        0,
        10.0,
        10.0,
        "Hi 你好",
        16.0,
        1.0,
        false,
        [0.1, 0.2, 0.3, 1.0],
    );
    emit_virtual_run(
        &mut scene,
        20,
        0,
        10.0,
        40.0,
        "Bold 标题",
        22.0,
        1.0,
        true,
        [0.9, 0.9, 0.9, 1.0],
    );

    atlas
        .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
        .expect("resolve mixed runs");

    // Spaces skipped in MonoSprite output, but preserved in shaped text runs!
    assert_eq!(text_system.shaped_inputs.len(), 2);
    assert_eq!(
        text_system.shaped_inputs[0],
        (10, 16.0, String::from("Hi 你好"))
    );
    assert_eq!(
        text_system.shaped_inputs[1],
        (20, 22.0, String::from("Bold 标题"))
    );
    // 4 visible glyphs in run 1 + 6 visible glyphs in run 2 = 10 sprites
    assert_eq!(scene.monochrome_sprites.len(), 10);
    // Exact 1:1 texel alignment (integer bounds & bounds.zw == source.zw)
    for sprite in &scene.monochrome_sprites {
        assert_eq!(sprite.bounds[0], sprite.bounds[0].floor());
        assert_eq!(sprite.bounds[1], sprite.bounds[1].floor());
        assert_eq!(sprite.bounds[2], sprite.source[2]);
        assert_eq!(sprite.bounds[3], sprite.source[3]);
    }

    // Second frame with identical text hits glyph cache (zero new rasterize_glyph calls).
    let calls_after_first = text_system.rasterize_calls;
    let mut scene2 = SceneData {
        clips: scene.clips.clone(),
        ..Default::default()
    };
    emit_virtual_run(
        &mut scene2,
        1,
        0,
        10.0,
        10.0,
        "Hi 你好",
        16.0,
        1.0,
        false,
        [0.1, 0.2, 0.3, 1.0],
    );
    atlas
        .resolve_scene_glyphs(&mut scene2, &mut text_system, &mut renderer)
        .expect("cached resolve");
    assert_eq!(text_system.rasterize_calls, calls_after_first);
}

#[test]
fn shelf_packing_page_rollover_and_1px_zero_gutter() {
    // Small 24x24 pages force shelf wraps and multi-page allocation for 14px glyphs.
    let mut atlas = GlyphAtlas::with_page_size(24);
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(64);

    let mut scene = SceneData::default();
    emit_virtual_run(
        &mut scene,
        1,
        0,
        0.0,
        0.0,
        "ABCDEFGHIJKL",
        14.0,
        1.0,
        false,
        [1.0; 4],
    );
    atlas
        .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
        .expect("multi-page pack");

    assert!(
        atlas.mono_page_count() >= 2,
        "expected multi-page rollover, got {} pages",
        atlas.mono_page_count()
    );
    assert_eq!(scene.monochrome_sprites.len(), 12);

    // Verify 1px zero-alpha gutter around EVERY packed glyph on EVERY page!
    for sprite in &scene.monochrome_sprites {
        let texture = renderer
            .textures
            .get(&sprite.texture_id)
            .expect("atlas texture exists");
        let atlas_x = sprite.source[0] as u32;
        let atlas_y = sprite.source[1] as u32;
        let glyph_width = sprite.source[2] as u32;
        let glyph_height = sprite.source[3] as u32;
        assert!(atlas_x >= 1 && atlas_y >= 1);
        assert!(atlas_x + glyph_width < texture.width && atlas_y + glyph_height < texture.height);

        // Top and bottom gutter rows must be 0.
        for x in (atlas_x - 1)..=(atlas_x + glyph_width) {
            assert_eq!(
                texture.pixels[((atlas_y - 1) * texture.width + x) as usize],
                0,
                "top gutter non-zero at ({x}, {})",
                atlas_y - 1
            );
            assert_eq!(
                texture.pixels[((atlas_y + glyph_height) * texture.width + x) as usize],
                0,
                "bottom gutter non-zero at ({x}, {})",
                atlas_y + glyph_height
            );
        }
        // Left and right gutter columns must be 0.
        for y in atlas_y..(atlas_y + glyph_height) {
            assert_eq!(
                texture.pixels[(y * texture.width + (atlas_x - 1)) as usize],
                0,
                "left gutter non-zero at ({}, {y})",
                atlas_x - 1
            );
            assert_eq!(
                texture.pixels[(y * texture.width + (atlas_x + glyph_width)) as usize],
                0,
                "right gutter non-zero at ({}, {y})",
                atlas_x + glyph_width
            );
        }
    }
}

#[test]
fn color_emoji_emits_poly_sprite_and_invalidate_reuploads() {
    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(512);

    let mut scene = SceneData::default();
    emit_virtual_run(
        &mut scene,
        7,
        0,
        12.0,
        16.0,
        "A🚀B",
        18.0,
        1.0,
        false,
        [0.2, 0.3, 0.4, 0.8],
    );
    atlas
        .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
        .expect("resolve color emoji");

    assert_eq!(scene.monochrome_sprites.len(), 2); // 'A', 'B'
    assert_eq!(scene.polychrome_sprites.len(), 1); // '🚀'
    assert_eq!(atlas.mono_page_count(), 1);
    assert_eq!(atlas.color_page_count(), 1);

    let polychrome = scene.polychrome_sprites[0];
    assert_eq!(polychrome.order, 7);
    assert_eq!(polychrome.nearest, 1);
    assert_eq!(polychrome.tint, [1.0, 1.0, 1.0, 0.8]);
    assert_eq!(polychrome.bounds[2], polychrome.source[2]);
    assert_eq!(polychrome.bounds[3], polychrome.source[3]);

    // Invalidate textures (e.g., SurfaceLost) -> clears caches & allocates new TextureIds on fresh renderer.
    atlas.invalidate_textures();
    assert_eq!(atlas.mono_page_count(), 0);
    assert_eq!(atlas.color_page_count(), 0);
    assert_eq!(atlas.cached_glyph_count(), 0);

    let mut renderer2 = MockRenderer::new(512);
    let mut scene2 = SceneData::default();
    emit_virtual_run(
        &mut scene2,
        7,
        0,
        12.0,
        16.0,
        "A🚀",
        18.0,
        1.0,
        false,
        [1.0; 4],
    );
    atlas
        .resolve_scene_glyphs(&mut scene2, &mut text_system, &mut renderer2)
        .expect("resolve after invalidate");
    assert_eq!(atlas.mono_page_count(), 1);
    assert_eq!(atlas.color_page_count(), 1);
    assert!(
        renderer2
            .textures
            .contains_key(&scene2.monochrome_sprites[0].texture_id)
    );
    assert!(
        renderer2
            .textures
            .contains_key(&scene2.polychrome_sprites[0].texture_id)
    );
}

#[test]
fn partial_damage_expands_for_descenders_and_leaves_unrelated_damage_untouched() {
    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(512);

    let mut scene = SceneData {
        clips: vec![ClipRect {
            bounds: [0.0, 0.0, 400.0, 300.0],
            corner_radii: [0.0; 4],
            transform: [1.0, 0.0, 0.0],
            clip_flags: 0,
        }],
        damage_rectangles: vec![
            // Overlaps the virtual run at (20, 20, w, 20)
            DamageRect {
                x: 20,
                y: 20,
                width: 40,
                height: 20,
            },
            // Completely unrelated damage rect elsewhere
            DamageRect {
                x: 300,
                y: 200,
                width: 30,
                height: 20,
            },
        ],
        ..Default::default()
    };
    emit_virtual_run(
        &mut scene, 1, 0, 20.0, 20.0, "gg", 20.0, 1.0, false, [1.0; 4],
    );

    atlas
        .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
        .expect("resolve with damage");

    let descender_bottom = scene
        .monochrome_sprites
        .iter()
        .map(|sprite| (sprite.bounds[1] + sprite.bounds[3]).ceil() as i32)
        .max()
        .unwrap();
    assert!(
        descender_bottom > 40,
        "test fixture 'g' descender should extend below y=40, got {descender_bottom}"
    );
    let first_damage = scene.damage_rectangles[0];
    assert!(
        first_damage.y + first_damage.height as i32 >= descender_bottom,
        "overlapping damage rect must expand to cover descender bottom {descender_bottom}, got {:?}",
        first_damage
    );
    assert_eq!(
        scene.damage_rectangles[1],
        DamageRect {
            x: 300,
            y: 200,
            width: 30,
            height: 20,
        },
        "unrelated damage rect must remain untouched"
    );
}

/// A frame that keeps failing to clear its new page must not leave a texture behind each time.
#[test]
fn failed_page_clear_releases_the_page_texture() {
    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(512);
    // A glyph on a mono page and one on a color page.
    for text in ["A", "🚀"] {
        let mut scene = SceneData::default();
        emit_virtual_run(&mut scene, 1, 0, 0.0, 0.0, text, 18.0, 1.0, false, [1.0; 4]);
        let pages = renderer.textures.len();

        renderer.fail_updates = true;
        for _ in 0..3 {
            atlas
                .resolve_scene_glyphs(&mut scene.clone(), &mut text_system, &mut renderer)
                .expect_err("upload failure is reported");
            assert_eq!(
                renderer.textures.len(),
                pages,
                "{text}: leaked page texture"
            );
        }

        renderer.fail_updates = false;
        atlas
            .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
            .expect("resolve after the failure");
        assert_eq!(renderer.textures.len(), pages + 1);
    }
}

#[test]
fn hidpi_clip_transform_maps_to_exact_physical_texels() {
    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(1024);

    let mut scene = SceneData {
        clips: vec![ClipRect {
            bounds: [0.0, 0.0, 1600.0, 1200.0],
            corner_radii: [0.0; 4],
            transform: [2.0, 0.0, 0.0],
            clip_flags: 0,
        }],
        ..Default::default()
    };
    emit_virtual_run(
        &mut scene, 1, 0, 25.0, 30.0, "Hi", 14.0, 2.0, false, [1.0; 4],
    );
    atlas
        .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
        .expect("hidpi resolve");

    assert_eq!(text_system.shaped_inputs[0], (10, 28.0, String::from("Hi")));
    for sprite in &scene.monochrome_sprites {
        let mapped_x = sprite.bounds[0] * 2.0;
        let mapped_y = sprite.bounds[1] * 2.0;
        let mapped_width = sprite.bounds[2] * 2.0;
        let mapped_height = sprite.bounds[3] * 2.0;
        assert_eq!(mapped_x, mapped_x.floor());
        assert_eq!(mapped_y, mapped_y.floor());
        assert_eq!(mapped_width, sprite.source[2]);
        assert_eq!(mapped_height, sprite.source[3]);
    }
}

fn scaled_clip(scale: f32) -> ClipRect {
    ClipRect {
        bounds: [0.0, 0.0, 1600.0, 1200.0],
        corner_radii: [0.0; 4],
        transform: [scale, 0.0, 0.0],
        clip_flags: 0,
    }
}

#[test]
fn viewbox_clip_scales_the_font_size() {
    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(1024);

    let mut scene = SceneData {
        clips: vec![scaled_clip(2.0), scaled_clip(3.0)],
        ..Default::default()
    };
    for (order, clip) in [(1, 0), (2, 1)] {
        emit_virtual_run(
            &mut scene, order, clip, 25.0, 30.0, "H", 14.0, 2.0, false, [1.0; 4],
        );
    }
    atlas
        .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
        .expect("viewbox resolve");

    assert_eq!(text_system.shaped_inputs[0], (10, 28.0, String::from("H")));
    assert_eq!(text_system.shaped_inputs[1], (10, 42.0, String::from("H")));
}

#[test]
fn viewbox_scales_the_size_before_it_is_quantized() {
    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(1024);
    let mut scene = SceneData {
        clips: vec![scaled_clip(1.0), scaled_clip(8.0)],
        ..Default::default()
    };
    emit_virtual_run(
        &mut scene, 1, 1, 25.0, 30.0, "H", 13.2, 1.0, false, [1.0; 4],
    );
    atlas
        .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
        .expect("viewbox resolve");
    // 13.2 px rounds to 13, which would make it 104.
    assert_eq!(text_system.shaped_inputs[0].1, 105.5);
}

#[test]
fn pages_over_budget_are_dropped_between_frames() {
    let mut atlas = GlyphAtlas::with_page_size(128);
    let budget = 4 * 128 * 128;
    atlas.page_budget = budget;
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(1024);

    let mut dropped = false;
    for step in 0..200 {
        let mut scene = SceneData::default();
        let size = 14.0 + step as f32 * 0.5;
        emit_virtual_run(
            &mut scene, 1, 0, 10.0, 20.0, "Hamburg", size, 1.0, false, [1.0; 4],
        );
        let before = renderer.textures.len();
        atlas
            .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
            .expect("resolve");
        dropped |= renderer.textures.len() < before;
        // Every glyph of the frame is still where its sprite says.
        assert!(!scene.monochrome_sprites.is_empty());
        for sprite in &scene.monochrome_sprites {
            let page = &renderer.textures[&sprite.texture_id];
            let [x, y, _, _] = sprite.source.map(|value| value as usize);
            assert_ne!(page.pixels[y * page.width as usize + x], 0);
        }
        assert_eq!(renderer.textures.len(), atlas.mono_page_count());
        atlas.page_budget = budget;
    }
    assert!(dropped);
}

#[test]
fn a_frame_larger_than_the_budget_raises_it() {
    let mut atlas = GlyphAtlas::with_page_size(4200);
    atlas.page_budget = 0;
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(4200);
    let mut frame = || {
        let mut scene = SceneData::default();
        emit_virtual_run(
            &mut scene, 1, 0, 10.0, 20.0, "Hamburg", 14.0, 1.0, false, [1.0; 4],
        );
        atlas
            .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
            .expect("resolve");
        (
            scene.monochrome_sprites[0].texture_id,
            atlas.page_budget,
            atlas.page_bytes(),
        )
    };

    let (first_page, _, _) = frame();
    let (second_page, budget, bytes) = frame();
    assert_ne!(second_page, first_page);
    assert_eq!(budget, 2 * bytes);
    assert!(budget > ATLAS_PAGE_BUDGET);
    assert_eq!(frame().0, second_page, "now the page fits");
}

#[test]
fn monospace_sentinels_custom_font_config_and_fallback_chain() {
    assert!(is_virtual_font_texture(VIRTUAL_FONT_TEX_REGULAR));
    assert!(is_virtual_font_texture(VIRTUAL_FONT_TEX_BOLD));
    assert!(is_virtual_font_texture(VIRTUAL_FONT_TEX_MONO_REGULAR));
    assert!(is_virtual_font_texture(VIRTUAL_FONT_TEX_MONO_BOLD));
    assert!(!is_virtual_font_texture(0xFFFF_0000));
    assert!(!is_virtual_font_texture(0xFFFF_0005));

    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(1024);

    // 1. Default config resolves proportional ("") and monospace ("monospace") for 400 and 700.
    let mut scene = SceneData::default();
    emit_virtual_run(&mut scene, 1, 0, 0.0, 0.0, "a", 14.0, 1.0, false, [1.0; 4]);
    emit_virtual_run(&mut scene, 5, 0, 0.0, 20.0, "b", 14.0, 1.0, true, [1.0; 4]);
    emit_virtual_mono_run(
        &mut scene, 10, 0, 0.0, 40.0, "c", 14.0, 1.0, false, [1.0; 4],
    );
    emit_virtual_mono_run(&mut scene, 15, 0, 0.0, 60.0, "d", 14.0, 1.0, true, [1.0; 4]);
    atlas
        .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
        .expect("default 4-slot resolve");
    assert_eq!(
        text_system.shaped_inputs,
        vec![
            (10, 14.0, String::from("a")),
            (20, 14.0, String::from("b")),
            (30, 14.0, String::from("c")),
            (40, 14.0, String::from("d")),
        ]
    );
    assert_eq!(atlas.cached_glyph_count(), 4);

    // 2. Identical set_font_config is a no-op; changed config clears font slots while keeping cached glyphs.
    assert!(!atlas.set_font_config("", ""));
    assert!(atlas.set_font_config("Inter", "JetBrains Mono"));
    assert_eq!(atlas.font_family(), "Inter");
    assert_eq!(atlas.mono_font_family(), "JetBrains Mono");
    assert_eq!(atlas.cached_glyph_count(), 4);
    assert!(!atlas.set_font_config("Inter", "JetBrains Mono"));

    text_system.shaped_inputs.clear();
    let mut scene2 = SceneData::default();
    emit_virtual_run(&mut scene2, 1, 0, 0.0, 0.0, "a", 14.0, 1.0, false, [1.0; 4]);
    emit_virtual_mono_run(&mut scene2, 5, 0, 0.0, 20.0, "c", 14.0, 1.0, true, [1.0; 4]);
    atlas
        .resolve_scene_glyphs(&mut scene2, &mut text_system, &mut renderer)
        .expect("custom font resolve");
    assert_eq!(
        text_system.shaped_inputs,
        vec![
            (50, 14.0, String::from("a")), // Inter 400
            (80, 14.0, String::from("c")), // JetBrains Mono 700
        ]
    );

    // 3. Fallback chain: missing custom mono -> "monospace" -> ""
    text_system.failing_families = vec![String::from("MissingFont"), String::from("MissingMono")];
    assert!(atlas.set_font_config("MissingFont", "MissingMono"));
    text_system.shaped_inputs.clear();
    text_system.resolve_queries.clear();
    let mut scene3 = SceneData::default();
    emit_virtual_run(&mut scene3, 1, 0, 0.0, 0.0, "x", 14.0, 1.0, false, [1.0; 4]);
    emit_virtual_mono_run(
        &mut scene3,
        5,
        0,
        0.0,
        20.0,
        "y",
        14.0,
        1.0,
        false,
        [1.0; 4],
    );
    atlas
        .resolve_scene_glyphs(&mut scene3, &mut text_system, &mut renderer)
        .expect("fallback to system default & system monospace");
    assert_eq!(
        text_system.shaped_inputs,
        vec![
            (10, 14.0, String::from("x")), // MissingFont -> ""
            (30, 14.0, String::from("y")), // MissingMono, monospace -> "monospace"
        ]
    );

    // 3b. Strict single-family TextSystem (rejects comma lists) falls back to single name, then "monospace".
    text_system.reject_comma_lists = true;
    assert!(atlas.set_font_config("Inter", "JetBrains Mono"));
    text_system.shaped_inputs.clear();
    let mut scene3b = SceneData::default();
    emit_virtual_mono_run(
        &mut scene3b,
        1,
        0,
        0.0,
        0.0,
        "j",
        14.0,
        1.0,
        false,
        [1.0; 4],
    );
    atlas
        .resolve_scene_glyphs(&mut scene3b, &mut text_system, &mut renderer)
        .expect("strict single-family custom mono");
    assert_eq!(
        text_system.shaped_inputs,
        vec![(70, 14.0, String::from("j"))]
    );

    assert!(atlas.set_font_config("MissingFont", "MissingMono"));
    text_system.shaped_inputs.clear();
    let mut scene3c = SceneData::default();
    emit_virtual_mono_run(
        &mut scene3c,
        1,
        0,
        0.0,
        0.0,
        "m",
        14.0,
        1.0,
        false,
        [1.0; 4],
    );
    atlas
        .resolve_scene_glyphs(&mut scene3c, &mut text_system, &mut renderer)
        .expect("strict single-family missing mono -> monospace");
    assert_eq!(
        text_system.shaped_inputs,
        vec![(30, 14.0, String::from("m"))]
    );
    text_system.reject_comma_lists = false;

    // 4. When even "monospace" is unavailable, monospace falls back to system default ""
    text_system.failing_families = vec![String::from("monospace")];
    assert!(atlas.set_font_config("", ""));
    text_system.shaped_inputs.clear();
    let mut scene4 = SceneData::default();
    emit_virtual_mono_run(&mut scene4, 1, 0, 0.0, 0.0, "z", 14.0, 1.0, false, [1.0; 4]);
    atlas
        .resolve_scene_glyphs(&mut scene4, &mut text_system, &mut renderer)
        .expect("monospace fallback to system default");
    assert_eq!(
        text_system.shaped_inputs,
        vec![(10, 14.0, String::from("z"))]
    );
}

#[test]
fn system_fonts_apply_where_the_app_names_none() {
    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(1024);
    let mut queries = |atlas: &mut GlyphAtlas| {
        let mut scene = SceneData::default();
        emit_virtual_run(&mut scene, 1, 0, 0.0, 0.0, "a", 14.0, 1.0, false, [1.0; 4]);
        emit_virtual_mono_run(&mut scene, 5, 0, 0.0, 20.0, "b", 14.0, 1.0, false, [1.0; 4]);
        atlas
            .resolve_scene_glyphs(&mut scene, &mut text_system, &mut renderer)
            .expect("resolve");
        let resolved = text_system.resolve_queries.drain(..);
        resolved.map(|(family, _, _)| family).collect::<Vec<_>>()
    };

    assert!(atlas.set_system_fonts("Noto Sans", "Hack"));
    assert!(!atlas.set_system_fonts("Noto Sans", "Hack"));
    assert_eq!(queries(&mut atlas), ["Noto Sans", "Hack, monospace"]);

    assert!(atlas.set_font_config("Inter", "JetBrains Mono"));
    assert_eq!(
        queries(&mut atlas),
        ["Inter, Noto Sans", "JetBrains Mono, Hack, monospace"]
    );

    assert!(atlas.set_font_config("system-ui", "monospace"));
    assert_eq!(queries(&mut atlas), ["Noto Sans", "Hack, monospace"]);

    assert!(atlas.set_system_fonts("", ""));
    assert_eq!(queries(&mut atlas), ["", "monospace"]);
}

#[test]
fn repeated_font_config_switches_reuse_cached_glyphs_without_leaking_pages() {
    let mut atlas = GlyphAtlas::with_page_size(64);
    let mut text_system = MockTextSystem::new();
    let mut renderer = MockRenderer::new(64);

    let render_pair =
        |atlas: &mut GlyphAtlas, text_system: &mut MockTextSystem, renderer: &mut MockRenderer| {
            let mut scene = SceneData::default();
            emit_virtual_run(
                &mut scene, 1, 0, 0.0, 0.0, "Hello", 14.0, 1.0, false, [1.0; 4],
            );
            emit_virtual_mono_run(
                &mut scene, 10, 0, 0.0, 20.0, "code", 14.0, 1.0, false, [1.0; 4],
            );
            atlas
                .resolve_scene_glyphs(&mut scene, text_system, renderer)
                .expect("resolve pair");
        };

    // Warm both font configurations once.
    render_pair(&mut atlas, &mut text_system, &mut renderer);
    assert!(atlas.set_font_config("Inter", "JetBrains Mono"));
    render_pair(&mut atlas, &mut text_system, &mut renderer);

    let warmed_pages = atlas.mono_page_count();
    let warmed_glyphs = atlas.cached_glyph_count();
    let warmed_rasterizes = text_system.rasterize_calls;
    let warmed_textures = renderer.textures.len();

    // Repeated toggles must reuse cached (font_id, size_q, glyph_id) entries with zero page growth.
    for i in 0..20 {
        if i % 2 == 0 {
            assert!(atlas.set_font_config("", ""));
        } else {
            assert!(atlas.set_font_config("Inter", "JetBrains Mono"));
        }
        render_pair(&mut atlas, &mut text_system, &mut renderer);
    }

    assert_eq!(atlas.mono_page_count(), warmed_pages);
    assert_eq!(atlas.cached_glyph_count(), warmed_glyphs);
    assert_eq!(text_system.rasterize_calls, warmed_rasterizes);
    assert_eq!(renderer.textures.len(), warmed_textures);
}

#[test]
fn atlas_page_clever_packing_reset_and_uv_edge_cases() {
    use super::page::AtlasPage;
    use crate::clever_ffi;
    use crate::types::TextureId;

    let mut page = AtlasPage::new(TextureId(1), 24, 24);
    assert_eq!(page.try_alloc(10, 8), Some((1, 1)));
    assert_eq!(page.try_alloc(10, 10), Some((12, 1)));
    // Wraps to next row below max height 10 (+1 gutter => y = 12).
    assert_eq!(page.try_alloc(10, 10), Some((1, 12)));
    assert_eq!(page.try_alloc(10, 10), Some((12, 12)));
    // Full now.
    assert_eq!(page.try_alloc(4, 4), None);
    // Overflow-safe.
    assert_eq!(page.try_alloc(u32::MAX, 4), None);

    // UV calculation.
    let uv_coordinates = page.glyph_uv(6, 12, 6, 12);
    assert_eq!(uv_coordinates, [0.25, 0.5, 0.5, 1.0]);

    // Reset restores cursor to (1, 1).
    page.reset();
    assert_eq!(page.try_alloc(10, 8), Some((1, 1)));

    // Verify quantize_size_px, premultiply_rgba8, decode_codepoint, and baseline_y parity.
    assert_eq!(clever_ffi::quantize_size_px(14.25), (29, 14.5));
    assert_eq!(clever_ffi::quantize_size_px(f32::NAN), (28, 14.0));
    assert_eq!(clever_ffi::quantize_size_px(1.0), (8, 4.0));
    assert_eq!(clever_ffi::quantize_size_px(500.0), (512, 256.0));

    let source = [255u8, 128, 64, 128, 255, 128, 64, 0, 255, 128, 64, 255];
    let mut destination = [0u8; 12];
    assert_eq!(clever_ffi::premultiply_rgba8(&source, &mut destination), 12);
    assert_eq!(
        destination,
        [128, 64, 32, 128, 0, 0, 0, 0, 255, 128, 64, 255]
    );

    assert_eq!(clever_ffi::decode_codepoint(65.0), 'A');
    assert_eq!(clever_ffi::decode_codepoint(0x1F680 as f32), '🚀');
    assert_eq!(clever_ffi::decode_codepoint(0xD800 as f32), '\u{FFFD}');
    assert_eq!(clever_ffi::decode_codepoint(-1.0), '\u{FFFD}');
    assert_eq!(clever_ffi::decode_codepoint(f32::INFINITY), '\u{FFFD}');

    // Damage rect clamping edge cases (negative coords, NaN/Inf bounds, empty rects).
    let mut rectangles = [
        DamageRect {
            x: -10,
            y: -5,
            width: 20,
            height: 15,
        },
        DamageRect {
            x: 100,
            y: 100,
            width: 0,
            height: 10,
        },
    ];
    let expanded_count = clever_ffi::expand_overlapping_damage(
        &mut rectangles,
        [-5.5, -2.2, 5.2, 8.1],
        [-12.1, -6.9, 14.3, 12.2],
    );
    assert_eq!(expanded_count, 1);
    assert_eq!(
        rectangles[0],
        DamageRect {
            x: -13,
            y: -7,
            width: 28,
            height: 20,
        }
    );
    assert_eq!(
        rectangles[1],
        DamageRect {
            x: 100,
            y: 100,
            width: 0,
            height: 10,
        }
    );
}

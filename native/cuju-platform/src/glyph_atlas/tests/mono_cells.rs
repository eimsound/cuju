//! Font metric measurement and per-cell glyph placement.

use super::support::{MockRenderer, MockTextSystem, emit_virtual_mono_run, emit_virtual_run};

use crate::glyph_atlas::GlyphAtlas;
use crate::protocol::InputEvent;
use crate::scene::SceneData;
use crate::types::{MonoAdvances, ShapedGlyph};

fn resolve(scene: &mut SceneData) {
    resolve_shaped(scene, |_, _| None);
}

/// Resolves `scene` with the glyphs `shaper` gives, positioned in em.
fn resolve_shaped(scene: &mut SceneData, shaper: fn(u32, &str) -> Option<Vec<ShapedGlyph>>) {
    let mut text_system = MockTextSystem::new();
    text_system.shaper = shaper;
    GlyphAtlas::new()
        .resolve_scene_glyphs(scene, &mut text_system, &mut MockRenderer::new(1024))
        .expect("resolve");
}

fn glyph(character: char, cluster: u32, x_advance: f32) -> ShapedGlyph {
    ShapedGlyph {
        glyph_id: character as u32,
        cluster,
        x_advance,
        ..ShapedGlyph::default()
    }
}

/// `text` in 20 px monospace, whose cells are 12 px wide (20 px from U+2E80 on).
fn mono_scene(text: &str) -> SceneData {
    let mut scene = SceneData::default();
    emit_virtual_mono_run(&mut scene, 1, 0, 0.0, 0.0, text, 20.0, 1.0, false, [1.0; 4]);
    scene
}

/// Left edge and width of every glyph drawn.
fn drawn(scene: &SceneData) -> Vec<(f32, f32)> {
    let sprites = scene.monochrome_sprites.iter();
    sprites
        .map(|sprite| (sprite.bounds[0], sprite.bounds[2]))
        .collect()
}

#[test]
fn mono_advances_are_thousandths_of_an_em_and_measured_once_per_font_config() {
    let mut atlas = GlyphAtlas::new();
    let mut text_system = MockTextSystem::new();
    let expected = MonoAdvances {
        regular: 550,
        regular_wide: 1000,
        bold: 550,
        bold_wide: 1000,
        emoji: 1000,
    };
    assert_eq!(atlas.mono_advances(&mut text_system), Ok(expected));
    let shaped = text_system.shaped_inputs.len();
    assert_eq!(atlas.mono_advances(&mut text_system), Ok(expected));
    assert_eq!(text_system.shaped_inputs.len(), shaped);

    assert!(atlas.set_font_config("", "JetBrains Mono"));
    assert_eq!(atlas.mono_advances(&mut text_system), Ok(expected));
    assert_eq!(text_system.shaped_inputs[shaped].0, 70);
}

#[test]
fn bold_advances_are_those_of_the_bold_proportional_font() {
    let mut text_system = MockTextSystem::new();
    text_system.shaper = |font_id, text| match (font_id, text) {
        (20, " ") => Some(vec![glyph(' ', 0, 0.25)]),
        (20, "~") => Some(Vec::new()),
        (20, "é") => Some(vec![glyph('é', 0, 0.6)]),
        (20, _) => Some(vec![glyph('x', 0, 0.7)]),
        _ => Some(vec![glyph('x', 0, 0.5)]),
    };
    let mut atlas = GlyphAtlas::new();
    let advances = atlas.bold_advances(&mut text_system).expect("measure");
    assert_eq!(advances.len(), 101);
    assert_eq!(
        (advances[0], advances[1], advances[94], advances[100]),
        (250, 700, 590, 600)
    );
    let shaped = text_system.shaped_inputs.len();
    assert_eq!(atlas.bold_advances(&mut text_system), Ok(advances));
    assert_eq!(text_system.shaped_inputs.len(), shaped);
}

#[test]
fn regular_advances_are_those_of_the_regular_proportional_font_and_emitted_in_metric_events() {
    let mut text_system = MockTextSystem::new();
    text_system.shaper = |font_id, text| match (font_id, text) {
        (10, " ") => Some(vec![glyph(' ', 0, 0.26)]),
        (10, "~") => Some(Vec::new()),
        (10, "é") => Some(vec![glyph('é', 0, 0.564)]),
        (10, _) => Some(vec![glyph('x', 0, 0.61)]),
        (20, _) => Some(vec![glyph('x', 0, 0.72)]),
        _ => Some(vec![glyph('x', 0, 0.5)]),
    };
    let mut atlas = GlyphAtlas::new();
    let advances = atlas.regular_advances(&mut text_system).expect("measure");
    assert_eq!(advances.len(), 101);
    assert_eq!(
        (advances[0], advances[1], advances[94], advances[100]),
        (260, 610, 550, 564)
    );
    let shaped = text_system.shaped_inputs.len();
    assert_eq!(
        atlas.regular_advances(&mut text_system),
        Ok(advances.clone())
    );
    assert_eq!(text_system.shaped_inputs.len(), shaped);

    let events = atlas.font_metric_events(&mut text_system).expect("events");
    assert_eq!(events.len(), 3);
    assert!(matches!(events[0], InputEvent::FontMetrics(_)));
    assert!(matches!(events[1], InputEvent::BoldAdvances(_)));
    assert_eq!(events[2], InputEvent::RegularAdvances(advances));

    assert!(atlas.set_font_config("Noto Sans", ""));
    let shaped_before = text_system.shaped_inputs.len();
    let refreshed = atlas.regular_advances(&mut text_system).expect("remeasure");
    assert_eq!(refreshed.len(), 101);
    assert!(text_system.shaped_inputs.len() > shaped_before);
}

#[test]
fn monospace_glyphs_start_at_their_cells_whatever_the_font_advance() {
    // The mock font advances by 0.55 em while the cells are 0.6 em (12 px) wide.
    let mut scene = SceneData::default();
    emit_virtual_mono_run(
        &mut scene, 1, 0, 5.0, 0.0, "abc中d", 20.0, 1.0, false, [1.0; 4],
    );
    resolve(&mut scene);
    let x_positions: Vec<f32> = scene
        .monochrome_sprites
        .iter()
        .map(|sprite| sprite.bounds[0])
        .collect();
    assert_eq!(x_positions, [5.0, 17.0, 29.0, 41.0, 61.0]);

    let mut proportional = SceneData::default();
    emit_virtual_run(
        &mut proportional,
        1,
        0,
        5.0,
        0.0,
        "abc",
        20.0,
        1.0,
        false,
        [1.0; 4],
    );
    resolve(&mut proportional);
    let x_positions: Vec<f32> = proportional
        .monochrome_sprites
        .iter()
        .map(|sprite| sprite.bounds[0])
        .collect();
    assert_eq!(x_positions, [5.0, 16.0, 27.0]);
}

#[test]
fn a_fallback_glyph_wider_than_its_cell_is_drawn_smaller() {
    let mut scene = SceneData::default();
    emit_virtual_mono_run(
        &mut scene, 1, 0, 0.0, 0.0, "🚀b", 20.0, 1.0, false, [1.0; 4],
    );
    // Core took the emoji for a narrow character.
    scene.monochrome_sprites[0].bounds[2] = 10.0;
    scene.monochrome_sprites[1].bounds[0] = 10.0;
    resolve(&mut scene);
    assert_eq!(scene.polychrome_sprites[0].bounds[2], 10.0);
    assert_eq!(scene.monochrome_sprites[0].bounds[0], 10.0);
}

#[test]
fn clusters_in_visual_order_keep_that_order() {
    // Right-to-left shaping: the last character comes first.
    let mut scene = mono_scene("abc");
    resolve_shaped(&mut scene, |_, _| {
        Some(vec![
            glyph('c', 2, 0.5),
            glyph('b', 1, 0.5),
            glyph('a', 0, 0.5),
        ])
    });
    let order: Vec<f32> = drawn(&scene).iter().map(|(x, _)| *x).collect();
    assert_eq!(order, [0.0, 12.0, 24.0]);

    // A wide character at the start of the text is drawn last, over two cells.
    let mut wide = mono_scene("中b");
    resolve_shaped(&mut wide, |_, _| {
        Some(vec![glyph('b', 3, 0.5), glyph('中', 0, 1.0)])
    });
    let order: Vec<f32> = drawn(&wide).iter().map(|(x, _)| *x).collect();
    assert_eq!(order, [0.0, 12.0]);
}

#[test]
fn unordered_clusters_never_panic() {
    for shaper in [
        (|_, _| {
            Some(vec![
                glyph('b', 1, 0.5),
                glyph('a', 0, 0.5),
                glyph('b', 1, 0.5),
            ])
        }) as fn(u32, &str) -> Option<Vec<ShapedGlyph>>,
        |_, _| Some(vec![glyph('a', 9, 0.5), glyph('b', 1, 0.5)]),
        |_, _| {
            Some(vec![
                glyph('c', 2, 0.5),
                glyph('a', 0, 0.5),
                glyph('b', 1, 0.5),
            ])
        },
        |_, _| Some(Vec::new()),
    ] {
        resolve_shaped(&mut mono_scene("abc"), shaper);
    }
}

#[test]
fn a_cluster_shrinks_by_the_advance_of_all_its_glyphs() {
    // A ligature over both cells (24 px): an empty spacer, then a glyph 36 px wide.
    let mut ligature = mono_scene("->");
    resolve_shaped(&mut ligature, |_, _| {
        Some(vec![glyph(' ', 0, 0.0), glyph('x', 0, 1.8)])
    });
    // The mock draws glyphs half an em wide: 10 px, shrunk to two thirds.
    assert_eq!(drawn(&ligature), [(0.0, 7.0)]);

    // Two glyphs of 0.7 cell (8.4 px) each in one cell of 12 px.
    let mut pair = mono_scene("a");
    resolve_shaped(&mut pair, |_, _| {
        Some(vec![glyph('a', 0, 0.42), glyph('b', 0, 0.42)])
    });
    // Size 14.25, so the second glyph starts at 6 px instead of 8.4.
    assert_eq!(drawn(&pair), [(0.0, 7.0), (6.0, 7.0)]);
}

#[test]
fn a_mark_moves_with_the_base_it_is_shrunk_with() {
    // A base twice as wide as its 12 px cell, with a mark at 0.6 em right and 0.4 em up.
    let shaper = |_: u32, _: &str| {
        let mark = ShapedGlyph {
            x_offset: 0.6,
            y_offset: 0.4,
            ..glyph('^', 0, 0.0)
        };
        Some(vec![glyph('m', 0, 1.2), mark])
    };
    let mut wide_cell = mono_scene("m");
    wide_cell.monochrome_sprites[0].bounds[2] = 24.0;
    resolve_shaped(&mut wide_cell, shaper);
    let mut shrunk = mono_scene("m");
    resolve_shaped(&mut shrunk, shaper);

    let rise = |scene: &SceneData| {
        let [base, mark] = &scene.monochrome_sprites[..] else {
            panic!("two glyphs");
        };
        let bottom = |bounds: [f32; 4]| bounds[1] + bounds[3];
        (mark.bounds[0], bottom(base.bounds) - bottom(mark.bounds))
    };
    assert_eq!(rise(&wide_cell), (36.0, 8.0));
    assert_eq!(rise(&shrunk), (18.0, 4.0));
}

#[test]
fn a_negative_cell_width_counts_as_zero() {
    let mut scene = mono_scene("ab");
    scene.monochrome_sprites[1].bounds[2] = -10.0;
    resolve_shaped(&mut scene, |_, _| Some(vec![glyph('x', 0, 1.2)]));
    // 24 px of advance in the 12 px that are left.
    assert_eq!(drawn(&scene), [(0.0, 5.0)]);
}

#[test]
fn a_cell_the_font_does_not_measure_follows_the_narrow_one() {
    let measure = |shaper| {
        let mut text_system = MockTextSystem::new();
        text_system.shaper = shaper;
        GlyphAtlas::new()
            .mono_advances(&mut text_system)
            .expect("measure")
    };
    // Font 30 is the regular monospace font, 40 the bold one.
    assert_eq!(
        measure(|font_id, text| match (font_id, text) {
            (30, "0") => Some(vec![glyph('0', 0, 0.5)]),
            (30, "中") => Some(vec![glyph('中', 0, 0.0)]),
            (30, _) => Some(vec![glyph('x', 0, 90.0)]),
            (_, "0") => Some(Vec::new()),
            _ => Some(vec![glyph('x', 0, f32::NAN)]),
        }),
        MonoAdvances {
            regular: 500,
            regular_wide: 1000,
            bold: 500,
            bold_wide: 1000,
            emoji: 1000,
        }
    );
    assert_eq!(
        measure(|_, _| Some(Vec::new())),
        MonoAdvances {
            regular: 600,
            regular_wide: 1200,
            bold: 600,
            bold_wide: 1200,
            emoji: 1200,
        }
    );
    // Two cells of a wide font are still a width the core accepts.
    assert_eq!(
        measure(|_, text| (text != "0")
            .then(Vec::new)
            .or(Some(vec![glyph('0', 0, 3.0)])))
        .emoji,
        4000
    );
}

//! Font resolution, shaping, rasterization, and fallback lifetime.

use cuju_platform::{
    GlyphAtlas, MonoSprite, PlatformError, Renderer, SceneData, SurfaceSize, TextSystem,
    TextureFormat, TextureId, VIRTUAL_FONT_TEX_MONO_REGULAR,
};

use crate::{FontconfigCatalog, LinuxTextSystem};

#[test]
fn typography_resolves_shapes_and_rasterizes_english_chinese_and_emoji() {
    let mut text_system = LinuxTextSystem::new().expect("LinuxTextSystem::new must succeed");
    let font_id = text_system
        .resolve_font("sans-serif", 400, false)
        .expect("resolve sans-serif");

    let metrics = text_system.font_metrics(font_id, 24.0).expect("font metrics");
    assert!(metrics.ascent > 0.0, "ascent should be > 0");
    assert!(metrics.descent >= 0.0, "descent should be >= 0");
    assert!(metrics.units_per_em > 0, "upem should be > 0");

    let (underline_position, underline_thickness) = text_system
        .underline_metrics(font_id, 24.0)
        .expect("underline metrics");
    assert!(underline_position.is_finite());
    assert!(underline_thickness > 0.0);

    // English shaping & monochrome Alpha8 rasterization
    let english_glyphs = text_system
        .shape_text(font_id, 24.0, "Hello Cuju")
        .expect("shape English");
    assert!(
        !english_glyphs.is_empty(),
        "English shaped run must be non-empty"
    );
    assert!(
        english_glyphs.iter().map(|glyph| glyph.x_advance).sum::<f32>() > 0.0,
        "English total advance must be positive"
    );
    let letter_h_bitmap = text_system
        .rasterize_glyph(font_id, 24.0, english_glyphs[0].glyph_id)
        .expect("rasterize 'H'");
    assert_eq!(letter_h_bitmap.format, TextureFormat::Alpha8);
    assert!(letter_h_bitmap.width > 0 && letter_h_bitmap.height > 0);
    assert_eq!(
        letter_h_bitmap.pixels.len(),
        (letter_h_bitmap.width * letter_h_bitmap.height) as usize
    );
    assert!(letter_h_bitmap.pixels.iter().any(|&alpha| alpha > 0));

    // Chinese shaping & rasterization
    let chinese_glyphs = text_system
        .shape_text(font_id, 24.0, "你好蹴鞠")
        .expect("shape Chinese");
    assert_eq!(
        chinese_glyphs.len(),
        4,
        "4 CJK characters should produce 4 glyphs"
    );
    assert!(
        chinese_glyphs.iter().all(|glyph| glyph.x_advance > 0.0),
        "every CJK glyph must have positive advance"
    );
    let chinese_bitmap = text_system
        .rasterize_glyph(font_id, 24.0, chinese_glyphs[0].glyph_id)
        .expect("rasterize '你'");
    assert_eq!(chinese_bitmap.format, TextureFormat::Alpha8);
    assert!(chinese_bitmap.width > 0 && chinese_bitmap.height > 0);
    assert_eq!(
        chinese_bitmap.pixels.len(),
        (chinese_bitmap.width * chinese_bitmap.height) as usize
    );
    assert!(chinese_bitmap.pixels.iter().any(|&alpha| alpha > 0));

    // Mixed ASCII + Chinese + Emoji run (tests transparent fallback glyph encoding)
    let mixed = text_system
        .shape_text(font_id, 28.0, "Hi 你好 🚀")
        .expect("shape mixed run");
    assert!(mixed.len() >= 6);
    assert!(mixed.iter().map(|glyph| glyph.x_advance).sum::<f32>() > 0.0);

    // Standalone Emoji shaping & rasterization
    let emoji = text_system
        .shape_text(font_id, 32.0, "🚀")
        .expect("shape Emoji");
    assert!(!emoji.is_empty(), "Emoji run must be non-empty");
    assert!(
        emoji[0].x_advance > 0.0,
        "Emoji glyph must have positive advance"
    );
    let emoji_bitmap = text_system
        .rasterize_glyph(font_id, 32.0, emoji[0].glyph_id)
        .expect("rasterize Emoji");
    assert!(emoji_bitmap.width > 0 && emoji_bitmap.height > 0);
    // Scaled down from 109px CBDT strike to ~32px (must not leak unscaled 128px strike).
    assert!(emoji_bitmap.width <= 64 && emoji_bitmap.height <= 64);
    let bytes_per_pixel = match emoji_bitmap.format {
        TextureFormat::Alpha8 => 1usize,
        TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => 4usize,
    };
    assert_eq!(
        emoji_bitmap.pixels.len(),
        (emoji_bitmap.width as usize) * (emoji_bitmap.height as usize) * bytes_per_pixel
    );
    assert!(emoji_bitmap.pixels.iter().any(|&byte| byte > 0));

    // Explicit Latin font ("DejaVu Sans") falling back to CJK + Color Emoji across one run
    let latin_id = text_system
        .resolve_font("DejaVu Sans", 700, true)
        .expect("resolve DejaVu Sans bold italic");
    let fallback_run = text_system
        .shape_text(latin_id, 24.0, "A你🚀")
        .expect("shape Latin+CJK+Emoji fallback run");
    assert_eq!(fallback_run.len(), 3);
    for glyph in &fallback_run {
        assert!(glyph.x_advance > 0.0);
        let bitmap = text_system
            .rasterize_glyph(latin_id, 24.0, glyph.glyph_id)
            .expect("rasterize fallback glyph");
        assert!(bitmap.width > 0 && bitmap.height > 0);
        let bytes_per_pixel = if bitmap.format == TextureFormat::Alpha8 {
            1
        } else {
            4
        };
        assert_eq!(
            bitmap.pixels.len(),
            (bitmap.width as usize) * (bitmap.height as usize) * bytes_per_pixel
        );
    }
    // Emoji glyph from Noto Color Emoji on Linux should rasterize as Rgba8Premultiplied.
    let fallback_emoji_bitmap = text_system
        .rasterize_glyph(latin_id, 24.0, fallback_run[2].glyph_id)
        .expect("rasterize fallback emoji");
    assert_eq!(
        fallback_emoji_bitmap.format,
        TextureFormat::Rgba8Premultiplied
    );

    // Second call hits LRU caches cleanly and returns identical results
    let english_cached = text_system
        .shape_text(font_id, 24.0, "Hello Cuju")
        .expect("cached shape");
    assert_eq!(english_glyphs, english_cached);
    let letter_h_cached = text_system
        .rasterize_glyph(font_id, 24.0, english_glyphs[0].glyph_id)
        .expect("cached rasterize");
    assert_eq!(letter_h_bitmap, letter_h_cached);

    // Invalid arguments rejected cleanly
    assert!(text_system.font_metrics(9999, 16.0).is_err());
    assert!(text_system.font_metrics(font_id, 0.0).is_err());
    assert!(text_system.shape_text(font_id, f32::NAN, "abc").is_err());
    assert!(
        text_system
            .rasterize_glyph(9999, 24.0, fallback_run[1].glyph_id)
            .is_err()
    );
}

#[test]
fn fallback_font_set_remains_valid_after_catalog_drop() {
    let catalog = FontconfigCatalog::open().expect("open fontconfig catalog");
    let fallback = catalog
        .sort_fallback("sans-serif", 400, false, None, false)
        .expect("sort fallback chain");
    assert!(!fallback.is_empty(), "system fallback chain must be non-empty");

    // Explicitly drop the catalog before touching or dropping `FallbackFontSet`.
    // Shared `Arc<FcConfigInner>` must keep `FcConfig*` alive until `fallback` drops.
    drop(catalog);

    let mut matched_a = false;
    for index in 0..fallback.len() {
        if fallback.covers_char(index, 'A') {
            let font_information = fallback
                .get(index)
                .expect("readable font match after catalog drop");
            assert!(!font_information.path.as_os_str().is_empty());
            matched_a = true;
            break;
        }
    }
    assert!(matched_a, "fallback chain should cover 'A' after catalog drop");

    // Out-of-bounds access stays safe.
    assert!(!fallback.covers_char(fallback.len(), 'A'));
    assert!(fallback.get(fallback.len()).is_none());

    drop(fallback);
}

#[test]
fn typography_resolves_and_shapes_system_monospace_font() {
    let mut text_system = LinuxTextSystem::new().expect("LinuxTextSystem::new must succeed");
    let monospace_regular = text_system
        .resolve_font("monospace", 400, false)
        .expect("resolve monospace regular");
    let monospace_bold = text_system
        .resolve_font("monospace", 700, false)
        .expect("resolve monospace bold");

    let metrics = text_system
        .font_metrics(monospace_regular, 16.0)
        .expect("monospace metrics");
    assert!(metrics.ascent > 0.0);
    assert!(metrics.units_per_em > 0);

    let shaped = text_system
        .shape_text(monospace_regular, 16.0, "iMw01")
        .expect("shape monospace ASCII");
    assert_eq!(shaped.len(), 5);
    assert!(shaped.iter().all(|glyph| glyph.x_advance > 0.0));

    let shaped_bold = text_system
        .shape_text(monospace_bold, 16.0, "fn main()")
        .expect("shape monospace bold");
    assert!(!shaped_bold.is_empty());
    let bitmap = text_system
        .rasterize_glyph(monospace_regular, 16.0, shaped[0].glyph_id)
        .expect("rasterize monospace glyph");
    assert_eq!(bitmap.format, TextureFormat::Alpha8);
    assert!(bitmap.width > 0 && bitmap.height > 0);
}

#[test]
fn shape_cache_holds_1000_distinct_runs_without_thrashing() {
    let mut text_system = LinuxTextSystem::new().expect("LinuxTextSystem::new must succeed");
    let font_id = text_system
        .resolve_font("sans-serif", 400, false)
        .expect("resolve sans-serif");
    let labels: Vec<String> = (0..1000)
        .map(|i| format!("Gallery Control Label #{i:04}"))
        .collect();

    let cold_start = std::time::Instant::now();
    let first_pass: Vec<usize> = labels
        .iter()
        .map(|label| {
            text_system
                .shape_text(font_id, 14.0, label)
                .expect("cold shape")
                .len()
        })
        .collect();
    let cold_microseconds = cold_start.elapsed().as_micros();

    let warm_start = std::time::Instant::now();
    let second_pass: Vec<usize> = labels
        .iter()
        .map(|label| {
            text_system
                .shape_text(font_id, 14.0, label)
                .expect("warm shape")
                .len()
        })
        .collect();
    let warm_microseconds = warm_start.elapsed().as_micros();

    assert_eq!(first_pass, second_pass);
    assert!(
        warm_microseconds * 3 < cold_microseconds.max(300),
        "1000 distinct runs should stay resident in shape cache (cold={cold_microseconds}us, warm={warm_microseconds}us)"
    );
    eprintln!(
        "shape_text(1000 distinct runs): cold={cold_microseconds}us warm={warm_microseconds}us"
    );
}

struct DummyAtlasRenderer {
    next_id: u32,
}

impl Renderer for DummyAtlasRenderer {
    fn max_texture_size(&self) -> u32 {
        1024
    }
    fn resize(&mut self, _size: SurfaceSize) -> Result<(), PlatformError> {
        Ok(())
    }
    fn render(&mut self, _scene: &SceneData, _clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        Ok(())
    }
    fn render_to_pixels(
        &mut self,
        _scene: &SceneData,
        _size: SurfaceSize,
        _clear_rgba: [f32; 4],
        _output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        Ok(())
    }
    fn create_texture(
        &mut self,
        _size: SurfaceSize,
        _format: TextureFormat,
        _mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        self.next_id += 1;
        Ok(TextureId(self.next_id))
    }
    fn update_texture(
        &mut self,
        _texture: TextureId,
        _x: u32,
        _y: u32,
        _width: u32,
        _height: u32,
        _pixels: &[u8],
    ) -> Result<(), PlatformError> {
        Ok(())
    }
    fn destroy_texture(&mut self, _texture: TextureId) -> Result<(), PlatformError> {
        Ok(())
    }
}

#[test]
fn nonexistent_custom_monospace_family_falls_back_to_system_monospace() {
    let catalog = FontconfigCatalog::open().expect("open fontconfig catalog");
    let expected_monospace = catalog
        .match_font("monospace", 400, false, false)
        .expect("match system monospace");
    let fallback_monospace = catalog
        .match_font("DefinitelyNotARealFontXYZ123, monospace", 400, false, false)
        .expect("match comma-separated monospace fallback");
    assert_eq!(
        fallback_monospace.path, expected_monospace.path,
        "missing custom mono family must fall back to system monospace ({:?}), not {:?}",
        expected_monospace.family, fallback_monospace.family
    );
    assert_eq!(fallback_monospace.family, expected_monospace.family);

    // Real installed family listed before ", monospace" must still take precedence.
    let installed_sans = catalog
        .match_font("sans-serif", 400, false, false)
        .expect("match sans-serif");
    let explicit_list = format!("{}, monospace", installed_sans.family);
    let matched_explicit = catalog
        .match_font(&explicit_list, 400, false, false)
        .expect("match explicit installed family before monospace");
    assert_eq!(matched_explicit.family, installed_sans.family);

    // End-to-end GlyphAtlas + LinuxTextSystem: missing custom mono resolves identical glyphs
    // to system monospace (not proportional sans).
    let mut text_system = LinuxTextSystem::new().expect("LinuxTextSystem::new");
    let mut renderer = DummyAtlasRenderer { next_id: 0 };

    let resolve_text = |monospace_family: &str,
                        text_system: &mut LinuxTextSystem,
                        renderer: &mut DummyAtlasRenderer| {
        let mut atlas = GlyphAtlas::new();
        atlas.set_font_config("", monospace_family);
        let mut scene = SceneData::default();
        for (index, character) in "iM".chars().enumerate() {
            scene.monochrome_sprites.push(MonoSprite {
                order: index as u32,
                clip: 0,
                texture_id: VIRTUAL_FONT_TEX_MONO_REGULAR,
                layer: 0,
                bounds: [index as f32 * 10.0, 0.0, 10.0, 16.0],
                color: [1.0; 4],
                source: [
                    character as u32 as f32,
                    16.0,
                    0.0,
                    if index == 0 { 0.0 } else { 1.0 },
                ],
            });
        }
        atlas
            .resolve_scene_glyphs(&mut scene, text_system, renderer)
            .expect("resolve mono scene");
        scene
            .monochrome_sprites
            .into_iter()
            .map(|sprite| (sprite.bounds, sprite.source[2], sprite.source[3]))
            .collect::<Vec<_>>()
    };

    let system_monospace = resolve_text("", &mut text_system, &mut renderer);
    let missing_monospace = resolve_text(
        "DefinitelyNotARealFontXYZ123",
        &mut text_system,
        &mut renderer,
    );
    assert_eq!(system_monospace.len(), 2);
    assert_eq!(missing_monospace, system_monospace);
}

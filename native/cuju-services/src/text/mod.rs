//! Linux typography service backed by fontconfig, HarfRust, Skrifa, and tiny-skia.

mod colr;
mod fonts;
mod raster;
mod shaping;

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

use cuju_platform::{GlyphBitmap, PlatformError, ShapedGlyph, TextMetrics, TextSystem};
use skrifa::ScalerFont;
use skrifa::font::Font;
use skrifa::font::glyph::GlyphSourceOrder;

use crate::fontconfig::{FallbackFontSet, FontconfigCatalog};
use crate::lru::LruCache;
use crate::text::colr::rasterize_colr_glyph;
use crate::text::raster::{rasterize_bitmap_glyph, rasterize_outline_glyph};
use crate::text::shaping::next_cluster_boundary;

const SHAPE_CACHE_CAPACITY: usize = 4096;
const GLYPH_CACHE_CAPACITY: usize = 4096;

/// Converts a validated positive `size_pixels` into an exact cache key.
#[inline]
fn size_cache_key(size_pixels: f32) -> u32 {
    size_pixels.to_bits()
}

/// Validates that `size_pixels` is finite and strictly positive.
fn validate_size_px(size_pixels: f32) -> Result<(), PlatformError> {
    if !size_pixels.is_finite() || size_pixels <= 0.0 || size_pixels > 4096.0 {
        return Err(PlatformError::InvalidArgument(format!(
            "font size must be finite and in (0, 4096], got {size_pixels}"
        )));
    }
    Ok(())
}

trait ResolveLookup {
    fn key_parts(&self) -> (&str, u16, bool);
}

impl PartialEq for dyn ResolveLookup + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.key_parts() == other.key_parts()
    }
}

impl Eq for dyn ResolveLookup + '_ {}

impl Hash for dyn ResolveLookup + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_parts().hash(state);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ResolveKey {
    family: String,
    weight: u16,
    italic: bool,
}

impl ResolveLookup for ResolveKey {
    #[inline]
    fn key_parts(&self) -> (&str, u16, bool) {
        (self.family.as_str(), self.weight, self.italic)
    }
}

impl Hash for ResolveKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_parts().hash(state);
    }
}

impl<'a> Borrow<dyn ResolveLookup + 'a> for ResolveKey {
    fn borrow(&self) -> &(dyn ResolveLookup + 'a) {
        self
    }
}

struct ResolveKeyRef<'a>(&'a str, u16, bool);

impl ResolveLookup for ResolveKeyRef<'_> {
    #[inline]
    fn key_parts(&self) -> (&str, u16, bool) {
        (self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FaceKey {
    path: PathBuf,
    face_index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FallbackChainKey {
    family: String,
    weight: u16,
    italic: bool,
    language: Option<&'static str>,
    prefer_color: bool,
}

trait ShapeLookup {
    fn key_parts(&self) -> (u32, u32, &str);
}

impl PartialEq for dyn ShapeLookup + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.key_parts() == other.key_parts()
    }
}

impl Eq for dyn ShapeLookup + '_ {}

impl Hash for dyn ShapeLookup + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_parts().hash(state);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ShapeCacheKey {
    font_id: u32,
    size_bits: u32,
    text: String,
}

impl ShapeLookup for ShapeCacheKey {
    #[inline]
    fn key_parts(&self) -> (u32, u32, &str) {
        (self.font_id, self.size_bits, self.text.as_str())
    }
}

impl Hash for ShapeCacheKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_parts().hash(state);
    }
}

impl<'a> Borrow<dyn ShapeLookup + 'a> for ShapeCacheKey {
    fn borrow(&self) -> &(dyn ShapeLookup + 'a) {
        self
    }
}

struct ShapeCacheKeyRef<'a>(u32, u32, &'a str);

impl ShapeLookup for ShapeCacheKeyRef<'_> {
    #[inline]
    fn key_parts(&self) -> (u32, u32, &str) {
        (self.0, self.1, self.2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GlyphCacheKey {
    face_index: usize,
    size_bits: u32,
    raw_glyph_id: u32,
}

struct LoadedFace {
    font: Font,
    is_color: bool,
}

struct FontEntry {
    face_index: usize,
    family: String,
    weight: u16,
    italic: bool,
}

/// Linux font discovery, shaping, metrics, and glyph rasterization engine implementing
/// [`cuju_platform::TextSystem`].
///
/// Multi-script fallback runs transparently encode fallback face indices in the upper 16 bits of
/// [`ShapedGlyph::glyph_id`] (keeping primary-face glyph IDs untouched with upper 16 bits = `0`),
/// so callers can pass any shaped glyph ID directly back into [`TextSystem::rasterize_glyph`]
/// with the original `font_id`.
pub struct LinuxTextSystem {
    // Declared before `catalog` so fallback sets drop first in the normal case (in addition to
    // each `FallbackFontSet` holding an `Arc` keeping the backing `FcConfig` alive).
    fallback_chains: HashMap<FallbackChainKey, FallbackFontSet>,
    catalog: FontconfigCatalog,
    file_bytes: HashMap<PathBuf, Arc<Vec<u8>>>,
    faces: Vec<LoadedFace>,
    face_by_key: HashMap<FaceKey, usize>,
    entries: Vec<FontEntry>,
    entry_by_resolve: HashMap<ResolveKey, u32>,
    shape_cache: LruCache<ShapeCacheKey, Vec<ShapedGlyph>>,
    glyph_cache: LruCache<GlyphCacheKey, GlyphBitmap>,
}

impl LinuxTextSystem {
    /// Initializes fontconfig and constructs a ready-to-use Linux typography service.
    pub fn new() -> Result<Self, PlatformError> {
        let catalog = FontconfigCatalog::open()?;
        Ok(Self {
            fallback_chains: HashMap::new(),
            catalog,
            file_bytes: HashMap::new(),
            faces: Vec::new(),
            face_by_key: HashMap::new(),
            entries: Vec::new(),
            entry_by_resolve: HashMap::new(),
            shape_cache: LruCache::new(SHAPE_CACHE_CAPACITY),
            glyph_cache: LruCache::new(GLYPH_CACHE_CAPACITY),
        })
    }
}

impl TextSystem for LinuxTextSystem {
    fn resolve_font(&mut self, family: &str, weight: u16, italic: bool) -> Result<u32, PlatformError> {
        let clamped_weight = if weight == 0 {
            400
        } else {
            weight.clamp(100, 900)
        };
        let normalized_family = family.trim();
        let lookup = ResolveKeyRef(normalized_family, clamped_weight, italic);
        if let Some(&id) = self.entry_by_resolve.get(&lookup as &dyn ResolveLookup) {
            return Ok(id);
        }
        let key = ResolveKey {
            family: normalized_family.to_owned(),
            weight: clamped_weight,
            italic,
        };

        let prefer_color = normalized_family.eq_ignore_ascii_case("emoji")
            || normalized_family.to_ascii_lowercase().contains("emoji");
        let matched = self
            .catalog
            .match_font(normalized_family, clamped_weight, italic, prefer_color)?;
        let face_index = self.load_face(&matched)?;

        let id = u32::try_from(self.entries.len())
            .map_err(|_| PlatformError::Backend(String::from("font entry table overflow")))?;
        self.entries.push(FontEntry {
            face_index,
            family: if matched.family.is_empty() {
                normalized_family.to_owned()
            } else {
                matched.family
            },
            weight: clamped_weight,
            italic,
        });
        self.entry_by_resolve.insert(key, id);
        Ok(id)
    }

    fn font_metrics(&self, font_id: u32, size_pixels: f32) -> Result<TextMetrics, PlatformError> {
        validate_size_px(size_pixels)?;
        let entry = self.font_entry(font_id)?;
        let face = &self.faces[entry.face_index];
        let scaler = ScalerFont::force_unhinted(face.font.clone(), Some(size_pixels));
        let metrics = scaler.metrics();

        let (ascent, descent, line_gap) = if let Some(line) = metrics.h_line() {
            (
                line.ascender.max(0.0),
                (-line.descender).max(0.0),
                line.line_gap.max(0.0),
            )
        } else {
            (size_pixels * 0.8, size_pixels * 0.2, 0.0)
        };

        let cap_height = metrics.cap_height().unwrap_or(ascent * 0.72).max(0.0);
        let x_height = metrics.x_height().unwrap_or(ascent * 0.52).max(0.0);

        Ok(TextMetrics {
            ascent,
            descent,
            line_gap,
            x_height,
            cap_height,
            units_per_em: u32::from(metrics.units_per_em()),
        })
    }

    fn shape_text(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        text: &str,
    ) -> Result<Vec<ShapedGlyph>, PlatformError> {
        validate_size_px(size_pixels)?;
        let (primary_face_index, weight, italic) = {
            let primary = self.font_entry(font_id)?;
            (primary.face_index, primary.weight, primary.italic)
        };

        if text.is_empty() {
            return Ok(Vec::new());
        }

        let size_bits = size_cache_key(size_pixels);
        let lookup = ShapeCacheKeyRef(font_id, size_bits, text);
        if let Some(cached) = self.shape_cache.get(&lookup as &dyn ShapeLookup) {
            return Ok(cached.clone());
        }

        let primary_family = self.entries[font_id as usize].family.clone();
        let cache_key = ShapeCacheKey {
            font_id,
            size_bits,
            text: text.to_owned(),
        };

        // Segment UTF-8 text into runs sharing one resolved font face.
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        let mut cursor = 0usize;
        while cursor < text.len() {
            let next = next_cluster_boundary(text, cursor);
            let cluster = &text[cursor..next];
            let face_index = self.pick_face_for_cluster(
                primary_face_index,
                &primary_family,
                weight,
                italic,
                cluster,
            );
            if let Some(last) = runs.last_mut()
                && last.0 == face_index
                && last.2 == cursor
            {
                last.2 = next;
            } else {
                runs.push((face_index, cursor, next));
            }
            cursor = next;
        }

        let mut glyphs = Vec::with_capacity(text.chars().count());
        for (face_index, start, end) in runs {
            self.shape_run_with_face(
                face_index,
                primary_face_index,
                size_pixels,
                &text[start..end],
                start,
                &mut glyphs,
            )?;
        }

        self.shape_cache.insert(cache_key, glyphs.clone());
        Ok(glyphs)
    }

    fn rasterize_glyph(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        glyph_id: u32,
    ) -> Result<GlyphBitmap, PlatformError> {
        validate_size_px(size_pixels)?;
        let (face_index, skrifa_glyph_id) = self.resolve_face_and_gid(font_id, glyph_id)?;

        let size_bits = size_cache_key(size_pixels);
        let cache_key = GlyphCacheKey {
            face_index,
            size_bits,
            raw_glyph_id: skrifa_glyph_id.to_u32(),
        };
        if let Some(cached) = self.glyph_cache.get(&cache_key) {
            return Ok(cached.clone());
        }

        let font = self.faces[face_index].font.clone();

        // 1. Try color bitmap strikes (CBDT / sbix) first.
        if let Some(bitmap_glyph) = font
            .bitmap_strikes_with(GlyphSourceOrder::COLOR_BITMAPS)
            .select_bitmap(skrifa_glyph_id, Some(size_pixels))
            && let Some(rendered) = rasterize_bitmap_glyph(&font, &bitmap_glyph, size_pixels)?
        {
            self.glyph_cache.insert(cache_key, rendered.clone());
            return Ok(rendered);
        }

        // 2. Try COLR v0/v1 vector color glyphs.
        if let Some(color_glyph) = font.color_glyphs().get(skrifa_glyph_id)
            && let Some(rendered) = rasterize_colr_glyph(&font, &color_glyph, size_pixels)?
        {
            self.glyph_cache.insert(cache_key, rendered.clone());
            return Ok(rendered);
        }

        // 3. Fallback to monochrome outline rasterization via Skrifa + tiny-skia.
        let rendered = rasterize_outline_glyph(&font, skrifa_glyph_id, size_pixels)?;
        self.glyph_cache.insert(cache_key, rendered.clone());
        Ok(rendered)
    }
}

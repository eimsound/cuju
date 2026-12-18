//! Android typography service implementing [`cuju_platform::TextSystem`] using
//! [`crate::fonts_xml::AndroidFontsCatalog`] (`/system/etc/fonts.xml` + `/system/fonts/`),
//! `harfrust`, `skrifa`, and `tiny-skia`.
//!
//! Matches `cuju-services` and `cuju-testing` coordinate conventions:
//! - Positive-above-baseline [`GlyphBitmap::top`] via Y-flipped `tiny_skia::Mask` rasterization.
//! - Y-up [`ShapedGlyph`] offsets/advances.
//! - Multi-script fallback runs transparently encode fallback face indices in the upper 16 bits
//!   of [`ShapedGlyph::glyph_id`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use cuju_platform::{
    GlyphBitmap, PlatformError, ShapedGlyph, TextMetrics, TextSystem, TextureFormat,
};
use harfrust::{Buffer, Direction, ShapeOptions, ShaperFont};
use skrifa::font::glyph::GlyphSourceOrder;
use skrifa::font::glyph::bitmap::{BitmapGlyph, Origin as BitmapOrigin, Pixels as BitmapPixels};
use skrifa::font::{Blob as FontBlob, Font};
use skrifa::{DrawMemory, GlyphId, PathSink, ScalerFont};

use crate::fonts_xml::{AndroidFontEntry, AndroidFontsCatalog};
use crate::imaging::{decode_png, validate_rgba8_dimensions};

fn validate_size_pixels(size_pixels: f32) -> Result<(), PlatformError> {
    if !size_pixels.is_finite() || size_pixels <= 0.0 || size_pixels > 4096.0 {
        return Err(PlatformError::InvalidArgument(format!(
            "font size must be finite and in (0, 4096], got {size_pixels}"
        )));
    }
    Ok(())
}

fn empty_alpha8_glyph() -> GlyphBitmap {
    GlyphBitmap {
        width: 0,
        height: 0,
        left: 0,
        top: 0,
        format: TextureFormat::Alpha8,
        pixels: Vec::new(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ResolveKey {
    family: String,
    weight: u16,
    italic: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FaceKey {
    path: PathBuf,
    face_index: u32,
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

/// Native Android typography service implementing [`cuju_platform::TextSystem`].
pub struct AndroidTextSystem {
    catalog: AndroidFontsCatalog,
    file_bytes: HashMap<PathBuf, Arc<Vec<u8>>>,
    faces: Vec<LoadedFace>,
    face_by_key: HashMap<FaceKey, usize>,
    entries: Vec<FontEntry>,
    entry_by_resolve: HashMap<ResolveKey, u32>,
}

impl AndroidTextSystem {
    /// Loads Android `/system/etc/font_fallback.xml` & `/system/etc/fonts.xml` and initializes
    /// the Android typography service.
    pub fn new() -> Result<Self, PlatformError> {
        let catalog = AndroidFontsCatalog::load_system();
        if catalog.family_count() == 0 {
            return Err(PlatformError::InitializationFailed(String::from(
                "no Android system fonts discovered in /system/etc/fonts.xml",
            )));
        }
        Ok(Self::from_catalog(catalog))
    }

    /// Constructs an [`AndroidTextSystem`] from a pre-parsed [`AndroidFontsCatalog`].
    pub fn from_catalog(catalog: AndroidFontsCatalog) -> Self {
        Self {
            catalog,
            file_bytes: HashMap::new(),
            faces: Vec::new(),
            face_by_key: HashMap::new(),
            entries: Vec::new(),
            entry_by_resolve: HashMap::new(),
        }
    }

    fn font_entry(&self, font_id: u32) -> Result<&FontEntry, PlatformError> {
        self.entries.get(font_id as usize).ok_or_else(|| {
            PlatformError::InvalidArgument(format!("unknown Android font_id {font_id}"))
        })
    }

    fn load_face(&mut self, entry: &AndroidFontEntry) -> Result<usize, PlatformError> {
        let key = FaceKey {
            path: entry.path.clone(),
            face_index: entry.face_index,
        };
        if let Some(&index) = self.face_by_key.get(&key) {
            return Ok(index);
        }

        let bytes = if let Some(cached) = self.file_bytes.get(&entry.path) {
            Arc::clone(cached)
        } else {
            let data = std::fs::read(&entry.path).map_err(|error| {
                PlatformError::DecodeFailed(format!(
                    "failed to read Android font {}: {error}",
                    entry.path.display()
                ))
            })?;
            let arc = Arc::new(data);
            self.file_bytes.insert(entry.path.clone(), Arc::clone(&arc));
            arc
        };

        let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes;
        let font = Font::new(FontBlob::Shared(shared), entry.face_index).ok_or_else(|| {
            PlatformError::DecodeFailed(format!(
                "failed to parse Android font {} index {}",
                entry.path.display(),
                entry.face_index
            ))
        })?;

        let has_color_bitmaps = !font
            .bitmap_strikes_with(GlyphSourceOrder::COLOR_BITMAPS)
            .is_empty();
        let is_color = has_color_bitmaps;

        let index = self.faces.len();
        self.faces.push(LoadedFace { font, is_color });
        self.face_by_key.insert(key, index);
        Ok(index)
    }

    fn pick_face_for_cluster(
        &mut self,
        primary_face_index: usize,
        primary_family: &str,
        weight: u16,
        italic: bool,
        cluster_text: &str,
    ) -> usize {
        let Some(first_character) = cluster_text.chars().next() else {
            return primary_face_index;
        };
        let prefer_color = cluster_prefers_emoji(cluster_text);
        if face_covers_cluster(&self.faces[primary_face_index].font, cluster_text)
            && (!prefer_color || self.faces[primary_face_index].is_color)
        {
            return primary_face_index;
        }

        let language_hint = script_language_hint(first_character, prefer_color);
        let candidates: Vec<AndroidFontEntry> = self
            .catalog
            .fallback_chain(primary_family, weight, italic, language_hint)
            .into_iter()
            .cloned()
            .collect();

        let mut partial: Option<usize> = None;
        for candidate in &candidates {
            if let Ok(face_index) = self.load_face(candidate) {
                let face = &self.faces[face_index];
                if !face_covers_character(&face.font, first_character) {
                    continue;
                }
                if face_covers_cluster(&face.font, cluster_text) {
                    if !prefer_color || face.is_color {
                        return face_index;
                    }
                    if partial.is_none() {
                        partial = Some(face_index);
                    }
                } else if partial.is_none() {
                    partial = Some(face_index);
                }
            }
        }

        partial.unwrap_or(primary_face_index)
    }

    fn shape_run_with_face(
        &self,
        face_index: usize,
        primary_face_index: usize,
        size_pixels: f32,
        run_text: &str,
        byte_offset: usize,
        output: &mut Vec<ShapedGlyph>,
    ) -> Result<(), PlatformError> {
        let face = &self.faces[face_index];
        let units_per_em = face.font.units_per_em().max(1);
        let shaper_font = ShaperFont::new(&face.font);

        let mut buffer = Buffer::new();
        for (relative_index, character) in run_text.char_indices() {
            buffer.push(character as u32, (byte_offset + relative_index) as u32);
        }
        buffer.set_direction(Direction::LeftToRight);
        buffer.guess_segment_properties();

        harfrust::shape(&shaper_font, &mut buffer, ShapeOptions::default()).map_err(|error| {
            PlatformError::Backend(format!("harfrust shaping failed: {error:?}"))
        })?;

        let scale = size_pixels / f32::from(units_per_em);
        let face_tag = if face_index == primary_face_index {
            0u32
        } else {
            u32::try_from(face_index + 1).map_err(|_| {
                PlatformError::Backend(String::from("loaded font face count exceeded u16 range"))
            })?
        };
        if face_tag > u32::from(u16::MAX) {
            return Err(PlatformError::Backend(String::from(
                "loaded font face count exceeded 65535",
            )));
        }

        for (info, glyph_position) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
            let raw_glyph_id = info.glyph_id;
            let encoded_glyph_id = if face_tag == 0 {
                raw_glyph_id
            } else {
                if raw_glyph_id > u32::from(u16::MAX) {
                    return Err(PlatformError::Backend(format!(
                        "fallback glyph id {raw_glyph_id} exceeded u16 range"
                    )));
                }
                (face_tag << 16) | raw_glyph_id
            };
            output.push(ShapedGlyph {
                glyph_id: encoded_glyph_id,
                cluster: info.cluster,
                x_offset: glyph_position.x_offset as f32 * scale,
                y_offset: glyph_position.y_offset as f32 * scale,
                x_advance: glyph_position.x_advance as f32 * scale,
                y_advance: glyph_position.y_advance as f32 * scale,
            });
        }
        Ok(())
    }

    fn resolve_face_and_glyph_id(
        &self,
        font_id: u32,
        glyph_id: u32,
    ) -> Result<(usize, GlyphId), PlatformError> {
        let primary_face_index = self.font_entry(font_id)?.face_index;
        let upper = glyph_id >> 16;
        let raw_glyph_id = glyph_id & 0xFFFF;
        let face_index = if upper == 0 {
            primary_face_index
        } else {
            let index = (upper - 1) as usize;
            if index >= self.faces.len() {
                return Err(PlatformError::InvalidArgument(format!(
                    "encoded fallback face index {index} out of range"
                )));
            }
            index
        };
        Ok((face_index, GlyphId::new(raw_glyph_id)))
    }
}

impl TextSystem for AndroidTextSystem {
    fn resolve_font(
        &mut self,
        family: &str,
        weight: u16,
        italic: bool,
    ) -> Result<u32, PlatformError> {
        let clamped_weight = if weight == 0 {
            400
        } else {
            weight.clamp(100, 900)
        };
        let normalized_family = family.trim();
        let key = ResolveKey {
            family: normalized_family.to_owned(),
            weight: clamped_weight,
            italic,
        };
        if let Some(&id) = self.entry_by_resolve.get(&key) {
            return Ok(id);
        }

        let matched = self
            .catalog
            .match_font(normalized_family, clamped_weight, italic)
            .cloned()
            .ok_or_else(|| {
                PlatformError::DecodeFailed(format!(
                    "no Android font matched family={normalized_family:?} weight={clamped_weight}"
                ))
            })?;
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
        validate_size_pixels(size_pixels)?;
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
        validate_size_pixels(size_pixels)?;
        let primary = self.font_entry(font_id)?;
        let primary_face_index = primary.face_index;
        let primary_family = primary.family.clone();
        let weight = primary.weight;
        let italic = primary.italic;

        if text.is_empty() {
            return Ok(Vec::new());
        }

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
        Ok(glyphs)
    }

    fn rasterize_glyph(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        glyph_id: u32,
    ) -> Result<GlyphBitmap, PlatformError> {
        validate_size_pixels(size_pixels)?;
        let (face_index, resolved_glyph_id) = self.resolve_face_and_glyph_id(font_id, glyph_id)?;
        let font = self.faces[face_index].font.clone();

        if let Some(bitmap_glyph) = font
            .bitmap_strikes_with(GlyphSourceOrder::COLOR_BITMAPS)
            .select_bitmap(resolved_glyph_id, Some(size_pixels))
            && let Some(rendered) = rasterize_bitmap_glyph(&font, &bitmap_glyph, size_pixels)?
        {
            return Ok(rendered);
        }

        rasterize_outline_glyph(&font, resolved_glyph_id, size_pixels)
    }
}

/// Rasterizes a monochrome outline glyph using `skrifa::ScalerFont` -> `tiny_skia::Mask`.
fn rasterize_outline_glyph(
    font: &Font,
    glyph_id: GlyphId,
    size_pixels: f32,
) -> Result<GlyphBitmap, PlatformError> {
    let scaler = ScalerFont::force_unhinted(font.clone(), Some(size_pixels));
    let Some(outline) = scaler.outline(glyph_id) else {
        return Ok(empty_alpha8_glyph());
    };

    let mut sink = TinySkiaPathSink::default();
    outline
        .draw(DrawMemory::Scratch, &mut sink)
        .map_err(|error| {
            PlatformError::DecodeFailed(format!("failed to extract glyph outline: {error}"))
        })?;

    let Some(path) = sink.builder.finish() else {
        return Ok(empty_alpha8_glyph());
    };

    let bounds = path.bounds();
    let minimum_x = bounds.left();
    let maximum_x = bounds.right();
    let minimum_y = bounds.top();
    let maximum_y = bounds.bottom();
    if !minimum_x.is_finite()
        || !maximum_x.is_finite()
        || !minimum_y.is_finite()
        || !maximum_y.is_finite()
    {
        return Ok(empty_alpha8_glyph());
    }

    let left = minimum_x.floor() as i32;
    let top = maximum_y.ceil() as i32;
    let width = (maximum_x.ceil() as i32).saturating_sub(left).max(0) as u32;
    let height = top.saturating_sub(minimum_y.floor() as i32).max(0) as u32;
    if width == 0 || height == 0 {
        return Ok(empty_alpha8_glyph());
    }

    let Some(mut mask) = tiny_skia::Mask::new(width, height) else {
        return Ok(empty_alpha8_glyph());
    };
    let transform = tiny_skia::Transform::from_row(1.0, 0.0, 0.0, -1.0, -(left as f32), top as f32);
    mask.fill_path(&path, tiny_skia::FillRule::Winding, true, transform);

    Ok(GlyphBitmap {
        width,
        height,
        left,
        top,
        format: TextureFormat::Alpha8,
        pixels: mask.take(),
    })
}

fn rasterize_bitmap_glyph(
    font: &Font,
    bitmap: &BitmapGlyph<'_>,
    size_pixels: f32,
) -> Result<Option<GlyphBitmap>, PlatformError> {
    let units_per_em = f32::from(font.units_per_em().max(1));
    let strike_pixels_per_em_x = f32::from(bitmap.ppem_x().max(1));
    let strike_pixels_per_em_y = f32::from(bitmap.ppem_y().max(1));
    let scale_x = size_pixels / strike_pixels_per_em_x;
    let scale_y = size_pixels / strike_pixels_per_em_y;

    let (source_width, source_height, source_rgba) = match bitmap.pixels() {
        BitmapPixels::Png(png_bytes) => {
            let decoded = decode_png(png_bytes)?;
            (decoded.width, decoded.height, decoded.pixels)
        }
        BitmapPixels::Bgra(bgra) => {
            let width = bgra.width();
            let height = bgra.height();
            let _ = validate_rgba8_dimensions(width, height)?;
            let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for pixel in bgra.data().as_chunks::<4>().0 {
                rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
            (width, height, rgba)
        }
        BitmapPixels::Mask(_) => return Ok(None),
    };

    if source_width == 0 || source_height == 0 {
        return Ok(None);
    }

    let outer_x = bitmap.x_bearing() as f32 * (size_pixels / units_per_em);
    let outer_y = bitmap.y_bearing() as f32 * (size_pixels / units_per_em);
    let left = (outer_x + bitmap.inner_x_bearing() as f32 * scale_x).round() as i32;
    let inner_top = match bitmap.origin() {
        BitmapOrigin::TopLeft => bitmap.inner_y_bearing(),
        BitmapOrigin::BottomLeft => bitmap.inner_y_bearing() + source_height as i32,
    };
    let top = (outer_y + inner_top as f32 * scale_y).round() as i32;

    let destination_width = ((source_width as f32) * scale_x).round().clamp(1.0, 2048.0) as u32;
    let destination_height = ((source_height as f32) * scale_y)
        .round()
        .clamp(1.0, 2048.0) as u32;

    if destination_width == source_width && destination_height == source_height {
        return Ok(Some(GlyphBitmap {
            width: source_width,
            height: source_height,
            left,
            top,
            format: TextureFormat::Rgba8Premultiplied,
            pixels: source_rgba,
        }));
    }

    let Some(source_pixmap) = tiny_skia::Pixmap::from_vec(
        source_rgba,
        tiny_skia::IntSize::from_wh(source_width, source_height).ok_or_else(|| {
            PlatformError::DecodeFailed(String::from("invalid bitmap glyph source dimensions"))
        })?,
    ) else {
        return Ok(None);
    };
    let Some(mut destination_pixmap) =
        tiny_skia::Pixmap::new(destination_width, destination_height)
    else {
        return Ok(None);
    };
    let paint = tiny_skia::PixmapPaint {
        opacity: 1.0,
        blend_mode: tiny_skia::BlendMode::Source,
        quality: tiny_skia::FilterQuality::Bilinear,
    };
    let blit_transform = tiny_skia::Transform::from_scale(
        destination_width as f32 / source_width as f32,
        destination_height as f32 / source_height as f32,
    );
    destination_pixmap.draw_pixmap(0, 0, source_pixmap.as_ref(), &paint, blit_transform, None);

    Ok(Some(GlyphBitmap {
        width: destination_width,
        height: destination_height,
        left,
        top,
        format: TextureFormat::Rgba8Premultiplied,
        pixels: destination_pixmap.take(),
    }))
}

#[derive(Default)]
struct TinySkiaPathSink {
    builder: tiny_skia::PathBuilder,
}

impl PathSink for TinySkiaPathSink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, control_x: f32, control_y: f32, x: f32, y: f32) {
        self.builder.quad_to(control_x, control_y, x, y);
    }

    fn curve_to(
        &mut self,
        first_control_x: f32,
        first_control_y: f32,
        second_control_x: f32,
        second_control_y: f32,
        x: f32,
        y: f32,
    ) {
        self.builder.cubic_to(
            first_control_x,
            first_control_y,
            second_control_x,
            second_control_y,
            x,
            y,
        );
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

fn face_covers_character(font: &Font, character: char) -> bool {
    matches!(font.charmap().map_unicode(character), Some(glyph_id) if glyph_id != GlyphId::NOTDEF)
}

fn face_covers_cluster(font: &Font, cluster: &str) -> bool {
    cluster.chars().all(|character| {
        if matches!(character, '\u{200D}' | '\u{FE0E}' | '\u{FE0F}') {
            true
        } else {
            face_covers_character(font, character)
        }
    })
}

fn next_cluster_boundary(text: &str, start: usize) -> usize {
    let mut iterator = text[start..].char_indices();
    let Some((_, first)) = iterator.next() else {
        return text.len();
    };
    let mut end = start + first.len_utf8();
    let mut saw_zwj = false;
    for (relative_offset, character) in iterator {
        let is_extension = character == '\u{200D}'
            || character == '\u{FE0E}'
            || character == '\u{FE0F}'
            || ('\u{0300}'..='\u{036F}').contains(&character)
            || ('\u{1F3FB}'..='\u{1F3FF}').contains(&character);
        if is_extension {
            saw_zwj = character == '\u{200D}';
            end = start + relative_offset + character.len_utf8();
        } else if saw_zwj {
            saw_zwj = false;
            end = start + relative_offset + character.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn cluster_prefers_emoji(cluster: &str) -> bool {
    if cluster.contains('\u{FE0E}') {
        return false;
    }
    if cluster.contains('\u{FE0F}') || cluster.contains('\u{200D}') {
        return true;
    }
    cluster.chars().any(|character| {
        let codepoint = character as u32;
        (0x1F300..=0x1FAFF).contains(&codepoint) || (0x2600..=0x27BF).contains(&codepoint)
    })
}

fn script_language_hint(character: char, prefer_color: bool) -> Option<&'static str> {
    if prefer_color {
        return Some("und-Zsye");
    }
    let codepoint = character as u32;
    if (0x0600..=0x06FF).contains(&codepoint) || (0x0750..=0x077F).contains(&codepoint) {
        Some("ar")
    } else if (0x3040..=0x30FF).contains(&codepoint) {
        Some("ja")
    } else if (0xAC00..=0xD7AF).contains(&codepoint) || (0x1100..=0x11FF).contains(&codepoint) {
        Some("ko")
    } else if (0x4E00..=0x9FFF).contains(&codepoint)
        || (0x3400..=0x4DBF).contains(&codepoint)
        || (0x20000..=0x2A6DF).contains(&codepoint)
    {
        Some("zh-Hans")
    } else {
        None
    }
}

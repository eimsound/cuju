//! Font selection, metrics, and rasterized-glyph caching with on-demand upload.

use super::GlyphAtlas;
use crate::clever_ffi;
use crate::traits::{Renderer, TextSystem};
use crate::types::{PlatformError, TextMetrics, TextureFormat, TextureId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct GlyphKey {
    font_id: u32,
    quantized_size: u32,
    glyph_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CachedGlyph {
    pub(super) texture_id: TextureId,
    pub(super) atlas_x: u32,
    pub(super) atlas_y: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) is_color: bool,
}

impl CachedGlyph {
    const EMPTY: Self = Self {
        texture_id: TextureId::INVALID,
        atlas_x: 0,
        atlas_y: 0,
        width: 0,
        height: 0,
        left: 0,
        top: 0,
        is_color: false,
    };
}

impl GlyphAtlas {
    pub(super) fn resolve_font_id(
        &mut self,
        bold: bool,
        monospace: bool,
        text_system: &mut dyn TextSystem,
    ) -> Result<u32, PlatformError> {
        let cached = match (monospace, bold) {
            (false, false) => self.regular_font_id,
            (false, true) => self.bold_font_id,
            (true, false) => self.monospace_regular_font_id,
            (true, true) => self.monospace_bold_font_id,
        };
        if let Some(id) = cached {
            return Ok(id);
        }
        let weight = if bold { 700 } else { 400 };
        let families = if monospace {
            family_list(
                &self.monospace_font_family,
                &self.system_monospace_font_family,
                "monospace",
            )
        } else {
            family_list(&self.font_family, &self.system_font_family, "")
        };
        let id = text_system
            .resolve_font(&families.join(", "), weight, false)
            .or_else(|error| {
                families
                    .iter()
                    .find_map(|family| text_system.resolve_font(family, weight, false).ok())
                    .ok_or(error)
            })
            .or_else(|_| text_system.resolve_font("", weight, false))?;
        match (monospace, bold) {
            (false, false) => self.regular_font_id = Some(id),
            (false, true) => self.bold_font_id = Some(id),
            (true, false) => self.monospace_regular_font_id = Some(id),
            (true, true) => self.monospace_bold_font_id = Some(id),
        }
        Ok(id)
    }

    pub(super) fn font_metrics_cached(
        &mut self,
        font_id: u32,
        quantized_size: u32,
        size_pixels: f32,
        text_system: &dyn TextSystem,
    ) -> Result<TextMetrics, PlatformError> {
        if let Some(&metrics) = self.metrics_cache.get(&(font_id, quantized_size)) {
            return Ok(metrics);
        }
        let metrics = text_system.font_metrics(font_id, size_pixels)?;
        self.metrics_cache
            .insert((font_id, quantized_size), metrics);
        Ok(metrics)
    }

    pub(super) fn get_or_upload_glyph(
        &mut self,
        font_id: u32,
        quantized_size: u32,
        size_pixels: f32,
        glyph_id: u32,
        text_system: &mut dyn TextSystem,
        renderer: &mut dyn Renderer,
    ) -> Result<CachedGlyph, PlatformError> {
        let key = GlyphKey {
            font_id,
            quantized_size,
            glyph_id,
        };
        if let Some(&cached) = self.glyph_cache.get(&key) {
            return Ok(cached);
        }

        let bitmap = text_system.rasterize_glyph(font_id, size_pixels, glyph_id)?;
        if bitmap.width == 0 || bitmap.height == 0 || bitmap.pixels.is_empty() {
            self.glyph_cache.insert(key, CachedGlyph::EMPTY);
            return Ok(CachedGlyph::EMPTY);
        }

        let (is_color, bytes_per_pixel) = match bitmap.format {
            TextureFormat::Alpha8 => (false, 1usize),
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => (true, 4usize),
        };
        let expected_bytes = (bitmap.width as usize)
            .checked_mul(bitmap.height as usize)
            .and_then(|pixel_count| pixel_count.checked_mul(bytes_per_pixel))
            .ok_or_else(|| {
                PlatformError::InvalidArgument(String::from("glyph bitmap byte size overflow"))
            })?;
        if bitmap.pixels.len() < expected_bytes {
            return Err(PlatformError::DecodeFailed(format!(
                "glyph bitmap pixels too small: got {}, expected {expected_bytes}",
                bitmap.pixels.len()
            )));
        }

        let Some((texture_id, atlas_x, atlas_y)) =
            self.alloc_atlas_rect(bitmap.width, bitmap.height, is_color, renderer)?
        else {
            // Glyph exceeds renderer max_texture_size; skip without crashing.
            self.glyph_cache.insert(key, CachedGlyph::EMPTY);
            return Ok(CachedGlyph::EMPTY);
        };

        if bitmap.format == TextureFormat::Rgba8 {
            let mut premultiplied = vec![0u8; expected_bytes];
            clever_ffi::premultiply_rgba8(&bitmap.pixels[..expected_bytes], &mut premultiplied);
            renderer.update_texture(
                texture_id,
                atlas_x,
                atlas_y,
                bitmap.width,
                bitmap.height,
                &premultiplied,
            )?;
        } else {
            renderer.update_texture(
                texture_id,
                atlas_x,
                atlas_y,
                bitmap.width,
                bitmap.height,
                &bitmap.pixels[..expected_bytes],
            )?;
        }

        let cached = CachedGlyph {
            texture_id,
            atlas_x,
            atlas_y,
            width: bitmap.width,
            height: bitmap.height,
            left: bitmap.left,
            top: bitmap.top,
            is_color,
        };
        self.glyph_cache.insert(key, cached);
        Ok(cached)
    }
}

/// Families to try in order: the application's, the desktop's, then the generic one. A generic
/// name the application gives means the desktop's font.
fn family_list<'a>(application: &'a str, system: &'a str, generic: &'a str) -> Vec<&'a str> {
    application
        .split(',')
        .map(|part| part.trim().trim_matches(['"', '\'']).trim())
        .filter(|part| !is_default_font_alias(part))
        .chain([system, generic])
        .filter(|family| !family.is_empty())
        .collect()
}

fn is_default_font_alias(family: &str) -> bool {
    ["monospace", "ui-monospace", "sans-serif", "system-ui"]
        .iter()
        .any(|alias| family.eq_ignore_ascii_case(alias))
}

#[inline]
pub(super) fn quantize_size_px(size_pixels: f32) -> (u32, f32) {
    clever_ffi::quantize_size_px(size_pixels)
}

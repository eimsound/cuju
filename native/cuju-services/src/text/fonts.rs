//! Font loading, per-face queries, and fallback face selection by coverage.

use std::sync::Arc;

use cuju_platform::PlatformError;
use skrifa::{GlyphId, ScalerFont};
use skrifa::font::{Blob as FontBlob, Font};
use skrifa::font::glyph::GlyphSourceOrder;

use crate::fontconfig::FontMatch;
use crate::text::{
    validate_size_px, FaceKey, FallbackChainKey, FontEntry, LinuxTextSystem, LoadedFace,
};
use crate::text::shaping::{cluster_prefers_emoji, is_cjk_char, is_cluster_ignorable};

impl LinuxTextSystem {
    /// Returns underline `(position, thickness)` in pixels for `font_id` at `size_pixels`.
    pub fn underline_metrics(
        &self,
        font_id: u32,
        size_pixels: f32,
    ) -> Result<(f32, f32), PlatformError> {
        validate_size_px(size_pixels)?;
        let entry = self.font_entry(font_id)?;
        let face = &self.faces[entry.face_index];
        let scaler = ScalerFont::force_unhinted(face.font.clone(), Some(size_pixels));
        let style = scaler.style_metrics();
        if let Some(underline) = style.underline() {
            Ok((underline.position, underline.thickness.max(0.5)))
        } else {
            Ok((-(size_pixels * 0.1), (size_pixels / 14.0).max(0.5)))
        }
    }

    /// Whether a font of this family is installed.
    pub fn has_family(&self, family: &str) -> bool {
        self.catalog.has_family(family)
    }

    pub(super) fn font_entry(&self, font_id: u32) -> Result<&FontEntry, PlatformError> {
        self.entries
            .get(font_id as usize)
            .ok_or_else(|| PlatformError::InvalidArgument(format!("unknown font_id {font_id}")))
    }

    pub(super) fn load_face(&mut self, font_match: &FontMatch) -> Result<usize, PlatformError> {
        let key = FaceKey {
            path: font_match.path.clone(),
            face_index: font_match.face_index,
        };
        if let Some(&index) = self.face_by_key.get(&key) {
            return Ok(index);
        }

        let bytes = if let Some(cached) = self.file_bytes.get(&font_match.path) {
            Arc::clone(cached)
        } else {
            let data = std::fs::read(&font_match.path).map_err(|error| {
                PlatformError::DecodeFailed(format!(
                    "failed to read font file {}: {error}",
                    font_match.path.display()
                ))
            })?;
            let shared_data = Arc::new(data);
            self.file_bytes
                .insert(font_match.path.clone(), Arc::clone(&shared_data));
            shared_data
        };

        let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes;
        let font = Font::new(FontBlob::Shared(shared), font_match.face_index).ok_or_else(|| {
            PlatformError::DecodeFailed(format!(
                "failed to parse font {} index {}",
                font_match.path.display(),
                font_match.face_index
            ))
        })?;

        let has_color_bitmaps = !font
            .bitmap_strikes_with(GlyphSourceOrder::COLOR_BITMAPS)
            .is_empty();
        let has_colr = !font.color_glyphs().is_empty();
        let is_color = font_match.color || has_color_bitmaps || has_colr;

        let index = self.faces.len();
        self.faces.push(LoadedFace { font, is_color });
        self.face_by_key.insert(key, index);
        Ok(index)
    }

    pub(super) fn pick_face_for_cluster(
        &mut self,
        primary_face_index: usize,
        primary_family: &str,
        weight: u16,
        italic: bool,
        cluster_text: &str,
    ) -> usize {
        let first_character = match cluster_text.chars().next() {
            Some(character) => character,
            None => return primary_face_index,
        };
        let prefer_color = cluster_prefers_emoji(cluster_text);

        // Use the primary face directly when it covers the cluster and matches color preference.
        let primary_covers =
            face_covers_cluster(&self.faces[primary_face_index].font, cluster_text);
        if primary_covers && (!prefer_color || self.faces[primary_face_index].is_color) {
            return primary_face_index;
        }

        let candidates = self.fallback_candidates(
            primary_family,
            weight,
            italic,
            first_character,
            prefer_color,
        );
        let covering =
            self.first_covering_face(&candidates, first_character, cluster_text, prefer_color);
        if let Some(index) = covering {
            return index;
        }

        // Last resort: if emoji was requested, try an explicit emoji match.
        if prefer_color
            && let Ok(font_match) = self.catalog.match_font("emoji", weight, false, true)
            && let Ok(face_index) = self.load_face(&font_match)
            && face_covers_char(&self.faces[face_index].font, first_character)
        {
            return face_index;
        }

        primary_face_index
    }

    /// Up to 12 faces from the cached fallback chain that cover `first_character`.
    fn fallback_candidates(
        &mut self,
        primary_family: &str,
        weight: u16,
        italic: bool,
        first_character: char,
        prefer_color: bool,
    ) -> Vec<FontMatch> {
        let language_hint = if prefer_color {
            Some("und-zsye")
        } else if is_cjk_char(first_character) {
            Some("zh-cn")
        } else {
            None
        };
        let query_family = if prefer_color {
            String::from("emoji")
        } else if primary_family.is_empty() {
            String::from("sans-serif")
        } else {
            primary_family.to_owned()
        };

        let chain_key = FallbackChainKey {
            family: query_family.clone(),
            weight,
            italic,
            language: language_hint,
            prefer_color,
        };

        if !self.fallback_chains.contains_key(&chain_key)
            && let Ok(set) = self.catalog.sort_fallback(
                &query_family,
                weight,
                italic,
                language_hint,
                prefer_color,
            )
        {
            self.fallback_chains.insert(chain_key.clone(), set);
        }

        // Collect candidate matches from the cached FcFontSet before mutating `self.faces`.
        let mut candidates: Vec<FontMatch> = Vec::new();
        if let Some(set) = self.fallback_chains.get(&chain_key) {
            let count = set.len();
            for i in 0..count {
                if set.covers_char(i, first_character)
                    && let Some(font_match) = set.get(i)
                {
                    candidates.push(font_match);
                    if candidates.len() >= 12 {
                        break;
                    }
                }
            }
        }
        candidates
    }

    /// A candidate covering the whole cluster, else the first one covering its lead char.
    fn first_covering_face(
        &mut self,
        candidates: &[FontMatch],
        first_character: char,
        cluster_text: &str,
        prefer_color: bool,
    ) -> Option<usize> {
        let mut partial_match: Option<usize> = None;
        for candidate in candidates {
            if let Ok(face_index) = self.load_face(candidate) {
                let face = &self.faces[face_index];
                if !face_covers_char(&face.font, first_character) {
                    continue;
                }
                if face_covers_cluster(&face.font, cluster_text) {
                    if !prefer_color || face.is_color {
                        return Some(face_index);
                    }
                    if partial_match.is_none() {
                        partial_match = Some(face_index);
                    }
                } else if partial_match.is_none() {
                    partial_match = Some(face_index);
                }
            }
        }

        partial_match
    }

    pub(super) fn resolve_face_and_gid(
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

/// Checks whether a font's charmap maps `character` to a non-`.notdef` glyph.
fn face_covers_char(font: &Font, character: char) -> bool {
    matches!(
        font.charmap().map_unicode(character),
        Some(glyph_id) if glyph_id != GlyphId::NOTDEF
    )
}

/// Checks whether a font covers all non-ignorable characters in `cluster`.
fn face_covers_cluster(font: &Font, cluster: &str) -> bool {
    let mut saw_visible = false;
    for character in cluster.chars() {
        if is_cluster_ignorable(character) {
            continue;
        }
        saw_visible = true;
        if !face_covers_char(font, character) {
            return false;
        }
    }
    saw_visible
        || cluster
            .chars()
            .next()
            .is_some_and(|character| face_covers_char(font, character))
}

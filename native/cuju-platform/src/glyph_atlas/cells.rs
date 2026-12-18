//! Font metrics reported to the core, and the cells glyph clusters of a monospace run are drawn in.

use std::ops::Range;

use super::GlyphAtlas;
use crate::protocol::InputEvent;
use crate::traits::TextSystem;
use crate::types::{MonoAdvances, PlatformError, ShapedGlyph};

/// Size the cells are measured at, so that one pixel is 1/1000 em.
const MEASURE_SIZE_PX: f32 = 1000.0;

/// Narrow cell of a font that does not tell its own, in 1/1000 em.
const DEFAULT_NARROW_MILLI: u32 = 600;

/// Regular advance of a font that does not tell its own, in 1/1000 em.
const DEFAULT_REGULAR_MILLI: u32 = 550;

/// Bold advance of a font that does not tell its own, in 1/1000 em.
const DEFAULT_BOLD_MILLI: u32 = 590;

/// Widest advance the core accepts, in 1/1000 em.
const MAX_ADVANCE_MILLI: u32 = 4000;

/// One code point's cell, in local run coordinates.
#[derive(Clone, Copy, Debug)]
pub(super) struct MonoCell {
    pub(super) byte_offset: u32,
    pub(super) x: f32,
    pub(super) width: f32,
}

/// The glyphs of one cluster and the cells they are drawn in.
#[derive(Debug, PartialEq)]
pub(super) struct ClusterCells {
    pub(super) glyphs: Range<usize>,
    pub(super) x: f32,
    pub(super) width: f32,
}

/// Lays the clusters of `shaped` over `cells`, left to right in the order they were shaped in.
pub(super) fn place_clusters(cells: &[MonoCell], shaped: &[ShapedGlyph]) -> Vec<ClusterCells> {
    let Some(first_cell) = cells.first() else {
        return Vec::new();
    };
    let mut starts: Vec<u32> = shaped.iter().map(|glyph| glyph.cluster).collect();
    // Right-to-left glyphs come in visual order, so their clusters do not follow the cells.
    let follows_cells = starts.is_sorted();
    starts.sort_unstable();

    let cell_index = |byte_offset| cells.partition_point(|cell| cell.byte_offset < byte_offset);
    let mut x = first_cell.x;
    let mut glyph_index = 0;
    shaped
        .chunk_by(|first, second| first.cluster == second.cluster)
        .map(|glyphs| {
            let start = glyphs[0].cluster;
            let next = starts.get(starts.partition_point(|other| *other <= start));
            let end = next.map_or(cells.len(), |next| cell_index(*next));
            let covered = &cells[cell_index(start)..end];
            if follows_cells && let Some(cell) = covered.first() {
                x = cell.x;
            }
            let width = match (covered.first(), covered.last()) {
                (Some(first), Some(last)) => (last.x + last.width - first.x).max(0.0),
                _ => 0.0,
            };
            let cluster = ClusterCells {
                glyphs: glyph_index..glyph_index + glyphs.len(),
                x,
                width,
            };
            x += width;
            glyph_index += glyphs.len();
            cluster
        })
        .collect()
}

impl GlyphAtlas {
    /// The font metrics the core lays text out with, as input events.
    pub fn font_metric_events(
        &mut self,
        text_system: &mut dyn TextSystem,
    ) -> Result<[InputEvent; 3], PlatformError> {
        Ok([
            InputEvent::FontMetrics(self.mono_advances(text_system)?),
            InputEvent::BoldAdvances(self.bold_advances(text_system)?),
            InputEvent::RegularAdvances(self.regular_advances(text_system)?),
        ])
    }

    fn proportional_advances(
        &mut self,
        bold: bool,
        text_system: &mut dyn TextSystem,
    ) -> Result<Vec<u32>, PlatformError> {
        let font_id = self.resolve_font_id(bold, false, text_system)?;
        let fallback = if bold {
            DEFAULT_BOLD_MILLI
        } else {
            DEFAULT_REGULAR_MILLI
        };
        Ok((' '..='~')
            .chain(['\u{2013}', '\u{2014}', '\u{2022}', '\u{2026}', '中', 'é'])
            .map(|character| {
                advance_milli(text_system, font_id, character.encode_utf8(&mut [0; 4]))
                    .unwrap_or(fallback)
            })
            .collect())
    }

    /// Advances of the regular proportional font in the order of the core's `BOLD_ADVANCE_COUNT`,
    /// measured once per font configuration.
    pub fn regular_advances(
        &mut self,
        text_system: &mut dyn TextSystem,
    ) -> Result<Vec<u32>, PlatformError> {
        if let Some(advances) = &self.regular_advances {
            return Ok(advances.clone());
        }
        let advances = self.proportional_advances(false, text_system)?;
        self.regular_advances = Some(advances.clone());
        Ok(advances)
    }

    /// Advances of the bold proportional font in the order of the core's `BOLD_ADVANCE_COUNT`,
    /// measured once per font configuration.
    pub fn bold_advances(
        &mut self,
        text_system: &mut dyn TextSystem,
    ) -> Result<Vec<u32>, PlatformError> {
        if let Some(advances) = &self.bold_advances {
            return Ok(advances.clone());
        }
        let advances = self.proportional_advances(true, text_system)?;
        self.bold_advances = Some(advances.clone());
        Ok(advances)
    }

    /// Cell widths of the configured monospace font, measured once per font configuration.
    pub fn mono_advances(
        &mut self,
        text_system: &mut dyn TextSystem,
    ) -> Result<MonoAdvances, PlatformError> {
        if let Some(advances) = self.monospace_advances {
            return Ok(advances);
        }
        let regular_id = self.resolve_font_id(false, true, text_system)?;
        let bold_id = self.resolve_font_id(true, true, text_system)?;
        let mut advance = |font_id, text| advance_milli(text_system, font_id, text);
        let regular = advance(regular_id, "0").unwrap_or(DEFAULT_NARROW_MILLI);
        let bold = advance(bold_id, "0").unwrap_or(regular);
        let two_cells = |narrow: u32| (narrow * 2).min(MAX_ADVANCE_MILLI);
        let advances = MonoAdvances {
            regular,
            regular_wide: advance(regular_id, "中").unwrap_or(two_cells(regular)),
            bold,
            bold_wide: advance(bold_id, "中").unwrap_or(two_cells(bold)),
            emoji: advance(regular_id, "😀").unwrap_or(two_cells(regular)),
        };
        self.monospace_advances = Some(advances);
        Ok(advances)
    }
}

/// Width of `text`; `None` when the font gives none the core accepts.
fn advance_milli(text_system: &mut dyn TextSystem, font_id: u32, text: &str) -> Option<u32> {
    let shaped = text_system
        .shape_text(font_id, MEASURE_SIZE_PX, text)
        .ok()?;
    let milli_em = shaped
        .iter()
        .map(|glyph| glyph.x_advance)
        .sum::<f32>()
        .round() as u32;
    (1..=MAX_ADVANCE_MILLI)
        .contains(&milli_em)
        .then_some(milli_em)
}

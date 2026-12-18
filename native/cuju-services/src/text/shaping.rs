//! HarfRust run shaping and Unicode cluster segmentation / classification.

use cuju_platform::{PlatformError, ShapedGlyph};
use harfrust::{Buffer, Direction, ShapeOptions, ShaperFont};

use crate::text::LinuxTextSystem;

impl LinuxTextSystem {
    pub(super) fn shape_run_with_face(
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

        harfrust::shape(&shaper_font, &mut buffer, ShapeOptions::default())
            .map_err(|error| PlatformError::Backend(format!("harfrust shaping failed: {error:?}")))?;

        let scale = size_pixels / f32::from(units_per_em);
        let glyph_informations = buffer.glyph_infos();
        let positions = buffer.glyph_positions();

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

        for (glyph_information, position) in glyph_informations.iter().zip(positions.iter()) {
            let raw_glyph_id = glyph_information.glyph_id;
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
                cluster: glyph_information.cluster,
                x_offset: position.x_offset as f32 * scale,
                y_offset: position.y_offset as f32 * scale,
                x_advance: position.x_advance as f32 * scale,
                y_advance: position.y_advance as f32 * scale,
            });
        }
        Ok(())
    }
}

pub(super) fn is_cluster_ignorable(character: char) -> bool {
    matches!(
        character as u32,
        0x200B..=0x200D | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF | 0x00AD | 0xFEFF
    )
}

pub(super) fn is_cjk_char(character: char) -> bool {
    let codepoint = character as u32;
    matches!(
        codepoint,
        0x2E80..=0x2FFF
            | 0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3100..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
            | 0x20000..=0x2FA1F
    )
}

fn is_emoji_codepoint(character: char) -> bool {
    let codepoint = character as u32;
    matches!(
        codepoint,
        0x1F000..=0x1FAFF
            | 0x2600..=0x27BF
            | 0x231A..=0x231B
            | 0x23E9..=0x23F3
            | 0x23F8..=0x23FA
            | 0x25AA..=0x25AB
            | 0x25B6
            | 0x25C0
            | 0x25FB..=0x25FE
            | 0x2934..=0x2935
            | 0x2B05..=0x2B07
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
    )
}

fn is_emoji_modifier_or_joiner(character: char) -> bool {
    matches!(
        character as u32,
        0x200D | 0xFE0F | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F
    )
}

fn is_combining_mark(character: char) -> bool {
    matches!(
        character as u32,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

pub(super) fn cluster_prefers_emoji(cluster: &str) -> bool {
    if cluster.contains('\u{FE0E}') {
        return false;
    }
    if cluster.contains('\u{FE0F}') {
        return true;
    }
    cluster.chars().any(is_emoji_codepoint)
}

/// Finds the end byte index of the cluster starting at `start` (grouping combining marks,
/// emoji variation selectors, skin tone modifiers, and ZWJ sequences).
pub(super) fn next_cluster_boundary(text: &str, start: usize) -> usize {
    let mut indices = text[start..].char_indices();
    let Some((_, first)) = indices.next() else {
        return text.len();
    };
    let mut end = start + first.len_utf8();
    let mut previous_was_zero_width_joiner = first == '\u{200D}';
    let mut previous_was_regional_indicator = matches!(first as u32, 0x1F1E6..=0x1F1FF);

    for (relative_offset, character) in indices {
        let absolute_offset = start + relative_offset;
        if previous_was_zero_width_joiner {
            end = absolute_offset + character.len_utf8();
            previous_was_zero_width_joiner = character == '\u{200D}';
            previous_was_regional_indicator = false;
            continue;
        }
        if previous_was_regional_indicator && matches!(character as u32, 0x1F1E6..=0x1F1FF) {
            end = absolute_offset + character.len_utf8();
            previous_was_regional_indicator = false;
            continue;
        }
        if is_combining_mark(character) || is_emoji_modifier_or_joiner(character) {
            end = absolute_offset + character.len_utf8();
            previous_was_zero_width_joiner = character == '\u{200D}';
            previous_was_regional_indicator = false;
            continue;
        }
        break;
    }
    end
}

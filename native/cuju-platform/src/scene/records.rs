//! Per-primitive field layout of the scene stream: one encoder/decoder pair per record type.

use super::primitives::{
    ClipRect, DamageRect, LayerComposite, MonoSprite, PathFill, PathVertex, PolySprite, Quad,
    Shadow, Underline,
};
use crate::protocol::CodecError;

pub(super) fn encode_clip(output: &mut Vec<u8>, item: &ClipRect) {
    push_f32_arr(output, &item.bounds);
    push_f32_arr(output, &item.corner_radii);
    push_f32_arr(output, &item.transform);
    push_u32(output, item.clip_flags);
}

pub(super) fn decode_clip(cursor: &mut SceneCursor<'_>) -> Result<ClipRect, CodecError> {
    Ok(ClipRect {
        bounds: cursor.read_f32_arr()?,
        corner_radii: cursor.read_f32_arr()?,
        transform: cursor.read_f32_arr()?,
        clip_flags: cursor.read_u32()?,
    })
}

pub(super) fn encode_quad(output: &mut Vec<u8>, item: &Quad) {
    push_u32(output, item.order);
    push_u32(output, item.clip);
    push_u32(output, item.layer);
    push_u32(output, item.reserved1);
    push_f32_arr(output, &item.bounds);
    push_f32_arr(output, &item.background);
    push_f32_arr(output, &item.border_color);
    push_f32_arr(output, &item.corner_radii);
    push_f32_arr(output, &item.border_widths);
}

pub(super) fn decode_quad(cursor: &mut SceneCursor<'_>) -> Result<Quad, CodecError> {
    Ok(Quad {
        order: cursor.read_u32()?,
        clip: cursor.read_u32()?,
        layer: cursor.read_u32()?,
        reserved1: cursor.read_u32()?,
        bounds: cursor.read_f32_arr()?,
        background: cursor.read_f32_arr()?,
        border_color: cursor.read_f32_arr()?,
        corner_radii: cursor.read_f32_arr()?,
        border_widths: cursor.read_f32_arr()?,
    })
}

pub(super) fn encode_shadow(output: &mut Vec<u8>, item: &Shadow) {
    push_u32(output, item.order);
    push_u32(output, item.clip);
    push_u32(output, item.layer);
    push_u32(output, item.inset);
    push_f32_arr(output, &item.bounds);
    push_f32_arr(output, &item.corner_radii);
    push_f32_arr(output, &item.shape_bounds);
    push_f32_arr(output, &item.shape_radii);
    push_f32_arr(output, &item.color);
    push_f32(output, item.sigma);
    push_u32(output, item.reserved0);
    push_u32(output, item.reserved1);
    push_u32(output, item.reserved2);
}

pub(super) fn decode_shadow(cursor: &mut SceneCursor<'_>) -> Result<Shadow, CodecError> {
    Ok(Shadow {
        order: cursor.read_u32()?,
        clip: cursor.read_u32()?,
        layer: cursor.read_u32()?,
        inset: cursor.read_u32()?,
        bounds: cursor.read_f32_arr()?,
        corner_radii: cursor.read_f32_arr()?,
        shape_bounds: cursor.read_f32_arr()?,
        shape_radii: cursor.read_f32_arr()?,
        color: cursor.read_f32_arr()?,
        sigma: cursor.read_f32()?,
        reserved0: cursor.read_u32()?,
        reserved1: cursor.read_u32()?,
        reserved2: cursor.read_u32()?,
    })
}

pub(super) fn encode_underline(output: &mut Vec<u8>, item: &Underline) {
    push_u32(output, item.order);
    push_u32(output, item.clip);
    push_u32(output, item.wavy);
    push_u32(output, item.layer);
    push_f32_arr(output, &item.bounds);
    push_f32_arr(output, &item.color);
    push_f32(output, item.thickness);
    push_f32(output, item.amplitude);
    push_f32(output, item.wavelength);
    push_u32(output, item.reserved0);
}

pub(super) fn decode_underline(cursor: &mut SceneCursor<'_>) -> Result<Underline, CodecError> {
    Ok(Underline {
        order: cursor.read_u32()?,
        clip: cursor.read_u32()?,
        wavy: cursor.read_u32()?,
        layer: cursor.read_u32()?,
        bounds: cursor.read_f32_arr()?,
        color: cursor.read_f32_arr()?,
        thickness: cursor.read_f32()?,
        amplitude: cursor.read_f32()?,
        wavelength: cursor.read_f32()?,
        reserved0: cursor.read_u32()?,
    })
}

pub(super) fn encode_mono_sprite(output: &mut Vec<u8>, item: &MonoSprite) {
    push_u32(output, item.order);
    push_u32(output, item.clip);
    push_u32(output, item.texture_id);
    push_u32(output, item.layer);
    push_f32_arr(output, &item.bounds);
    push_f32_arr(output, &item.color);
    push_f32_arr(output, &item.source);
}

pub(super) fn decode_mono_sprite(cursor: &mut SceneCursor<'_>) -> Result<MonoSprite, CodecError> {
    Ok(MonoSprite {
        order: cursor.read_u32()?,
        clip: cursor.read_u32()?,
        texture_id: cursor.read_u32()?,
        layer: cursor.read_u32()?,
        bounds: cursor.read_f32_arr()?,
        color: cursor.read_f32_arr()?,
        source: cursor.read_f32_arr()?,
    })
}

pub(super) fn encode_poly_sprite(output: &mut Vec<u8>, item: &PolySprite) {
    push_u32(output, item.order);
    push_u32(output, item.clip);
    push_u32(output, item.texture_id);
    push_u32(output, item.layer);
    push_f32_arr(output, &item.bounds);
    push_f32_arr(output, &item.source);
    push_f32_arr(output, &item.corner_radii);
    push_f32_arr(output, &item.tint);
    push_u32(output, item.nearest);
    push_u32(output, item.reserved0);
    push_u32(output, item.reserved1);
    push_u32(output, item.reserved2);
}

pub(super) fn decode_poly_sprite(cursor: &mut SceneCursor<'_>) -> Result<PolySprite, CodecError> {
    Ok(PolySprite {
        order: cursor.read_u32()?,
        clip: cursor.read_u32()?,
        texture_id: cursor.read_u32()?,
        layer: cursor.read_u32()?,
        bounds: cursor.read_f32_arr()?,
        source: cursor.read_f32_arr()?,
        corner_radii: cursor.read_f32_arr()?,
        tint: cursor.read_f32_arr()?,
        nearest: cursor.read_u32()?,
        reserved0: cursor.read_u32()?,
        reserved1: cursor.read_u32()?,
        reserved2: cursor.read_u32()?,
    })
}

pub(super) fn encode_layer(output: &mut Vec<u8>, item: &LayerComposite) {
    push_u32(output, item.order);
    push_u32(output, item.clip);
    push_u32(output, item.layer);
    push_u32(output, item.source);
    push_f32_arr(output, &item.bounds);
    push_f32_arr(output, &item.corner_radii);
    push_f32_arr(output, &item.content_bounds);
    push_f32(output, item.opacity);
    push_f32(output, item.backdrop_sigma);
    push_u32(output, item.flags);
    push_u32(output, item.reserved0);
}

pub(super) fn decode_layer(cursor: &mut SceneCursor<'_>) -> Result<LayerComposite, CodecError> {
    Ok(LayerComposite {
        order: cursor.read_u32()?,
        clip: cursor.read_u32()?,
        layer: cursor.read_u32()?,
        source: cursor.read_u32()?,
        bounds: cursor.read_f32_arr()?,
        corner_radii: cursor.read_f32_arr()?,
        content_bounds: cursor.read_f32_arr()?,
        opacity: cursor.read_f32()?,
        backdrop_sigma: cursor.read_f32()?,
        flags: cursor.read_u32()?,
        reserved0: cursor.read_u32()?,
    })
}

pub(super) fn encode_path_fill(output: &mut Vec<u8>, item: &PathFill) {
    push_u32(output, item.order);
    push_u32(output, item.clip);
    push_u32(output, item.vertex_count);
    push_u32(output, item.layer);
    push_f32_arr(output, &item.bounds);
    push_f32_arr(output, &item.color);
    push_u32(output, item.fill_rule);
    push_u32(output, item.vertex_start);
}

pub(super) fn decode_path_fill(cursor: &mut SceneCursor<'_>) -> Result<PathFill, CodecError> {
    Ok(PathFill {
        order: cursor.read_u32()?,
        clip: cursor.read_u32()?,
        vertex_count: cursor.read_u32()?,
        layer: cursor.read_u32()?,
        bounds: cursor.read_f32_arr()?,
        color: cursor.read_f32_arr()?,
        fill_rule: cursor.read_u32()?,
        vertex_start: cursor.read_u32()?,
    })
}

pub(super) fn encode_path_vertex(output: &mut Vec<u8>, item: &PathVertex) {
    push_f32(output, item.x);
    push_f32(output, item.y);
    push_f32(output, item.u);
    push_f32(output, item.v);
}

pub(super) fn decode_path_vertex(cursor: &mut SceneCursor<'_>) -> Result<PathVertex, CodecError> {
    Ok(PathVertex {
        x: cursor.read_f32()?,
        y: cursor.read_f32()?,
        u: cursor.read_f32()?,
        v: cursor.read_f32()?,
    })
}

pub(super) fn encode_damage_rect(output: &mut Vec<u8>, item: &DamageRect) {
    push_i32(output, item.x);
    push_i32(output, item.y);
    push_u32(output, item.width);
    push_u32(output, item.height);
}

pub(super) fn decode_damage_rect(cursor: &mut SceneCursor<'_>) -> Result<DamageRect, CodecError> {
    Ok(DamageRect {
        x: cursor.read_i32()?,
        y: cursor.read_i32()?,
        width: cursor.read_u32()?,
        height: cursor.read_u32()?,
    })
}

pub(super) struct SceneCursor<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> SceneCursor<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn read_4(&mut self) -> Result<[u8; 4], CodecError> {
        let remaining = self.bytes.len().saturating_sub(self.offset);
        if remaining < 4 {
            return Err(CodecError::UnexpectedEof {
                needed: 4,
                remaining,
            });
        }
        let slice = &self.bytes[self.offset..self.offset + 4];
        self.offset += 4;
        Ok([slice[0], slice[1], slice[2], slice[3]])
    }

    pub(super) fn read_u32(&mut self) -> Result<u32, CodecError> {
        Ok(u32::from_le_bytes(self.read_4()?))
    }

    fn read_i32(&mut self) -> Result<i32, CodecError> {
        Ok(i32::from_le_bytes(self.read_4()?))
    }

    fn read_f32(&mut self) -> Result<f32, CodecError> {
        Ok(f32::from_le_bytes(self.read_4()?))
    }

    fn read_f32_arr<const N: usize>(&mut self) -> Result<[f32; N], CodecError> {
        let mut output = [0.0f32; N];
        for slot in &mut output {
            *slot = self.read_f32()?;
        }
        Ok(output)
    }
}

pub(super) fn push_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_i32(output: &mut Vec<u8>, value: i32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_f32(output: &mut Vec<u8>, value: f32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_f32_arr<const N: usize>(output: &mut Vec<u8>, values: &[f32; N]) {
    for &value in values {
        push_f32(output, value);
    }
}

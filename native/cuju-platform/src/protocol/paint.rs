//! `PaintOp` stream: retained PaintSink opcodes and their codec.

use super::error::CodecError;
use super::wire::{
    PayloadReader, StreamReader, push_f32, push_f32_arr, push_str, push_u32, push_u64, write_record,
};

const STREAM: &str = "PaintOp";

// ---- Wire native text field flags (`PaintOp::PlaceTextField.field_flags`, `[enums.text_field_flag]`) ----

pub const TEXT_FIELD_FLAG_MULTILINE: u32 = 1 << 0;
pub const TEXT_FIELD_FLAG_PASSWORD: u32 = 1 << 1;
pub const TEXT_FIELD_FLAG_READ_ONLY: u32 = 1 << 2;
pub const TEXT_FIELD_FLAG_DISABLED: u32 = 1 << 3;
pub const TEXT_FIELD_FLAG_FOCUSED: u32 = 1 << 4;

// ---- Wire glyph span style flags & font ids (`PaintOp::DrawGlyphSpan`, `[enums.glyph_span_flag]`, `[enums.glyph_font_id]`) ----

pub const GLYPH_SPAN_FLAG_BOLD: u32 = 1 << 0;
pub const GLYPH_SPAN_FLAG_MONOSPACE: u32 = 1 << 1;
pub const GLYPH_SPAN_FLAG_ITALIC: u32 = 1 << 2;

pub const GLYPH_FONT_ID_PROPORTIONAL: u32 = 0;
pub const GLYPH_FONT_ID_MONOSPACE: u32 = 1;

/// Core-to-host semantic retained drawing command (`op` 1..=21).
#[derive(Clone, Debug, PartialEq)]
pub enum PaintOp {
    Reset,
    FrameClear {
        rgba8: u32,
        scale: f32,
        width_pixels: u32,
        height_pixels: u32,
    },
    BeginNode {
        node_id: u64,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        test_id: String,
    },
    EndNode,
    RetainNode {
        node_id: u64,
        x: f32,
        y: f32,
    },
    DropNode {
        node_id: u64,
    },
    FillQuad {
        bounds: [f32; 4],
        background: [f32; 4],
        border_color: [f32; 4],
        border_widths: [f32; 4],
        radii: [f32; 4],
    },
    DrawShadow {
        bounds: [f32; 4],
        radii: [f32; 4],
        offset: [f32; 2],
        sigma: f32,
        spread: f32,
        color: [f32; 4],
        inset: bool,
    },
    DrawUnderline {
        bounds: [f32; 4],
        color: [f32; 4],
        thickness: f32,
        wavy: bool,
    },
    PushClip {
        bounds: [f32; 4],
        radii: [f32; 4],
    },
    PopClip,
    PushLayer {
        opacity: f32,
        bounds: [f32; 4],
        radii: [f32; 4],
        blur_sigma: f32,
    },
    PopLayer,
    PushTransform {
        scale: f32,
        translate_x: f32,
        translate_y: f32,
        pivot_x: f32,
        pivot_y: f32,
    },
    PopTransform,
    DrawGlyphSpan {
        x: f32,
        y: f32,
        font_id: u32,
        size: f32,
        color_rgba8: u32,
        span_flags: u32,
        text: String,
        advances: Vec<f32>,
    },
    DefinePath {
        path_id: u32,
        fill_rule: u32,
        viewbox: [f32; 4],
        svg: String,
    },
    DrawPath {
        path_id: u32,
        bounds: [f32; 4],
        is_stroke: bool,
        stroke_width: f32,
        color_rgba8: u32,
    },
    DrawImage {
        bitmap_id: u32,
        source: [f32; 4],
        destination: [f32; 4],
        radii: [f32; 4],
        tint_rgba8: u32,
        nearest: bool,
    },
    ReleaseBitmap {
        bitmap_id: u32,
    },
    PlaceTextField {
        field_id: u64,
        bounds: [f32; 4],
        field_flags: u32,
        selection_start: u32,
        selection_end: u32,
        font_size: f32,
        text_color_rgba8: u32,
        text: String,
    },
}

/// Encodes `operations` into a new framed `PaintOp` byte buffer.
pub fn encode_paint_ops(operations: &[PaintOp]) -> Vec<u8> {
    let mut output = Vec::new();
    encode_paint_ops_into(operations, &mut output);
    output
}

/// Encodes `operations` into `output`, clearing any existing bytes while reusing capacity.
pub fn encode_paint_ops_into(operations: &[PaintOp], output: &mut Vec<u8>) {
    output.clear();
    for item in operations {
        encode_paint_op(item, output);
    }
}

fn encode_paint_op(item: &PaintOp, output: &mut Vec<u8>) {
    match item {
        PaintOp::Reset
        | PaintOp::FrameClear { .. }
        | PaintOp::BeginNode { .. }
        | PaintOp::EndNode
        | PaintOp::RetainNode { .. }
        | PaintOp::DropNode { .. } => encode_node_op(item, output),
        PaintOp::FillQuad { .. } | PaintOp::DrawShadow { .. } | PaintOp::DrawUnderline { .. } => {
            encode_shape_op(item, output)
        }
        PaintOp::PushClip { .. }
        | PaintOp::PopClip
        | PaintOp::PushLayer { .. }
        | PaintOp::PopLayer
        | PaintOp::PushTransform { .. }
        | PaintOp::PopTransform => encode_stack_op(item, output),
        PaintOp::DrawGlyphSpan { .. }
        | PaintOp::DefinePath { .. }
        | PaintOp::DrawPath { .. }
        | PaintOp::DrawImage { .. }
        | PaintOp::ReleaseBitmap { .. }
        | PaintOp::PlaceTextField { .. } => encode_content_op(item, output),
    }
}

/// Encodes frame setup and retained-node bookkeeping (`op` 1..=6).
fn encode_node_op(item: &PaintOp, output: &mut Vec<u8>) {
    match item {
        PaintOp::Reset => write_record(output, 1, 0, |_| {}),
        PaintOp::FrameClear {
            rgba8,
            scale,
            width_pixels,
            height_pixels,
        } => write_record(output, 2, 0, |payload| {
            push_u32(payload, *rgba8);
            push_f32(payload, *scale);
            push_u32(payload, *width_pixels);
            push_u32(payload, *height_pixels);
        }),
        PaintOp::BeginNode {
            node_id,
            x,
            y,
            width,
            height,
            test_id,
        } => write_record(output, 3, 0, |payload| {
            push_u64(payload, *node_id);
            push_f32(payload, *x);
            push_f32(payload, *y);
            push_f32(payload, *width);
            push_f32(payload, *height);
            push_str(payload, test_id);
        }),
        PaintOp::EndNode => write_record(output, 4, 0, |_| {}),
        PaintOp::RetainNode { node_id, x, y } => write_record(output, 5, 0, |payload| {
            push_u64(payload, *node_id);
            push_f32(payload, *x);
            push_f32(payload, *y);
        }),
        PaintOp::DropNode { node_id } => write_record(output, 6, 0, |payload| {
            push_u64(payload, *node_id);
        }),
        _ => unreachable!("`encode_paint_op` dispatches other variants elsewhere"),
    }
}

/// Encodes quads, shadows, and underlines (`op` 7..=9).
fn encode_shape_op(item: &PaintOp, output: &mut Vec<u8>) {
    match item {
        PaintOp::FillQuad {
            bounds,
            background,
            border_color,
            border_widths,
            radii,
        } => write_record(output, 7, 0, |payload| {
            push_f32_arr(payload, bounds);
            push_f32_arr(payload, background);
            push_f32_arr(payload, border_color);
            push_f32_arr(payload, border_widths);
            push_f32_arr(payload, radii);
        }),
        PaintOp::DrawShadow {
            bounds,
            radii,
            offset,
            sigma,
            spread,
            color,
            inset,
        } => write_record(output, 8, 0, |payload| {
            push_f32_arr(payload, bounds);
            push_f32_arr(payload, radii);
            push_f32_arr(payload, offset);
            push_f32(payload, *sigma);
            push_f32(payload, *spread);
            push_f32_arr(payload, color);
            push_u32(payload, u32::from(*inset));
        }),
        PaintOp::DrawUnderline {
            bounds,
            color,
            thickness,
            wavy,
        } => write_record(output, 9, 0, |payload| {
            push_f32_arr(payload, bounds);
            push_f32_arr(payload, color);
            push_f32(payload, *thickness);
            push_u32(payload, u32::from(*wavy));
        }),
        _ => unreachable!("`encode_paint_op` dispatches other variants elsewhere"),
    }
}

/// Encodes clip, layer, and transform stack changes (`op` 10..=15).
fn encode_stack_op(item: &PaintOp, output: &mut Vec<u8>) {
    match item {
        PaintOp::PushClip { bounds, radii } => write_record(output, 10, 0, |payload| {
            push_f32_arr(payload, bounds);
            push_f32_arr(payload, radii);
        }),
        PaintOp::PopClip => write_record(output, 11, 0, |_| {}),
        PaintOp::PushLayer {
            opacity,
            bounds,
            radii,
            blur_sigma,
        } => write_record(output, 12, 0, |payload| {
            push_f32(payload, *opacity);
            push_f32_arr(payload, bounds);
            push_f32_arr(payload, radii);
            push_f32(payload, *blur_sigma);
        }),
        PaintOp::PopLayer => write_record(output, 13, 0, |_| {}),
        PaintOp::PushTransform {
            scale,
            translate_x,
            translate_y,
            pivot_x,
            pivot_y,
        } => write_record(output, 14, 0, |payload| {
            push_f32(payload, *scale);
            push_f32(payload, *translate_x);
            push_f32(payload, *translate_y);
            push_f32(payload, *pivot_x);
            push_f32(payload, *pivot_y);
        }),
        PaintOp::PopTransform => write_record(output, 15, 0, |_| {}),
        _ => unreachable!("`encode_paint_op` dispatches other variants elsewhere"),
    }
}

/// Encodes text, path, bitmap, and native text-field draws (`op` 16..=21).
fn encode_content_op(item: &PaintOp, output: &mut Vec<u8>) {
    match item {
        PaintOp::DrawGlyphSpan {
            x,
            y,
            font_id,
            size,
            color_rgba8,
            span_flags,
            text,
            advances,
        } => write_record(output, 16, 0, |payload| {
            push_f32(payload, *x);
            push_f32(payload, *y);
            push_u32(payload, *font_id);
            push_f32(payload, *size);
            push_u32(payload, *color_rgba8);
            push_u32(payload, *span_flags);
            push_str(payload, text);
            push_u32(
                payload,
                u32::try_from(advances.len()).expect("advance count exceeds u32::MAX"),
            );
            for &advance in advances {
                push_f32(payload, advance);
            }
        }),
        PaintOp::DefinePath {
            path_id,
            fill_rule,
            viewbox,
            svg,
        } => write_record(output, 17, 0, |payload| {
            push_u32(payload, *path_id);
            push_u32(payload, *fill_rule);
            push_f32_arr(payload, viewbox);
            push_str(payload, svg);
        }),
        PaintOp::DrawPath {
            path_id,
            bounds,
            is_stroke,
            stroke_width,
            color_rgba8,
        } => write_record(output, 18, 0, |payload| {
            push_u32(payload, *path_id);
            push_f32_arr(payload, bounds);
            push_u32(payload, u32::from(*is_stroke));
            push_f32(payload, *stroke_width);
            push_u32(payload, *color_rgba8);
        }),
        PaintOp::DrawImage {
            bitmap_id,
            source,
            destination,
            radii,
            tint_rgba8,
            nearest,
        } => write_record(output, 19, 0, |payload| {
            push_u32(payload, *bitmap_id);
            push_f32_arr(payload, source);
            push_f32_arr(payload, destination);
            push_f32_arr(payload, radii);
            push_u32(payload, *tint_rgba8);
            push_u32(payload, u32::from(*nearest));
        }),
        PaintOp::ReleaseBitmap { bitmap_id } => write_record(output, 20, 0, |payload| {
            push_u32(payload, *bitmap_id);
        }),
        PaintOp::PlaceTextField {
            field_id,
            bounds,
            field_flags,
            selection_start,
            selection_end,
            font_size,
            text_color_rgba8,
            text,
        } => write_record(output, 21, 0, |payload| {
            push_u64(payload, *field_id);
            push_f32_arr(payload, bounds);
            push_u32(payload, *field_flags);
            push_u32(payload, *selection_start);
            push_u32(payload, *selection_end);
            push_f32(payload, *font_size);
            push_u32(payload, *text_color_rgba8);
            push_str(payload, text);
        }),
        _ => unreachable!("`encode_paint_op` dispatches other variants elsewhere"),
    }
}

/// Decodes a framed `PaintOp` stream.
pub fn decode_paint_ops(bytes: &[u8]) -> Result<Vec<PaintOp>, CodecError> {
    let mut reader = StreamReader::new(bytes);
    let mut output = Vec::new();
    while let Some((opcode, _flags, mut payload)) = reader.next_record()? {
        output.push(decode_paint_op(opcode, &mut payload)?);
    }
    Ok(output)
}

fn decode_paint_op(opcode: u8, payload: &mut PayloadReader<'_>) -> Result<PaintOp, CodecError> {
    match opcode {
        1..=6 => decode_node_op(opcode, payload),
        7..=9 => decode_shape_op(opcode, payload),
        10..=15 => decode_stack_op(opcode, payload),
        16..=21 => decode_content_op(opcode, payload),
        _ => Err(CodecError::UnknownOpcode {
            stream: STREAM,
            opcode,
        }),
    }
}

/// Decodes frame setup and retained-node bookkeeping (`op` 1..=6).
fn decode_node_op(opcode: u8, payload: &mut PayloadReader<'_>) -> Result<PaintOp, CodecError> {
    let item = match opcode {
        1 => {
            payload.expect_len(STREAM, opcode, 0)?;
            PaintOp::Reset
        }
        2 => {
            payload.expect_len(STREAM, opcode, 16)?;
            PaintOp::FrameClear {
                rgba8: payload.read_u32()?,
                scale: payload.read_f32()?,
                width_pixels: payload.read_u32()?,
                height_pixels: payload.read_u32()?,
            }
        }
        3 => {
            let node_id = payload.read_u64()?;
            let x = payload.read_f32()?;
            let y = payload.read_f32()?;
            let width = payload.read_f32()?;
            let height = payload.read_f32()?;
            let test_id = payload.read_str(STREAM, opcode)?;
            payload.expect_empty(STREAM, opcode)?;
            PaintOp::BeginNode {
                node_id,
                x,
                y,
                width,
                height,
                test_id,
            }
        }
        4 => {
            payload.expect_len(STREAM, opcode, 0)?;
            PaintOp::EndNode
        }
        5 => {
            payload.expect_len(STREAM, opcode, 16)?;
            PaintOp::RetainNode {
                node_id: payload.read_u64()?,
                x: payload.read_f32()?,
                y: payload.read_f32()?,
            }
        }
        6 => {
            payload.expect_len(STREAM, opcode, 8)?;
            PaintOp::DropNode {
                node_id: payload.read_u64()?,
            }
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(item)
}

/// Decodes quads, shadows, and underlines (`op` 7..=9).
fn decode_shape_op(opcode: u8, payload: &mut PayloadReader<'_>) -> Result<PaintOp, CodecError> {
    let item = match opcode {
        7 => {
            payload.expect_len(STREAM, opcode, 80)?;
            PaintOp::FillQuad {
                bounds: payload.read_f32_arr()?,
                background: payload.read_f32_arr()?,
                border_color: payload.read_f32_arr()?,
                border_widths: payload.read_f32_arr()?,
                radii: payload.read_f32_arr()?,
            }
        }
        8 => {
            payload.expect_len(STREAM, opcode, 68)?;
            PaintOp::DrawShadow {
                bounds: payload.read_f32_arr()?,
                radii: payload.read_f32_arr()?,
                offset: payload.read_f32_arr()?,
                sigma: payload.read_f32()?,
                spread: payload.read_f32()?,
                color: payload.read_f32_arr()?,
                inset: payload.read_u32()? != 0,
            }
        }
        9 => {
            payload.expect_len(STREAM, opcode, 40)?;
            PaintOp::DrawUnderline {
                bounds: payload.read_f32_arr()?,
                color: payload.read_f32_arr()?,
                thickness: payload.read_f32()?,
                wavy: payload.read_u32()? != 0,
            }
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(item)
}

/// Decodes clip, layer, and transform stack changes (`op` 10..=15).
fn decode_stack_op(opcode: u8, payload: &mut PayloadReader<'_>) -> Result<PaintOp, CodecError> {
    let item = match opcode {
        10 => {
            payload.expect_len(STREAM, opcode, 32)?;
            PaintOp::PushClip {
                bounds: payload.read_f32_arr()?,
                radii: payload.read_f32_arr()?,
            }
        }
        11 => {
            payload.expect_len(STREAM, opcode, 0)?;
            PaintOp::PopClip
        }
        12 => {
            payload.expect_len(STREAM, opcode, 40)?;
            PaintOp::PushLayer {
                opacity: payload.read_f32()?,
                bounds: payload.read_f32_arr()?,
                radii: payload.read_f32_arr()?,
                blur_sigma: payload.read_f32()?,
            }
        }
        13 => {
            payload.expect_len(STREAM, opcode, 0)?;
            PaintOp::PopLayer
        }
        14 => {
            payload.expect_len(STREAM, opcode, 20)?;
            PaintOp::PushTransform {
                scale: payload.read_f32()?,
                translate_x: payload.read_f32()?,
                translate_y: payload.read_f32()?,
                pivot_x: payload.read_f32()?,
                pivot_y: payload.read_f32()?,
            }
        }
        15 => {
            payload.expect_len(STREAM, opcode, 0)?;
            PaintOp::PopTransform
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(item)
}

/// Decodes text, path, bitmap, and native text-field draws (`op` 16..=21).
fn decode_content_op(opcode: u8, payload: &mut PayloadReader<'_>) -> Result<PaintOp, CodecError> {
    let item = match opcode {
        16 => decode_glyph_span(opcode, payload)?,
        17 => {
            let path_id = payload.read_u32()?;
            let fill_rule = payload.read_u32()?;
            let viewbox = payload.read_f32_arr()?;
            let svg = payload.read_str(STREAM, opcode)?;
            payload.expect_empty(STREAM, opcode)?;
            PaintOp::DefinePath {
                path_id,
                fill_rule,
                viewbox,
                svg,
            }
        }
        18 => {
            payload.expect_len(STREAM, opcode, 32)?;
            PaintOp::DrawPath {
                path_id: payload.read_u32()?,
                bounds: payload.read_f32_arr()?,
                is_stroke: payload.read_u32()? != 0,
                stroke_width: payload.read_f32()?,
                color_rgba8: payload.read_u32()?,
            }
        }
        19 => {
            payload.expect_len(STREAM, opcode, 60)?;
            PaintOp::DrawImage {
                bitmap_id: payload.read_u32()?,
                source: payload.read_f32_arr()?,
                destination: payload.read_f32_arr()?,
                radii: payload.read_f32_arr()?,
                tint_rgba8: payload.read_u32()?,
                nearest: payload.read_u32()? != 0,
            }
        }
        20 => {
            payload.expect_len(STREAM, opcode, 4)?;
            PaintOp::ReleaseBitmap {
                bitmap_id: payload.read_u32()?,
            }
        }
        21 => {
            let field_id = payload.read_u64()?;
            let bounds = payload.read_f32_arr()?;
            let field_flags = payload.read_u32()?;
            let selection_start = payload.read_u32()?;
            let selection_end = payload.read_u32()?;
            let font_size = payload.read_f32()?;
            let text_color_rgba8 = payload.read_u32()?;
            let text = payload.read_str(STREAM, opcode)?;
            payload.expect_empty(STREAM, opcode)?;
            PaintOp::PlaceTextField {
                field_id,
                bounds,
                field_flags,
                selection_start,
                selection_end,
                font_size,
                text_color_rgba8,
                text,
            }
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(item)
}

/// `advance_count` is checked against the remaining bytes before anything is allocated for it.
fn decode_glyph_span(opcode: u8, payload: &mut PayloadReader<'_>) -> Result<PaintOp, CodecError> {
    let x = payload.read_f32()?;
    let y = payload.read_f32()?;
    let font_id = payload.read_u32()?;
    let size = payload.read_f32()?;
    let color_rgba8 = payload.read_u32()?;
    let span_flags = payload.read_u32()?;
    let text = payload.read_str(STREAM, opcode)?;
    let advance_count = payload.read_u32()? as usize;
    let needed_bytes = advance_count
        .checked_mul(4)
        .ok_or(CodecError::LengthOverflow { stream: STREAM })?;
    if payload.remaining() < needed_bytes {
        return Err(CodecError::UnexpectedEof {
            needed: needed_bytes,
            remaining: payload.remaining(),
        });
    }
    let mut advances = Vec::with_capacity(advance_count);
    for _ in 0..advance_count {
        advances.push(payload.read_f32()?);
    }
    payload.expect_empty(STREAM, opcode)?;
    Ok(PaintOp::DrawGlyphSpan {
        x,
        y,
        font_id,
        size,
        color_rgba8,
        span_flags,
        text,
        advances,
    })
}

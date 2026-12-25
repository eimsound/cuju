//! `InputEvent` stream: host-to-core input events and their codec.

use super::error::CodecError;
use super::wire::{
    PayloadReader, StreamReader, push_f32, push_str, push_u32, push_u64, write_record,
};
use crate::types::MonoAdvances;

const STREAM: &str = "InputEvent";

// ---- Wire native text field event kinds (`InputEvent::NativeTextFieldEvent.kind`, `[enums.native_text_event_kind]`) ----

pub const NATIVE_TEXT_EVENT_REPLACE: u32 = 1;
pub const NATIVE_TEXT_EVENT_SELECTION: u32 = 2;
pub const NATIVE_TEXT_EVENT_FOCUS: u32 = 3;
pub const NATIVE_TEXT_EVENT_BLUR: u32 = 4;

/// Host-to-core batched input event (`op` 1..=24).
#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    PointerMove {
        x: f32,
        y: f32,
        modifiers: u32,
    },
    PointerDown {
        x: f32,
        y: f32,
        button: u32,
        click_count: u32,
        modifiers: u32,
    },
    PointerUp {
        x: f32,
        y: f32,
        button: u32,
        modifiers: u32,
    },
    PointerLeave,
    PointerCancel,
    Scroll {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        modifiers: u32,
    },
    KeyDown {
        key_code: u32,
        modifiers: u32,
        repeat: bool,
    },
    KeyUp {
        key_code: u32,
        modifiers: u32,
    },
    TextInput {
        text: String,
    },
    ImePreedit {
        cursor_start: u32,
        cursor_end: u32,
        text: String,
    },
    Resize {
        width_pixels: u32,
        height_pixels: u32,
        scale: f32,
    },
    Focus {
        focused: bool,
    },
    Appearance {
        dark: bool,
        high_contrast: bool,
        reduced_motion: bool,
        accent_rgba8: u32,
    },
    ClipboardData {
        text: String,
    },
    NativeTextFieldEvent {
        field_id: u64,
        kind: u32,
        selection_start: u32,
        selection_end: u32,
        text: String,
    },
    Tick {
        timestamp_milliseconds: u64,
    },
    A11yAction {
        node_id: u64,
        action: u32,
        value: String,
    },
    CloseRequested,
    FileDialogResult {
        request_id: u32,
        accepted: bool,
        path: String,
    },
    ImageDecoded {
        request_id: u32,
        bitmap_id: u32,
        width: u32,
        height: u32,
        ok: bool,
    },
    FontMetrics(MonoAdvances),
    /// Proportional bold advances in 1/1000 em, see [`crate::GlyphAtlas::bold_advances`].
    BoldAdvances(Vec<u32>),
    /// Proportional regular advances in 1/1000 em, see [`crate::GlyphAtlas::regular_advances`].
    RegularAdvances(Vec<u32>),
    /// Deletes `before_bytes` UTF-8 bytes before the caret and `after_bytes` UTF-8 bytes after it.
    ImeDeleteSurrounding {
        before_bytes: u32,
        after_bytes: u32,
    },
}

/// Encodes `events` into a new framed byte buffer.
pub fn encode_input_events(events: &[InputEvent]) -> Vec<u8> {
    let mut output = Vec::new();
    encode_input_events_into(events, &mut output);
    output
}

/// Encodes `events` into `output`, clearing any existing bytes while reusing capacity.
pub fn encode_input_events_into(events: &[InputEvent], output: &mut Vec<u8>) {
    output.clear();
    for event in events {
        encode_input_event(event, output);
    }
}

fn encode_input_event(event: &InputEvent, output: &mut Vec<u8>) {
    match event {
        InputEvent::PointerMove { .. }
        | InputEvent::PointerDown { .. }
        | InputEvent::PointerUp { .. }
        | InputEvent::PointerLeave
        | InputEvent::PointerCancel
        | InputEvent::Scroll { .. } => encode_pointer_event(event, output),
        InputEvent::KeyDown { .. }
        | InputEvent::KeyUp { .. }
        | InputEvent::TextInput { .. }
        | InputEvent::ImePreedit { .. }
        | InputEvent::ImeDeleteSurrounding { .. } => encode_text_event(event, output),
        InputEvent::Resize { .. }
        | InputEvent::Focus { .. }
        | InputEvent::Appearance { .. }
        | InputEvent::FontMetrics(_)
        | InputEvent::BoldAdvances(_)
        | InputEvent::RegularAdvances(_) => encode_window_event(event, output),
        InputEvent::ClipboardData { .. }
        | InputEvent::NativeTextFieldEvent { .. }
        | InputEvent::Tick { .. }
        | InputEvent::A11yAction { .. }
        | InputEvent::CloseRequested
        | InputEvent::FileDialogResult { .. }
        | InputEvent::ImageDecoded { .. } => encode_host_event(event, output),
    }
}

/// Encodes pointer and scroll events (`op` 1..=6).
fn encode_pointer_event(event: &InputEvent, output: &mut Vec<u8>) {
    match event {
        InputEvent::PointerMove { x, y, modifiers } => write_record(output, 1, 0, |payload| {
            push_f32(payload, *x);
            push_f32(payload, *y);
            push_u32(payload, *modifiers);
        }),
        InputEvent::PointerDown {
            x,
            y,
            button,
            click_count,
            modifiers,
        } => write_record(output, 2, 0, |payload| {
            push_f32(payload, *x);
            push_f32(payload, *y);
            push_u32(payload, *button);
            push_u32(payload, *click_count);
            push_u32(payload, *modifiers);
        }),
        InputEvent::PointerUp {
            x,
            y,
            button,
            modifiers,
        } => write_record(output, 3, 0, |payload| {
            push_f32(payload, *x);
            push_f32(payload, *y);
            push_u32(payload, *button);
            push_u32(payload, *modifiers);
        }),
        InputEvent::PointerLeave => write_record(output, 4, 0, |_| {}),
        InputEvent::PointerCancel => write_record(output, 5, 0, |_| {}),
        InputEvent::Scroll {
            x,
            y,
            dx,
            dy,
            modifiers,
        } => write_record(output, 6, 0, |payload| {
            push_f32(payload, *x);
            push_f32(payload, *y);
            push_f32(payload, *dx);
            push_f32(payload, *dy);
            push_u32(payload, *modifiers);
        }),
        _ => unreachable!("`encode_input_event` dispatches other variants elsewhere"),
    }
}

/// Encodes keyboard, text, and IME events (`op` 7..=10, 24).
fn encode_text_event(event: &InputEvent, output: &mut Vec<u8>) {
    match event {
        InputEvent::KeyDown {
            key_code,
            modifiers,
            repeat,
        } => write_record(output, 7, 0, |payload| {
            push_u32(payload, *key_code);
            push_u32(payload, *modifiers);
            push_u32(payload, u32::from(*repeat));
        }),
        InputEvent::KeyUp {
            key_code,
            modifiers,
        } => write_record(output, 8, 0, |payload| {
            push_u32(payload, *key_code);
            push_u32(payload, *modifiers);
        }),
        InputEvent::TextInput { text } => write_record(output, 9, 0, |payload| {
            push_str(payload, text);
        }),
        InputEvent::ImePreedit {
            cursor_start,
            cursor_end,
            text,
        } => write_record(output, 10, 0, |payload| {
            push_u32(payload, *cursor_start);
            push_u32(payload, *cursor_end);
            push_str(payload, text);
        }),
        InputEvent::ImeDeleteSurrounding {
            before_bytes,
            after_bytes,
        } => write_record(output, 24, 0, |payload| {
            push_u32(payload, *before_bytes);
            push_u32(payload, *after_bytes);
        }),
        _ => unreachable!("`encode_input_event` dispatches other variants elsewhere"),
    }
}

/// Encodes window geometry, focus, appearance, and font metrics events (`op` 11..=13, 21, 22).
fn encode_window_event(event: &InputEvent, output: &mut Vec<u8>) {
    match event {
        InputEvent::Resize {
            width_pixels,
            height_pixels,
            scale,
        } => write_record(output, 11, 0, |payload| {
            push_u32(payload, *width_pixels);
            push_u32(payload, *height_pixels);
            push_f32(payload, *scale);
        }),
        InputEvent::Focus { focused } => write_record(output, 12, 0, |payload| {
            push_u32(payload, u32::from(*focused));
        }),
        InputEvent::Appearance {
            dark,
            high_contrast,
            reduced_motion,
            accent_rgba8,
        } => write_record(output, 13, 0, |payload| {
            push_u32(payload, u32::from(*dark));
            push_u32(payload, u32::from(*high_contrast));
            push_u32(payload, u32::from(*reduced_motion));
            push_u32(payload, *accent_rgba8);
        }),
        InputEvent::FontMetrics(advances) => write_record(output, 21, 0, |payload| {
            push_u32(payload, advances.regular);
            push_u32(payload, advances.regular_wide);
            push_u32(payload, advances.bold);
            push_u32(payload, advances.bold_wide);
            push_u32(payload, advances.emoji);
        }),
        InputEvent::BoldAdvances(advances) => write_record(output, 22, 0, |payload| {
            for advance in advances {
                push_u32(payload, *advance);
            }
        }),
        InputEvent::RegularAdvances(advances) => write_record(output, 23, 0, |payload| {
            for advance in advances {
                push_u32(payload, *advance);
            }
        }),
        _ => unreachable!("`encode_input_event` dispatches other variants elsewhere"),
    }
}

/// Encodes clipboard, native field, timer, accessibility, and async-result events (`op` 14..=20).
fn encode_host_event(event: &InputEvent, output: &mut Vec<u8>) {
    match event {
        InputEvent::ClipboardData { text } => write_record(output, 14, 0, |payload| {
            push_str(payload, text);
        }),
        InputEvent::NativeTextFieldEvent {
            field_id,
            kind,
            selection_start,
            selection_end,
            text,
        } => write_record(output, 15, 0, |payload| {
            push_u64(payload, *field_id);
            push_u32(payload, *kind);
            push_u32(payload, *selection_start);
            push_u32(payload, *selection_end);
            push_str(payload, text);
        }),
        InputEvent::Tick {
            timestamp_milliseconds,
        } => write_record(output, 16, 0, |payload| {
            push_u64(payload, *timestamp_milliseconds);
        }),
        InputEvent::A11yAction {
            node_id,
            action,
            value,
        } => write_record(output, 17, 0, |payload| {
            push_u64(payload, *node_id);
            push_u32(payload, *action);
            push_str(payload, value);
        }),
        InputEvent::CloseRequested => write_record(output, 18, 0, |_| {}),
        InputEvent::FileDialogResult {
            request_id,
            accepted,
            path,
        } => write_record(output, 19, 0, |payload| {
            push_u32(payload, *request_id);
            push_u32(payload, u32::from(*accepted));
            push_str(payload, path);
        }),
        InputEvent::ImageDecoded {
            request_id,
            bitmap_id,
            width,
            height,
            ok,
        } => write_record(output, 20, 0, |payload| {
            push_u32(payload, *request_id);
            push_u32(payload, *bitmap_id);
            push_u32(payload, *width);
            push_u32(payload, *height);
            push_u32(payload, u32::from(*ok));
        }),
        _ => unreachable!("`encode_input_event` dispatches other variants elsewhere"),
    }
}

/// Decodes a framed `InputEvent` stream.
pub fn decode_input_events(bytes: &[u8]) -> Result<Vec<InputEvent>, CodecError> {
    let mut reader = StreamReader::new(bytes);
    let mut output = Vec::new();
    while let Some((opcode, _flags, mut payload)) = reader.next_record()? {
        output.push(decode_input_event(opcode, &mut payload)?);
    }
    Ok(output)
}

fn decode_input_event(
    opcode: u8,
    payload: &mut PayloadReader<'_>,
) -> Result<InputEvent, CodecError> {
    match opcode {
        1..=6 => decode_pointer_event(opcode, payload),
        7..=10 | 24 => decode_text_event(opcode, payload),
        11..=13 | 21 | 22 | 23 => decode_window_event(opcode, payload),
        14..=20 => decode_host_event(opcode, payload),
        _ => Err(CodecError::UnknownOpcode {
            stream: STREAM,
            opcode,
        }),
    }
}

/// Decodes pointer and scroll events (`op` 1..=6).
fn decode_pointer_event(
    opcode: u8,
    payload: &mut PayloadReader<'_>,
) -> Result<InputEvent, CodecError> {
    let event = match opcode {
        1 => {
            payload.expect_len(STREAM, opcode, 12)?;
            InputEvent::PointerMove {
                x: payload.read_f32()?,
                y: payload.read_f32()?,
                modifiers: payload.read_u32()?,
            }
        }
        2 => {
            payload.expect_len(STREAM, opcode, 20)?;
            InputEvent::PointerDown {
                x: payload.read_f32()?,
                y: payload.read_f32()?,
                button: payload.read_u32()?,
                click_count: payload.read_u32()?,
                modifiers: payload.read_u32()?,
            }
        }
        3 => {
            payload.expect_len(STREAM, opcode, 16)?;
            InputEvent::PointerUp {
                x: payload.read_f32()?,
                y: payload.read_f32()?,
                button: payload.read_u32()?,
                modifiers: payload.read_u32()?,
            }
        }
        4 => {
            payload.expect_len(STREAM, opcode, 0)?;
            InputEvent::PointerLeave
        }
        5 => {
            payload.expect_len(STREAM, opcode, 0)?;
            InputEvent::PointerCancel
        }
        6 => {
            payload.expect_len(STREAM, opcode, 20)?;
            InputEvent::Scroll {
                x: payload.read_f32()?,
                y: payload.read_f32()?,
                dx: payload.read_f32()?,
                dy: payload.read_f32()?,
                modifiers: payload.read_u32()?,
            }
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(event)
}

/// Decodes keyboard, text, and IME events (`op` 7..=10, 24).
fn decode_text_event(
    opcode: u8,
    payload: &mut PayloadReader<'_>,
) -> Result<InputEvent, CodecError> {
    let event = match opcode {
        7 => {
            payload.expect_len(STREAM, opcode, 12)?;
            InputEvent::KeyDown {
                key_code: payload.read_u32()?,
                modifiers: payload.read_u32()?,
                repeat: payload.read_u32()? != 0,
            }
        }
        8 => {
            payload.expect_len(STREAM, opcode, 8)?;
            InputEvent::KeyUp {
                key_code: payload.read_u32()?,
                modifiers: payload.read_u32()?,
            }
        }
        9 => {
            let text = payload.read_str(STREAM, opcode)?;
            payload.expect_empty(STREAM, opcode)?;
            InputEvent::TextInput { text }
        }
        10 => {
            let cursor_start = payload.read_u32()?;
            let cursor_end = payload.read_u32()?;
            let text = payload.read_str(STREAM, opcode)?;
            payload.expect_empty(STREAM, opcode)?;
            InputEvent::ImePreedit {
                cursor_start,
                cursor_end,
                text,
            }
        }
        24 => {
            payload.expect_len(STREAM, opcode, 8)?;
            InputEvent::ImeDeleteSurrounding {
                before_bytes: payload.read_u32()?,
                after_bytes: payload.read_u32()?,
            }
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(event)
}

/// Decodes window geometry, focus, appearance, and font metrics events (`op` 11..=13, 21, 22).
fn decode_window_event(
    opcode: u8,
    payload: &mut PayloadReader<'_>,
) -> Result<InputEvent, CodecError> {
    let event = match opcode {
        11 => {
            payload.expect_len(STREAM, opcode, 12)?;
            InputEvent::Resize {
                width_pixels: payload.read_u32()?,
                height_pixels: payload.read_u32()?,
                scale: payload.read_f32()?,
            }
        }
        12 => {
            payload.expect_len(STREAM, opcode, 4)?;
            InputEvent::Focus {
                focused: payload.read_u32()? != 0,
            }
        }
        13 => {
            payload.expect_len(STREAM, opcode, 16)?;
            InputEvent::Appearance {
                dark: payload.read_u32()? != 0,
                high_contrast: payload.read_u32()? != 0,
                reduced_motion: payload.read_u32()? != 0,
                accent_rgba8: payload.read_u32()?,
            }
        }
        21 => {
            payload.expect_len(STREAM, opcode, 20)?;
            InputEvent::FontMetrics(MonoAdvances {
                regular: payload.read_u32()?,
                regular_wide: payload.read_u32()?,
                bold: payload.read_u32()?,
                bold_wide: payload.read_u32()?,
                emoji: payload.read_u32()?,
            })
        }
        22 => {
            let count = payload.remaining() / size_of::<u32>();
            let advances = (0..count)
                .map(|_| payload.read_u32())
                .collect::<Result<_, _>>()?;
            payload.expect_empty(STREAM, opcode)?;
            InputEvent::BoldAdvances(advances)
        }
        23 => {
            let count = payload.remaining() / size_of::<u32>();
            let advances = (0..count)
                .map(|_| payload.read_u32())
                .collect::<Result<_, _>>()?;
            payload.expect_empty(STREAM, opcode)?;
            InputEvent::RegularAdvances(advances)
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(event)
}

/// Decodes clipboard, native field, timer, accessibility, and async-result events (`op` 14..=20).
fn decode_host_event(
    opcode: u8,
    payload: &mut PayloadReader<'_>,
) -> Result<InputEvent, CodecError> {
    let event = match opcode {
        14 => {
            let text = payload.read_str(STREAM, opcode)?;
            payload.expect_empty(STREAM, opcode)?;
            InputEvent::ClipboardData { text }
        }
        15 => {
            let field_id = payload.read_u64()?;
            let kind = payload.read_u32()?;
            let selection_start = payload.read_u32()?;
            let selection_end = payload.read_u32()?;
            let text = payload.read_str(STREAM, opcode)?;
            payload.expect_empty(STREAM, opcode)?;
            InputEvent::NativeTextFieldEvent {
                field_id,
                kind,
                selection_start,
                selection_end,
                text,
            }
        }
        16 => {
            payload.expect_len(STREAM, opcode, 8)?;
            InputEvent::Tick {
                timestamp_milliseconds: payload.read_u64()?,
            }
        }
        17 => {
            let node_id = payload.read_u64()?;
            let action = payload.read_u32()?;
            let value = payload.read_str(STREAM, opcode)?;
            payload.expect_empty(STREAM, opcode)?;
            InputEvent::A11yAction {
                node_id,
                action,
                value,
            }
        }
        18 => {
            payload.expect_len(STREAM, opcode, 0)?;
            InputEvent::CloseRequested
        }
        19 => {
            let request_id = payload.read_u32()?;
            let accepted = payload.read_u32()? != 0;
            let path = payload.read_str(STREAM, opcode)?;
            payload.expect_empty(STREAM, opcode)?;
            InputEvent::FileDialogResult {
                request_id,
                accepted,
                path,
            }
        }
        20 => {
            payload.expect_len(STREAM, opcode, 20)?;
            InputEvent::ImageDecoded {
                request_id: payload.read_u32()?,
                bitmap_id: payload.read_u32()?,
                width: payload.read_u32()?,
                height: payload.read_u32()?,
                ok: payload.read_u32()? != 0,
            }
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(event)
}

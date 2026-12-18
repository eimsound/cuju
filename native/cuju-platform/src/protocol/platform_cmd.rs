//! `PlatformCmd` stream: core-to-host window/IME/clipboard requests and their codec.

use super::error::CodecError;
use super::wire::{
    StreamReader, push_bytes, push_f32, push_f32_arr, push_str, push_u32, push_u64, write_record,
};

// ---- Wire image decode kinds (`PlatformCmd::RequestImageDecode.kind`, `[enums.image_decode_kind]`) ----

pub const IMAGE_DECODE_KIND_AUTO: u32 = 0;
pub const IMAGE_DECODE_KIND_SVG: u32 = 1;
pub const IMAGE_DECODE_KIND_RASTER: u32 = 2;

/// Wire format hint for `PlatformCmd::RequestImageDecode.kind` (`[enums.image_decode_kind]`).
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageDecodeKind {
    /// Sniff format from payload bytes (SVG vs raster).
    #[default]
    Auto = IMAGE_DECODE_KIND_AUTO,
    /// Decode payload as SVG vector XML (or gzipped SVGZ).
    Svg = IMAGE_DECODE_KIND_SVG,
    /// Decode payload as raster image bytes (PNG, JPEG, WebP, ...).
    Raster = IMAGE_DECODE_KIND_RASTER,
}

impl ImageDecodeKind {
    /// Converts a wire `u32` image decode kind into [`ImageDecodeKind`].
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            IMAGE_DECODE_KIND_AUTO => Some(Self::Auto),
            IMAGE_DECODE_KIND_SVG => Some(Self::Svg),
            IMAGE_DECODE_KIND_RASTER => Some(Self::Raster),
            _ => None,
        }
    }

    /// Returns the wire `u32` identifier.
    pub const fn as_u32(self) -> u32 {
        self as u32
    }
}

/// Core-to-host platform command (`op` 1..=13).
#[derive(Clone, Debug, PartialEq)]
pub enum PlatformCmd {
    SetCursor {
        shape: u32,
    },
    SetTitle {
        title: String,
    },
    SetClipboard {
        text: String,
    },
    RequestClipboard,
    SetImeEnabled {
        enabled: bool,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    OpenPopup {
        popup_id: u64,
        anchor: [f32; 4],
        width: f32,
        height: f32,
        placement: u32,
    },
    ClosePopup {
        popup_id: u64,
    },
    WindowAction {
        action: u32,
        edge_flags: u8,
    },
    OpenFileDialog {
        request_id: u32,
        mode: u32,
        title: String,
    },
    RequestImageDecode {
        request_id: u32,
        kind: u32,
        width_pixels: u32,
        height_pixels: u32,
        data: Vec<u8>,
    },
    SetWindowMaterial {
        material: u32,
        blur_radius: f32,
    },
    SetFontConfig {
        family: String,
        monospace_family: String,
    },
    ReleaseBitmap {
        bitmap_id: u32,
    },
}

/// Encodes `commands` into a new framed `PlatformCmd` byte buffer.
pub fn encode_platform_cmds(commands: &[PlatformCmd]) -> Vec<u8> {
    let mut output = Vec::new();
    encode_platform_cmds_into(commands, &mut output);
    output
}

/// Encodes `commands` into `output`, clearing any existing bytes while reusing capacity.
pub fn encode_platform_cmds_into(commands: &[PlatformCmd], output: &mut Vec<u8>) {
    output.clear();
    for command in commands {
        match command {
            PlatformCmd::SetCursor { shape } => write_record(output, 1, 0, |payload| {
                push_u32(payload, *shape);
            }),
            PlatformCmd::SetTitle { title } => write_record(output, 2, 0, |payload| {
                push_str(payload, title);
            }),
            PlatformCmd::SetClipboard { text } => write_record(output, 3, 0, |payload| {
                push_str(payload, text);
            }),
            PlatformCmd::RequestClipboard => write_record(output, 4, 0, |_| {}),
            PlatformCmd::SetImeEnabled {
                enabled,
                x,
                y,
                width,
                height,
            } => write_record(output, 5, 0, |payload| {
                push_u32(payload, u32::from(*enabled));
                push_f32(payload, *x);
                push_f32(payload, *y);
                push_f32(payload, *width);
                push_f32(payload, *height);
            }),
            PlatformCmd::OpenPopup {
                popup_id,
                anchor,
                width,
                height,
                placement,
            } => write_record(output, 6, 0, |payload| {
                push_u64(payload, *popup_id);
                push_f32_arr(payload, anchor);
                push_f32(payload, *width);
                push_f32(payload, *height);
                push_u32(payload, *placement);
            }),
            PlatformCmd::ClosePopup { popup_id } => write_record(output, 7, 0, |payload| {
                push_u64(payload, *popup_id);
            }),
            PlatformCmd::WindowAction { action, edge_flags } => {
                write_record(output, 8, 0, |payload| {
                    push_u32(payload, *action);
                    payload.push(*edge_flags);
                })
            }
            PlatformCmd::OpenFileDialog {
                request_id,
                mode,
                title,
            } => write_record(output, 9, 0, |payload| {
                push_u32(payload, *request_id);
                push_u32(payload, *mode);
                push_str(payload, title);
            }),
            PlatformCmd::RequestImageDecode {
                request_id,
                kind,
                width_pixels,
                height_pixels,
                data,
            } => write_record(output, 10, 0, |payload| {
                push_u32(payload, *request_id);
                push_u32(payload, *kind);
                push_u32(payload, *width_pixels);
                push_u32(payload, *height_pixels);
                push_bytes(payload, data);
            }),
            PlatformCmd::SetWindowMaterial {
                material,
                blur_radius,
            } => write_record(output, 11, 0, |payload| {
                push_u32(payload, *material);
                push_f32(payload, *blur_radius);
            }),
            PlatformCmd::SetFontConfig {
                family,
                monospace_family,
            } => write_record(output, 12, 0, |payload| {
                push_str(payload, family);
                push_str(payload, monospace_family);
            }),
            PlatformCmd::ReleaseBitmap { bitmap_id } => write_record(output, 13, 0, |payload| {
                push_u32(payload, *bitmap_id);
            }),
        }
    }
}

/// Decodes a framed `PlatformCmd` stream.
pub fn decode_platform_cmds(bytes: &[u8]) -> Result<Vec<PlatformCmd>, CodecError> {
    const STREAM: &str = "PlatformCmd";
    let mut reader = StreamReader::new(bytes);
    let mut output = Vec::new();
    while let Some((opcode, _flags, mut payload)) = reader.next_record()? {
        let command = match opcode {
            1 => {
                payload.expect_len(STREAM, opcode, 4)?;
                PlatformCmd::SetCursor {
                    shape: payload.read_u32()?,
                }
            }
            2 => {
                let title = payload.read_str(STREAM, opcode)?;
                payload.expect_empty(STREAM, opcode)?;
                PlatformCmd::SetTitle { title }
            }
            3 => {
                let text = payload.read_str(STREAM, opcode)?;
                payload.expect_empty(STREAM, opcode)?;
                PlatformCmd::SetClipboard { text }
            }
            4 => {
                payload.expect_len(STREAM, opcode, 0)?;
                PlatformCmd::RequestClipboard
            }
            5 => {
                payload.expect_len(STREAM, opcode, 20)?;
                PlatformCmd::SetImeEnabled {
                    enabled: payload.read_u32()? != 0,
                    x: payload.read_f32()?,
                    y: payload.read_f32()?,
                    width: payload.read_f32()?,
                    height: payload.read_f32()?,
                }
            }
            6 => {
                payload.expect_len(STREAM, opcode, 36)?;
                PlatformCmd::OpenPopup {
                    popup_id: payload.read_u64()?,
                    anchor: payload.read_f32_arr()?,
                    width: payload.read_f32()?,
                    height: payload.read_f32()?,
                    placement: payload.read_u32()?,
                }
            }
            7 => {
                payload.expect_len(STREAM, opcode, 8)?;
                PlatformCmd::ClosePopup {
                    popup_id: payload.read_u64()?,
                }
            }
            8 => {
                payload.expect_len(STREAM, opcode, 5)?;
                PlatformCmd::WindowAction {
                    action: payload.read_u32()?,
                    edge_flags: payload.read_u8()?,
                }
            }
            9 => {
                let request_id = payload.read_u32()?;
                let mode = payload.read_u32()?;
                let title = payload.read_str(STREAM, opcode)?;
                payload.expect_empty(STREAM, opcode)?;
                PlatformCmd::OpenFileDialog {
                    request_id,
                    mode,
                    title,
                }
            }
            10 => {
                let request_id = payload.read_u32()?;
                let kind = payload.read_u32()?;
                let width_pixels = payload.read_u32()?;
                let height_pixels = payload.read_u32()?;
                let data = payload.read_bytes_prefixed()?;
                payload.expect_empty(STREAM, opcode)?;
                PlatformCmd::RequestImageDecode {
                    request_id,
                    kind,
                    width_pixels,
                    height_pixels,
                    data,
                }
            }
            11 => {
                payload.expect_len(STREAM, opcode, 8)?;
                PlatformCmd::SetWindowMaterial {
                    material: payload.read_u32()?,
                    blur_radius: payload.read_f32()?,
                }
            }
            12 => {
                let family = payload.read_str(STREAM, opcode)?;
                let monospace_family = payload.read_str(STREAM, opcode)?;
                payload.expect_empty(STREAM, opcode)?;
                PlatformCmd::SetFontConfig {
                    family,
                    monospace_family,
                }
            }
            13 => {
                payload.expect_len(STREAM, opcode, 4)?;
                PlatformCmd::ReleaseBitmap {
                    bitmap_id: payload.read_u32()?,
                }
            }
            _ => {
                return Err(CodecError::UnknownOpcode {
                    stream: STREAM,
                    opcode,
                });
            }
        };
        output.push(command);
    }
    Ok(output)
}

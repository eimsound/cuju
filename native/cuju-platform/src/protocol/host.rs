//! Host wire codecs shared across the `cuju_host_*` C ABI boundary:
//! [`FrameHeader`], [`PollPayload`], [`PresentPayload`], and [`HostAppConfig`] (`"CJHC"`).

use crate::scene::FrameHeader;
use crate::types::TitleBarStyle;

use super::error::CodecError;
use super::wire::{PayloadReader, push_bytes, push_str, push_u32, push_u64};

/// Wire magic for `CujuAppConfig` (`"CJHC"`).
pub const CUJU_HOST_CONFIG_MAGIC: u32 = 0x434A_4843;

/// Wire version for `CujuAppConfig`.
pub const CUJU_HOST_CONFIG_VERSION: u32 = 2;

/// Decoded application configuration passed to `cuju_host_open`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostAppConfig {
    pub title: String,
    pub app_id: String,
    pub width: u32,
    pub height: u32,
    pub minimum_width: u32,
    pub minimum_height: u32,
    /// Forced dark (`true`) or light (`false`); `None` follows the desktop.
    pub dark_mode: Option<bool>,
    pub title_bar: TitleBarStyle,
}

impl Default for HostAppConfig {
    fn default() -> Self {
        Self {
            title: String::from("Cuju"),
            app_id: String::from("org.cuju.App"),
            width: 960,
            height: 640,
            minimum_width: 320,
            minimum_height: 240,
            dark_mode: None,
            title_bar: TitleBarStyle::System,
        }
    }
}

/// Decodes a `CujuAppConfig` byte payload produced by `encodeCujuAppConfig` in `src/app/host.clvr`.
pub fn decode_host_app_config(bytes: &[u8]) -> Result<HostAppConfig, CodecError> {
    if bytes.is_empty() {
        return Ok(HostAppConfig::default());
    }
    if bytes.len() < 32 {
        return Err(CodecError::UnexpectedEof {
            needed: 32,
            remaining: bytes.len(),
        });
    }
    let mut reader = PayloadReader::new(bytes);
    let magic = reader.read_u32()?;
    if magic != CUJU_HOST_CONFIG_MAGIC {
        return Err(CodecError::InvalidMagic {
            expected: CUJU_HOST_CONFIG_MAGIC,
            actual: magic,
        });
    }
    let version = reader.read_u32()?;
    if version != CUJU_HOST_CONFIG_VERSION {
        return Err(CodecError::UnsupportedVersion {
            expected: CUJU_HOST_CONFIG_VERSION,
            actual: version,
        });
    }
    let width = reader.read_u32()?.max(1);
    let height = reader.read_u32()?.max(1);
    let minimum_width = reader.read_u32()?;
    let minimum_height = reader.read_u32()?;
    let dark_mode = match reader.read_u32()? {
        0 => None,
        1 => Some(false),
        2 => Some(true),
        value => {
            return Err(CodecError::InvalidValue {
                field: "theme mode",
                value,
            });
        }
    };
    let title_bar = match reader.read_u32()? {
        0 => TitleBarStyle::System,
        1 => TitleBarStyle::Custom,
        value => {
            return Err(CodecError::InvalidValue {
                field: "title bar style",
                value,
            });
        }
    };
    let title = reader.read_str("CujuAppConfig", 1)?;
    let app_id = reader.read_str("CujuAppConfig", 2)?;
    if reader.remaining() != 0 {
        return Err(CodecError::TrailingBytes {
            count: reader.remaining(),
        });
    }
    Ok(HostAppConfig {
        title: if title.is_empty() {
            String::from("Cuju")
        } else {
            title
        },
        app_id: if app_id.is_empty() {
            String::from("org.cuju.App")
        } else {
            app_id
        },
        width,
        height,
        minimum_width,
        minimum_height,
        dark_mode,
        title_bar,
    })
}

/// Appends a `HostAppConfig` wire payload into `output`.
pub fn encode_host_app_config_into(output: &mut Vec<u8>, config: &HostAppConfig) {
    push_u32(output, CUJU_HOST_CONFIG_MAGIC);
    push_u32(output, CUJU_HOST_CONFIG_VERSION);
    push_u32(output, config.width);
    push_u32(output, config.height);
    push_u32(output, config.minimum_width);
    push_u32(output, config.minimum_height);
    let theme_mode: u32 = match config.dark_mode {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    push_u32(output, theme_mode);
    let title_bar_code: u32 = match config.title_bar {
        TitleBarStyle::System => 0,
        TitleBarStyle::Custom => 1,
    };
    push_u32(output, title_bar_code);
    push_str(output, &config.title);
    push_str(output, &config.app_id);
}

/// Encodes a `HostAppConfig` into the exact wire format expected by `cuju_host_open`.
pub fn encode_host_app_config(config: &HostAppConfig) -> Vec<u8> {
    let mut output = Vec::with_capacity(40 + config.title.len() + config.app_id.len());
    encode_host_app_config_into(&mut output, config);
    output
}

/// Appends the 64-byte little-endian [`FrameHeader`] wire encoding into `output`.
pub fn write_frame_header(output: &mut Vec<u8>, header: &FrameHeader) {
    push_u64(output, header.frame_id);
    push_u64(output, header.next_frame_delay_ms);
    push_u32(output, header.protocol_version);
    push_u32(output, header.render_mode);
    push_u32(output, header.flags);
    push_u32(output, header.clear_color_rgba8);
    push_u32(output, header.clip_count);
    push_u32(output, header.quad_count);
    push_u32(output, header.shadow_count);
    push_u32(output, header.underline_count);
    push_u32(output, header.mono_sprite_count);
    push_u32(output, header.poly_sprite_count);
    push_u32(output, header.layer_count);
    push_u32(output, header.path_fill_count);
}

fn read_frame_header_from_reader(
    reader: &mut PayloadReader<'_>,
) -> Result<FrameHeader, CodecError> {
    Ok(FrameHeader {
        frame_id: reader.read_u64()?,
        next_frame_delay_ms: reader.read_u64()?,
        protocol_version: reader.read_u32()?,
        render_mode: reader.read_u32()?,
        flags: reader.read_u32()?,
        clear_color_rgba8: reader.read_u32()?,
        clip_count: reader.read_u32()?,
        quad_count: reader.read_u32()?,
        shadow_count: reader.read_u32()?,
        underline_count: reader.read_u32()?,
        mono_sprite_count: reader.read_u32()?,
        poly_sprite_count: reader.read_u32()?,
        layer_count: reader.read_u32()?,
        path_fill_count: reader.read_u32()?,
    })
}

/// Reads a 64-byte little-endian [`FrameHeader`] from the start of `bytes`, returning
/// the decoded header and the unconsumed tail slice.
pub fn read_frame_header(bytes: &[u8]) -> Result<(FrameHeader, &[u8]), CodecError> {
    let mut reader = PayloadReader::new(bytes);
    let header = read_frame_header_from_reader(&mut reader)?;
    let consumed = bytes.len() - reader.remaining();
    Ok((header, &bytes[consumed..]))
}

/// Decoded frame poll payload produced by `cuju_host_poll_read`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PollPayload<'a> {
    pub header: FrameHeader,
    pub input_events_bytes: &'a [u8],
    pub effect_events_bytes: &'a [u8],
}

/// Encodes a poll payload (`FrameHeader` + length-prefixed input and effect event streams)
/// into `output`, replacing any previous contents.
pub fn encode_poll_payload_into(
    output: &mut Vec<u8>,
    header: &FrameHeader,
    input_events_bytes: &[u8],
    effect_events_bytes: &[u8],
) {
    output.clear();
    write_frame_header(output, header);
    push_bytes(output, input_events_bytes);
    push_bytes(output, effect_events_bytes);
}

/// Decodes a poll payload produced by [`encode_poll_payload_into`].
pub fn decode_poll_payload(bytes: &[u8]) -> Result<PollPayload<'_>, CodecError> {
    let mut reader = PayloadReader::new(bytes);
    let header = read_frame_header_from_reader(&mut reader)?;
    let input_events_bytes = reader.read_bytes_slice()?;
    let effect_events_bytes = reader.read_bytes_slice()?;
    if reader.remaining() != 0 {
        return Err(CodecError::TrailingBytes {
            count: reader.remaining(),
        });
    }
    Ok(PollPayload {
        header,
        input_events_bytes,
        effect_events_bytes,
    })
}

/// Decoded frame present payload passed to `cuju_host_present`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentPayload<'a> {
    pub header: FrameHeader,
    pub scene_bytes: &'a [u8],
    pub paint_sink_bytes: &'a [u8],
    pub platform_commands_bytes: &'a [u8],
    pub a11y_bytes: &'a [u8],
    pub effect_commands_bytes: &'a [u8],
}

/// Encodes a [`PresentPayload`] into `output`, replacing any previous contents.
pub fn encode_present_payload_into(output: &mut Vec<u8>, payload: &PresentPayload<'_>) {
    output.clear();
    write_frame_header(output, &payload.header);
    push_bytes(output, payload.scene_bytes);
    push_bytes(output, payload.paint_sink_bytes);
    push_bytes(output, payload.platform_commands_bytes);
    push_bytes(output, payload.a11y_bytes);
    push_bytes(output, payload.effect_commands_bytes);
}

/// Decodes a present payload passed to `cuju_host_present`.
pub fn decode_present_payload(bytes: &[u8]) -> Result<PresentPayload<'_>, CodecError> {
    let mut reader = PayloadReader::new(bytes);
    let header = read_frame_header_from_reader(&mut reader)?;
    let scene_bytes = reader.read_bytes_slice()?;
    let paint_sink_bytes = reader.read_bytes_slice()?;
    let platform_commands_bytes = reader.read_bytes_slice()?;
    let a11y_bytes = reader.read_bytes_slice()?;
    let effect_commands_bytes = reader.read_bytes_slice()?;
    if reader.remaining() != 0 {
        return Err(CodecError::TrailingBytes {
            count: reader.remaining(),
        });
    }
    Ok(PresentPayload {
        header,
        scene_bytes,
        paint_sink_bytes,
        platform_commands_bytes,
        a11y_bytes,
        effect_commands_bytes,
    })
}

//! `EffectCmd`: host-bound effect commands, opcodes, and batch codec.

use super::notification::{NotificationCmd, decode_notification_cmd, encode_notification_cmd};
use super::wire::{
    EFFECT_BATCH_CMD, EFFECT_WIRE_MAGIC, EFFECT_WIRE_VERSION, EffectPayloadReader, push_bytes,
    push_str, push_u32, push_u64, read_batch_header, write_record,
};
use crate::protocol::CodecError;

const STREAM: &str = "EffectCmd";

/// Sentinel invalid task ID (`0`).
pub const TASK_ID_INVALID: u64 = 0;

/// First valid task ID allocated by Clever `EffectQueue` (`1`).
pub const TASK_ID_FIRST: u64 = 1;

// Effect command opcodes (matching `src/app/effect/types.clvr`)
pub const EFFECT_OP_DELAY: u8 = 1;
pub const EFFECT_OP_HTTP_REQUEST: u8 = 2;
pub const EFFECT_OP_READ_FILE: u8 = 3;
pub const EFFECT_OP_WRITE_FILE: u8 = 4;
pub const EFFECT_OP_OPEN_URL: u8 = 5;
pub const EFFECT_OP_STORAGE_GET: u8 = 6;
pub const EFFECT_OP_STORAGE_SET: u8 = 7;
pub const EFFECT_OP_STORAGE_REMOVE: u8 = 8;
pub const EFFECT_OP_CANCEL_TASK: u8 = 9;
pub const EFFECT_OP_OPEN_WINDOW: u8 = 10;
pub const EFFECT_OP_CLOSE_WINDOW: u8 = 11;
pub const EFFECT_OP_NOTIFICATION: u8 = 12;

/// Core-to-host declarative side-effect command (`op` 1..=12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EffectCmd {
    Delay {
        task_id: u64,
        delay_milliseconds: u64,
    },
    HttpRequest {
        task_id: u64,
        method: String,
        url: String,
        headers: String,
        body: Vec<u8>,
    },
    ReadFile {
        task_id: u64,
        path: String,
    },
    WriteFile {
        task_id: u64,
        path: String,
        data: Vec<u8>,
    },
    OpenUrl {
        task_id: u64,
        url: String,
    },
    StorageGet {
        task_id: u64,
        key: String,
    },
    StorageSet {
        task_id: u64,
        key: String,
        value: Vec<u8>,
    },
    StorageRemove {
        task_id: u64,
        key: String,
    },
    CancelTask {
        task_id: u64,
        target_task_id: u64,
    },
    OpenWindow {
        task_id: u64,
        window_id: u64,
        parent_window_id: u64,
        width_pixels: u32,
        height_pixels: u32,
        modal: bool,
        title: String,
    },
    CloseWindow {
        task_id: u64,
        window_id: u64,
    },
    Notification {
        task_id: u64,
        command: NotificationCmd,
    },
}

impl EffectCmd {
    /// Returns the Clever-assigned `task_id` for this command.
    pub const fn task_id(&self) -> u64 {
        match self {
            Self::Delay { task_id, .. }
            | Self::HttpRequest { task_id, .. }
            | Self::ReadFile { task_id, .. }
            | Self::WriteFile { task_id, .. }
            | Self::OpenUrl { task_id, .. }
            | Self::StorageGet { task_id, .. }
            | Self::StorageSet { task_id, .. }
            | Self::StorageRemove { task_id, .. }
            | Self::CancelTask { task_id, .. }
            | Self::OpenWindow { task_id, .. }
            | Self::CloseWindow { task_id, .. }
            | Self::Notification { task_id, .. } => *task_id,
        }
    }

    /// Returns the wire opcode (`1..=12`) for this command.
    pub const fn opcode(&self) -> u8 {
        match self {
            Self::Delay { .. } => EFFECT_OP_DELAY,
            Self::HttpRequest { .. } => EFFECT_OP_HTTP_REQUEST,
            Self::ReadFile { .. } => EFFECT_OP_READ_FILE,
            Self::WriteFile { .. } => EFFECT_OP_WRITE_FILE,
            Self::OpenUrl { .. } => EFFECT_OP_OPEN_URL,
            Self::StorageGet { .. } => EFFECT_OP_STORAGE_GET,
            Self::StorageSet { .. } => EFFECT_OP_STORAGE_SET,
            Self::StorageRemove { .. } => EFFECT_OP_STORAGE_REMOVE,
            Self::CancelTask { .. } => EFFECT_OP_CANCEL_TASK,
            Self::OpenWindow { .. } => EFFECT_OP_OPEN_WINDOW,
            Self::CloseWindow { .. } => EFFECT_OP_CLOSE_WINDOW,
            Self::Notification { .. } => EFFECT_OP_NOTIFICATION,
        }
    }
}

/// Encodes `commands` into a binary `CJEF` command batch.
pub fn encode_effect_batch(commands: &[EffectCmd]) -> Vec<u8> {
    let mut output = Vec::new();
    encode_effect_batch_into(commands, &mut output);
    output
}

/// Encodes `commands` into `output`, clearing existing bytes while reusing capacity.
pub fn encode_effect_batch_into(commands: &[EffectCmd], output: &mut Vec<u8>) {
    output.clear();
    let count = u32::try_from(commands.len()).expect("effect batch count exceeds u32::MAX");
    push_u32(output, EFFECT_WIRE_MAGIC);
    push_u32(output, EFFECT_WIRE_VERSION);
    push_u32(output, EFFECT_BATCH_CMD);
    push_u32(output, count);

    for command in commands {
        encode_effect_cmd(command, output);
    }
}

fn encode_effect_cmd(command: &EffectCmd, output: &mut Vec<u8>) {
    match command {
        EffectCmd::Delay { .. } | EffectCmd::HttpRequest { .. } | EffectCmd::CancelTask { .. } => {
            encode_task_cmd(command, output)
        }
        EffectCmd::ReadFile { .. } | EffectCmd::WriteFile { .. } | EffectCmd::OpenUrl { .. } => {
            encode_file_cmd(command, output)
        }
        EffectCmd::StorageGet { .. }
        | EffectCmd::StorageSet { .. }
        | EffectCmd::StorageRemove { .. } => encode_storage_cmd(command, output),
        EffectCmd::OpenWindow { .. } | EffectCmd::CloseWindow { .. } => {
            encode_window_cmd(command, output)
        }
        EffectCmd::Notification {
            task_id,
            command: notification_command,
        } => {
            write_record(output, EFFECT_OP_NOTIFICATION, 0, |payload| {
                push_u64(payload, *task_id);
                push_bytes(payload, &encode_notification_cmd(notification_command));
            });
        }
    }
}

/// Encodes timer, HTTP, and cancellation commands.
fn encode_task_cmd(command: &EffectCmd, output: &mut Vec<u8>) {
    match command {
        EffectCmd::Delay {
            task_id,
            delay_milliseconds,
        } => {
            write_record(output, EFFECT_OP_DELAY, 0, |payload| {
                push_u64(payload, *task_id);
                push_u64(payload, *delay_milliseconds);
            });
        }
        EffectCmd::HttpRequest {
            task_id,
            method,
            url,
            headers,
            body,
        } => {
            write_record(output, EFFECT_OP_HTTP_REQUEST, 0, |payload| {
                push_u64(payload, *task_id);
                push_str(payload, method);
                push_str(payload, url);
                push_str(payload, headers);
                push_bytes(payload, body);
            });
        }
        EffectCmd::CancelTask {
            task_id,
            target_task_id,
        } => {
            write_record(output, EFFECT_OP_CANCEL_TASK, 0, |payload| {
                push_u64(payload, *task_id);
                push_u64(payload, *target_task_id);
            });
        }
        _ => unreachable!("`encode_effect_cmd` dispatches other variants elsewhere"),
    }
}

/// Encodes file and URL commands.
fn encode_file_cmd(command: &EffectCmd, output: &mut Vec<u8>) {
    match command {
        EffectCmd::ReadFile { task_id, path } => {
            write_record(output, EFFECT_OP_READ_FILE, 0, |payload| {
                push_u64(payload, *task_id);
                push_str(payload, path);
            });
        }
        EffectCmd::WriteFile {
            task_id,
            path,
            data,
        } => {
            write_record(output, EFFECT_OP_WRITE_FILE, 0, |payload| {
                push_u64(payload, *task_id);
                push_str(payload, path);
                push_bytes(payload, data);
            });
        }
        EffectCmd::OpenUrl { task_id, url } => {
            write_record(output, EFFECT_OP_OPEN_URL, 0, |payload| {
                push_u64(payload, *task_id);
                push_str(payload, url);
            });
        }
        _ => unreachable!("`encode_effect_cmd` dispatches other variants elsewhere"),
    }
}

/// Encodes key-value storage commands.
fn encode_storage_cmd(command: &EffectCmd, output: &mut Vec<u8>) {
    match command {
        EffectCmd::StorageGet { task_id, key } => {
            write_record(output, EFFECT_OP_STORAGE_GET, 0, |payload| {
                push_u64(payload, *task_id);
                push_str(payload, key);
            });
        }
        EffectCmd::StorageSet {
            task_id,
            key,
            value,
        } => {
            write_record(output, EFFECT_OP_STORAGE_SET, 0, |payload| {
                push_u64(payload, *task_id);
                push_str(payload, key);
                push_bytes(payload, value);
            });
        }
        EffectCmd::StorageRemove { task_id, key } => {
            write_record(output, EFFECT_OP_STORAGE_REMOVE, 0, |payload| {
                push_u64(payload, *task_id);
                push_str(payload, key);
            });
        }
        _ => unreachable!("`encode_effect_cmd` dispatches other variants elsewhere"),
    }
}

/// Encodes child window commands.
fn encode_window_cmd(command: &EffectCmd, output: &mut Vec<u8>) {
    match command {
        EffectCmd::OpenWindow {
            task_id,
            window_id,
            parent_window_id,
            width_pixels,
            height_pixels,
            modal,
            title,
        } => {
            let flags = u8::from(*modal);
            write_record(output, EFFECT_OP_OPEN_WINDOW, flags, |payload| {
                push_u64(payload, *task_id);
                push_u64(payload, *window_id);
                push_u64(payload, *parent_window_id);
                push_u32(payload, *width_pixels);
                push_u32(payload, *height_pixels);
                push_str(payload, title);
            });
        }
        EffectCmd::CloseWindow { task_id, window_id } => {
            write_record(output, EFFECT_OP_CLOSE_WINDOW, 0, |payload| {
                push_u64(payload, *task_id);
                push_u64(payload, *window_id);
            });
        }
        _ => unreachable!("`encode_effect_cmd` dispatches other variants elsewhere"),
    }
}

/// Decodes a binary `CJEF` command batch with OOM guards, UTF-8 checks, and strict bounds checking.
pub fn decode_effect_batch(bytes: &[u8]) -> Result<Vec<EffectCmd>, CodecError> {
    let (count, mut cursor) = read_batch_header(bytes, EFFECT_BATCH_CMD, STREAM)?;

    let mut output = Vec::with_capacity(count);
    for _ in 0..count {
        let (opcode, flags, mut payload) = cursor.next_record()?;
        let command = decode_effect_cmd(opcode, flags, &mut payload)?;
        payload.expect_empty(STREAM, opcode)?;
        output.push(command);
    }

    if cursor.remaining() != 0 {
        return Err(CodecError::TrailingBytes {
            count: cursor.remaining(),
        });
    }
    Ok(output)
}

/// Dispatches on `opcode` first, so an unknown opcode is reported before any payload byte is read.
fn decode_effect_cmd(
    opcode: u8,
    flags: u8,
    payload: &mut EffectPayloadReader<'_>,
) -> Result<EffectCmd, CodecError> {
    match opcode {
        EFFECT_OP_DELAY | EFFECT_OP_HTTP_REQUEST | EFFECT_OP_CANCEL_TASK => {
            decode_task_cmd(opcode, payload)
        }
        EFFECT_OP_READ_FILE | EFFECT_OP_WRITE_FILE | EFFECT_OP_OPEN_URL => {
            decode_file_cmd(opcode, payload)
        }
        EFFECT_OP_STORAGE_GET | EFFECT_OP_STORAGE_SET | EFFECT_OP_STORAGE_REMOVE => {
            decode_storage_cmd(opcode, payload)
        }
        EFFECT_OP_OPEN_WINDOW | EFFECT_OP_CLOSE_WINDOW => decode_window_cmd(opcode, flags, payload),
        EFFECT_OP_NOTIFICATION => Ok(EffectCmd::Notification {
            task_id: payload.read_u64()?,
            command: decode_notification_cmd(&payload.read_bytes()?)?,
        }),
        _ => Err(CodecError::UnknownOpcode {
            stream: STREAM,
            opcode,
        }),
    }
}

/// Decodes timer, HTTP, and cancellation commands.
fn decode_task_cmd(
    opcode: u8,
    payload: &mut EffectPayloadReader<'_>,
) -> Result<EffectCmd, CodecError> {
    let task_id = payload.read_u64()?;
    let command = match opcode {
        EFFECT_OP_DELAY => {
            let delay_milliseconds = payload.read_u64()?;
            EffectCmd::Delay {
                task_id,
                delay_milliseconds,
            }
        }
        EFFECT_OP_HTTP_REQUEST => {
            let method = payload.read_str(STREAM, opcode)?;
            let url = payload.read_str(STREAM, opcode)?;
            let headers = payload.read_str(STREAM, opcode)?;
            let body = payload.read_bytes()?;
            EffectCmd::HttpRequest {
                task_id,
                method,
                url,
                headers,
                body,
            }
        }
        EFFECT_OP_CANCEL_TASK => {
            let target_task_id = payload.read_u64()?;
            EffectCmd::CancelTask {
                task_id,
                target_task_id,
            }
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(command)
}

/// Decodes file and URL commands.
fn decode_file_cmd(
    opcode: u8,
    payload: &mut EffectPayloadReader<'_>,
) -> Result<EffectCmd, CodecError> {
    let task_id = payload.read_u64()?;
    let command = match opcode {
        EFFECT_OP_READ_FILE => {
            let path = payload.read_str(STREAM, opcode)?;
            EffectCmd::ReadFile { task_id, path }
        }
        EFFECT_OP_WRITE_FILE => {
            let path = payload.read_str(STREAM, opcode)?;
            let data = payload.read_bytes()?;
            EffectCmd::WriteFile {
                task_id,
                path,
                data,
            }
        }
        EFFECT_OP_OPEN_URL => {
            let url = payload.read_str(STREAM, opcode)?;
            EffectCmd::OpenUrl { task_id, url }
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(command)
}

/// Decodes key-value storage commands.
fn decode_storage_cmd(
    opcode: u8,
    payload: &mut EffectPayloadReader<'_>,
) -> Result<EffectCmd, CodecError> {
    let task_id = payload.read_u64()?;
    let command = match opcode {
        EFFECT_OP_STORAGE_GET => {
            let key = payload.read_str(STREAM, opcode)?;
            EffectCmd::StorageGet { task_id, key }
        }
        EFFECT_OP_STORAGE_SET => {
            let key = payload.read_str(STREAM, opcode)?;
            let value = payload.read_bytes()?;
            EffectCmd::StorageSet {
                task_id,
                key,
                value,
            }
        }
        EFFECT_OP_STORAGE_REMOVE => {
            let key = payload.read_str(STREAM, opcode)?;
            EffectCmd::StorageRemove { task_id, key }
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(command)
}

/// Decodes child window commands.
fn decode_window_cmd(
    opcode: u8,
    flags: u8,
    payload: &mut EffectPayloadReader<'_>,
) -> Result<EffectCmd, CodecError> {
    let task_id = payload.read_u64()?;
    let command = match opcode {
        EFFECT_OP_OPEN_WINDOW => {
            let window_id = payload.read_u64()?;
            let parent_window_id = payload.read_u64()?;
            let width_pixels = payload.read_u32()?;
            let height_pixels = payload.read_u32()?;
            let title = payload.read_str(STREAM, opcode)?;
            EffectCmd::OpenWindow {
                task_id,
                window_id,
                parent_window_id,
                width_pixels,
                height_pixels,
                modal: (flags & 1) != 0,
                title,
            }
        }
        EFFECT_OP_CLOSE_WINDOW => {
            let window_id = payload.read_u64()?;
            EffectCmd::CloseWindow { task_id, window_id }
        }
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    Ok(command)
}

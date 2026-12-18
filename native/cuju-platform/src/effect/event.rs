//! `EffectEvent`: core-bound completion events, opcodes, and batch codec.

use super::notification::NotificationChange;
use super::wire::{
    EFFECT_BATCH_EVENT, EFFECT_WIRE_MAGIC, EFFECT_WIRE_VERSION, push_bytes, push_str, push_u32,
    push_u64, read_batch_header, write_record,
};
use crate::protocol::CodecError;

// Effect event opcodes (matching `src/app/effect/types.clvr`)
pub const EFFECT_EVT_OP_TIMER_FIRED: u8 = 1;
pub const EFFECT_EVT_OP_HTTP_RESPONSE: u8 = 2;
pub const EFFECT_EVT_OP_FILE_DATA: u8 = 3;
pub const EFFECT_EVT_OP_STORAGE_VALUE: u8 = 4;
pub const EFFECT_EVT_OP_TASK_OK: u8 = 5;
pub const EFFECT_EVT_OP_TASK_ERROR: u8 = 6;
pub const EFFECT_EVT_OP_FILES_DROPPED: u8 = 7;
pub const EFFECT_EVT_OP_URL_NAVIGATED: u8 = 8;
pub const EFFECT_EVT_OP_NOTIFICATION: u8 = 9;

/// Host-to-core asynchronous completion or external notification event (`op` 1..=9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EffectEvent {
    TimerFired {
        task_id: u64,
    },
    HttpResponse {
        task_id: u64,
        status_code: u32,
        body: Vec<u8>,
    },
    FileData {
        task_id: u64,
        data: Vec<u8>,
    },
    StorageValue {
        task_id: u64,
        found: bool,
        key: String,
        value: Vec<u8>,
    },
    TaskOk {
        task_id: u64,
    },
    TaskError {
        task_id: u64,
        error_code: u32,
        message: String,
    },
    FilesDropped {
        task_id: u64,
        /// Newline-separated UTF-8 file paths (matching `src/app/effect/codec.clvr`).
        paths: String,
    },
    UrlNavigated {
        task_id: u64,
        url_path: String,
    },
    /// `task_id` is the task that showed the notification.
    Notification {
        task_id: u64,
        change: NotificationChange,
    },
}

impl EffectEvent {
    /// Returns the associated `task_id` (`0` for unsolicited host events like `FilesDropped`).
    pub const fn task_id(&self) -> u64 {
        match self {
            Self::TimerFired { task_id }
            | Self::HttpResponse { task_id, .. }
            | Self::FileData { task_id, .. }
            | Self::StorageValue { task_id, .. }
            | Self::TaskOk { task_id }
            | Self::TaskError { task_id, .. }
            | Self::FilesDropped { task_id, .. }
            | Self::UrlNavigated { task_id, .. }
            | Self::Notification { task_id, .. } => *task_id,
        }
    }

    /// Returns the wire opcode (`1..=9`) for this event.
    pub const fn opcode(&self) -> u8 {
        match self {
            Self::TimerFired { .. } => EFFECT_EVT_OP_TIMER_FIRED,
            Self::HttpResponse { .. } => EFFECT_EVT_OP_HTTP_RESPONSE,
            Self::FileData { .. } => EFFECT_EVT_OP_FILE_DATA,
            Self::StorageValue { .. } => EFFECT_EVT_OP_STORAGE_VALUE,
            Self::TaskOk { .. } => EFFECT_EVT_OP_TASK_OK,
            Self::TaskError { .. } => EFFECT_EVT_OP_TASK_ERROR,
            Self::FilesDropped { .. } => EFFECT_EVT_OP_FILES_DROPPED,
            Self::UrlNavigated { .. } => EFFECT_EVT_OP_URL_NAVIGATED,
            Self::Notification { .. } => EFFECT_EVT_OP_NOTIFICATION,
        }
    }

    /// Constructs a [`EffectEvent::FilesDropped`] from a list of paths joined with `\n`.
    pub fn files_dropped_from_paths<S: AsRef<str>>(task_id: u64, paths: &[S]) -> Self {
        let mut joined = String::new();
        for path in paths {
            let trimmed = path.as_ref().trim_matches(['\r', '\n']);
            if trimmed.is_empty() {
                continue;
            }
            if !joined.is_empty() {
                joined.push('\n');
            }
            joined.push_str(trimmed);
        }
        Self::FilesDropped {
            task_id,
            paths: joined,
        }
    }
}

/// Splits newline-separated UTF-8 paths from an [`EffectEvent::FilesDropped`] payload,
/// matching `effectSplitDroppedPaths` in `src/app/effect/types.clvr`.
pub fn split_dropped_paths(newline_separated: &str) -> Vec<String> {
    newline_separated
        .split('\n')
        .map(|segment| segment.strip_suffix('\r').unwrap_or(segment))
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Encodes `events` into a binary `CJEF` event batch.
pub fn encode_effect_event_batch(events: &[EffectEvent]) -> Vec<u8> {
    let mut output = Vec::new();
    encode_effect_event_batch_into(events, &mut output);
    output
}

/// Encodes `events` into `output`, clearing existing bytes while reusing capacity.
pub fn encode_effect_event_batch_into(events: &[EffectEvent], output: &mut Vec<u8>) {
    output.clear();
    let count = u32::try_from(events.len()).expect("effect event batch count exceeds u32::MAX");
    push_u32(output, EFFECT_WIRE_MAGIC);
    push_u32(output, EFFECT_WIRE_VERSION);
    push_u32(output, EFFECT_BATCH_EVENT);
    push_u32(output, count);

    for event in events {
        match event {
            EffectEvent::TimerFired { task_id } => {
                write_record(output, EFFECT_EVT_OP_TIMER_FIRED, 0, |payload| {
                    push_u64(payload, *task_id);
                });
            }
            EffectEvent::HttpResponse {
                task_id,
                status_code,
                body,
            } => {
                write_record(output, EFFECT_EVT_OP_HTTP_RESPONSE, 0, |payload| {
                    push_u64(payload, *task_id);
                    push_u32(payload, *status_code);
                    push_bytes(payload, body);
                });
            }
            EffectEvent::FileData { task_id, data } => {
                write_record(output, EFFECT_EVT_OP_FILE_DATA, 0, |payload| {
                    push_u64(payload, *task_id);
                    push_bytes(payload, data);
                });
            }
            EffectEvent::StorageValue {
                task_id,
                found,
                key,
                value,
            } => {
                let flags = u8::from(*found);
                write_record(output, EFFECT_EVT_OP_STORAGE_VALUE, flags, |payload| {
                    push_u64(payload, *task_id);
                    push_str(payload, key);
                    push_bytes(payload, value);
                });
            }
            EffectEvent::TaskOk { task_id } => {
                write_record(output, EFFECT_EVT_OP_TASK_OK, 0, |payload| {
                    push_u64(payload, *task_id);
                });
            }
            EffectEvent::TaskError {
                task_id,
                error_code,
                message,
            } => {
                write_record(output, EFFECT_EVT_OP_TASK_ERROR, 0, |payload| {
                    push_u64(payload, *task_id);
                    push_u32(payload, *error_code);
                    push_str(payload, message);
                });
            }
            EffectEvent::FilesDropped { task_id, paths } => {
                write_record(output, EFFECT_EVT_OP_FILES_DROPPED, 0, |payload| {
                    push_u64(payload, *task_id);
                    push_str(payload, paths);
                });
            }
            EffectEvent::UrlNavigated { task_id, url_path } => {
                write_record(output, EFFECT_EVT_OP_URL_NAVIGATED, 0, |payload| {
                    push_u64(payload, *task_id);
                    push_str(payload, url_path);
                });
            }
            EffectEvent::Notification { task_id, change } => {
                let interactive = matches!(change, NotificationChange::Shown { interactive: true });
                write_record(
                    output,
                    EFFECT_EVT_OP_NOTIFICATION,
                    u8::from(interactive),
                    |payload| {
                        push_u64(payload, *task_id);
                        push_u32(payload, change.code());
                        push_str(payload, change.action_id());
                    },
                );
            }
        }
    }
}

/// Decodes a binary `CJEF` event batch with OOM guards, UTF-8 checks, and strict bounds checking.
pub fn decode_effect_event_batch(bytes: &[u8]) -> Result<Vec<EffectEvent>, CodecError> {
    const STREAM: &str = "EffectEvent";
    let (count, mut cursor) = read_batch_header(bytes, EFFECT_BATCH_EVENT, STREAM)?;

    let mut output = Vec::with_capacity(count);
    for _ in 0..count {
        let (opcode, flags, mut payload) = cursor.next_record()?;
        if !matches!(
            opcode,
            EFFECT_EVT_OP_TIMER_FIRED
                | EFFECT_EVT_OP_HTTP_RESPONSE
                | EFFECT_EVT_OP_FILE_DATA
                | EFFECT_EVT_OP_STORAGE_VALUE
                | EFFECT_EVT_OP_TASK_OK
                | EFFECT_EVT_OP_TASK_ERROR
                | EFFECT_EVT_OP_FILES_DROPPED
                | EFFECT_EVT_OP_URL_NAVIGATED
                | EFFECT_EVT_OP_NOTIFICATION
        ) {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
        let task_id = payload.read_u64()?;
        let event = match opcode {
            EFFECT_EVT_OP_TIMER_FIRED => EffectEvent::TimerFired { task_id },
            EFFECT_EVT_OP_HTTP_RESPONSE => {
                let status_code = payload.read_u32()?;
                let body = payload.read_bytes()?;
                EffectEvent::HttpResponse {
                    task_id,
                    status_code,
                    body,
                }
            }
            EFFECT_EVT_OP_FILE_DATA => {
                let data = payload.read_bytes()?;
                EffectEvent::FileData { task_id, data }
            }
            EFFECT_EVT_OP_STORAGE_VALUE => {
                let key = payload.read_str(STREAM, opcode)?;
                let value = payload.read_bytes()?;
                EffectEvent::StorageValue {
                    task_id,
                    found: (flags & 1) != 0,
                    key,
                    value,
                }
            }
            EFFECT_EVT_OP_TASK_OK => EffectEvent::TaskOk { task_id },
            EFFECT_EVT_OP_TASK_ERROR => {
                let error_code = payload.read_u32()?;
                let message = payload.read_str(STREAM, opcode)?;
                EffectEvent::TaskError {
                    task_id,
                    error_code,
                    message,
                }
            }
            EFFECT_EVT_OP_FILES_DROPPED => {
                let paths = payload.read_str(STREAM, opcode)?;
                EffectEvent::FilesDropped { task_id, paths }
            }
            EFFECT_EVT_OP_URL_NAVIGATED => {
                let url_path = payload.read_str(STREAM, opcode)?;
                EffectEvent::UrlNavigated { task_id, url_path }
            }
            EFFECT_EVT_OP_NOTIFICATION => {
                let code = payload.read_u32()?;
                let action_id = payload.read_str(STREAM, opcode)?;
                let change = NotificationChange::from_wire(code, (flags & 1) != 0, action_id)
                    .ok_or(CodecError::UnknownOpcode {
                        stream: STREAM,
                        opcode,
                    })?;
                EffectEvent::Notification { task_id, change }
            }
            _ => {
                return Err(CodecError::UnknownOpcode {
                    stream: STREAM,
                    opcode,
                });
            }
        };
        payload.expect_empty(STREAM, opcode)?;
        output.push(event);
    }

    if cursor.remaining() != 0 {
        return Err(CodecError::TrailingBytes {
            count: cursor.remaining(),
        });
    }
    Ok(output)
}

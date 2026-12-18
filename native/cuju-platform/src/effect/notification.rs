//! System notification commands and changes, with the `CJNT` payload codec of
//! `src/app/desktop/notification.clvr`.

use super::wire::{EffectPayloadReader, push_str, push_u32, push_u64};
use crate::protocol::CodecError;

const STREAM: &str = "SystemNotificationCmd";

/// Canonical `CJNT` system notification wire header magic (`[notification_wire]`).
pub const NOTIFICATION_WIRE_MAGIC: u32 = 0x434A_4E54;

/// Canonical `CJNT` system notification wire version (`[notification_wire]`).
pub const NOTIFICATION_WIRE_VERSION: u32 = 1;

/// Maximum actions allowed per notification payload (`[notification_wire]`).
pub const NOTIFICATION_MAX_ACTIONS: u32 = 4096;

// ---- System notification command kinds (`[enums.notification_cmd_kind]`) ----

pub const NOTIFICATION_CMD_POST: u8 = 1;
pub const NOTIFICATION_CMD_WITHDRAW: u8 = 2;

// ---- System notification event kinds (`[enums.notification_event_kind]`) ----

pub const NOTIFICATION_EVENT_SHOWN: u32 = 0;
pub const NOTIFICATION_EVENT_ACTIVATED: u32 = 1;
pub const NOTIFICATION_EVENT_ACTION_CLICKED: u32 = 2;
pub const NOTIFICATION_EVENT_DISMISSED: u32 = 3;
pub const NOTIFICATION_EVENT_WITHDRAWN: u32 = 4;
pub const NOTIFICATION_EVENT_EXPIRED: u32 = 5;
pub const NOTIFICATION_EVENT_LOST: u32 = 6;

/// How much a notification may interrupt the user.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NotificationUrgency {
    Low = 0,
    #[default]
    Normal = 1,
    Critical = 2,
}

impl NotificationUrgency {
    /// Converts a wire `u8` urgency code into [`NotificationUrgency`].
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Low),
            1 => Some(Self::Normal),
            2 => Some(Self::Critical),
            _ => None,
        }
    }

    /// Returns the wire `u8` discriminant.
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// A button of a notification.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotificationAction {
    pub action_id: String,
    pub label: String,
}

/// What a notification shows. One with a non-empty `tag` replaces the one shown with that tag.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotificationSpec {
    pub title: String,
    pub body: String,
    pub subtitle: String,
    pub tag: String,
    pub urgency: NotificationUrgency,
    pub actions: Vec<NotificationAction>,
}

/// A notification is known by the id of the task that shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationCmd {
    Show {
        notification_id: u64,
        specification: NotificationSpec,
    },
    Withdraw {
        notification_id: u64,
    },
}

/// What happened to a notification; the first change, `Shown`, is the result of its task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationChange {
    /// `interactive`: whether the system reports clicks and shows buttons.
    Shown {
        interactive: bool,
    },
    Activated,
    ActionClicked {
        action_id: String,
    },
    Dismissed,
    Withdrawn,
    Expired,
    /// The system stopped reporting on it, whether it still shows or not.
    Lost,
}

impl NotificationChange {
    /// Returns the wire event discriminant (`[enums.notification_event_kind]`).
    pub const fn wire_code(&self) -> u32 {
        match self {
            Self::Shown { .. } => NOTIFICATION_EVENT_SHOWN,
            Self::Activated => NOTIFICATION_EVENT_ACTIVATED,
            Self::ActionClicked { .. } => NOTIFICATION_EVENT_ACTION_CLICKED,
            Self::Dismissed => NOTIFICATION_EVENT_DISMISSED,
            Self::Withdrawn => NOTIFICATION_EVENT_WITHDRAWN,
            Self::Expired => NOTIFICATION_EVENT_EXPIRED,
            Self::Lost => NOTIFICATION_EVENT_LOST,
        }
    }

    pub(super) const fn code(&self) -> u32 {
        self.wire_code()
    }

    pub(super) fn action_id(&self) -> &str {
        match self {
            Self::ActionClicked { action_id } => action_id,
            _ => "",
        }
    }

    pub(super) fn from_wire(code: u32, interactive: bool, action_id: String) -> Option<Self> {
        Some(match code {
            NOTIFICATION_EVENT_SHOWN => Self::Shown { interactive },
            NOTIFICATION_EVENT_ACTIVATED => Self::Activated,
            NOTIFICATION_EVENT_ACTION_CLICKED => Self::ActionClicked { action_id },
            NOTIFICATION_EVENT_DISMISSED => Self::Dismissed,
            NOTIFICATION_EVENT_WITHDRAWN => Self::Withdrawn,
            NOTIFICATION_EVENT_EXPIRED => Self::Expired,
            NOTIFICATION_EVENT_LOST => Self::Lost,
            _ => return None,
        })
    }
}

pub(super) fn encode_notification_cmd(command: &NotificationCmd) -> Vec<u8> {
    let mut output = Vec::new();
    push_u32(&mut output, NOTIFICATION_WIRE_MAGIC);
    push_u32(&mut output, NOTIFICATION_WIRE_VERSION);
    match command {
        NotificationCmd::Show {
            notification_id,
            specification,
        } => {
            output.push(NOTIFICATION_CMD_POST);
            push_u64(&mut output, *notification_id);
            output.push(specification.urgency.as_u8());
            push_str(&mut output, &specification.title);
            push_str(&mut output, &specification.body);
            push_str(&mut output, &specification.subtitle);
            push_str(&mut output, &specification.tag);
            let count =
                u32::try_from(specification.actions.len()).expect("too many notification actions");
            push_u32(&mut output, count);
            for action in &specification.actions {
                push_str(&mut output, &action.action_id);
                push_str(&mut output, &action.label);
            }
        }
        NotificationCmd::Withdraw { notification_id } => {
            output.push(NOTIFICATION_CMD_WITHDRAW);
            push_u64(&mut output, *notification_id);
        }
    }
    output
}

pub(super) fn decode_notification_cmd(bytes: &[u8]) -> Result<NotificationCmd, CodecError> {
    let mut reader = EffectPayloadReader::new(bytes);
    let magic = reader.read_u32()?;
    if magic != NOTIFICATION_WIRE_MAGIC {
        return Err(CodecError::InvalidMagic {
            expected: NOTIFICATION_WIRE_MAGIC,
            actual: magic,
        });
    }
    let version = reader.read_u32()?;
    if version != NOTIFICATION_WIRE_VERSION {
        return Err(CodecError::UnsupportedVersion {
            expected: NOTIFICATION_WIRE_VERSION,
            actual: version,
        });
    }
    let opcode = reader.read_u8()?;
    let notification_id = reader.read_u64()?;
    let command = match opcode {
        NOTIFICATION_CMD_POST => NotificationCmd::Show {
            notification_id,
            specification: read_spec(&mut reader, opcode)?,
        },
        NOTIFICATION_CMD_WITHDRAW => NotificationCmd::Withdraw { notification_id },
        _ => {
            return Err(CodecError::UnknownOpcode {
                stream: STREAM,
                opcode,
            });
        }
    };
    reader.expect_empty(STREAM, opcode)?;
    Ok(command)
}

fn read_spec(
    reader: &mut EffectPayloadReader<'_>,
    opcode: u8,
) -> Result<NotificationSpec, CodecError> {
    let urgency =
        NotificationUrgency::from_u8(reader.read_u8()?).ok_or(CodecError::UnknownOpcode {
            stream: STREAM,
            opcode,
        })?;
    let title = reader.read_str(STREAM, opcode)?;
    let body = reader.read_str(STREAM, opcode)?;
    let subtitle = reader.read_str(STREAM, opcode)?;
    let tag = reader.read_str(STREAM, opcode)?;
    let count = reader.read_u32()?;
    if count > NOTIFICATION_MAX_ACTIONS {
        return Err(CodecError::LengthOverflow { stream: STREAM });
    }
    let mut actions = Vec::new();
    for _ in 0..count {
        actions.push(NotificationAction {
            action_id: reader.read_str(STREAM, opcode)?,
            label: reader.read_str(STREAM, opcode)?,
        });
    }
    Ok(NotificationSpec {
        title,
        body,
        subtitle,
        tag,
        urgency,
        actions,
    })
}

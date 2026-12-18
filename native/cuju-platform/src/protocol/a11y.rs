//! `A11yDiffOp` stream: accessibility tree diffs and their codec.

use super::error::CodecError;
use super::wire::{StreamReader, push_f32_arr, push_str, push_u32, push_u64, write_record};

// ---- Wire role constants (`A11yDiffOp::UpsertNode.role`, `protocol/schema.toml` `[enums.a11y_role]`) ----

pub const A11Y_ROLE_GENERIC: u32 = 0;
pub const A11Y_ROLE_WINDOW: u32 = 1;
pub const A11Y_ROLE_GROUP: u32 = 2;
pub const A11Y_ROLE_LABEL: u32 = 3;
pub const A11Y_ROLE_BUTTON: u32 = 4;
pub const A11Y_ROLE_TEXT_INPUT: u32 = 5;
pub const A11Y_ROLE_MULTILINE_TEXT_INPUT: u32 = 6;
pub const A11Y_ROLE_PASSWORD_INPUT: u32 = 7;
pub const A11Y_ROLE_CHECK_BOX: u32 = 8;
pub const A11Y_ROLE_SWITCH: u32 = 9;
pub const A11Y_ROLE_RADIO_BUTTON: u32 = 10;
pub const A11Y_ROLE_SLIDER: u32 = 11;
pub const A11Y_ROLE_PROGRESS_INDICATOR: u32 = 12;
pub const A11Y_ROLE_HEADING: u32 = 13;
pub const A11Y_ROLE_IMAGE: u32 = 14;
pub const A11Y_ROLE_LINK: u32 = 15;
pub const A11Y_ROLE_LIST: u32 = 16;
pub const A11Y_ROLE_LIST_ITEM: u32 = 17;
pub const A11Y_ROLE_MENU: u32 = 18;
pub const A11Y_ROLE_MENU_ITEM: u32 = 19;
pub const A11Y_ROLE_TAB_LIST: u32 = 20;
pub const A11Y_ROLE_TAB: u32 = 21;
pub const A11Y_ROLE_TAB_PANEL: u32 = 22;
pub const A11Y_ROLE_SCROLL_VIEW: u32 = 23;
pub const A11Y_ROLE_DIALOG: u32 = 24;
pub const A11Y_ROLE_TOOLTIP: u32 = 25;
pub const A11Y_ROLE_STATUS: u32 = 26;
pub const A11Y_ROLE_ALERT: u32 = 27;

// ---- Wire flag bits (`A11yDiffOp::UpsertNode.flags`, `protocol/schema.toml` `[enums.a11y_flag]`) ----

pub const A11Y_FLAG_FOCUSABLE: u32 = 1 << 0;
pub const A11Y_FLAG_CLICKABLE: u32 = 1 << 1;
pub const A11Y_FLAG_DISABLED: u32 = 1 << 2;
pub const A11Y_FLAG_READ_ONLY: u32 = 1 << 3;
pub const A11Y_FLAG_HIDDEN: u32 = 1 << 4;
pub const A11Y_FLAG_CHECKED: u32 = 1 << 5;
pub const A11Y_FLAG_MIXED: u32 = 1 << 6;
pub const A11Y_FLAG_SELECTED: u32 = 1 << 7;
pub const A11Y_FLAG_EXPANDED: u32 = 1 << 8;
pub const A11Y_FLAG_MODAL: u32 = 1 << 9;
pub const A11Y_FLAG_REQUIRED: u32 = 1 << 10;
pub const A11Y_FLAG_CONTEXT_MENU: u32 = 1 << 11;

// ---- Wire action codes (`InputEvent::A11yAction.action`, `protocol/schema.toml` `[enums.a11y_action]`) ----

pub const A11Y_ACTION_CLICK: u32 = 1;
pub const A11Y_ACTION_FOCUS: u32 = 2;
pub const A11Y_ACTION_BLUR: u32 = 3;
pub const A11Y_ACTION_SET_VALUE: u32 = 4;
pub const A11Y_ACTION_INCREMENT: u32 = 5;
pub const A11Y_ACTION_DECREMENT: u32 = 6;
pub const A11Y_ACTION_EXPAND: u32 = 7;
pub const A11Y_ACTION_COLLAPSE: u32 = 8;
pub const A11Y_ACTION_SCROLL_INTO_VIEW: u32 = 9;
pub const A11Y_ACTION_SHOW_CONTEXT_MENU: u32 = 10;

/// Converts a Cuju accessibility wire role integer into its canonical role name.
pub const fn a11y_role_name(role: u32) -> &'static str {
    match role {
        A11Y_ROLE_GENERIC => "Generic",
        A11Y_ROLE_WINDOW => "Window",
        A11Y_ROLE_GROUP => "Group",
        A11Y_ROLE_LABEL => "Label",
        A11Y_ROLE_BUTTON => "Button",
        A11Y_ROLE_TEXT_INPUT => "TextInput",
        A11Y_ROLE_MULTILINE_TEXT_INPUT => "MultilineTextInput",
        A11Y_ROLE_PASSWORD_INPUT => "PasswordInput",
        A11Y_ROLE_CHECK_BOX => "CheckBox",
        A11Y_ROLE_SWITCH => "Switch",
        A11Y_ROLE_RADIO_BUTTON => "RadioButton",
        A11Y_ROLE_SLIDER => "Slider",
        A11Y_ROLE_PROGRESS_INDICATOR => "ProgressIndicator",
        A11Y_ROLE_HEADING => "Heading",
        A11Y_ROLE_IMAGE => "Image",
        A11Y_ROLE_LINK => "Link",
        A11Y_ROLE_LIST => "List",
        A11Y_ROLE_LIST_ITEM => "ListItem",
        A11Y_ROLE_MENU => "Menu",
        A11Y_ROLE_MENU_ITEM => "MenuItem",
        A11Y_ROLE_TAB_LIST => "TabList",
        A11Y_ROLE_TAB => "Tab",
        A11Y_ROLE_TAB_PANEL => "TabPanel",
        A11Y_ROLE_SCROLL_VIEW => "ScrollView",
        A11Y_ROLE_DIALOG => "Dialog",
        A11Y_ROLE_TOOLTIP => "Tooltip",
        A11Y_ROLE_STATUS => "Status",
        A11Y_ROLE_ALERT => "Alert",
        _ => "Unknown",
    }
}

/// Incremental accessibility tree diff operation (`op` 1..=4).
#[derive(Clone, Debug, PartialEq)]
pub enum A11yDiffOp {
    SetRoot {
        root_id: u64,
        focus_id: u64,
    },
    UpsertNode {
        node_id: u64,
        parent_id: u64,
        role: u32,
        flags: u32,
        bounds: [f32; 4],
        children: Vec<u64>,
        label: String,
        value: String,
    },
    RemoveNode {
        node_id: u64,
    },
    SetFocus {
        node_id: u64,
    },
}

/// Encodes `operations` into a new framed `A11yDiffOp` byte buffer.
pub fn encode_a11y_diff(operations: &[A11yDiffOp]) -> Vec<u8> {
    let mut output = Vec::new();
    encode_a11y_diff_into(operations, &mut output);
    output
}

/// Encodes `operations` into `output`, clearing any existing bytes while reusing capacity.
pub fn encode_a11y_diff_into(operations: &[A11yDiffOp], output: &mut Vec<u8>) {
    output.clear();
    for operation in operations {
        match operation {
            A11yDiffOp::SetRoot { root_id, focus_id } => write_record(output, 1, 0, |payload| {
                push_u64(payload, *root_id);
                push_u64(payload, *focus_id);
            }),
            A11yDiffOp::UpsertNode {
                node_id,
                parent_id,
                role,
                flags,
                bounds,
                children,
                label,
                value,
            } => write_record(output, 2, 0, |payload| {
                push_u64(payload, *node_id);
                push_u64(payload, *parent_id);
                push_u32(payload, *role);
                push_u32(payload, *flags);
                push_f32_arr(payload, bounds);
                push_u32(
                    payload,
                    u32::try_from(children.len()).expect("a11y child count exceeds u32::MAX"),
                );
                for &child in children {
                    push_u64(payload, child);
                }
                push_str(payload, label);
                push_str(payload, value);
            }),
            A11yDiffOp::RemoveNode { node_id } => write_record(output, 3, 0, |payload| {
                push_u64(payload, *node_id);
            }),
            A11yDiffOp::SetFocus { node_id } => write_record(output, 4, 0, |payload| {
                push_u64(payload, *node_id);
            }),
        }
    }
}

/// Decodes a framed `A11yDiffOp` stream.
pub fn decode_a11y_diff(bytes: &[u8]) -> Result<Vec<A11yDiffOp>, CodecError> {
    const STREAM: &str = "A11yDiffOp";
    let mut reader = StreamReader::new(bytes);
    let mut output = Vec::new();
    while let Some((opcode, _flags, mut payload)) = reader.next_record()? {
        let item = match opcode {
            1 => {
                payload.expect_len(STREAM, opcode, 16)?;
                A11yDiffOp::SetRoot {
                    root_id: payload.read_u64()?,
                    focus_id: payload.read_u64()?,
                }
            }
            2 => {
                let node_id = payload.read_u64()?;
                let parent_id = payload.read_u64()?;
                let role = payload.read_u32()?;
                let flags = payload.read_u32()?;
                let bounds = payload.read_f32_arr()?;
                let child_count = payload.read_u32()? as usize;
                let needed_bytes = child_count
                    .checked_mul(8)
                    .ok_or(CodecError::LengthOverflow { stream: STREAM })?;
                if payload.remaining() < needed_bytes {
                    return Err(CodecError::UnexpectedEof {
                        needed: needed_bytes,
                        remaining: payload.remaining(),
                    });
                }
                let mut children = Vec::with_capacity(child_count);
                for _ in 0..child_count {
                    children.push(payload.read_u64()?);
                }
                let label = payload.read_str(STREAM, opcode)?;
                let value = payload.read_str(STREAM, opcode)?;
                payload.expect_empty(STREAM, opcode)?;
                A11yDiffOp::UpsertNode {
                    node_id,
                    parent_id,
                    role,
                    flags,
                    bounds,
                    children,
                    label,
                    value,
                }
            }
            3 => {
                payload.expect_len(STREAM, opcode, 8)?;
                A11yDiffOp::RemoveNode {
                    node_id: payload.read_u64()?,
                }
            }
            4 => {
                payload.expect_len(STREAM, opcode, 8)?;
                A11yDiffOp::SetFocus {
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
        output.push(item);
    }
    Ok(output)
}

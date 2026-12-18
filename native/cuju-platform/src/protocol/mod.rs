//! Binary codecs for framed Cuju cross-boundary streams (`InputEvent`, `PaintOp`, `PlatformCmd`, `A11yDiffOp`).
//!
//! Every record uses a uniform 6-byte little-endian header:
//! `[op: u8][flags: u8][payload_len: u32 LE][payload: payload_len bytes]`.

mod a11y;
mod error;
mod host;
mod input;
mod paint;
mod platform_cmd;
mod wire;

pub use a11y::{
    A11Y_ACTION_BLUR, A11Y_ACTION_CLICK, A11Y_ACTION_COLLAPSE, A11Y_ACTION_DECREMENT,
    A11Y_ACTION_EXPAND, A11Y_ACTION_FOCUS, A11Y_ACTION_INCREMENT, A11Y_ACTION_SCROLL_INTO_VIEW,
    A11Y_ACTION_SET_VALUE, A11Y_ACTION_SHOW_CONTEXT_MENU, A11Y_FLAG_CHECKED, A11Y_FLAG_CLICKABLE,
    A11Y_FLAG_CONTEXT_MENU, A11Y_FLAG_DISABLED, A11Y_FLAG_EXPANDED, A11Y_FLAG_FOCUSABLE,
    A11Y_FLAG_HIDDEN, A11Y_FLAG_MIXED, A11Y_FLAG_MODAL, A11Y_FLAG_READ_ONLY, A11Y_FLAG_REQUIRED,
    A11Y_FLAG_SELECTED, A11Y_ROLE_ALERT, A11Y_ROLE_BUTTON, A11Y_ROLE_CHECK_BOX, A11Y_ROLE_DIALOG,
    A11Y_ROLE_GENERIC, A11Y_ROLE_GROUP, A11Y_ROLE_HEADING, A11Y_ROLE_IMAGE, A11Y_ROLE_LABEL,
    A11Y_ROLE_LINK, A11Y_ROLE_LIST, A11Y_ROLE_LIST_ITEM, A11Y_ROLE_MENU, A11Y_ROLE_MENU_ITEM,
    A11Y_ROLE_MULTILINE_TEXT_INPUT, A11Y_ROLE_PASSWORD_INPUT, A11Y_ROLE_PROGRESS_INDICATOR,
    A11Y_ROLE_RADIO_BUTTON, A11Y_ROLE_SCROLL_VIEW, A11Y_ROLE_SLIDER, A11Y_ROLE_STATUS,
    A11Y_ROLE_SWITCH, A11Y_ROLE_TAB, A11Y_ROLE_TAB_LIST, A11Y_ROLE_TAB_PANEL, A11Y_ROLE_TEXT_INPUT,
    A11Y_ROLE_TOOLTIP, A11Y_ROLE_WINDOW, A11yDiffOp, a11y_role_name, decode_a11y_diff,
    encode_a11y_diff, encode_a11y_diff_into,
};
pub use error::CodecError;
pub use host::{
    CUJU_HOST_CONFIG_MAGIC, CUJU_HOST_CONFIG_VERSION, HostAppConfig, PollPayload, PresentPayload,
    decode_host_app_config, decode_poll_payload, decode_present_payload, encode_host_app_config,
    encode_host_app_config_into, encode_poll_payload_into, encode_present_payload_into,
    read_frame_header, write_frame_header,
};
pub use input::{
    InputEvent, NATIVE_TEXT_EVENT_BLUR, NATIVE_TEXT_EVENT_FOCUS, NATIVE_TEXT_EVENT_REPLACE,
    NATIVE_TEXT_EVENT_SELECTION, decode_input_events, encode_input_events,
    encode_input_events_into,
};
pub use paint::{
    GLYPH_FONT_ID_MONOSPACE, GLYPH_FONT_ID_PROPORTIONAL, GLYPH_SPAN_FLAG_BOLD,
    GLYPH_SPAN_FLAG_ITALIC, GLYPH_SPAN_FLAG_MONOSPACE, PaintOp, TEXT_FIELD_FLAG_DISABLED,
    TEXT_FIELD_FLAG_FOCUSED, TEXT_FIELD_FLAG_MULTILINE, TEXT_FIELD_FLAG_PASSWORD,
    TEXT_FIELD_FLAG_READ_ONLY, decode_paint_ops, encode_paint_ops, encode_paint_ops_into,
};
pub use platform_cmd::{
    IMAGE_DECODE_KIND_AUTO, IMAGE_DECODE_KIND_RASTER, IMAGE_DECODE_KIND_SVG, ImageDecodeKind,
    PlatformCmd, decode_platform_cmds, encode_platform_cmds, encode_platform_cmds_into,
};

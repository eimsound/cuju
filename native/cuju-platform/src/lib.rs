//! OS-independent platform contracts, binary codecs, and shared POD types for Cuju.

mod clever_ffi;
pub mod effect;
pub mod glyph_atlas;
pub mod protocol;
pub mod scene;
pub mod traits;
pub mod types;

use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};

pub use effect::{
    AssetCacheStats, AssetError, AssetKind, AssetMetadata, AssetSource, ChildWindowSpec,
    EFFECT_BATCH_CMD, EFFECT_BATCH_EVENT, EFFECT_EVT_OP_FILE_DATA, EFFECT_EVT_OP_FILES_DROPPED,
    EFFECT_EVT_OP_HTTP_RESPONSE, EFFECT_EVT_OP_NOTIFICATION, EFFECT_EVT_OP_STORAGE_VALUE,
    EFFECT_EVT_OP_TASK_ERROR, EFFECT_EVT_OP_TASK_OK, EFFECT_EVT_OP_TIMER_FIRED,
    EFFECT_EVT_OP_URL_NAVIGATED, EFFECT_MAX_BATCH_ITEMS, EFFECT_MIN_RECORD_BYTES,
    EFFECT_OP_CANCEL_TASK, EFFECT_OP_CLOSE_WINDOW, EFFECT_OP_DELAY, EFFECT_OP_HTTP_REQUEST,
    EFFECT_OP_NOTIFICATION, EFFECT_OP_OPEN_URL, EFFECT_OP_OPEN_WINDOW, EFFECT_OP_READ_FILE,
    EFFECT_OP_STORAGE_GET, EFFECT_OP_STORAGE_REMOVE, EFFECT_OP_STORAGE_SET, EFFECT_OP_WRITE_FILE,
    EFFECT_WIRE_HEADER_BYTES, EFFECT_WIRE_MAGIC, EFFECT_WIRE_VERSION, EffectCmd, EffectEvent,
    EffectExecutor, KvStorage, MAX_OPEN_URL_LENGTH, NOTIFICATION_CMD_POST,
    NOTIFICATION_CMD_WITHDRAW, NOTIFICATION_EVENT_ACTION_CLICKED, NOTIFICATION_EVENT_ACTIVATED,
    NOTIFICATION_EVENT_DISMISSED, NOTIFICATION_EVENT_EXPIRED, NOTIFICATION_EVENT_LOST,
    NOTIFICATION_EVENT_SHOWN, NOTIFICATION_EVENT_WITHDRAWN, NOTIFICATION_MAX_ACTIONS,
    NOTIFICATION_WIRE_MAGIC, NOTIFICATION_WIRE_VERSION, NotificationAction, NotificationChange,
    NotificationCmd, NotificationSpec, NotificationUrgency, SHORTCUT_ALT, SHORTCUT_CTRL,
    SHORTCUT_META, SHORTCUT_MOD_EVENT_MASK, SHORTCUT_PRIMARY, SHORTCUT_SHIFT, ShortcutPlatformKind,
    StorageError, TASK_ID_FIRST, TASK_ID_INVALID, asset_id_from_path, decode_effect_batch,
    decode_effect_event_batch, encode_effect_batch, encode_effect_batch_into,
    encode_effect_event_batch, encode_effect_event_batch_into, fnv1a64, normalize_primary_shortcut,
    shortcut_matches, split_dropped_paths, validate_logical_asset_path, validate_open_url,
};

pub use glyph_atlas::{DEFAULT_ATLAS_PAGE_SIZE, GlyphAtlas, is_virtual_font_texture};
pub use protocol::{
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
    A11Y_ROLE_TOOLTIP, A11Y_ROLE_WINDOW, A11yDiffOp, CUJU_HOST_CONFIG_MAGIC,
    CUJU_HOST_CONFIG_VERSION, CodecError, GLYPH_FONT_ID_MONOSPACE, GLYPH_FONT_ID_PROPORTIONAL,
    GLYPH_SPAN_FLAG_BOLD, GLYPH_SPAN_FLAG_ITALIC, GLYPH_SPAN_FLAG_MONOSPACE, HostAppConfig,
    IMAGE_DECODE_KIND_AUTO, IMAGE_DECODE_KIND_RASTER, IMAGE_DECODE_KIND_SVG, ImageDecodeKind,
    InputEvent, NATIVE_TEXT_EVENT_BLUR, NATIVE_TEXT_EVENT_FOCUS, NATIVE_TEXT_EVENT_REPLACE,
    NATIVE_TEXT_EVENT_SELECTION, PaintOp, PlatformCmd, PollPayload, PresentPayload,
    TEXT_FIELD_FLAG_DISABLED, TEXT_FIELD_FLAG_FOCUSED, TEXT_FIELD_FLAG_MULTILINE,
    TEXT_FIELD_FLAG_PASSWORD, TEXT_FIELD_FLAG_READ_ONLY, a11y_role_name, decode_a11y_diff,
    decode_host_app_config, decode_input_events, decode_paint_ops, decode_platform_cmds,
    decode_poll_payload, decode_present_payload, encode_a11y_diff, encode_a11y_diff_into,
    encode_host_app_config, encode_host_app_config_into, encode_input_events,
    encode_input_events_into, encode_paint_ops, encode_paint_ops_into, encode_platform_cmds,
    encode_platform_cmds_into, encode_poll_payload_into, encode_present_payload_into,
    read_frame_header, write_frame_header,
};
pub use scene::{
    ClipRect, DamageRect, FRAME_DELAY_NONE, FrameFlags, FrameHeader, GpuPathFill, LayerComposite,
    MonoSprite, PATH_FILL_RULE_EVEN_ODD, PATH_FILL_RULE_NONZERO, PROTOCOL_VERSION, PathFill,
    PathVertex, PolySprite, Quad, RENDER_FLAG_DISABLE_MEMO, RENDER_FLAG_DISABLE_PATCH,
    RENDER_FLAG_FORCE_FULL_REBUILD, RENDER_MODE_MASK, RenderMode, SCENE_MAGIC, SCENE_VERSION,
    SceneData, SceneHeader, Shadow, Underline, VIRTUAL_FONT_TEX_BOLD, VIRTUAL_FONT_TEX_MONO_BOLD,
    VIRTUAL_FONT_TEX_MONO_REGULAR, VIRTUAL_FONT_TEX_REGULAR, decode_scene, encode_scene,
    encode_scene_into,
};
pub use traits::{
    AccessibilityBridge, Clipboard, ImageDecoder, NativeTextField, PaintSink, Platform,
    PlatformPopup, PlatformWaker, PlatformWindow, Renderer, TextSystem, WindowEvents,
};
pub use types::{
    CursorShape, DecodedImage, FrameHit, GlyphBitmap, KeyModifiers, MaterialSupport, MonoAdvances,
    NativeTextFieldState, POPUP_FLAG_LIGHT_DISMISS, POPUP_FLAG_OPAQUE,
    POPUP_PLACEMENT_ADJUSTMENTS_MASK, POPUP_PLACEMENT_ADJUSTMENTS_SHIFT,
    POPUP_PLACEMENT_ALIGN_MASK, POPUP_PLACEMENT_ALIGN_SHIFT, POPUP_PLACEMENT_SIDE_MASK,
    PlatformError, PointerButton, PopupAdjustments, PopupAlignment, PopupPlacement, PopupRequest,
    PopupSide, ShapedGlyph, SurfaceHandle, SystemAppearance, TextInputRect, TextMetrics,
    TextureFormat, TextureId, TitleBarStyle, WindowActionKind, WindowConfig, WindowEvent,
    WindowMaterial, WindowState,
};

/// Platform ABI contract version exported by `cuju-platform`.
pub const PLATFORM_ABI_VERSION: u32 = 1;

/// Canonical Cuju wire protocol version alias (`protocol/schema.toml` `[wire].protocol_version`).
pub const CUJU_PROTOCOL_VERSION: u32 = PROTOCOL_VERSION;

/// Logical or physical surface dimensions in pixels.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct SurfaceSize {
    pub width: u32,
    pub height: u32,
}

bitflags! {
    /// Capabilities reported by a concrete platform backend.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PlatformCaps: u32 {
        const WAYLAND_SURFACE   = 1 << 0;
        const VULKAN_HEADLESS   = 1 << 1;
        const TEXT_INPUT_V3     = 1 << 2;
        const ACCESSIBILITY     = 1 << 3;
        const FRACTIONAL_SCALE  = 1 << 4;
        const SERVER_DECORATION = 1 << 5;
        const CLIPBOARD         = 1 << 6;
        const FILE_CHOOSER      = 1 << 7;
        const WINDOW_BLUR       = 1 << 8;
    }
}

#[cfg(test)]
mod tests;

//! Declarative async effect wire codec (`CJEF`), KV storage, asset source, and cross-platform
//! shortcut contracts mirroring `src/app/effect/` and `src/app/platform/`.

mod asset;
mod command;
mod event;
mod host;
mod notification;
mod shortcut;
mod url;
mod wire;

pub use asset::{
    AssetCacheStats, AssetError, AssetKind, AssetMetadata, AssetSource, asset_id_from_path,
    fnv1a64, validate_logical_asset_path,
};
pub use command::{
    EFFECT_OP_CANCEL_TASK, EFFECT_OP_CLOSE_WINDOW, EFFECT_OP_DELAY, EFFECT_OP_HTTP_REQUEST,
    EFFECT_OP_NOTIFICATION, EFFECT_OP_OPEN_URL, EFFECT_OP_OPEN_WINDOW, EFFECT_OP_READ_FILE,
    EFFECT_OP_STORAGE_GET, EFFECT_OP_STORAGE_REMOVE, EFFECT_OP_STORAGE_SET, EFFECT_OP_WRITE_FILE,
    EffectCmd, TASK_ID_FIRST, TASK_ID_INVALID, decode_effect_batch, encode_effect_batch,
    encode_effect_batch_into,
};
pub use event::{
    EFFECT_EVT_OP_FILE_DATA, EFFECT_EVT_OP_FILES_DROPPED, EFFECT_EVT_OP_HTTP_RESPONSE,
    EFFECT_EVT_OP_NOTIFICATION, EFFECT_EVT_OP_STORAGE_VALUE, EFFECT_EVT_OP_TASK_ERROR,
    EFFECT_EVT_OP_TASK_OK, EFFECT_EVT_OP_TIMER_FIRED, EFFECT_EVT_OP_URL_NAVIGATED, EffectEvent,
    decode_effect_event_batch, encode_effect_event_batch, encode_effect_event_batch_into,
    split_dropped_paths,
};
pub use host::{ChildWindowSpec, EffectExecutor, KvStorage, StorageError};
pub use notification::{
    NOTIFICATION_CMD_POST, NOTIFICATION_CMD_WITHDRAW, NOTIFICATION_EVENT_ACTION_CLICKED,
    NOTIFICATION_EVENT_ACTIVATED, NOTIFICATION_EVENT_DISMISSED, NOTIFICATION_EVENT_EXPIRED,
    NOTIFICATION_EVENT_LOST, NOTIFICATION_EVENT_SHOWN, NOTIFICATION_EVENT_WITHDRAWN,
    NOTIFICATION_MAX_ACTIONS, NOTIFICATION_WIRE_MAGIC, NOTIFICATION_WIRE_VERSION,
    NotificationAction, NotificationChange, NotificationCmd, NotificationSpec, NotificationUrgency,
};
pub use shortcut::{
    SHORTCUT_ALT, SHORTCUT_CTRL, SHORTCUT_META, SHORTCUT_MOD_EVENT_MASK, SHORTCUT_PRIMARY,
    SHORTCUT_SHIFT, ShortcutPlatformKind, normalize_primary_shortcut, shortcut_matches,
};
pub use url::{MAX_OPEN_URL_LENGTH, validate_open_url};
pub use wire::{
    EFFECT_BATCH_CMD, EFFECT_BATCH_EVENT, EFFECT_MAX_BATCH_ITEMS, EFFECT_MIN_RECORD_BYTES,
    EFFECT_WIRE_HEADER_BYTES, EFFECT_WIRE_MAGIC, EFFECT_WIRE_VERSION,
};

#[cfg(test)]
mod tests;

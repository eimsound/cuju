//! Cross-platform native system services: raster & SVG decoding (`resvg` + `tiny-skia` +
//! `png`/`zune-jpeg`/`image-webp`/`gif`), KV storage, sandboxed async effects, assets,
//! AccessKit bridge, and Linux-specific typography (`fontconfig` + `harfrust` + `skrifa`),
//! XDG Desktop Portal (`zbus`), and AT-SPI accessibility (`accesskit_unix`).

pub mod accessibility;
pub mod assets;
mod clever_ffi;
pub mod desktop_fonts;
pub mod effects;
#[cfg(target_os = "linux")]
pub mod fontconfig;
pub mod imaging;
pub mod kv_storage;
#[cfg(target_os = "linux")]
mod lru;
#[cfg(target_os = "linux")]
pub mod portal;
#[cfg(target_os = "linux")]
pub mod text;

#[cfg(test)]
mod tests;

#[cfg(target_os = "linux")]
use std::sync::Arc;

#[cfg(target_os = "linux")]
use cuju_platform::{PlatformError, PlatformWaker};

pub use accessibility::{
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
    A11Y_ROLE_TOOLTIP, A11Y_ROLE_WINDOW, LinuxAccessibilityBridge,
};
pub use assets::{
    AssetManager, DEFAULT_ASSET_CACHE_BUDGET_BYTES, DirAssetSource, EmbeddedAssetSource,
    validate_logical_asset_path,
};
pub use desktop_fonts::{DesktopFonts, FontFamilies};
#[cfg(target_os = "linux")]
pub use effects::XdgOpenUrlLauncher;
pub use effects::{
    DEFAULT_HTTP_MAX_BODY_BYTES, DEFAULT_HTTP_TIMEOUT, HttpTransport, MockEffectExecutor,
    NativeEffectExecutor, NativeEffectExecutorConfig, NotificationSender, PlatformUrlLauncher,
    StdHttpTransport, UrlLaunchStrategy, UrlLauncher, plan_url_launch, validate_open_url,
};
#[cfg(target_os = "linux")]
pub use fontconfig::{FallbackFontSet, FontMatch, FontconfigCatalog};
pub use imaging::{
    LinuxImageDecoder, MAX_IMAGE_DIMENSION, MAX_IMAGE_PIXELS, decode_svg_with_fontdb,
};
pub use kv_storage::{
    AppDataDirectoryEnvironment, FileKvStorage, KV_FILE_MAGIC, KV_FILE_VERSION, KV_MAX_ENTRIES,
    KV_MAX_KEY_BYTES, MemoryKvStorage, app_kv_storage_path, app_kv_storage_path_for_os,
    app_kv_storage_path_in_directory, resolve_app_data_dir_for_os, xdg_kv_storage_path,
};
#[cfg(target_os = "linux")]
pub use portal::{
    APPEARANCE_NAMESPACE, FileDialogMode, FileDialogRequest, GNOME_INTERFACE_NAMESPACE,
    KDE_GLOBALS_NAMESPACE, PortalAppearanceState, PortalChange, PortalFileChooser, PortalSettings,
    PortalSettingsWatcher, path_from_file_uri, rgb_f64_to_rgba8,
};
#[cfg(target_os = "linux")]
pub use text::LinuxTextSystem;

/// Services ABI marker confirming `cuju-platform` linkage.
pub const SERVICES_API_VERSION: u32 = cuju_platform::PLATFORM_ABI_VERSION;

/// Factory/namespace marker for Linux native system services.
#[cfg(target_os = "linux")]
#[derive(Debug, Default)]
pub struct LinuxServices;

#[cfg(target_os = "linux")]
impl LinuxServices {
    /// Creates a new [`LinuxTextSystem`] backed by `libfontconfig.so.1`, HarfRust, Skrifa, and Zeno.
    pub fn text_system() -> Result<LinuxTextSystem, PlatformError> {
        LinuxTextSystem::new()
    }

    /// Creates a new [`LinuxImageDecoder`] for PNG/JPEG/WebP/GIF and SVG/SVGZ.
    pub fn image_decoder() -> LinuxImageDecoder {
        LinuxImageDecoder::new()
    }

    /// Creates a live AT-SPI [`LinuxAccessibilityBridge`] backed by `accesskit_unix`.
    pub fn accessibility_bridge(waker: Option<Arc<dyn PlatformWaker>>) -> LinuxAccessibilityBridge {
        LinuxAccessibilityBridge::new_unix(waker)
    }
}

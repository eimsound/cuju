//! Starter templates written by `cuju new`: `src/main.clvr`, `cuju.toml`, and `clever.toml`
//! (delegated to CleverLang).

use std::path::Path;

/// Generates the `src/main.clvr` of a new app: `appInit`, `appView`, `appEncodeState`,
/// `appDecodeState`, and a native `fun main(io: Io, host: &mut CujuHost): U8`.
///
/// `dark_mode` forces dark or light; `None` follows the desktop.
pub fn render_starter_main_clvr(
    package_name: &str,
    app_title: &str,
    dark_mode: Option<bool>,
) -> String {
    crate::clever_ffi::render_starter_main_clvr(package_name, app_title, dark_mode)
}

/// Variant of [`render_starter_main_clvr`] accepting an explicit reverse-DNS `app_id`.
pub fn render_starter_main_clvr_with_app_id(
    package_name: &str,
    app_title: &str,
    app_id: &str,
    dark_mode: Option<bool>,
) -> String {
    crate::clever_ffi::render_starter_main_clvr_with_app_id(
        package_name,
        app_title,
        app_id,
        dark_mode,
    )
}

/// Generates a starter `cuju.toml` manifest for `cuju new`.
pub fn render_starter_cuju_toml(name: &str, app_id: &str) -> String {
    crate::clever_ffi::render_starter_cuju_toml(name, app_id)
}

/// Generates a starter `clever.toml` manifest for `cuju new`.
pub fn render_starter_clever_toml(package_name: &str, cuju_path: &Path) -> String {
    crate::clever_ffi::render_starter_clever_toml(package_name, &cuju_path.to_string_lossy())
}

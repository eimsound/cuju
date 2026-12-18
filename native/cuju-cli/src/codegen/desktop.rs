//! Desktop packaging metadata (`.desktop`, `Info.plist`, Windows `.manifest`) delegated to CleverLang.

use crate::manifest::CujuManifest;

/// Generates a Freedesktop `.desktop` file from `cuju.toml` with proper Desktop Entry escaping.
pub fn generate_desktop_entry(
    manifest: &CujuManifest,
    executable_path: &str,
    icon_value: Option<&str>,
) -> String {
    crate::clever_ffi::generate_desktop_entry(manifest, executable_path, icon_value)
}

/// Generates a macOS `Info.plist` template from `cuju.toml` with strict XML escaping.
pub fn generate_macos_info_plist(manifest: &CujuManifest, executable_name: &str) -> String {
    crate::clever_ffi::generate_macos_info_plist(manifest, executable_name)
}

/// Generates a Windows application `.manifest` XML template (PerMonitorV2 DPI + UTF-8 code page)
/// from `cuju.toml` with strict XML escaping.
pub fn generate_windows_manifest(manifest: &CujuManifest) -> String {
    crate::clever_ffi::generate_windows_manifest(manifest)
}

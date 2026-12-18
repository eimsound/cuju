//! Name, app id, path, and locale validation plus derivation of default ids from project names.
//!
//! Delegated to CleverLang (`native/cuju-cli/clever/src/validate.clvr`) via [`crate::clever_ffi`].

use crate::clever_ffi;

/// Derives a safe default reverse-DNS `app_id` from an application name (e.g. `"my-demo"` -> `"org.cuju.my_demo"`).
pub fn default_app_id_for_name(name: &str) -> String {
    clever_ffi::default_app_id_for_name(name)
}

/// Derives a valid CleverLang package identifier from an app name (e.g. `"hello-cuju"` -> `"hello_cuju"`).
pub fn sanitize_clever_package_name(name: &str) -> String {
    clever_ffi::sanitize_clever_package_name(name)
}

/// Strictly validates a reverse-DNS `app_id` (e.g. `"org.example.demo"`), rejecting path
/// traversal (`..`), path separators, control chars, or malformed segments.
pub fn validate_app_id(app_id: &str) -> Result<(), String> {
    clever_ffi::validate_app_id(app_id)
}

/// Validates a relative path from `cuju.toml`, rejecting absolute paths, drive prefixes,
/// backslashes, control characters (including NUL/CR/LF), and `.` / `..` traversal segments.
pub fn validate_safe_relative_path(field: &str, raw: &str) -> Result<(), String> {
    clever_ffi::validate_safe_relative_path(field, raw)
}

/// Validates a CleverLang dotted package name (e.g. `"demo_app"` or `"org.demo.app"`).
pub fn validate_clever_package_name(package_name: &str) -> Result<(), String> {
    clever_ffi::validate_clever_package_name(package_name)
}

pub(crate) fn validate_locale_tag(tag: &str) -> Result<(), String> {
    clever_ffi::validate_locale_tag(tag)
}

//! Manifest data model for `cuju.toml` / `clever.toml` and its documented defaults.

use std::collections::BTreeMap;
use std::path::PathBuf;

use cuju_platform::TitleBarStyle;

/// Default window width in logical pixels (`[app].width`).
pub const DEFAULT_APP_WIDTH: u32 = 960;
/// Default window height in logical pixels (`[app].height`).
pub const DEFAULT_APP_HEIGHT: u32 = 640;
/// Default minimum window width (`[app].min_width`).
pub const DEFAULT_APP_MIN_WIDTH: u32 = 320;
/// Default minimum window height (`[app].min_height`).
pub const DEFAULT_APP_MIN_HEIGHT: u32 = 240;

/// Parsed and validated `cuju.toml` application manifest (`ADR-013`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CujuManifest {
    pub app: AppConfig,
    pub assets: AssetsConfig,
    pub i18n: I18nConfig,
    pub permissions: PermissionsConfig,
}

/// `[app]` section of `cuju.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppConfig {
    pub name: String,
    pub app_id: String,
    pub version: String,
    pub title: String,
    pub entry: String,
    pub icon: Option<String>,
    pub width: u32,
    pub height: u32,
    pub min_width: u32,
    pub min_height: u32,
    /// Forced dark (`true`) or light (`false`); `None` follows the desktop.
    pub dark_mode: Option<bool>,
    pub title_bar: TitleBarStyle,
}

/// `[assets]` section of `cuju.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetsConfig {
    pub directory: String,
    pub embed: bool,
}

impl Default for AssetsConfig {
    fn default() -> Self {
        Self {
            directory: String::from("assets"),
            embed: true,
        }
    }
}

/// `[i18n]` section of `cuju.toml` (`ADR-014`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct I18nConfig {
    pub enabled: bool,
    pub locales_directory: String,
    pub output_directory: String,
    pub default_locale: String,
    pub generator: Option<String>,
}

impl Default for I18nConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            locales_directory: String::from("locales"),
            output_directory: String::from("src/i18n"),
            default_locale: String::from("en"),
            generator: None,
        }
    }
}

/// `[permissions]` section of `cuju.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionsConfig {
    pub network: bool,
    pub filesystem: bool,
    pub open_url: bool,
}

impl Default for PermissionsConfig {
    fn default() -> Self {
        Self {
            network: false,
            filesystem: false,
            open_url: true,
        }
    }
}

/// Parsed `[package]` + `[deps]` subset of a CleverLang `clever.toml` manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleverManifest {
    pub package_name: String,
    pub path_dependencies: BTreeMap<String, PathBuf>,
    pub all_dependencies: Vec<String>,
}

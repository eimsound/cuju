//! Single-source-of-truth resolved application configuration derived from `cuju.toml`.
//!
//! Native codegen (`app_config.clvr`, `entry_shim`, `abi_shim`, `launch` env) and Web
//! bundle generation (`bootstrap.js`, `index.html`, `abi_shim`) all derive from
//! [`ResolvedAppConfig`] so Native and Web defaults stay strictly synchronized.

use cuju_platform::TitleBarStyle;

use super::types::CujuManifest;
use crate::locale::is_rtl_locale;

/// Canonical theme mode preference derived from `[app].dark_mode` in `cuju.toml`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AppThemePreference {
    /// Follow the host OS / browser color scheme (`dark_mode` omitted).
    #[default]
    System,
    /// Force light theme (`dark_mode = false`).
    Light,
    /// Force dark theme (`dark_mode = true`).
    Dark,
}

impl AppThemePreference {
    /// Converts `[app].dark_mode` (`Option<bool>`) into the canonical tri-state preference.
    pub const fn from_dark_mode(dark_mode: Option<bool>) -> Self {
        match dark_mode {
            None => Self::System,
            Some(false) => Self::Light,
            Some(true) => Self::Dark,
        }
    }

    /// Converts back to `[app].dark_mode` (`Option<bool>`).
    pub const fn as_dark_mode(self) -> Option<bool> {
        match self {
            Self::System => None,
            Self::Light => Some(false),
            Self::Dark => Some(true),
        }
    }

    /// Wire tag shared with `native/cuju-cli/clever/src/manifest.clvr` (`DARK_MODE_*`).
    pub const fn wire_tag(self) -> u8 {
        match self {
            Self::System => 0,
            Self::Light => 1,
            Self::Dark => 2,
        }
    }

    /// CleverLang `CujuThemeMode` enum literal for Native generated shims and config modules.
    pub const fn clever_literal(self) -> &'static str {
        match self {
            Self::System => "CujuThemeMode.System",
            Self::Light => "CujuThemeMode.Light",
            Self::Dark => "CujuThemeMode.Dark",
        }
    }

    /// JavaScript `CONFIG.darkMode` literal for Web `bootstrap.js`.
    pub const fn js_dark_mode_literal(self) -> &'static str {
        match self {
            Self::System => "null",
            Self::Light => "false",
            Self::Dark => "true",
        }
    }

    /// HTML `<meta name="color-scheme" content="...">` value for Web `index.html`.
    pub const fn html_color_scheme(self) -> &'static str {
        match self {
            Self::System => "light dark",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// Host runtime `CUJU_DARK_MODE` environment value for Native `entry_shim` launches.
    pub const fn env_dark_mode(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::Light => Some("0"),
            Self::Dark => Some("1"),
        }
    }
}

/// Unified application configuration derived from a parsed [`CujuManifest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedAppConfig {
    pub name: String,
    pub app_id: String,
    pub version: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub min_width: u32,
    pub min_height: u32,
    pub theme: AppThemePreference,
    pub title_bar: TitleBarStyle,
    pub locale: String,
    pub direction: String,
    pub allow_network: bool,
}

impl ResolvedAppConfig {
    /// Derives the canonical Native + Web application config from `manifest`.
    pub fn from_manifest(manifest: &CujuManifest) -> Self {
        let locale = manifest.i18n.default_locale.clone();
        let direction = if is_rtl_locale(&locale) {
            String::from("rtl")
        } else {
            String::from("ltr")
        };
        Self {
            name: manifest.app.name.clone(),
            app_id: manifest.app.app_id.clone(),
            version: manifest.app.version.clone(),
            title: manifest.app.title.clone(),
            width: manifest.app.width,
            height: manifest.app.height,
            min_width: manifest.app.min_width,
            min_height: manifest.app.min_height,
            theme: AppThemePreference::from_dark_mode(manifest.app.dark_mode),
            title_bar: manifest.app.title_bar,
            locale,
            direction,
            allow_network: manifest.permissions.network,
        }
    }

    /// Returns a copy with explicit `locale` and `direction` overrides (used by page-rendering helpers).
    #[cfg(test)]
    pub(crate) fn with_locale_direction(mut self, locale: &str, direction: &str) -> Self {
        self.locale = locale.to_owned();
        self.direction = direction.to_owned();
        self
    }

    /// Wire tag shared with `native/cuju-cli/clever/src/manifest.clvr` (`TITLE_BAR_*`).
    pub const fn title_bar_wire_tag(&self) -> u8 {
        match self.title_bar {
            TitleBarStyle::System => 0,
            TitleBarStyle::Custom => 1,
        }
    }

    /// CleverLang `CujuTitleBarStyle` enum literal.
    pub const fn clever_title_bar_literal(&self) -> &'static str {
        match self.title_bar {
            TitleBarStyle::System => "CujuTitleBarStyle.System",
            TitleBarStyle::Custom => "CujuTitleBarStyle.Custom",
        }
    }
}

impl CujuManifest {
    /// Derives the unified [`ResolvedAppConfig`] shared by Native and Web targets.
    pub fn resolved_app_config(&self) -> ResolvedAppConfig {
        ResolvedAppConfig::from_manifest(self)
    }
}

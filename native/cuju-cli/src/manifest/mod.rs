//! Strict zero-dependency `cuju.toml` and `clever.toml` manifest parsers and validators.
//!
//! Core TOML parsing, schema validation, and identifier/path validation live in CleverLang
//! under `native/cuju-cli/clever/src/{toml,manifest,validate}.clvr`.

mod app_config;
mod parse;
mod types;
mod validate;

pub use app_config::{AppThemePreference, ResolvedAppConfig};
pub use types::{
    AppConfig, AssetsConfig, CleverManifest, CujuManifest, DEFAULT_APP_HEIGHT,
    DEFAULT_APP_MIN_HEIGHT, DEFAULT_APP_MIN_WIDTH, DEFAULT_APP_WIDTH, I18nConfig,
    PermissionsConfig,
};
pub(crate) use validate::validate_locale_tag;
pub use validate::{
    default_app_id_for_name, sanitize_clever_package_name, validate_app_id,
    validate_clever_package_name, validate_safe_relative_path,
};

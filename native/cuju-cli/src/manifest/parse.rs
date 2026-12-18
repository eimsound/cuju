//! Loading and section/key mapping of `cuju.toml` and `clever.toml` with line-numbered errors.
//!
//! Pure parsing and validation are implemented in CleverLang
//! (`native/cuju-cli/clever/src/{toml,manifest}.clvr`) and invoked via [`crate::clever_ffi`].

use std::fs;
use std::path::Path;

use super::types::{CleverManifest, CujuManifest};
use crate::clever_ffi;
use crate::error::CliError;

impl CujuManifest {
    /// Loads and validates `cuju.toml` from `path`.
    pub fn load(path: &Path) -> Result<Self, CliError> {
        let source = fs::read_to_string(path)
            .map_err(|error| CliError::io(format!("failed to read {}", path.display()), error))?;
        Self::parse_str(&source, path)
    }

    /// Loads `cuju.toml` from `<project_root>/cuju.toml`.
    pub fn load_from_project(project_root: &Path) -> Result<Self, CliError> {
        let path = project_root.join("cuju.toml");
        if !path.exists() {
            return Err(CliError::validation(format!(
                "`{}` is not a Cuju project: it has no cuju.toml (`cuju new <name>` creates one)",
                project_root.display()
            )));
        }
        Self::load(&path)
    }

    /// Parses and validates a `cuju.toml` string with exact line-numbered error reporting.
    pub fn parse_str(source: &str, path: &Path) -> Result<Self, CliError> {
        clever_ffi::parse_cuju_manifest(source, path)
    }
}

impl CleverManifest {
    /// Loads and parses `clever.toml` from `path`.
    pub fn load(path: &Path) -> Result<Self, CliError> {
        let source = fs::read_to_string(path)
            .map_err(|error| CliError::io(format!("failed to read {}", path.display()), error))?;
        Self::parse_str(&source, path)
    }

    /// Loads `clever.toml` from `<project_root>/clever.toml`.
    pub fn load_from_project(project_root: &Path) -> Result<Self, CliError> {
        Self::load(&project_root.join("clever.toml"))
    }

    /// Parses `[package].name` and `[deps]` path dependencies from `clever.toml`.
    pub fn parse_str(source: &str, path: &Path) -> Result<Self, CliError> {
        clever_ffi::parse_clever_manifest(source, path)
    }
}

//! Toolchain pin, Cuju dependency / repository location, entry module path, and idempotent writes.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::CliError;
use crate::manifest::CleverManifest;

/// Pinned CleverLang toolchain version for scaffolded Cuju apps (`ADR-008`), derived directly
/// from the repository root `clever-toolchain` file (single source of truth).
pub const CLEVER_TOOLCHAIN_VERSION: &str =
    include_str!("../../../../clever-toolchain").trim_ascii();

/// Attempts to locate the local Cuju repository root when `cuju-cli` is built/run inside the Cuju
/// workspace checkout.
pub fn detect_cuju_repo_root() -> Option<PathBuf> {
    let manifest_directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_directory.parent()?.parent()?;
    if root.join("clever.toml").is_file() && root.join("src").join("lib.clvr").is_file() {
        Some(root.to_path_buf())
    } else {
        None
    }
}

pub(crate) fn derive_app_import_module(
    app_package: &str,
    entry_relative_path: &str,
) -> Result<String, CliError> {
    crate::clever_ffi::derive_app_import_module(app_package, entry_relative_path)
}

pub(crate) fn resolve_cuju_dep_path(
    project_root: &Path,
    clever_manifest: &CleverManifest,
) -> Result<PathBuf, CliError> {
    if let Some(relative_path) = clever_manifest.path_dependencies.get("cuju") {
        let joined = if relative_path.is_absolute() {
            relative_path.clone()
        } else {
            project_root.join(relative_path)
        };
        let resolved = fs::canonicalize(&joined).unwrap_or(joined);
        if resolved.join("clever.toml").is_file() {
            return Ok(resolved);
        }
        return Err(CliError::codegen(format!(
            "cuju dependency path `{}` declared in clever.toml does not contain a clever.toml",
            resolved.display()
        )));
    }

    if let Some(repository_root) = detect_cuju_repo_root() {
        return Ok(fs::canonicalize(&repository_root).unwrap_or(repository_root));
    }

    Err(CliError::codegen(
        "could not resolve `cuju` dependency path from clever.toml `[deps].cuju`",
    ))
}

pub(super) fn write_if_changed(path: &Path, content: &str) -> Result<(), CliError> {
    if let Ok(existing) = fs::read_to_string(path)
        && existing == content
    {
        return Ok(());
    }
    fs::write(path, content)
        .map_err(|error| CliError::io(format!("failed to write {}", path.display()), error))
}

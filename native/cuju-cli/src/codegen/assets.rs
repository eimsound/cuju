//! Asset scanning and typed `AssetId` codegen: Clever constants, JSON manifest, binary bundle.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use cuju_platform::{AssetKind, asset_id_from_path, fnv1a64, validate_logical_asset_path};

use crate::error::CliError;

/// Binary asset bundle magic (`"CJPK"` in big-endian hex).
pub const ASSET_BUNDLE_MAGIC: u32 = 0x434A_504B;
/// Binary asset bundle format version.
pub const ASSET_BUNDLE_VERSION: u32 = 1;

/// Metadata for a single scanned project asset under `[assets].dir`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScannedAsset {
    pub logical_path: String,
    pub constant_name: String,
    pub asset_id: u32,
    pub kind: AssetKind,
    pub content_hash: u64,
    pub byte_length: usize,
    pub absolute_path: PathBuf,
}

/// Scans `project_root/<assets_directory_relative>` recursively, rejecting any path traversal or
/// symlink escaping the assets root, and computes deterministic `AssetId` values matching Clever
/// `assetIdFromPath`.
pub fn scan_assets(
    project_root: &Path,
    assets_directory_relative: &str,
) -> Result<Vec<ScannedAsset>, CliError> {
    let canonical_project_root = fs::canonicalize(project_root).map_err(|error| {
        CliError::io(
            format!("failed to resolve project root {}", project_root.display()),
            error,
        )
    })?;
    let assets_directory = project_root.join(assets_directory_relative);
    match fs::symlink_metadata(&assets_directory) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(CliError::io(
                format!("failed to stat assets dir {}", assets_directory.display()),
                error,
            ));
        }
    }
    let canonical_root = fs::canonicalize(&assets_directory).map_err(|error| {
        CliError::validation(format!(
            "failed to resolve assets dir `{}` (broken symlink or inaccessible): {error}",
            assets_directory.display()
        ))
    })?;
    if !canonical_root.starts_with(&canonical_project_root) {
        return Err(CliError::validation(format!(
            "assets root `{}` escapes project root `{}` via symlink",
            assets_directory.display(),
            canonical_project_root.display()
        )));
    }
    if !canonical_root.is_dir() {
        return Err(CliError::validation(format!(
            "assets path `{}` is not a directory",
            assets_directory.display()
        )));
    }

    let mut visited_directories = HashSet::new();
    visited_directories.insert(canonical_root.clone());
    let mut raw_entries: Vec<(String, PathBuf)> = Vec::new();
    collect_assets_recursive(
        &canonical_root,
        &canonical_root,
        "",
        &mut visited_directories,
        &mut raw_entries,
    )?;
    raw_entries.sort_by(|first, second| first.0.cmp(&second.0));

    let mut used_names = BTreeSet::new();
    let mut scanned = Vec::with_capacity(raw_entries.len());

    for (logical_path, absolute_path) in raw_entries {
        validate_logical_asset_path(&logical_path)?;
        let bytes = fs::read(&absolute_path).map_err(|error| {
            CliError::io(
                format!("failed to read asset {}", absolute_path.display()),
                error,
            )
        })?;
        let base_constant = asset_const_name(&logical_path);
        let constant_name = uniquify_const_name(&base_constant, &mut used_names);
        scanned.push(ScannedAsset {
            asset_id: asset_id_from_path(&logical_path),
            kind: AssetKind::from_logical_path(&logical_path),
            content_hash: fnv1a64(&bytes),
            byte_length: bytes.len(),
            logical_path,
            constant_name,
            absolute_path,
        });
    }

    Ok(scanned)
}

fn collect_assets_recursive(
    canonical_root: &Path,
    directory: &Path,
    prefix: &str,
    visited_directories: &mut HashSet<PathBuf>,
    output: &mut Vec<(String, PathBuf)>,
) -> Result<(), CliError> {
    let entries = fs::read_dir(directory).map_err(|error| {
        CliError::io(
            format!("failed to read directory {}", directory.display()),
            error,
        )
    })?;

    for entry in entries {
        let entry = entry.map_err(|error| {
            CliError::io(
                format!("failed to read entry in {}", directory.display()),
                error,
            )
        })?;
        let native_file_name = entry.file_name();
        let Some(name) = native_file_name.to_str() else {
            return Err(CliError::validation(format!(
                "non-UTF-8 asset filename under {}",
                directory.display()
            )));
        };
        if name.chars().any(|character| character.is_control()) {
            return Err(CliError::validation(format!(
                "asset filename under {} contains control characters: {:?}",
                directory.display(),
                name
            )));
        }
        if name.starts_with('.') {
            continue;
        }

        let path = entry.path();
        let canonical_entry = fs::canonicalize(&path).map_err(|error| {
            CliError::validation(format!(
                "failed to resolve asset `{}` (broken symlink or inaccessible): {error}",
                path.display()
            ))
        })?;
        if !canonical_entry.starts_with(canonical_root) {
            return Err(CliError::validation(format!(
                "asset `{}` escapes assets root `{}` via symlink",
                path.display(),
                canonical_root.display()
            )));
        }

        let logical = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };

        if canonical_entry.is_dir() {
            if !visited_directories.insert(canonical_entry.clone()) {
                return Err(CliError::validation(format!(
                    "asset directory symlink cycle detected at `{}`",
                    path.display()
                )));
            }
            collect_assets_recursive(
                canonical_root,
                &canonical_entry,
                &logical,
                visited_directories,
                output,
            )?;
        } else if canonical_entry.is_file() {
            output.push((logical, canonical_entry));
        }
    }
    Ok(())
}

/// Converts a logical asset path (e.g. `"icons/logo.svg"`) into a clean Clever `ASSET_*` constant
/// identifier (e.g. `"ASSET_ICONS_LOGO"`).
pub fn asset_const_name(logical_path: &str) -> String {
    crate::clever_ffi::asset_const_name(logical_path)
}

fn uniquify_const_name(base: &str, used: &mut BTreeSet<String>) -> String {
    if used.insert(base.to_owned()) {
        return base.to_owned();
    }
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base}_{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        suffix += 1;
    }
}

/// Emits typed Clever `AssetId` constants for all scanned assets (matching `cuju.app.AssetId` and
/// `assetIdFromPath`).
pub fn generate_assets_clever_source(package_name: &str, assets: &[ScannedAsset]) -> String {
    crate::clever_ffi::generate_assets_clever_source(package_name, assets)
}

/// Emits deterministic JSON metadata (`assets_manifest.json`) for `cuju build`.
pub fn generate_assets_manifest_json(assets: &[ScannedAsset]) -> String {
    crate::clever_ffi::generate_assets_manifest_json(assets)
}

/// Packs all scanned assets into a deterministic binary `CJPK` bundle for release distribution.
///
/// CleverLang validates metadata and encodes the 12-byte header and per-entry prefixes, while
/// Rust streams raw asset file bytes directly into the output `Vec<u8>` so arbitrarily large
/// asset bundles never touch Clever's 64 MiB C heap.
pub fn generate_assets_bundle_binary(assets: &[ScannedAsset]) -> Result<Vec<u8>, CliError> {
    let mut output = crate::clever_ffi::encode_asset_bundle_header(assets.len())?;

    for asset in assets {
        let data = fs::read(&asset.absolute_path).map_err(|error| {
            CliError::io(
                format!("failed to read asset {}", asset.absolute_path.display()),
                error,
            )
        })?;
        let prefix = crate::clever_ffi::encode_asset_bundle_entry_prefix(asset, data.len())?;
        output.extend_from_slice(&prefix);
        output.extend_from_slice(&data);
    }

    Ok(output)
}

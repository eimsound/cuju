//! Content-hashed bundle assets: files, `assets-manifest.json`, font CSS, and favicon.

use std::fs;
use std::path::Path;

use cuju_platform::AssetKind;

use super::bundle::short_hash;
use super::dev_server::mime_type_for_path;
use crate::codegen::ScannedAsset;
use crate::error::CliError;
use crate::manifest::CujuManifest;

#[derive(Clone, Debug)]
pub(crate) struct EmittedWebAsset {
    pub(crate) constant_name: String,
    pub(crate) logical_path: String,
    pub(crate) asset_id: u32,
    pub(crate) kind: AssetKind,
    pub(crate) mime: &'static str,
    pub(crate) url: String,
    pub(crate) content_hash: u64,
    pub(crate) byte_length: usize,
}

pub(crate) fn emit_hashed_web_assets(
    output_directory: &Path,
    scanned: &[ScannedAsset],
) -> Result<Vec<EmittedWebAsset>, CliError> {
    let assets_output_root = output_directory.join("assets");
    if let Ok(metadata) = fs::symlink_metadata(&assets_output_root) {
        if metadata.is_dir() {
            fs::remove_dir_all(&assets_output_root).map_err(|error| {
                CliError::io(
                    format!(
                        "failed to clean stale assets dir {}",
                        assets_output_root.display()
                    ),
                    error,
                )
            })?;
        } else {
            fs::remove_file(&assets_output_root).map_err(|error| {
                CliError::io(
                    format!(
                        "failed to remove stale assets path {}",
                        assets_output_root.display()
                    ),
                    error,
                )
            })?;
        }
    }
    if !scanned.is_empty() {
        fs::create_dir_all(&assets_output_root).map_err(|error| {
            CliError::io(
                format!("failed to create {}", assets_output_root.display()),
                error,
            )
        })?;
    }

    let mut emitted = Vec::with_capacity(scanned.len());
    for asset in scanned {
        let bytes = fs::read(&asset.absolute_path).map_err(|error| {
            CliError::io(
                format!("failed to read asset {}", asset.absolute_path.display()),
                error,
            )
        })?;
        let hash_digest = short_hash(&bytes);
        let hashed_relative_path = hashed_asset_rel_path(&asset.logical_path, &hash_digest);
        let destination = assets_output_root.join(&hashed_relative_path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                CliError::io(format!("failed to create {}", parent.display()), error)
            })?;
        }
        fs::write(&destination, &bytes).map_err(|error| {
            CliError::io(format!("failed to write {}", destination.display()), error)
        })?;

        emitted.push(EmittedWebAsset {
            constant_name: asset.constant_name.clone(),
            logical_path: asset.logical_path.clone(),
            asset_id: asset.asset_id,
            kind: asset.kind,
            mime: mime_type_for_path(Path::new(&asset.logical_path)),
            url: format!(
                "./assets/{}",
                encode_url_path_segments(&hashed_relative_path)
            ),
            content_hash: asset.content_hash,
            byte_length: asset.byte_length,
        });
    }
    Ok(emitted)
}

pub(crate) fn encode_url_path_segments(relative_path: &str) -> String {
    crate::clever_ffi::encode_url_path_segments(relative_path)
}

fn hashed_asset_rel_path(logical_path: &str, hash_digest: &str) -> String {
    crate::clever_ffi::hashed_asset_rel_path(logical_path, hash_digest)
}

pub(crate) fn render_web_assets_manifest_json(assets: &[EmittedWebAsset]) -> String {
    crate::clever_ffi::render_web_assets_manifest_json(assets)
}

pub(crate) fn render_fonts_css(assets: &[EmittedWebAsset]) -> Option<String> {
    crate::clever_ffi::render_fonts_css(assets)
}

pub(crate) fn resolve_web_favicon(
    project_directory: &Path,
    project_canonical: &Path,
    manifest: &CujuManifest,
    output_directory: &Path,
    web_assets: &[EmittedWebAsset],
) -> Result<Option<(String, &'static str)>, CliError> {
    let Some(icon_relative_path) = manifest.app.icon.as_deref() else {
        return Ok(None);
    };

    let stripped = icon_relative_path
        .strip_prefix(&format!("{}/", manifest.assets.directory))
        .unwrap_or(icon_relative_path);
    if let Some(found) = web_assets
        .iter()
        .find(|asset| asset.logical_path == icon_relative_path || asset.logical_path == stripped)
    {
        return Ok(Some((found.url.clone(), found.mime)));
    }

    let candidate = project_directory.join(icon_relative_path);
    if candidate.is_file() {
        let canonical = fs::canonicalize(&candidate).map_err(|error| {
            CliError::io(
                format!("failed to resolve icon {}", candidate.display()),
                error,
            )
        })?;
        if !canonical.starts_with(project_canonical) {
            return Err(CliError::validation(format!(
                "[app].icon `{icon_relative_path}` escapes project root"
            )));
        }
        let bytes = fs::read(&canonical).map_err(|error| {
            CliError::io(
                format!("failed to read icon {}", canonical.display()),
                error,
            )
        })?;
        let hash_digest = short_hash(&bytes);
        let extension = canonical
            .extension()
            .and_then(|value| value.to_str())
            .filter(|value| {
                !value.is_empty()
                    && value
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric())
            })
            .unwrap_or("png");
        let assets_output = output_directory.join("assets");
        fs::create_dir_all(&assets_output).map_err(|error| {
            CliError::io(
                format!("failed to create {}", assets_output.display()),
                error,
            )
        })?;
        let filename = format!("favicon.{hash_digest}.{extension}");
        let destination = assets_output.join(&filename);
        fs::write(&destination, &bytes).map_err(|error| {
            CliError::io(format!("failed to write {}", destination.display()), error)
        })?;
        return Ok(Some((
            format!("./assets/{filename}"),
            mime_type_for_path(&canonical),
        )));
    }

    Ok(None)
}

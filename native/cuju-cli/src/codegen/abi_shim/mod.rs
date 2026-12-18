//! Generation of the hidden `.cuju/abi_shim/` package (used by `cuju test` and Web).

mod main_template;
mod state_template;

use std::fs;
use std::path::{Path, PathBuf};

use super::assets::{ScannedAsset, generate_assets_clever_source, scan_assets};
use super::entry_shim::generate_app_config_clever_source;
use super::project::{
    CLEVER_TOOLCHAIN_VERSION, derive_app_import_module, resolve_cuju_dep_path, write_if_changed,
};
use crate::error::CliError;
use crate::manifest::{CleverManifest, CujuManifest};

pub use main_template::{render_abi_shim_clvr, render_abi_shim_clvr_with_config};
pub use state_template::render_abi_shim_state_clvr;

/// Result of generating the hidden `.cuju/abi_shim/` Clever package (used by `cuju test` and Web).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedAbiShim {
    pub shim_directory: PathBuf,
    pub entry_file: PathBuf,
    pub state_file: PathBuf,
    pub clever_toml: PathBuf,
    pub app_config_file: PathBuf,
    pub assets_file: Option<PathBuf>,
    pub scanned_assets: Vec<ScannedAsset>,
}

/// Generates the hidden `.cuju/abi_shim/` Clever package wrapping a pure-Clever user app with the
/// complete Cuju host ABI (`FrameHeader`, `cuju_abi_version`, `cuju_add`, `cuju_bytes_empty`,
/// `cuju_init`, `cuju_step`, `cuju_save_state`, `cuju_load_state`), full retained-state
/// serialization, `RENDER_FLAG_*` handling, and scanned typed `AssetId` constants.
pub fn generate_abi_shim(
    project_root: &Path,
    manifest: &CujuManifest,
    clever_manifest: &CleverManifest,
) -> Result<GeneratedAbiShim, CliError> {
    let cuju_dependency_path = resolve_cuju_dep_path(project_root, clever_manifest)?;
    let project_canonical =
        fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());

    let entry_absolute = project_root.join(&manifest.app.entry);
    if !entry_absolute.is_file() {
        return Err(CliError::validation(format!(
            "[app].entry `{}` does not exist at `{}`",
            manifest.app.entry,
            entry_absolute.display()
        )));
    }
    let entry_canonical = fs::canonicalize(&entry_absolute).map_err(|error| {
        CliError::io(
            format!("failed to resolve [app].entry {}", entry_absolute.display()),
            error,
        )
    })?;
    if !entry_canonical.starts_with(&project_canonical) {
        return Err(CliError::validation(format!(
            "[app].entry `{}` escapes project root `{}`",
            manifest.app.entry,
            project_canonical.display()
        )));
    }
    let app_import_module =
        derive_app_import_module(&clever_manifest.package_name, &manifest.app.entry)?;

    let shim_directory = project_root.join(".cuju").join("abi_shim");
    let shim_source_directory = shim_directory.join("src");
    fs::create_dir_all(&shim_source_directory).map_err(|error| {
        CliError::io(
            format!(
                "failed to create ABI shim directory {}",
                shim_source_directory.display()
            ),
            error,
        )
    })?;

    // Copy/write clever-toolchain so `clever c` inside `.cuju/abi_shim/` uses the exact same toolchain.
    let toolchain_value = fs::read_to_string(project_root.join("clever-toolchain"))
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| String::from(CLEVER_TOOLCHAIN_VERSION));
    write_if_changed(
        &shim_directory.join("clever-toolchain"),
        &format!("{toolchain_value}\n"),
    )?;

    let shim_clever_toml = crate::clever_ffi::render_shim_clever_toml(
        "cuju.abi_shim",
        &cuju_dependency_path.to_string_lossy(),
        &clever_manifest.package_name,
        &project_canonical.to_string_lossy(),
    );
    let clever_toml_path = shim_directory.join("clever.toml");
    write_if_changed(&clever_toml_path, &shim_clever_toml)?;

    let state_source = render_abi_shim_state_clvr(&app_import_module);
    let state_file = shim_source_directory.join("state.clvr");
    write_if_changed(&state_file, &state_source)?;

    let app_config = manifest.resolved_app_config();
    let app_config_source =
        generate_app_config_clever_source(&clever_manifest.package_name, &app_config);
    let app_config_file = project_root.join(".cuju").join("app_config.clvr");
    write_if_changed(&app_config_file, &app_config_source)?;

    let shim_source = render_abi_shim_clvr_with_config(&app_import_module, &app_config);
    let entry_file = shim_source_directory.join("main.clvr");
    write_if_changed(&entry_file, &shim_source)?;

    // Scan assets and emit typed `AssetId` constants into `.cuju/assets.clvr`.
    let scanned_assets = scan_assets(project_root, &manifest.assets.directory)?;
    let assets_file = if !scanned_assets.is_empty() {
        let assets_source =
            generate_assets_clever_source(&clever_manifest.package_name, &scanned_assets);
        let output_path = project_root.join(".cuju").join("assets.clvr");
        write_if_changed(&output_path, &assets_source)?;
        Some(output_path)
    } else {
        None
    };

    Ok(GeneratedAbiShim {
        shim_directory,
        entry_file,
        state_file,
        clever_toml: clever_toml_path,
        app_config_file,
        assets_file,
        scanned_assets,
    })
}

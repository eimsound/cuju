//! Native entry resolution and the `.cuju/entry_shim/` package for apps without `fun main`.

use std::fs;
use std::path::{Path, PathBuf};

use super::assets::{ScannedAsset, generate_assets_clever_source, scan_assets};
use super::main_detect::project_has_clever_main;
use super::project::{
    CLEVER_TOOLCHAIN_VERSION, derive_app_import_module, resolve_cuju_dep_path, write_if_changed,
};
use crate::error::CliError;
use crate::manifest::{CleverManifest, CujuManifest, ResolvedAppConfig};

/// Renders `.cuju/app_config.clvr` containing typed `CUJU_APP_*` constants and a
/// `cujuManifestAppConfig()` helper derived from [`ResolvedAppConfig`].
pub fn generate_app_config_clever_source(package_name: &str, config: &ResolvedAppConfig) -> String {
    crate::clever_ffi::render_app_config_clvr(package_name, config)
}

/// Result of generating the thin `.cuju/entry_shim/` package for legacy apps without `fun main`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedEntryShim {
    pub shim_directory: PathBuf,
    pub entry_file: PathBuf,
    pub clever_toml: PathBuf,
    pub app_config_file: PathBuf,
    pub assets_file: Option<PathBuf>,
    pub scanned_assets: Vec<ScannedAsset>,
}

/// Resolved native Clever entry point (`[app].entry` directly if it defines `fun main`,
/// otherwise the auto-generated `.cuju/entry_shim/src/main.clvr`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedNativeEntry {
    pub entry_file: PathBuf,
    pub used_entry_shim: bool,
    pub app_config_file: PathBuf,
    pub assets_file: Option<PathBuf>,
    pub scanned_assets: Vec<ScannedAsset>,
}

/// Resolves the native Clever entry point for `cuju dev` / `cuju build`.
///
/// If `[app].entry` already defines `fun main(`, returns it directly (zero wrapper shim).
/// Otherwise generates a thin `.cuju/entry_shim/` package calling `cujuHostRun` over the
/// legacy `appInit`/`appView`/`appEncodeState`/`appDecodeState` app functions.
pub fn resolve_native_entry(
    project_root: &Path,
    manifest: &CujuManifest,
    clever_manifest: &CleverManifest,
) -> Result<ResolvedNativeEntry, CliError> {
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

    let entry_source = fs::read_to_string(&entry_canonical).map_err(|error| {
        CliError::io(
            format!("failed to read [app].entry {}", entry_canonical.display()),
            error,
        )
    })?;

    if project_has_clever_main(&entry_source) {
        let cuju_directory = project_root.join(".cuju");
        fs::create_dir_all(&cuju_directory).map_err(|error| {
            CliError::io(
                format!("failed to create {}", cuju_directory.display()),
                error,
            )
        })?;
        let app_config = manifest.resolved_app_config();
        let app_config_source =
            generate_app_config_clever_source(&clever_manifest.package_name, &app_config);
        let app_config_file = cuju_directory.join("app_config.clvr");
        write_if_changed(&app_config_file, &app_config_source)?;

        let scanned_assets = scan_assets(project_root, &manifest.assets.directory)?;
        let assets_file = if !scanned_assets.is_empty() {
            let assets_source =
                generate_assets_clever_source(&clever_manifest.package_name, &scanned_assets);
            let output_path = cuju_directory.join("assets.clvr");
            write_if_changed(&output_path, &assets_source)?;
            Some(output_path)
        } else {
            None
        };
        return Ok(ResolvedNativeEntry {
            entry_file: entry_canonical,
            used_entry_shim: false,
            app_config_file,
            assets_file,
            scanned_assets,
        });
    }

    let shim = generate_entry_shim(project_root, manifest, clever_manifest)?;
    Ok(ResolvedNativeEntry {
        entry_file: shim.entry_file,
        used_entry_shim: true,
        app_config_file: shim.app_config_file,
        assets_file: shim.assets_file,
        scanned_assets: shim.scanned_assets,
    })
}

/// Generates a thin `.cuju/entry_shim/` package with `fun main(io: Io, host: &mut CujuHost): U8`
/// for legacy Cuju projects that only define `appInit`/`appView`/`appEncodeState`/`appDecodeState`.
pub fn generate_entry_shim(
    project_root: &Path,
    manifest: &CujuManifest,
    clever_manifest: &CleverManifest,
) -> Result<GeneratedEntryShim, CliError> {
    let cuju_dependency_path = resolve_cuju_dep_path(project_root, clever_manifest)?;
    let project_canonical =
        fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let app_import_module =
        derive_app_import_module(&clever_manifest.package_name, &manifest.app.entry)?;

    let shim_directory = project_root.join(".cuju").join("entry_shim");
    let shim_source_directory = shim_directory.join("src");
    fs::create_dir_all(&shim_source_directory).map_err(|error| {
        CliError::io(
            format!(
                "failed to create entry shim directory {}",
                shim_source_directory.display()
            ),
            error,
        )
    })?;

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
        "cuju.entry_shim",
        &cuju_dependency_path.to_string_lossy(),
        &clever_manifest.package_name,
        &project_canonical.to_string_lossy(),
    );
    let clever_toml_path = shim_directory.join("clever.toml");
    write_if_changed(&clever_toml_path, &shim_clever_toml)?;

    let app_config = manifest.resolved_app_config();
    let app_config_source =
        generate_app_config_clever_source(&clever_manifest.package_name, &app_config);
    let app_config_file = project_root.join(".cuju").join("app_config.clvr");
    write_if_changed(&app_config_file, &app_config_source)?;

    let entry_source =
        crate::clever_ffi::render_entry_shim_clvr_from_config(&app_import_module, &app_config);
    let entry_file = shim_source_directory.join("main.clvr");
    write_if_changed(&entry_file, &entry_source)?;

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

    Ok(GeneratedEntryShim {
        shim_directory,
        entry_file,
        clever_toml: clever_toml_path,
        app_config_file,
        assets_file,
        scanned_assets,
    })
}

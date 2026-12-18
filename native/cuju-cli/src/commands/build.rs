//! `cuju build`: relocatable native desktop builds, static Web bundles, and cross-platform
//! packaging/scaffolds for Windows, macOS, Android, iOS, and Linux.

use std::fs;
use std::path::{Path, PathBuf};

use crate::cli::{BuildArgs, BuildTarget};
use crate::codegen::{
    ScannedAsset, generate_assets_bundle_binary, generate_assets_manifest_json,
    generate_desktop_entry, generate_macos_info_plist, generate_windows_manifest,
    resolve_native_entry, scan_assets,
};
use crate::error::CliError;
use crate::i18n_tool::run_i18n_codegen_if_enabled;
use crate::manifest::{CleverManifest, CujuManifest, sanitize_clever_package_name};
use crate::web_build::{WebBuildSummary, build_web_bundle};

use super::canonical_project_dir;
use super::clever::{ProcessLinuxSystemLibraryEnvironment, compile_clever_native_executable};
use super::host_lib::NativeHostLinkage;
use super::platform_package::{
    PlatformPackageSummary, android::package_android, ios::package_ios, macos::package_macos,
    windows::package_windows,
};

/// Result summary for `cuju build`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildSummary {
    pub target: BuildTarget,
    pub project_directory: PathBuf,
    pub output_directory: PathBuf,
    pub executable: PathBuf,
    /// The dynamic host library shipped next to (or inside the package of) the executable;
    /// `None` for single-binary builds (static `libcuju_host.a`) and Web builds.
    pub host_library: Option<PathBuf>,
    pub desktop_file: PathBuf,
    pub assets_manifest: PathBuf,
    pub assets_bundle: Option<PathBuf>,
    pub asset_count: usize,
    pub release: bool,
    pub web: Option<WebBuildSummary>,
    pub platform_package: Option<PlatformPackageSummary>,
}

/// Builds a Cuju application for the requested `--target`:
/// - `native`: standalone relocatable desktop build for the current host OS; on Linux a single
///   binary statically linking `libcuju_host.a` (no `libcuju_host.so` next to it).
/// - `linux`: single-binary native Linux build on Linux hosts (or staged Linux desktop package
///   elsewhere, whose helper script links `libcuju_host.a` the same way).
/// - `windows`: Windows `.exe.manifest` + `package_manifest.json` + `build_windows.ps1` (plus
///   native `.exe` & `cuju_host.dll` when invoked on Windows).
/// - `macos`: standard `.app` bundle layout + `build_macos.sh` (plus native binary &
///   `libcuju_host.dylib` when invoked on macOS).
/// - `android`: Gradle/NDK/JNI project scaffold matching `cuju-android` JNI entrypoints.
/// - `ios`: Xcode/UIKit/Metal project scaffold (`Info.plist`, delegates, `project.yml`, `build_ios.sh`).
/// - `web`: standalone Wasm + Web Native DOM runtime bundle.
pub fn cmd_build(arguments: &BuildArgs) -> Result<BuildSummary, CliError> {
    let project_directory = canonical_project_dir(&arguments.project_directory)?;

    match arguments.target {
        BuildTarget::Web => {
            let web = build_web_bundle(
                &project_directory,
                arguments.release,
                arguments.output_directory.as_deref(),
            )?;
            Ok(BuildSummary {
                target: BuildTarget::Web,
                project_directory,
                output_directory: web.output_directory.clone(),
                executable: PathBuf::new(),
                host_library: None,
                desktop_file: PathBuf::new(),
                assets_manifest: web.assets_manifest.clone(),
                assets_bundle: None,
                asset_count: web.asset_count,
                release: arguments.release,
                web: Some(web),
                platform_package: None,
            })
        }
        BuildTarget::Native => build_native(project_directory, arguments, BuildTarget::Native),
        BuildTarget::Linux => build_linux(project_directory, arguments),
        BuildTarget::Windows | BuildTarget::Macos | BuildTarget::Android | BuildTarget::Ios => {
            build_platform_package(project_directory, arguments)
        }
    }
}

/// Linux hosts build the single binary natively; other hosts stage a Linux package whose
/// `build_linux.sh` links the same single binary on a Linux machine.
fn build_linux(
    project_directory: PathBuf,
    arguments: &BuildArgs,
) -> Result<BuildSummary, CliError> {
    if cfg!(target_os = "linux") {
        return build_native(project_directory, arguments, BuildTarget::Linux);
    }
    let manifest = CujuManifest::load_from_project(&project_directory)?;
    let clever_manifest = CleverManifest::load_from_project(&project_directory)?;
    let scanned_assets = scan_assets(&project_directory, &manifest.assets.directory)?;
    let output_directory = create_output_directory(&project_directory, arguments)?;
    let (executable, desktop_file, assets_manifest, assets_bundle, platform_package) =
        super::platform_package::stage_linux_non_host(
            &project_directory,
            &output_directory,
            &manifest,
            &clever_manifest,
            &scanned_assets,
            arguments,
        )?;

    Ok(BuildSummary {
        target: BuildTarget::Linux,
        project_directory,
        output_directory,
        executable,
        host_library: None,
        desktop_file,
        assets_manifest,
        assets_bundle,
        asset_count: scanned_assets.len(),
        release: arguments.release,
        web: None,
        platform_package: Some(platform_package),
    })
}

fn build_platform_package(
    project_directory: PathBuf,
    arguments: &BuildArgs,
) -> Result<BuildSummary, CliError> {
    let manifest = CujuManifest::load_from_project(&project_directory)?;
    let clever_manifest = CleverManifest::load_from_project(&project_directory)?;
    let scanned_assets = scan_assets(&project_directory, &manifest.assets.directory)?;
    let output_directory = create_output_directory(&project_directory, arguments)?;

    let (executable, host_library, assets_manifest, assets_bundle, platform_package) =
        match arguments.target {
            BuildTarget::Windows => package_windows(
                &project_directory,
                &output_directory,
                &manifest,
                &clever_manifest,
                &scanned_assets,
                arguments,
            )?,
            BuildTarget::Macos => package_macos(
                &project_directory,
                &output_directory,
                &manifest,
                &clever_manifest,
                &scanned_assets,
                arguments,
            )?,
            BuildTarget::Android => package_android(
                &project_directory,
                &output_directory,
                &manifest,
                &clever_manifest,
                &scanned_assets,
                arguments,
            )?,
            BuildTarget::Ios => package_ios(
                &project_directory,
                &output_directory,
                &manifest,
                &clever_manifest,
                &scanned_assets,
                arguments,
            )?,
            BuildTarget::Native | BuildTarget::Linux | BuildTarget::Web => {
                unreachable!("non-package build targets are dispatched earlier")
            }
        };

    Ok(BuildSummary {
        target: arguments.target,
        project_directory,
        output_directory,
        executable,
        host_library: Some(host_library),
        desktop_file: PathBuf::new(),
        assets_manifest,
        assets_bundle,
        asset_count: scanned_assets.len(),
        release: arguments.release,
        web: None,
        platform_package: Some(platform_package),
    })
}

fn build_native(
    project_directory: PathBuf,
    arguments: &BuildArgs,
    reported_target: BuildTarget,
) -> Result<BuildSummary, CliError> {
    let manifest = CujuManifest::load_from_project(&project_directory)?;
    let clever_manifest = CleverManifest::load_from_project(&project_directory)?;

    let _ = run_i18n_codegen_if_enabled(&project_directory, &manifest)?;
    let resolved = resolve_native_entry(&project_directory, &manifest, &clever_manifest)?;
    let host_linkage = NativeHostLinkage::resolve_standalone_for_current_os(
        &project_directory,
        &clever_manifest,
        arguments.release,
        &ProcessLinuxSystemLibraryEnvironment,
    )?;
    let output_directory = create_output_directory(&project_directory, arguments)?;

    // 1. Compile Clever entry -> standalone native executable using 3-tier split-unit cache
    let executable_stem = sanitize_clever_package_name(&manifest.app.name);
    let executable = output_directory.join(&executable_stem);
    compile_clever_native_executable(
        &project_directory,
        &resolved.entry_file,
        host_linkage.link_inputs(),
        &executable,
        arguments.release,
    )?;

    // 2. Single binary: nothing to ship beside the executable (and no stale dynamic host library
    //    from an earlier bridge build). Dynamic bridge: bundle the host library next to it so the
    //    output stays relocatable.
    let host_library = match host_linkage.runtime_host_library() {
        None => {
            remove_stale_dynamic_host_library(&output_directory)?;
            None
        }
        Some(source_host_library) => {
            Some(bundle_host_library(source_host_library, &output_directory)?)
        }
    };

    // 3. Assets metadata, copied assets/, and optional binary bundle `assets.cjpk`
    copy_assets(&resolved.scanned_assets, &output_directory.join("assets"))?;
    let (assets_manifest, assets_bundle) = write_assets_metadata(
        &resolved.scanned_assets,
        &output_directory,
        manifest.assets.embed,
    )?;

    // 4. Desktop packaging metadata (`.desktop`, `Info.plist`, Windows `.manifest`)
    let desktop_file =
        write_packaging_metadata(&manifest, &output_directory, &executable, &executable_stem)?;

    Ok(BuildSummary {
        target: reported_target,
        project_directory,
        output_directory,
        executable,
        host_library,
        desktop_file,
        assets_manifest,
        assets_bundle,
        asset_count: resolved.scanned_assets.len(),
        release: arguments.release,
        web: None,
        platform_package: None,
    })
}

/// Resolves `--out-dir` (relative to the project; default `dist/<profile>` for `native`, or
/// `dist/<target>` for explicit platform targets) and creates it.
fn create_output_directory(
    project_directory: &Path,
    arguments: &BuildArgs,
) -> Result<PathBuf, CliError> {
    let default_subfolder = match arguments.target {
        BuildTarget::Native => {
            if arguments.release {
                "release"
            } else {
                "debug"
            }
        }
        other => other.as_str(),
    };
    let output_directory = match &arguments.output_directory {
        Some(path) if path.is_absolute() => path.clone(),
        Some(path) => project_directory.join(path),
        None => project_directory.join("dist").join(default_subfolder),
    };
    fs::create_dir_all(&output_directory).map_err(|error| {
        CliError::io(
            format!(
                "failed to create build output directory {}",
                output_directory.display()
            ),
            error,
        )
    })?;
    Ok(output_directory)
}

/// Removes `<output_directory>/<dynamic host library>` (name from `cuju_host_abi`) left by an
/// earlier dynamic-bridge build, so a single-binary output directory never ships one.
fn remove_stale_dynamic_host_library(output_directory: &Path) -> Result<(), CliError> {
    let stale_host_library = output_directory.join(cuju_host_abi::CUJU_HOST_LIB_NAME);
    match fs::remove_file(&stale_host_library) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(CliError::io(
            format!(
                "failed to remove stale {} from the single-binary output",
                stale_host_library.display()
            ),
            error,
        )),
    }
}

/// Copies the current OS's dynamic host library (from `cuju_host_abi`) into `output_directory`
/// unless it already lives there and returns its path.
fn bundle_host_library(
    source_host_library: &Path,
    output_directory: &Path,
) -> Result<PathBuf, CliError> {
    let host_library_name = BuildTarget::Native
        .host_os_name()
        .and_then(cuju_host_abi::host_library_name_for_os)
        .unwrap_or(cuju_host_abi::CUJU_HOST_LIB_NAME);
    let host_library = output_directory.join(host_library_name);
    if source_host_library != host_library {
        fs::copy(source_host_library, &host_library).map_err(|error| {
            CliError::io(
                format!(
                    "failed to copy {} to {}",
                    source_host_library.display(),
                    host_library.display()
                ),
                error,
            )
        })?;
    }
    Ok(host_library)
}

pub(super) fn copy_assets(
    assets: &[ScannedAsset],
    output_assets_directory: &Path,
) -> Result<(), CliError> {
    fs::create_dir_all(output_assets_directory).map_err(|error| {
        CliError::io(
            format!("failed to create {}", output_assets_directory.display()),
            error,
        )
    })?;
    for asset in assets {
        let destination = output_assets_directory.join(&asset.logical_path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                CliError::io(format!("failed to create {}", parent.display()), error)
            })?;
        }
        fs::copy(&asset.absolute_path, &destination).map_err(|error| {
            CliError::io(
                format!(
                    "failed to copy asset {} to {}",
                    asset.absolute_path.display(),
                    destination.display()
                ),
                error,
            )
        })?;
    }
    Ok(())
}

/// Writes `assets_manifest.json` and, when `embed` is set, the binary bundle `assets.cjpk`.
pub(super) fn write_assets_metadata(
    assets: &[ScannedAsset],
    output_directory: &Path,
    embed: bool,
) -> Result<(PathBuf, Option<PathBuf>), CliError> {
    let assets_manifest = output_directory.join("assets_manifest.json");
    fs::write(&assets_manifest, generate_assets_manifest_json(assets))
        .map_err(|error| CliError::io("failed to write assets_manifest.json", error))?;

    let assets_bundle = if embed {
        let bundle_path = output_directory.join("assets.cjpk");
        let bytes = generate_assets_bundle_binary(assets)?;
        fs::write(&bundle_path, bytes)
            .map_err(|error| CliError::io("failed to write assets.cjpk", error))?;
        Some(bundle_path)
    } else {
        None
    };
    Ok((assets_manifest, assets_bundle))
}

/// Writes the `.desktop` entry and `packaging/` (`Info.plist`, Windows `.manifest`); returns the
/// `.desktop` path.
fn write_packaging_metadata(
    manifest: &CujuManifest,
    output_directory: &Path,
    executable: &Path,
    executable_stem: &str,
) -> Result<PathBuf, CliError> {
    let desktop_file = output_directory.join(format!("{}.desktop", manifest.app.app_id));
    let desktop_content = generate_desktop_entry(
        manifest,
        &executable.to_string_lossy(),
        manifest.app.icon.as_deref(),
    );
    fs::write(&desktop_file, desktop_content)
        .map_err(|error| CliError::io("failed to write .desktop file", error))?;

    let packaging_directory = output_directory.join("packaging");
    fs::create_dir_all(&packaging_directory).map_err(|error| {
        CliError::io(
            format!("failed to create {}", packaging_directory.display()),
            error,
        )
    })?;
    fs::write(
        packaging_directory.join("Info.plist"),
        generate_macos_info_plist(manifest, executable_stem),
    )
    .map_err(|error| CliError::io("failed to write packaging/Info.plist", error))?;
    fs::write(
        packaging_directory.join(format!("{executable_stem}.exe.manifest")),
        generate_windows_manifest(manifest),
    )
    .map_err(|error| CliError::io("failed to write Windows .manifest", error))?;
    Ok(desktop_file)
}

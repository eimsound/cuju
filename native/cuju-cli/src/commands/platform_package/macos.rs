//! macOS (`--target macos`) `.app` bundle generator and cross-staging helper.

use std::fs;
use std::path::{Path, PathBuf};

use crate::cli::{BuildArgs, BuildTarget, RUST_TARGET_MACOS_X86_64};
use crate::codegen::{ScannedAsset, generate_macos_info_plist};
use crate::error::CliError;
use crate::manifest::{CleverManifest, CujuManifest, sanitize_clever_package_name};

use super::sanitize::{
    escape_json_string, escape_shell_single_quoted, sanitize_apple_bundle_identifier,
    sanitize_bundle_filename,
};
use super::{
    PackageHostLinkage, PlatformPackageSummary, ResolvedScriptRoots,
    bridge_library_name_for_target, host_library_name_for_target,
    render_posix_script_root_preamble, resolve_script_roots, write_executable_script,
    write_text_file,
};

/// Generates a standard macOS `.app` bundle layout under `output_directory`
/// (`<AppName>.app/Contents/{Info.plist,MacOS,Frameworks,Resources}`), a `package_manifest.json`,
/// and an executable `build_macos.sh` staging script. When run on macOS, also compiles and
/// populates the native binary and `libcuju_host.dylib`.
pub(crate) fn package_macos(
    project_directory: &Path,
    output_directory: &Path,
    manifest: &CujuManifest,
    clever_manifest: &CleverManifest,
    scanned_assets: &[ScannedAsset],
    arguments: &BuildArgs,
) -> Result<
    (
        PathBuf,
        PathBuf,
        PathBuf,
        Option<PathBuf>,
        PlatformPackageSummary,
    ),
    CliError,
> {
    let default_macos_target_triple = BuildTarget::Macos.primary_rust_target_triple();
    let host_library_name = host_library_name_for_target(BuildTarget::Macos)?;
    let bridge_library_name = bridge_library_name_for_target(BuildTarget::Macos)?;
    let script_roots = resolve_script_roots(project_directory, clever_manifest);
    let executable_stem = sanitize_clever_package_name(&manifest.app.name);
    let bundle_name = sanitize_bundle_filename(&manifest.app.name);
    let bundle_identifier =
        sanitize_apple_bundle_identifier(&manifest.app.app_id, &manifest.app.name);
    let profile = if arguments.release {
        "release"
    } else {
        "debug"
    };

    let bundle_directory = output_directory.join(format!("{bundle_name}.app"));
    let contents_directory = bundle_directory.join("Contents");
    let macos_directory = contents_directory.join("MacOS");
    let frameworks_directory = contents_directory.join("Frameworks");
    let resources_directory = contents_directory.join("Resources");

    for directory in [
        &macos_directory,
        &frameworks_directory,
        &resources_directory,
    ] {
        fs::create_dir_all(directory).map_err(|error| {
            CliError::io(format!("failed to create {}", directory.display()), error)
        })?;
    }

    // 1. Write `Contents/Info.plist` using sanitized bundle identifier and XML-escaped fields
    let mut plist_manifest = manifest.clone();
    plist_manifest.app.app_id = bundle_identifier.clone();
    let info_plist_path = contents_directory.join("Info.plist");
    write_text_file(
        &info_plist_path,
        &generate_macos_info_plist(&plist_manifest, &executable_stem),
    )?;

    // 2. Copy assets and write assets metadata into `Contents/Resources/`
    crate::commands::build::copy_assets(scanned_assets, &resources_directory.join("assets"))?;
    let (assets_manifest, assets_bundle) = crate::commands::build::write_assets_metadata(
        scanned_assets,
        &resources_directory,
        manifest.assets.embed,
    )?;

    // 3. Optionally build natively when running on macOS
    let (staged_only, executable_path, bundled_host_library) = compile_macos_native_if_host(
        project_directory,
        &macos_directory,
        &frameworks_directory,
        manifest,
        clever_manifest,
        &executable_stem,
        host_library_name,
        arguments.release,
    )?;

    if staged_only {
        let frameworks_placeholder = frameworks_directory.join(".gitkeep");
        write_text_file(
            &frameworks_placeholder,
            &format!("# Place {host_library_name} here via ./build_macos.sh\n"),
        )?;
    }

    // 4. Write `package_manifest.json`
    let package_manifest_path = output_directory.join("package_manifest.json");
    let bundle_relative_path = format!("{bundle_name}.app");
    let package_manifest_json = render_macos_package_manifest_json(
        manifest,
        default_macos_target_triple,
        &bundle_identifier,
        &bundle_relative_path,
        &executable_stem,
        profile,
        host_library_name,
        bridge_library_name,
        staged_only,
    );
    write_text_file(&package_manifest_path, &package_manifest_json)?;

    // 5. Write executable `build_macos.sh`
    let helper_script_path = output_directory.join("build_macos.sh");
    let helper_script_source = render_macos_build_script(
        manifest,
        default_macos_target_triple,
        &script_roots,
        &bundle_relative_path,
        &executable_stem,
        host_library_name,
        bridge_library_name,
        arguments.release,
    );
    write_executable_script(&helper_script_path, &helper_script_source)?;

    let mut generated_files = vec![
        info_plist_path,
        package_manifest_path,
        helper_script_path.clone(),
        assets_manifest.clone(),
    ];
    if let Some(bundle) = &assets_bundle {
        generated_files.push(bundle.clone());
    }
    if !staged_only {
        generated_files.push(executable_path.clone());
        generated_files.push(bundled_host_library.clone());
    }

    let package_summary = PlatformPackageSummary {
        target: BuildTarget::Macos,
        target_triple: default_macos_target_triple.to_owned(),
        staged_only,
        host_linkage: PackageHostLinkage::DynamicHost {
            host_library_name: host_library_name.to_owned(),
            bridge_library_name: bridge_library_name.to_owned(),
        },
        helper_script: helper_script_path,
        generated_files,
    };

    Ok((
        executable_path,
        bundled_host_library,
        assets_manifest,
        assets_bundle,
        package_summary,
    ))
}

#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments)]
fn compile_macos_native_if_host(
    project_directory: &Path,
    macos_directory: &Path,
    frameworks_directory: &Path,
    manifest: &CujuManifest,
    clever_manifest: &CleverManifest,
    executable_stem: &str,
    host_library_name: &str,
    release: bool,
) -> Result<(bool, PathBuf, PathBuf), CliError> {
    let resolved =
        crate::codegen::resolve_native_entry(project_directory, manifest, clever_manifest)?;
    let bridge_artifacts = crate::commands::host_lib::DynamicBridgeArtifacts::resolve(
        project_directory,
        clever_manifest,
        release,
        &crate::commands::clever::ProcessLinuxSystemLibraryEnvironment,
    )?;
    let source_host_library = &bridge_artifacts.host_library;
    let executable_path = macos_directory.join(executable_stem);
    crate::commands::clever::compile_clever_native_executable(
        project_directory,
        &resolved.entry_file,
        &bridge_artifacts.link_inputs,
        &executable_path,
        release,
    )?;
    let host_library_destination = frameworks_directory.join(host_library_name);
    if *source_host_library != host_library_destination {
        fs::copy(source_host_library, &host_library_destination).map_err(|error| {
            CliError::io(
                format!(
                    "failed to copy {} to {}",
                    source_host_library.display(),
                    host_library_destination.display()
                ),
                error,
            )
        })?;
    }
    Ok((false, executable_path, host_library_destination))
}

#[cfg(not(target_os = "macos"))]
#[allow(clippy::too_many_arguments)]
fn compile_macos_native_if_host(
    _project_directory: &Path,
    macos_directory: &Path,
    frameworks_directory: &Path,
    _manifest: &CujuManifest,
    _clever_manifest: &CleverManifest,
    executable_stem: &str,
    host_library_name: &str,
    _release: bool,
) -> Result<(bool, PathBuf, PathBuf), CliError> {
    Ok((
        true,
        macos_directory.join(executable_stem),
        frameworks_directory.join(host_library_name),
    ))
}

#[allow(clippy::too_many_arguments)]
fn render_macos_package_manifest_json(
    manifest: &CujuManifest,
    default_macos_target_triple: &str,
    bundle_identifier: &str,
    bundle_relative_path: &str,
    executable_stem: &str,
    profile: &str,
    host_library_name: &str,
    bridge_library_name: &str,
    staged_only: bool,
) -> String {
    format!(
        "{{\n  \"target\": \"macos\",\n  \"target_triple\": \"{}\",\n  \"supported_target_triples\": [\n    \"{}\",\n    \"{}\"\n  ],\n  \"profile\": \"{}\",\n  \"staged_only\": {},\n  \"app_name\": \"{}\",\n  \"bundle_identifier\": \"{}\",\n  \"bundle_path\": \"{}\",\n  \"version\": \"{}\",\n  \"title\": \"{}\",\n  \"entry_source\": \"{}\",\n  \"executable\": \"Contents/MacOS/{}\",\n  \"host_library\": \"Contents/Frameworks/{}\",\n  \"host_bridge_library\": \"{}\",\n  \"host_library_loading\": {{\n    \"bundle_relative_path\": \"Contents/Frameworks/{}\",\n    \"bridge_search_path\": \"<exe_dir>/../Frameworks/{}\",\n    \"rpath\": \"@executable_path/../Frameworks\",\n    \"runtime_override_env\": \"{}\"\n  }}\n}}\n",
        escape_json_string(default_macos_target_triple),
        escape_json_string(default_macos_target_triple),
        escape_json_string(RUST_TARGET_MACOS_X86_64),
        escape_json_string(profile),
        staged_only,
        escape_json_string(&manifest.app.name),
        escape_json_string(bundle_identifier),
        escape_json_string(bundle_relative_path),
        escape_json_string(&manifest.app.version),
        escape_json_string(&manifest.app.title),
        escape_json_string(&manifest.app.entry),
        escape_json_string(executable_stem),
        escape_json_string(host_library_name),
        escape_json_string(bridge_library_name),
        escape_json_string(host_library_name),
        escape_json_string(host_library_name),
        escape_json_string(cuju_host_abi::CUJU_HOST_LIB_ENV),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_macos_build_script(
    manifest: &CujuManifest,
    default_macos_target_triple: &str,
    script_roots: &ResolvedScriptRoots,
    bundle_relative_path: &str,
    executable_stem: &str,
    host_library_name: &str,
    bridge_library_name: &str,
    release: bool,
) -> String {
    let cargo_profile_flag = if release { "--release" } else { "" };
    let cargo_profile_folder = if release { "release" } else { "debug" };
    let clever_release_flag = if release { "--release" } else { "--dev" };

    let root_preamble = render_posix_script_root_preamble(script_roots);
    let bundle_quoted = escape_shell_single_quoted(bundle_relative_path);
    let executable_quoted = escape_shell_single_quoted(executable_stem);
    let entry_quoted = escape_shell_single_quoted(&manifest.app.entry);
    let host_library_quoted = escape_shell_single_quoted(host_library_name);
    let bridge_library_quoted = escape_shell_single_quoted(bridge_library_name);
    let default_target_quoted = escape_shell_single_quoted(default_macos_target_triple);
    let host_lib_env = cuju_host_abi::CUJU_HOST_LIB_ENV;

    format!(
        r#"#!/usr/bin/env bash
# Auto-generated by cuju build (target macos)
#
# Runtime dylib resolution:
# - Contents/Frameworks/{host_library_name} is resolved automatically by cuju-host-bridge via
#   <exe_dir>/../Frameworks/{host_library_name} AND via the @executable_path/../Frameworks rpath
#   added with install_name_tool below.
# - Set {host_lib_env} at runtime to explicitly override the loaded host library path.
# - Set MACOS_RUST_TARGET={RUST_TARGET_MACOS_X86_64} to target Intel Macs (default: {default_macos_target_triple}).
set -euo pipefail

SCRIPT_DIRECTORY="$(cd "$(dirname "$0")" && pwd)"
{root_preamble}

DEFAULT_MACOS_RUST_TARGET={default_target_quoted}
TARGET_TRIPLE="${{MACOS_RUST_TARGET:-$DEFAULT_MACOS_RUST_TARGET}}"
BUNDLE_PATH="$SCRIPT_DIRECTORY/"{bundle_quoted}
EXECUTABLE_NAME={executable_quoted}
HOST_LIBRARY_NAME={host_library_quoted}
BRIDGE_LIBRARY_NAME={bridge_library_quoted}
ENTRY_SOURCE="$CUJU_PROJECT_ROOT/"{entry_quoted}

if [ ! -f "$ENTRY_SOURCE" ]; then
    echo "error: Clever entrypoint not found: $ENTRY_SOURCE" >&2
    exit 1
fi

echo "Building Cuju host runtime for $TARGET_TRIPLE ({cargo_profile_folder})..."
cargo build {cargo_profile_flag} --target "$TARGET_TRIPLE" --manifest-path "$CUJU_NATIVE_ROOT/Cargo.toml" -p cuju-host
cargo build {cargo_profile_flag} --target "$TARGET_TRIPLE" --manifest-path "$CUJU_NATIVE_ROOT/cuju-host-bridge/Cargo.toml"

BRIDGE_PATH="$CUJU_NATIVE_ROOT/cuju-host-bridge/target/$TARGET_TRIPLE/{cargo_profile_folder}/$BRIDGE_LIBRARY_NAME"
HOST_LIBRARY_PATH="$CUJU_NATIVE_ROOT/target/$TARGET_TRIPLE/{cargo_profile_folder}/$HOST_LIBRARY_NAME"
EXECUTABLE_OUTPUT="$BUNDLE_PATH/Contents/MacOS/$EXECUTABLE_NAME"
FRAMEWORKS_OUTPUT="$BUNDLE_PATH/Contents/Frameworks/$HOST_LIBRARY_NAME"

if [ ! -f "$BRIDGE_PATH" ]; then
    echo "error: expected host bridge archive was not produced: $BRIDGE_PATH" >&2
    exit 1
fi
if [ ! -f "$HOST_LIBRARY_PATH" ]; then
    echo "error: expected host library was not produced: $HOST_LIBRARY_PATH" >&2
    exit 1
fi

echo "Compiling Clever entrypoint $ENTRY_SOURCE -> $EXECUTABLE_OUTPUT..."
clever c --exe --split-units {clever_release_flag} --caps=host --link "$BRIDGE_PATH" "$ENTRY_SOURCE" -o "$EXECUTABLE_OUTPUT"

cp -f "$HOST_LIBRARY_PATH" "$FRAMEWORKS_OUTPUT"
install_name_tool -id "@rpath/$HOST_LIBRARY_NAME" "$FRAMEWORKS_OUTPUT"
install_name_tool -add_rpath "@executable_path/../Frameworks" "$EXECUTABLE_OUTPUT" || true
codesign --force --deep --sign - "$BUNDLE_PATH"

echo "macOS app bundle ready: $BUNDLE_PATH"
"#
    )
}

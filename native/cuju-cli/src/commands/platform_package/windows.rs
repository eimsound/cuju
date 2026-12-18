//! Windows (`--target windows`) packaging and cross-staging generator.

use std::fs;
use std::path::{Path, PathBuf};

use crate::cli::{BuildArgs, BuildTarget};
use crate::codegen::{ScannedAsset, generate_windows_manifest};
use crate::error::CliError;
use crate::manifest::{CleverManifest, CujuManifest, sanitize_clever_package_name};

use super::sanitize::{escape_json_string, escape_powershell_single_quoted};
use super::{
    PackageHostLinkage, PlatformPackageSummary, ResolvedScriptRoots,
    bridge_library_name_for_target, host_library_name_for_target, resolve_script_roots,
    write_text_file,
};

/// Stages Windows packaging artifacts (`<app>.exe.manifest`, `package_manifest.json`,
/// `build_windows.ps1`, assets) and, when invoked on a Windows host, also compiles the native
/// `.exe` and bundles `cuju_host.dll`.
pub(crate) fn package_windows(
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
    let windows_target_triple = BuildTarget::Windows.primary_rust_target_triple();
    let host_library_name = host_library_name_for_target(BuildTarget::Windows)?;
    let bridge_library_name = bridge_library_name_for_target(BuildTarget::Windows)?;
    let script_roots = resolve_script_roots(project_directory, clever_manifest);
    let executable_stem = sanitize_clever_package_name(&manifest.app.name);
    let executable_filename = format!("{executable_stem}.exe");
    let manifest_filename = format!("{executable_stem}.exe.manifest");
    let profile = if arguments.release {
        "release"
    } else {
        "debug"
    };

    // 1. Copy assets & emit assets_manifest.json (and optional assets.cjpk)
    crate::commands::build::copy_assets(scanned_assets, &output_directory.join("assets"))?;
    let (assets_manifest, assets_bundle) = crate::commands::build::write_assets_metadata(
        scanned_assets,
        output_directory,
        manifest.assets.embed,
    )?;

    // 2. Write `<output_directory>/<executable_stem>.exe.manifest`
    let manifest_path = output_directory.join(&manifest_filename);
    write_text_file(&manifest_path, &generate_windows_manifest(manifest))?;

    // 3. Optionally build natively when running on Windows
    let (staged_only, executable_path, bundled_host_library) = compile_windows_native_if_host(
        project_directory,
        output_directory,
        manifest,
        clever_manifest,
        &executable_filename,
        host_library_name,
        arguments.release,
    )?;

    // 4. Write `package_manifest.json`
    let package_manifest_path = output_directory.join("package_manifest.json");
    let package_manifest_json = render_windows_package_manifest_json(
        manifest,
        windows_target_triple,
        profile,
        &executable_filename,
        &manifest_filename,
        host_library_name,
        bridge_library_name,
        staged_only,
    );
    write_text_file(&package_manifest_path, &package_manifest_json)?;

    // 5. Write `build_windows.ps1`
    let helper_script_path = output_directory.join("build_windows.ps1");
    let helper_script_source = render_windows_build_script(
        manifest,
        windows_target_triple,
        &script_roots,
        &executable_filename,
        &manifest_filename,
        host_library_name,
        bridge_library_name,
        arguments.release,
    );
    write_text_file(&helper_script_path, &helper_script_source)?;

    let mut generated_files = vec![
        manifest_path.clone(),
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
        target: BuildTarget::Windows,
        target_triple: windows_target_triple.to_owned(),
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

#[cfg(target_os = "windows")]
fn compile_windows_native_if_host(
    project_directory: &Path,
    output_directory: &Path,
    manifest: &CujuManifest,
    clever_manifest: &CleverManifest,
    executable_filename: &str,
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
    let executable_path = output_directory.join(executable_filename);
    crate::commands::clever::compile_clever_native_executable(
        project_directory,
        &resolved.entry_file,
        &bridge_artifacts.link_inputs,
        &executable_path,
        release,
    )?;
    let host_library_destination = output_directory.join(host_library_name);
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

#[cfg(not(target_os = "windows"))]
fn compile_windows_native_if_host(
    _project_directory: &Path,
    output_directory: &Path,
    _manifest: &CujuManifest,
    _clever_manifest: &CleverManifest,
    executable_filename: &str,
    host_library_name: &str,
    _release: bool,
) -> Result<(bool, PathBuf, PathBuf), CliError> {
    let _ = fs::metadata(output_directory);
    Ok((
        true,
        output_directory.join(executable_filename),
        output_directory.join(host_library_name),
    ))
}

#[allow(clippy::too_many_arguments)]
fn render_windows_package_manifest_json(
    manifest: &CujuManifest,
    windows_target_triple: &str,
    profile: &str,
    executable_filename: &str,
    manifest_filename: &str,
    host_library_name: &str,
    bridge_library_name: &str,
    staged_only: bool,
) -> String {
    format!(
        "{{\n  \"target\": \"windows\",\n  \"target_triple\": \"{}\",\n  \"profile\": \"{}\",\n  \"staged_only\": {},\n  \"app_name\": \"{}\",\n  \"app_id\": \"{}\",\n  \"version\": \"{}\",\n  \"title\": \"{}\",\n  \"entry_source\": \"{}\",\n  \"executable\": \"{}\",\n  \"application_manifest\": \"{}\",\n  \"host_library\": \"{}\",\n  \"host_bridge_library\": \"{}\",\n  \"assets_manifest\": \"assets_manifest.json\"\n}}\n",
        escape_json_string(windows_target_triple),
        escape_json_string(profile),
        staged_only,
        escape_json_string(&manifest.app.name),
        escape_json_string(&manifest.app.app_id),
        escape_json_string(&manifest.app.version),
        escape_json_string(&manifest.app.title),
        escape_json_string(&manifest.app.entry),
        escape_json_string(executable_filename),
        escape_json_string(manifest_filename),
        escape_json_string(host_library_name),
        escape_json_string(bridge_library_name),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_windows_build_script(
    manifest: &CujuManifest,
    windows_target_triple: &str,
    script_roots: &ResolvedScriptRoots,
    executable_filename: &str,
    manifest_filename: &str,
    host_library_name: &str,
    bridge_library_name: &str,
    release: bool,
) -> String {
    let cargo_profile_flag = if release { "--release" } else { "" };
    let cargo_profile_folder = if release { "release" } else { "debug" };
    let clever_release_flag = if release { "--release" } else { "--dev" };

    let project_root_quoted =
        escape_powershell_single_quoted(&script_roots.project_root.to_string_lossy());
    let native_root_quoted = match &script_roots.cuju_native_root {
        Some(path) => escape_powershell_single_quoted(&path.to_string_lossy()),
        None => String::from("''"),
    };
    let entry_quoted = escape_powershell_single_quoted(&manifest.app.entry);
    let executable_quoted = escape_powershell_single_quoted(executable_filename);
    let manifest_quoted = escape_powershell_single_quoted(manifest_filename);
    let host_library_quoted = escape_powershell_single_quoted(host_library_name);
    let bridge_library_quoted = escape_powershell_single_quoted(bridge_library_name);
    let target_triple_quoted = escape_powershell_single_quoted(windows_target_triple);

    format!(
        r#"# Auto-generated by cuju build (target windows)
# Run from a Visual Studio x64 Native Tools PowerShell prompt on Windows.
param(
    [string]$ProjectRoot = $(if ($env:CUJU_PROJECT_ROOT) {{ $env:CUJU_PROJECT_ROOT }} else {{ {project_root_quoted} }}),
    [string]$CujuNativeRoot = $(if ($env:CUJU_NATIVE_ROOT) {{ $env:CUJU_NATIVE_ROOT }} else {{ {native_root_quoted} }})
)

$ErrorActionPreference = 'Stop'

if (-not $ProjectRoot -or -not (Test-Path -Path $ProjectRoot -PathType Container)) {{
    throw "CUJU_PROJECT_ROOT directory does not exist: $ProjectRoot"
}}
if (-not $CujuNativeRoot -or -not (Test-Path -Path (Join-Path $CujuNativeRoot 'Cargo.toml') -PathType Leaf)) {{
    throw "CUJU_NATIVE_ROOT must point to the Cuju native/ workspace containing Cargo.toml (pass -CujuNativeRoot or set `$env:CUJU_NATIVE_ROOT)."
}}

$TargetTriple = {target_triple_quoted}
$ExecutableName = {executable_quoted}
$ManifestName = {manifest_quoted}
$HostLibraryName = {host_library_quoted}
$BridgeLibraryName = {bridge_library_quoted}
$EntrySource = Join-Path $ProjectRoot {entry_quoted}
$OutputDirectory = $PSScriptRoot

if (-not (Test-Path -Path $EntrySource -PathType Leaf)) {{
    throw "Clever entrypoint not found: $EntrySource"
}}

Write-Host "Building Cuju host runtime for $TargetTriple ({cargo_profile_folder})..."
cargo build {cargo_profile_flag} --target $TargetTriple --manifest-path (Join-Path $CujuNativeRoot 'Cargo.toml') -p cuju-host
cargo build {cargo_profile_flag} --target $TargetTriple --manifest-path (Join-Path $CujuNativeRoot 'cuju-host-bridge\Cargo.toml')

$BridgePath = Join-Path $CujuNativeRoot "cuju-host-bridge\target\$TargetTriple\{cargo_profile_folder}\$BridgeLibraryName"
$HostLibraryPath = Join-Path $CujuNativeRoot "target\$TargetTriple\{cargo_profile_folder}\$HostLibraryName"
$ExecutablePath = Join-Path $OutputDirectory $ExecutableName
$ManifestPath = Join-Path $OutputDirectory $ManifestName

if (-not (Test-Path -Path $BridgePath -PathType Leaf)) {{
    throw "Expected host bridge library was not produced: $BridgePath"
}}
if (-not (Test-Path -Path $HostLibraryPath -PathType Leaf)) {{
    throw "Expected host library was not produced: $HostLibraryPath"
}}

Write-Host "Compiling Clever entrypoint $EntrySource -> $ExecutablePath..."
clever c --exe --split-units {clever_release_flag} --caps=host --link $BridgePath $EntrySource -o $ExecutablePath

Copy-Item -Force $HostLibraryPath (Join-Path $OutputDirectory $HostLibraryName)

if (Get-Command mt.exe -ErrorAction SilentlyContinue) {{
    Write-Host "Embedding application manifest $ManifestPath..."
    mt.exe -nologo -manifest $ManifestPath -outputresource:"$ExecutablePath;1"
}} else {{
    Write-Warning "mt.exe not found on PATH; keeping side-by-side manifest $ManifestName."
}}

Write-Host "Windows package ready in $OutputDirectory"
"#
    )
}

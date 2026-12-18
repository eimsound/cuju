//! `cuju doctor`: probes the toolchain, runtime libraries, and the project manifest.

use std::env;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::DoctorArgs;
use crate::error::CliError;
use crate::i18n_tool::{I18nToolSource, find_executable_in_path, resolve_clever_i18n_generator};
use crate::manifest::{CleverManifest, CujuManifest};
use crate::web_build::probe_web_doctor_checks;

use super::clever::clever_binary;
use super::doctor_platforms::{
    PlatformReadinessReport, build_cross_platform_checks, evaluate_cross_platform_readiness,
    format_platform_readiness_section, probe_cross_platform_environment,
};
use super::host_lib::{
    resolve_cuju_host_bridge_lib, resolve_cuju_host_bridge_lib_default, resolve_cuju_host_lib,
    resolve_cuju_host_lib_default, resolve_cuju_host_static_lib,
    resolve_cuju_host_static_lib_default,
};
use super::hot_reload::{HotReloadToolLookup, locate_clever_hot_reload_from_environment};

/// Single diagnostic check item produced by `cuju doctor`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoctorCheck {
    pub name: String,
    pub passed: bool,
    /// Only some workflows need what this check looks for (its `detail` says which), so a failed
    /// optional check is listed as `[OPT]` rather than `[WARN]`.
    pub optional: bool,
    pub detail: String,
}

impl DoctorCheck {
    /// The report tag: `[OK]`, `[WARN]` for a failed required check, `[OPT]` for a failed
    /// optional one.
    pub fn status_tag(&self) -> &'static str {
        match (self.passed, self.optional) {
            (true, _) => "[OK]  ",
            (false, false) => "[WARN]",
            (false, true) => "[OPT] ",
        }
    }
}

/// Structured status report produced by `cuju doctor`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoctorReport {
    pub checks: Vec<DoctorCheck>,
    pub platforms: Vec<PlatformReadinessReport>,
}

impl fmt::Display for DoctorReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(formatter, "cuju doctor report:")?;
        for check in &self.checks {
            writeln!(
                formatter,
                "  {} {:<18} {}",
                check.status_tag(),
                check.name,
                check.detail
            )?;
        }
        if self
            .checks
            .iter()
            .any(|check| check.optional && !check.passed)
        {
            writeln!(
                formatter,
                "  [OPT] marks optional components that are unavailable; only the workflows named in their detail need them."
            )?;
        }
        write!(
            formatter,
            "{}",
            format_platform_readiness_section(&self.platforms)
        )?;
        Ok(())
    }
}

/// Probes host toolchain (`clever`, `clang`/`cc`, `wayland-scanner`), runtime libraries
/// (`libvulkan.so.1`, `WAYLAND_DISPLAY`), cross-platform Rust targets & SDKs (Linux, Windows,
/// macOS, Android, iOS, Web), `cuju.toml`, and `clever-i18n` auto-discovery.
pub fn cmd_doctor(arguments: &DoctorArgs) -> DoctorReport {
    let mut checks = Vec::new();
    let path_environment = env::var_os("PATH");

    // 1. `clever`
    checks.push(probe_clever(&arguments.project_directory));

    // 1b. `clever-hot-reload`
    checks.push(probe_clever_hot_reload());

    // 1c. `cuju-host` static archive (single binary), static bridge, and dynamic host library
    //     (hot reload); names from `cuju_host_abi`
    checks.extend(probe_cuju_host(&arguments.project_directory));

    // 2. `clang` / `cc`
    checks.push(probe_cc(path_environment.as_deref()));

    // 3. `wayland-scanner`
    let wayland_scanner_check =
        probe_tool_version("wayland-scanner", "wayland-scanner", &["--version"]);
    let has_wayland_scanner = wayland_scanner_check.passed;
    checks.push(wayland_scanner_check);

    // 4. `libvulkan.so.1`
    let vulkan_check = probe_libvulkan();
    let has_linux_vulkan = vulkan_check.passed;
    checks.push(vulkan_check);

    // 5. `WAYLAND_DISPLAY`
    checks.push(probe_wayland_display());

    // 5b. Web target toolchain diagnostics (clang --target=wasm32, wasm-ld, web/src runtime)
    let web_checks = probe_web_doctor_checks(&arguments.project_directory);
    let has_wasm_clang = web_checks
        .iter()
        .any(|item| item.name == "web-clang" && item.passed);
    let has_wasm_ld = web_checks
        .iter()
        .any(|item| item.name == "wasm-ld" && item.passed);
    let has_web_runtime = web_checks
        .iter()
        .any(|item| item.name == "web-runtime" && item.passed);
    checks.extend(web_checks);

    // 5c. Cross-platform Rust targets & SDK probes (Linux, Windows, macOS, Android, iOS, Web)
    let cross_snapshot = probe_cross_platform_environment(
        path_environment.as_deref(),
        has_wasm_clang,
        has_wasm_ld,
        has_web_runtime,
        has_linux_vulkan,
        has_wayland_scanner,
    );
    checks.extend(build_cross_platform_checks(&cross_snapshot));
    let platforms = evaluate_cross_platform_readiness(&cross_snapshot);

    // 6. `cuju.toml` & 7. `clever-i18n`
    checks.extend(probe_project_manifest(
        &arguments.project_directory,
        path_environment.as_deref(),
    ));

    DoctorReport { checks, platforms }
}

fn check(name: &str, passed: bool, detail: impl Into<String>) -> DoctorCheck {
    DoctorCheck {
        name: name.to_owned(),
        passed,
        optional: false,
        detail: detail.into(),
    }
}

fn optional_check(name: &str, passed: bool, detail: impl Into<String>) -> DoctorCheck {
    DoctorCheck {
        optional: true,
        ..check(name, passed, detail)
    }
}

/// What a host artifact is used for on this OS, when only some workflows need it.
struct HostArtifactUse {
    name: &'static str,
    override_env: &'static str,
    /// `Some(purpose)` when the artifact is optional on this OS.
    optional_purpose: Option<&'static str>,
}

/// `found (<path>)` when a host artifact was located, the lookup error otherwise. A missing
/// optional artifact is `[OPT]`; a missing required one, or any artifact whose override
/// environment variable is set but wrong, is `[WARN]`.
fn located_check(artifact: &HostArtifactUse, located: Result<PathBuf, CliError>) -> DoctorCheck {
    match located {
        Ok(path) => check(artifact.name, true, format!("found ({})", path.display())),
        Err(error) if override_is_set(artifact.override_env) => {
            check(artifact.name, false, error.to_string())
        }
        Err(error) => match artifact.optional_purpose {
            Some(purpose) => optional_check(
                artifact.name,
                false,
                format!("{error}; optional: {purpose}"),
            ),
            None => check(
                artifact.name,
                false,
                format!(
                    "{error}; `cuju dev` and `cuju build` run that build themselves when the project's Cuju dependency is a checkout"
                ),
            ),
        },
    }
}

fn override_is_set(variable: &str) -> bool {
    env::var_os(variable).is_some_and(|value| !value.to_string_lossy().trim().is_empty())
}

/// Found: `--version` must work. Not found: optional, since `cuju dev` then runs without hot
/// reload. A `CUJU_HOT_RELOAD_BIN` naming a missing file fails, as `cuju dev` does.
fn probe_clever_hot_reload() -> DoctorCheck {
    match locate_clever_hot_reload_from_environment() {
        HotReloadToolLookup::Found(path) => {
            probe_tool_version("clever-hot-reload", &path.to_string_lossy(), &["--version"])
        }
        HotReloadToolLookup::NotFound { sibling_build } => optional_check(
            "clever-hot-reload",
            false,
            format!(
                "not found; optional: `cuju dev` runs the app without hot reload (to enable it, {})",
                HotReloadToolLookup::install_guidance(sibling_build.as_deref())
            ),
        ),
        HotReloadToolLookup::InvalidOverride(error) => {
            check("clever-hot-reload", false, error.to_string())
        }
    }
}

/// Locates `libcuju_host.a`, `libcuju_host_bridge.a`, and `libcuju_host.so` through the project's
/// `clever.toml` when it has one, through the defaults otherwise.
///
/// On Linux native executables are single binaries linking `libcuju_host.a`, so only hot reload
/// uses the bridge and the dynamic host library; elsewhere executables use the bridge, so the
/// static archive is the optional one.
fn probe_cuju_host(project_directory: &Path) -> [DoctorCheck; 3] {
    let maybe_clever = CleverManifest::load_from_project(project_directory).ok();
    let static_library_result = match &maybe_clever {
        Some(clever_manifest) => {
            resolve_cuju_host_static_lib(project_directory, clever_manifest, false)
        }
        None => resolve_cuju_host_static_lib_default(),
    };
    let bridge_result = match &maybe_clever {
        Some(clever_manifest) => {
            resolve_cuju_host_bridge_lib(project_directory, clever_manifest, false)
        }
        None => resolve_cuju_host_bridge_lib_default(),
    };
    let host_library_result = match &maybe_clever {
        Some(clever_manifest) => resolve_cuju_host_lib(project_directory, clever_manifest, false),
        None => resolve_cuju_host_lib_default(),
    };
    let host_library_label = cuju_host_abi::host_library_name_for_os(std::env::consts::OS)
        .unwrap_or(cuju_host_abi::CUJU_HOST_LIB_NAME);
    let static_library_label = cuju_host_abi::host_static_library_name_for_os(std::env::consts::OS)
        .unwrap_or(cuju_host_abi::CUJU_HOST_STATIC_LIB_NAME);
    let single_binary_host = cfg!(target_os = "linux");
    let hot_reload_only = "only `cuju dev` hot reload uses it on Linux, and builds it from a Cuju checkout when missing";
    [
        located_check(
            &HostArtifactUse {
                name: static_library_label,
                override_env: cuju_host_abi::CUJU_HOST_STATIC_LIB_ENV,
                optional_purpose: (!single_binary_host)
                    .then_some("only Linux single-binary executables link it"),
            },
            static_library_result,
        ),
        located_check(
            &HostArtifactUse {
                name: "cuju-host-bridge",
                override_env: cuju_host_abi::CUJU_HOST_BRIDGE_LIB_ENV,
                optional_purpose: single_binary_host.then_some(hot_reload_only),
            },
            bridge_result,
        ),
        located_check(
            &HostArtifactUse {
                name: host_library_label,
                override_env: cuju_host_abi::CUJU_HOST_LIB_ENV,
                optional_purpose: single_binary_host.then_some(hot_reload_only),
            },
            host_library_result,
        ),
    ]
}

/// `CUJU_CC`, else `clang` when it is on `PATH`, else `cc`.
fn probe_cc(path_environment: Option<&OsStr>) -> DoctorCheck {
    let compiler_binary = env::var("CUJU_CC").unwrap_or_else(|_| {
        if find_executable_in_path("clang", path_environment).is_some() {
            String::from("clang")
        } else {
            String::from("cc")
        }
    });
    probe_tool_version("cc", &compiler_binary, &["--version"])
}

fn probe_wayland_display() -> DoctorCheck {
    match env::var("WAYLAND_DISPLAY") {
        Ok(value) if !value.trim().is_empty() => {
            check("WAYLAND_DISPLAY", true, format!("set (`{value}`)"))
        }
        _ => optional_check(
            "WAYLAND_DISPLAY",
            false,
            "unset; optional: interactive Wayland windows require a Wayland compositor (--headless still works)",
        ),
    }
}

/// The `cuju.toml` and `clever-i18n` checks.
fn probe_project_manifest(
    project_directory: &Path,
    path_environment: Option<&OsStr>,
) -> [DoctorCheck; 2] {
    let manifest_path = project_directory.join("cuju.toml");
    if !manifest_path.is_file() {
        return [
            check(
                "cuju.toml",
                true,
                format!("not in a Cuju project (no {})", manifest_path.display()),
            ),
            probe_clever_i18n_outside_project(path_environment),
        ];
    }
    match CujuManifest::load(&manifest_path) {
        Ok(manifest) => [
            check(
                "cuju.toml",
                true,
                format!(
                    "valid (name=`{}`, app_id=`{}`, version=`{}`, entry=`{}`)",
                    manifest.app.name,
                    manifest.app.app_id,
                    manifest.app.version,
                    manifest.app.entry
                ),
            ),
            probe_clever_i18n(project_directory, &manifest),
        ],
        Err(error) => [
            check("cuju.toml", false, error.to_string()),
            check("clever-i18n", false, "skipped due to invalid cuju.toml"),
        ],
    }
}

fn probe_clever_i18n(project_directory: &Path, manifest: &CujuManifest) -> DoctorCheck {
    if !manifest.i18n.enabled {
        return check("clever-i18n", true, "not needed ([i18n].enabled = false)");
    }
    match resolve_clever_i18n_generator(project_directory, manifest) {
        Ok(resolved) => {
            let location = match (&resolved.binary_path, &resolved.source) {
                (Some(path), _) => path.display().to_string(),
                (None, I18nToolSource::DependencyCargoSource { package_root }) => {
                    package_root.display().to_string()
                }
                _ => String::from("<unknown>"),
            };
            check(
                "clever-i18n",
                true,
                format!("{} ({location})", resolved.source.label()),
            )
        }
        Err(error) => check("clever-i18n", false, error.to_string()),
    }
}

fn probe_clever_i18n_outside_project(path_environment: Option<&OsStr>) -> DoctorCheck {
    if let Some(path) = find_executable_in_path("clever-i18n", path_environment) {
        check("clever-i18n", true, format!("PATH ({})", path.display()))
    } else {
        check(
            "clever-i18n",
            true,
            "not needed outside a project (auto-discovered from clever.toml deps when [i18n].enabled = true)",
        )
    }
}

/// `clever --version` run in the project directory: the `clever` launcher picks the toolchain
/// pinned by its working directory, so this reports the project's toolchain, not the caller's.
fn probe_clever(project_directory: &Path) -> DoctorCheck {
    let clever_binary = clever_binary();
    let mut command = match cuju_abi::clever_command_in(&clever_binary, project_directory) {
        Ok(command) => command,
        Err(error) => {
            return check(
                "clever",
                false,
                format!("could not resolve the paths for `{clever_binary}` ({error})"),
            );
        }
    };
    command.arg("--version");
    probe_command_version("clever", &clever_binary, command)
}

fn probe_tool_version(name: &str, program: &str, arguments: &[&str]) -> DoctorCheck {
    let mut command = Command::new(program);
    command.args(arguments);
    probe_command_version(name, program, command)
}

fn probe_command_version(name: &str, program: &str, mut command: Command) -> DoctorCheck {
    match command.output() {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let first_line = stdout
                .lines()
                .chain(stderr.lines())
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("found");
            DoctorCheck {
                name: name.to_owned(),
                passed: output.status.success(),
                optional: false,
                detail: format!("{program}: {first_line}"),
            }
        }
        Err(error) => DoctorCheck {
            name: name.to_owned(),
            passed: false,
            optional: false,
            detail: format!("`{program}` not found ({error})"),
        },
    }
}

fn probe_libvulkan() -> DoctorCheck {
    let mut search_directories: Vec<PathBuf> = Vec::new();
    if let Some(library_path) = env::var_os("LD_LIBRARY_PATH") {
        search_directories.extend(env::split_paths(&library_path));
    }
    for standard_directory in [
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/usr/lib64",
        "/usr/lib",
        "/lib/x86_64-linux-gnu",
        "/lib64",
        "/lib",
    ] {
        search_directories.push(PathBuf::from(standard_directory));
    }

    for directory in search_directories {
        let candidate = directory.join("libvulkan.so.1");
        if candidate.is_file() {
            return DoctorCheck {
                name: String::from("libvulkan.so.1"),
                passed: true,
                optional: false,
                detail: format!("found ({})", candidate.display()),
            };
        }
    }

    if let Ok(output) = Command::new("ldconfig").arg("-p").output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(line) = text.lines().find(|line| line.contains("libvulkan.so.1")) {
            return DoctorCheck {
                name: String::from("libvulkan.so.1"),
                passed: true,
                optional: false,
                detail: line.trim().to_owned(),
            };
        }
    }

    DoctorCheck {
        name: String::from("libvulkan.so.1"),
        passed: false,
        optional: false,
        detail: String::from("not found in standard library paths or ldconfig cache"),
    }
}

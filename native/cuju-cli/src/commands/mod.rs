//! Implementation of the 5 `cuju` CLI commands: `new`, `dev`, `test`, `build`, and `doctor`,
//! plus the helpers they share (host library lookup, `clever` compilation, process spawning).

mod build;
mod clever;
mod dev;
mod dev_watch;
mod doctor;
mod doctor_platforms;
mod host_lib;
mod hot_reload;
mod launch;
mod new;
mod platform_package;
mod process;
mod test;

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::CliError;

pub use build::{BuildSummary, cmd_build};
#[cfg(test)]
pub(crate) use clever::{
    LINUX_HOST_SYSTEM_LIBRARIES, LINUX_MATH_LIBRARY, LinuxSystemLibrary,
    LinuxSystemLibraryEnvironment, NativeLinkInputs, locate_linux_system_library,
};
pub use dev::{DevSummary, cmd_dev, cmd_refresh_codegen};
#[cfg(test)]
pub(crate) use dev::{NativeDevLaunch, plan_native_dev_launch};
#[cfg(test)]
pub(crate) use dev_watch::{ProjectMetadataTracker, refresh_codegen_and_touch_watched};
pub use doctor::{DoctorCheck, DoctorReport, cmd_doctor};
#[cfg(test)]
pub(crate) use doctor_platforms::select_latest_ndk_version_directory;
pub use doctor_platforms::{
    ALL_KNOWN_RUST_TARGETS, CrossPlatformEnvironmentSnapshot, HostOperatingSystem,
    PlatformReadinessReport, TargetReadiness, build_cross_platform_checks,
    evaluate_cross_platform_readiness, format_platform_readiness_section,
    parse_rustup_installed_targets,
};
pub use host_lib::{
    resolve_cuju_host_bridge_lib, resolve_cuju_host_lib, resolve_cuju_host_static_lib,
};
#[cfg(test)]
pub(crate) use host_lib::{
    resolve_cuju_host_bridge_lib_for_profile, resolve_cuju_host_lib_for_profile,
    resolve_cuju_host_static_lib_for_profile,
};
pub use hot_reload::resolve_clever_hot_reload_bin;
#[cfg(test)]
pub(crate) use hot_reload::{
    CUJU_HOT_RELOAD_BIN_ENV, HotReloadToolLookup, build_interactive_hot_reload_command,
    dev_build_shell_command_with_cuju, locate_clever_hot_reload,
    locate_clever_hot_reload_from_environment,
};
#[cfg(test)]
pub(crate) use launch::{
    apply_host_runtime_env, build_direct_dev_command, parse_host_headless_summary,
};
pub use new::{NewSummary, cmd_new};
#[cfg(test)]
pub(crate) use platform_package::{
    LinuxStagedPackage, ResolvedScriptRoots, render_linux_build_script,
    render_linux_package_manifest_json, render_posix_script_root_preamble,
    resolve_script_roots_with_repo_fallback, windows::render_windows_build_script,
};
pub use platform_package::{PackageHostLinkage, PlatformPackageSummary};
pub use test::{TestSummary, cmd_test};

fn canonical_project_dir(directory: &Path) -> Result<PathBuf, CliError> {
    if !directory.exists() {
        return Err(CliError::validation(format!(
            "project directory `{}` does not exist",
            directory.display()
        )));
    }
    fs::canonicalize(directory).map_err(|error| {
        CliError::io(
            format!(
                "failed to resolve project directory {}",
                directory.display()
            ),
            error,
        )
    })
}

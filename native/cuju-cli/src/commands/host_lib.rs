//! Locating the three `cuju-host` link/runtime artifacts and building them when needed:
//!
//! - `libcuju_host.a` (static host archive, linked into single-binary native executables),
//! - `libcuju_host.so` / `.dylib` / `.dll` (dynamic host library, loaded at runtime by the bridge),
//! - `libcuju_host_bridge.a` (static dynamic-loading bridge for hot-reload / bridge builds).
//!
//! Every filename and override environment variable comes from `cuju_host_abi`; one
//! [`HostArtifact`] descriptor per artifact drives one shared lookup / profile / cargo-build path.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use cuju_host_abi::{
    CUJU_HOST_BRIDGE_LIB_ENV, CUJU_HOST_BRIDGE_LIB_NAME, CUJU_HOST_LIB_ENV, CUJU_HOST_LIB_NAME,
    CUJU_HOST_STATIC_LIB_ENV, CUJU_HOST_STATIC_LIB_NAME,
};

use crate::codegen::{detect_cuju_repo_root, resolve_cuju_dep_path};
use crate::error::CliError;
use crate::manifest::CleverManifest;

use super::clever::{LinuxSystemLibraryEnvironment, NativeLinkInputs};
use super::process::run_checked_command;

/// How cargo produces a host artifact inside a Cuju checkout.
#[derive(Clone, Copy, Debug)]
enum CargoBuildRecipe {
    /// A member of the `native/` workspace: `cargo build -p <package>` into `native/target`.
    WorkspacePackage { package: &'static str },
    /// A crate excluded from the workspace with its own `native/<crate_directory>/target`.
    StandaloneCrate { crate_directory: &'static str },
}

/// One `cuju-host` artifact: its canonical filename and override environment variable (both
/// from `cuju_host_abi`) plus how a Cuju checkout builds it.
#[derive(Clone, Copy, Debug)]
struct HostArtifact {
    file_name: &'static str,
    override_env: &'static str,
    recipe: CargoBuildRecipe,
}

const HOST_STATIC_LIBRARY: HostArtifact = HostArtifact {
    file_name: CUJU_HOST_STATIC_LIB_NAME,
    override_env: CUJU_HOST_STATIC_LIB_ENV,
    recipe: CargoBuildRecipe::WorkspacePackage {
        package: "cuju-host",
    },
};

const HOST_DYNAMIC_LIBRARY: HostArtifact = HostArtifact {
    file_name: CUJU_HOST_LIB_NAME,
    override_env: CUJU_HOST_LIB_ENV,
    recipe: CargoBuildRecipe::WorkspacePackage {
        package: "cuju-host",
    },
};

const HOST_BRIDGE_LIBRARY: HostArtifact = HostArtifact {
    file_name: CUJU_HOST_BRIDGE_LIB_NAME,
    override_env: CUJU_HOST_BRIDGE_LIB_ENV,
    recipe: CargoBuildRecipe::StandaloneCrate {
        crate_directory: "cuju-host-bridge",
    },
};

impl HostArtifact {
    /// `<root>/native/...` directories holding cargo `target/<profile>` outputs, most specific first.
    fn target_directories(&self, root: &Path) -> Vec<PathBuf> {
        let native_directory = root.join("native");
        match self.recipe {
            CargoBuildRecipe::WorkspacePackage { .. } => vec![native_directory.join("target")],
            CargoBuildRecipe::StandaloneCrate { crate_directory } => vec![
                native_directory.join(crate_directory).join("target"),
                native_directory.join("target"),
            ],
        }
    }

    /// `(manifest_path, target_directory, extra cargo arguments)` for a release build under `root`.
    fn cargo_build_inputs(&self, root: &Path) -> (PathBuf, PathBuf, Vec<&'static str>) {
        let native_directory = root.join("native");
        match self.recipe {
            CargoBuildRecipe::WorkspacePackage { package } => (
                native_directory.join("Cargo.toml"),
                native_directory.join("target"),
                vec!["-p", package],
            ),
            CargoBuildRecipe::StandaloneCrate { crate_directory } => {
                let crate_path = native_directory.join(crate_directory);
                (
                    crate_path.join("Cargo.toml"),
                    crate_path.join("target"),
                    vec![],
                )
            }
        }
    }

    fn build_command_label(&self) -> String {
        match self.recipe {
            CargoBuildRecipe::WorkspacePackage { package } => {
                format!("cargo build --release --manifest-path cuju/native/Cargo.toml -p {package}")
            }
            CargoBuildRecipe::StandaloneCrate { crate_directory } => format!(
                "cargo build --release --manifest-path cuju/native/{crate_directory}/Cargo.toml"
            ),
        }
    }

    fn not_found_error(&self) -> CliError {
        CliError::validation(format!(
            "could not locate `{}` (build with `{}` or set {})",
            self.file_name,
            self.build_command_label(),
            self.override_env
        ))
    }

    /// `Some(Ok(path))` for an existing override file, `Some(Err)` for a missing one, `None` when
    /// the override environment variable is unset or blank.
    fn explicit_override(&self) -> Option<Result<PathBuf, CliError>> {
        let explicit = env::var(self.override_env).ok()?;
        let trimmed = explicit.trim();
        if trimmed.is_empty() {
            return None;
        }
        let path = PathBuf::from(trimmed);
        Some(if path.is_file() {
            Ok(canonical_or_original(path))
        } else {
            Err(CliError::validation(format!(
                "{} `{}` does not exist",
                self.override_env,
                path.display()
            )))
        })
    }

    /// Lookup through the project's `[deps].cuju` checkout and the local Cuju workspace.
    ///
    /// When `prefer_release` is `true` (e.g. `cuju build --release`), a workspace release build is
    /// preferred over any debug sibling, and first brought up to date via cargo when
    /// `build_if_missing` is `true`.
    fn resolve_for_profile(
        &self,
        project_root: &Path,
        clever_manifest: &CleverManifest,
        build_if_missing: bool,
        prefer_release: bool,
    ) -> Result<PathBuf, CliError> {
        if let Some(explicit) = self.explicit_override() {
            return explicit;
        }
        let search_roots = host_artifact_search_roots(project_root, clever_manifest);
        let found = if prefer_release {
            self.find_release_preferred(&search_roots, build_if_missing)?
        } else {
            self.find_any(&search_roots, build_if_missing)?
        };
        found.ok_or_else(|| self.not_found_error())
    }

    /// Lookup without a project: override, newest existing build in the local Cuju workspace,
    /// then next to the running executable. Never builds.
    fn resolve_default(&self) -> Result<PathBuf, CliError> {
        if let Some(Ok(explicit)) = self.explicit_override() {
            return Ok(explicit);
        }
        let repository_roots: Vec<PathBuf> = detect_cuju_repo_root().into_iter().collect();
        self.newest_workspace_artifact(&repository_roots, &["release", "debug"])
            .or_else(|| exe_sibling_artifact(self.file_name))
            .ok_or_else(|| self.not_found_error())
    }

    /// Workspace release build, brought up to date first (if allowed and cargo can), else the copy
    /// next to the running executable, else a workspace debug build.
    fn find_release_preferred(
        &self,
        search_roots: &[PathBuf],
        build_if_missing: bool,
    ) -> Result<Option<PathBuf>, CliError> {
        let found = self.workspace_artifact(search_roots, &["release"]);
        if build_if_missing {
            match self.build_workspace_release(search_roots) {
                Ok(Some(built)) => return Ok(Some(built)),
                Err(error) if found.is_none() => return Err(error),
                Err(error) => {
                    eprintln!("warning: using `{}` as it is: {error}", self.file_name)
                }
                Ok(None) => {}
            }
        }
        if found.is_some() {
            return Ok(found);
        }
        Ok(exe_sibling_artifact(self.file_name)
            .or_else(|| self.workspace_artifact(search_roots, &["debug"])))
    }

    /// The newest existing workspace build (comparing `release` and `debug` modification times so
    /// a freshly rebuilt `debug` artifact wins over a stale `release` artifact, even when `cuju`
    /// itself runs from `target/release` or `target/debug`), else the copy next to a packaged
    /// executable, else a fresh release build (if allowed).
    fn find_any(
        &self,
        search_roots: &[PathBuf],
        build_if_missing: bool,
    ) -> Result<Option<PathBuf>, CliError> {
        if let Some(found) = self
            .newest_workspace_artifact(search_roots, &["release", "debug"])
            .or_else(|| exe_sibling_artifact(self.file_name))
        {
            return Ok(Some(found));
        }
        if build_if_missing {
            return self.build_workspace_release(search_roots);
        }
        Ok(None)
    }

    /// Within the first `search_roots` entry that contains at least one built artifact across
    /// `profiles` and `target_directories`, returns the candidate with the newest modification
    /// time (`mtime`), breaking ties in favor of earlier `profiles` (so `release` wins on tie).
    fn newest_workspace_artifact(
        &self,
        search_roots: &[PathBuf],
        profiles: &[&str],
    ) -> Option<PathBuf> {
        for root in search_roots {
            let mut best: Option<(Option<std::time::SystemTime>, PathBuf)> = None;
            for profile in profiles {
                for target_directory in self.target_directories(root) {
                    let candidate = target_directory.join(profile).join(self.file_name);
                    let Ok(metadata) = fs::metadata(&candidate) else {
                        continue;
                    };
                    if !metadata.is_file() {
                        continue;
                    }
                    let modified = metadata.modified().ok();
                    let should_replace = match &best {
                        None => true,
                        Some((best_modified, _)) => match (modified, *best_modified) {
                            (Some(current_time), Some(best_time)) => current_time > best_time,
                            (Some(_), None) => true,
                            _ => false,
                        },
                    };
                    if should_replace {
                        best = Some((modified, candidate));
                    }
                }
            }
            if let Some((_, chosen)) = best {
                return Some(canonical_or_original(chosen));
            }
        }
        None
    }

    /// First `<target_directory>/<profile>/<file_name>` that exists, roots before profiles before
    /// target directories.
    fn workspace_artifact(&self, search_roots: &[PathBuf], profiles: &[&str]) -> Option<PathBuf> {
        for root in search_roots {
            for profile in profiles {
                for target_directory in self.target_directories(root) {
                    let candidate = target_directory.join(profile).join(self.file_name);
                    if candidate.is_file() {
                        return Some(canonical_or_original(candidate));
                    }
                }
            }
        }
        None
    }

    fn build_workspace_release(
        &self,
        search_roots: &[PathBuf],
    ) -> Result<Option<PathBuf>, CliError> {
        for root in search_roots {
            let (manifest_path, target_directory, extra_arguments) = self.cargo_build_inputs(root);
            if !manifest_path.is_file() {
                continue;
            }
            let mut cargo_command = Command::new("cargo");
            cargo_command
                .arg("build")
                .arg("--release")
                .arg("--manifest-path")
                .arg(&manifest_path)
                .arg("--target-dir")
                .arg(&target_directory)
                .args(extra_arguments);
            run_checked_command(cargo_command, &self.build_command_label())?;
            let built = target_directory.join("release").join(self.file_name);
            if built.is_file() {
                return Ok(Some(canonical_or_original(built)));
            }
        }
        Ok(None)
    }
}

/// Locates `libcuju_host_bridge.a` for linking Clever native executables, optionally building
/// `cuju-host-bridge` when running inside a Cuju workspace checkout.
pub fn resolve_cuju_host_bridge_lib(
    project_root: &Path,
    clever_manifest: &CleverManifest,
    build_if_missing: bool,
) -> Result<PathBuf, CliError> {
    resolve_cuju_host_bridge_lib_for_profile(project_root, clever_manifest, build_if_missing, false)
}

/// Locates `libcuju_host_bridge.a` with optional release-profile preference.
pub(crate) fn resolve_cuju_host_bridge_lib_for_profile(
    project_root: &Path,
    clever_manifest: &CleverManifest,
    build_if_missing: bool,
    prefer_release: bool,
) -> Result<PathBuf, CliError> {
    HOST_BRIDGE_LIBRARY.resolve_for_profile(
        project_root,
        clever_manifest,
        build_if_missing,
        prefer_release,
    )
}

pub(super) fn resolve_cuju_host_bridge_lib_default() -> Result<PathBuf, CliError> {
    HOST_BRIDGE_LIBRARY.resolve_default()
}

/// Locates the dynamic host library (`libcuju_host.so` / `.dylib` / `.dll`), optionally building
/// `cuju-host` via `cargo build --release -p cuju-host` inside a Cuju workspace checkout.
pub fn resolve_cuju_host_lib(
    project_root: &Path,
    clever_manifest: &CleverManifest,
    build_if_missing: bool,
) -> Result<PathBuf, CliError> {
    resolve_cuju_host_lib_for_profile(project_root, clever_manifest, build_if_missing, false)
}

/// Locates the dynamic host library with optional release-profile preference.
pub(crate) fn resolve_cuju_host_lib_for_profile(
    project_root: &Path,
    clever_manifest: &CleverManifest,
    build_if_missing: bool,
    prefer_release: bool,
) -> Result<PathBuf, CliError> {
    HOST_DYNAMIC_LIBRARY.resolve_for_profile(
        project_root,
        clever_manifest,
        build_if_missing,
        prefer_release,
    )
}

pub(super) fn resolve_cuju_host_lib_default() -> Result<PathBuf, CliError> {
    HOST_DYNAMIC_LIBRARY.resolve_default()
}

/// Locates the static host archive (`libcuju_host.a` / `cuju_host.lib`) linked into single-binary
/// native executables, optionally building `cuju-host` via `cargo build --release -p cuju-host`
/// inside a Cuju workspace checkout.
pub fn resolve_cuju_host_static_lib(
    project_root: &Path,
    clever_manifest: &CleverManifest,
    build_if_missing: bool,
) -> Result<PathBuf, CliError> {
    resolve_cuju_host_static_lib_for_profile(project_root, clever_manifest, build_if_missing, false)
}

/// Locates the static host archive with optional release-profile preference.
pub(crate) fn resolve_cuju_host_static_lib_for_profile(
    project_root: &Path,
    clever_manifest: &CleverManifest,
    build_if_missing: bool,
    prefer_release: bool,
) -> Result<PathBuf, CliError> {
    HOST_STATIC_LIBRARY.resolve_for_profile(
        project_root,
        clever_manifest,
        build_if_missing,
        prefer_release,
    )
}

pub(super) fn resolve_cuju_host_static_lib_default() -> Result<PathBuf, CliError> {
    HOST_STATIC_LIBRARY.resolve_default()
}

/// The static bridge archive plus the dynamic host library it loads at runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DynamicBridgeArtifacts {
    pub link_inputs: NativeLinkInputs,
    pub host_library: PathBuf,
}

impl DynamicBridgeArtifacts {
    /// Resolves (building when missing) `libcuju_host_bridge.a` and the dynamic host library.
    pub(crate) fn resolve(
        project_root: &Path,
        clever_manifest: &CleverManifest,
        prefer_release: bool,
        system_libraries: &dyn LinuxSystemLibraryEnvironment,
    ) -> Result<Self, CliError> {
        let bridge_archive = resolve_cuju_host_bridge_lib_for_profile(
            project_root,
            clever_manifest,
            true,
            prefer_release,
        )?;
        let host_library =
            resolve_cuju_host_lib_for_profile(project_root, clever_manifest, true, prefer_release)?;
        Ok(Self {
            link_inputs: NativeLinkInputs::dynamic_bridge(bridge_archive, system_libraries),
            host_library,
        })
    }
}

/// How a standalone native executable reaches `cuju-host`, with exactly the artifacts that mode
/// needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NativeHostLinkage {
    /// Single binary: the static host archive is linked into the executable; nothing is loaded
    /// at runtime, so no dynamic host library exists or is bundled.
    SingleBinary { link_inputs: NativeLinkInputs },
    /// The static bridge is linked into the executable and loads the dynamic host library at
    /// runtime (native builds on hosts without single-binary support yet).
    DynamicBridge(DynamicBridgeArtifacts),
}

impl NativeHostLinkage {
    /// The default for standalone native executables on the current OS: a single binary
    /// (`libcuju_host.a` + Linux system shared libraries) on Linux, the dynamic bridge elsewhere.
    pub(crate) fn resolve_standalone_for_current_os(
        project_root: &Path,
        clever_manifest: &CleverManifest,
        prefer_release: bool,
        system_libraries: &dyn LinuxSystemLibraryEnvironment,
    ) -> Result<Self, CliError> {
        if cfg!(target_os = "linux") {
            let static_archive = resolve_cuju_host_static_lib_for_profile(
                project_root,
                clever_manifest,
                true,
                prefer_release,
            )?;
            Ok(Self::SingleBinary {
                link_inputs: NativeLinkInputs::linux_single_binary(
                    static_archive,
                    system_libraries,
                )?,
            })
        } else {
            DynamicBridgeArtifacts::resolve(
                project_root,
                clever_manifest,
                prefer_release,
                system_libraries,
            )
            .map(Self::DynamicBridge)
        }
    }

    pub(crate) fn link_inputs(&self) -> &NativeLinkInputs {
        match self {
            Self::SingleBinary { link_inputs }
            | Self::DynamicBridge(DynamicBridgeArtifacts { link_inputs, .. }) => link_inputs,
        }
    }

    /// The dynamic host library the executable loads at runtime, `None` for a single binary.
    pub(crate) fn runtime_host_library(&self) -> Option<&Path> {
        match self {
            Self::SingleBinary { .. } => None,
            Self::DynamicBridge(artifacts) => Some(&artifacts.host_library),
        }
    }
}

/// The project's `[deps].cuju` checkout, then the local Cuju workspace (when different).
fn host_artifact_search_roots(
    project_root: &Path,
    clever_manifest: &CleverManifest,
) -> Vec<PathBuf> {
    let mut search_roots = Vec::new();
    if let Ok(cuju_dependency) = resolve_cuju_dep_path(project_root, clever_manifest) {
        search_roots.push(cuju_dependency);
    }
    if let Some(repository_root) = detect_cuju_repo_root()
        && !search_roots.contains(&repository_root)
    {
        search_roots.push(repository_root);
    }
    search_roots
}

fn exe_sibling_artifact(file_name: &str) -> Option<PathBuf> {
    let executable = env::current_exe().ok()?;
    let sibling = executable.parent()?.join(file_name);
    sibling.is_file().then(|| canonical_or_original(sibling))
}

fn canonical_or_original(path: PathBuf) -> PathBuf {
    fs::canonicalize(&path).unwrap_or(path)
}

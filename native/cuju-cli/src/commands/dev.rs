//! `cuju dev`: runs the app headless, directly, or under `clever-hot-reload`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::{BuildTarget, DevArgs, HotReloadMode};
use crate::codegen::{ResolvedNativeEntry, resolve_native_entry};
use crate::error::CliError;
use crate::i18n_tool::run_i18n_codegen_if_enabled;
use crate::manifest::{CleverManifest, CujuManifest, sanitize_clever_package_name};
use crate::web_build::{WebDevSummary, run_dev_web};

use super::canonical_project_dir;
use super::clever::{ProcessLinuxSystemLibraryEnvironment, compile_clever_native_executable};
use super::dev_watch::DevMetadataWatcher;
use super::host_lib::{DynamicBridgeArtifacts, NativeHostLinkage};
use super::hot_reload::{
    HotReloadToolLookup, build_interactive_hot_reload_command,
    locate_clever_hot_reload_from_environment,
};
use super::launch::{build_direct_dev_command, parse_host_headless_summary};
use super::process::run_checked_command;

/// Result summary for `cuju dev` (populated cleanly on `--headless` exit or interactive close).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevSummary {
    pub target: BuildTarget,
    pub project_directory: PathBuf,
    pub shim_entry: PathBuf,
    pub headless: bool,
    pub frames_rendered: u64,
    pub last_title: String,
    pub web: Option<WebDevSummary>,
}

/// Synchronously runs `[i18n]` codegen (when enabled) and refreshes `.cuju/app_config.clvr`,
/// `.cuju/assets.clvr`, and `.cuju/entry_shim/` before `clever c` compiles the project.
pub fn cmd_refresh_codegen(project_directory: &Path) -> Result<ResolvedNativeEntry, CliError> {
    let project_directory = canonical_project_dir(project_directory)?;
    let manifest = CujuManifest::load_from_project(&project_directory)?;
    let clever_manifest = CleverManifest::load_from_project(&project_directory)?;
    let _ = run_i18n_codegen_if_enabled(&project_directory, &manifest)?;
    resolve_native_entry(&project_directory, &manifest, &clever_manifest)
}

/// Runs a Cuju pure-Clever app in development mode using CleverLang's 3-tier split-unit
/// compilation cache (`clever c --exe --split-units --caps=host --link ...`).
///
/// - `--headless` and `--hot-reload=false` on Linux link `libcuju_host.a` plus the Linux system
///   shared libraries into one single binary (no `CUJU_HOST_LIB`).
/// - Interactive hot reload runs under `clever-hot-reload`, relinking only the small
///   `libcuju_host_bridge.a` per edit while the bridge loads `libcuju_host.so` through
///   `CUJU_HOST_LIB`, keeping relinks in the millisecond range. Without a `--hot-reload` flag it
///   is used when `clever-hot-reload` is found; otherwise `cuju dev` says why on stderr and runs
///   the app as `--hot-reload=false` does (see [`plan_native_dev_launch`]).
///
/// Each mode resolves only the tools and host artifacts it links or loads.
pub fn cmd_dev(arguments: &DevArgs) -> Result<DevSummary, CliError> {
    let project_directory = canonical_project_dir(&arguments.project_directory)?;
    let manifest = CujuManifest::load_from_project(&project_directory)?;

    if arguments.target == BuildTarget::Web {
        let web = run_dev_web(&project_directory, arguments.port, arguments.headless)?;
        return Ok(DevSummary {
            target: BuildTarget::Web,
            project_directory,
            shim_entry: web.build.entry_file.clone(),
            headless: arguments.headless,
            frames_rendered: 0,
            last_title: manifest.app.title,
            web: Some(web),
        });
    }

    if !arguments.target.matches_current_host_os() {
        return Err(CliError::validation(format!(
            "`cuju dev --target {}` cannot run natively on `{}` host; use `cuju build --target {}` to generate the platform scaffold/package or `cuju dev --target native|web`",
            arguments.target,
            std::env::consts::OS,
            arguments.target
        )));
    }

    let launch = plan_native_dev_launch(
        arguments.headless,
        arguments.hot_reload,
        locate_clever_hot_reload_from_environment,
    )?;
    let session = NativeDevSession::prepare(project_directory, manifest)?;
    match launch {
        NativeDevLaunch::Headless => session.run_headless(arguments),
        NativeDevLaunch::Direct { fallback_notice } => {
            if let Some(notice) = fallback_notice {
                eprintln!("{notice}");
            }
            session.run_direct(arguments)
        }
        NativeDevLaunch::HotReload { hot_reload_binary } => {
            session.run_hot_reload(&hot_reload_binary, arguments)
        }
    }
}

/// How a native `cuju dev` run starts the app.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NativeDevLaunch {
    /// `--headless`: run `--frames` frames without a window.
    Headless,
    /// Compile once and run in the foreground. `fallback_notice` is set when automatic hot reload
    /// was skipped because `clever-hot-reload` is missing, and says so.
    Direct { fallback_notice: Option<String> },
    /// Run under `clever-hot-reload`.
    HotReload { hot_reload_binary: PathBuf },
}

/// Chooses the native launch. `locate_hot_reload` runs only for an interactive run with hot reload
/// not disabled, so `--headless` and `--hot-reload=false` never need `clever-hot-reload`.
///
/// | mode \ lookup | found      | not found                        | bad `CUJU_HOT_RELOAD_BIN` |
/// |---------------|------------|----------------------------------|---------------------------|
/// | `Auto`        | hot reload | direct, with a notice            | error                     |
/// | `Required`    | hot reload | error with install guidance      | error                     |
pub(crate) fn plan_native_dev_launch(
    headless: bool,
    mode: HotReloadMode,
    locate_hot_reload: impl FnOnce() -> HotReloadToolLookup,
) -> Result<NativeDevLaunch, CliError> {
    if headless {
        return Ok(NativeDevLaunch::Headless);
    }
    if mode == HotReloadMode::Disabled {
        return Ok(NativeDevLaunch::Direct {
            fallback_notice: None,
        });
    }
    match (locate_hot_reload(), mode) {
        (HotReloadToolLookup::Found(hot_reload_binary), _) => {
            Ok(NativeDevLaunch::HotReload { hot_reload_binary })
        }
        (HotReloadToolLookup::InvalidOverride(error), _) => Err(error),
        (HotReloadToolLookup::NotFound { sibling_build }, HotReloadMode::Auto) => {
            Ok(NativeDevLaunch::Direct {
                fallback_notice: Some(format!(
                    "cuju dev: running without hot reload: `clever-hot-reload` was not found (to enable hot reload, {}; pass --hot-reload=false to skip this lookup)",
                    HotReloadToolLookup::install_guidance(sibling_build.as_deref())
                )),
            })
        }
        (HotReloadToolLookup::NotFound { sibling_build }, _) => Err(CliError::validation(format!(
            "`cuju dev --hot-reload=true` needs `clever-hot-reload`, which was not found: {} (or run `cuju dev --hot-reload=false` to run without hot reload)",
            HotReloadToolLookup::install_guidance(sibling_build.as_deref())
        ))),
    }
}

/// Everything a native `cuju dev` run needs once the project is resolved and `.cuju/dev/` exists.
struct NativeDevSession {
    project_directory: PathBuf,
    manifest: CujuManifest,
    clever_manifest: CleverManifest,
    entry_file: PathBuf,
    used_entry_shim: bool,
    output_binary: PathBuf,
    state_file: PathBuf,
}

impl NativeDevSession {
    /// Runs `[i18n]` codegen, resolves the native entry, and prepares `.cuju/dev/` (clearing any
    /// stale hot-reload snapshot). Host artifacts are resolved later, per launch mode.
    fn prepare(project_directory: PathBuf, manifest: CujuManifest) -> Result<Self, CliError> {
        let clever_manifest = CleverManifest::load_from_project(&project_directory)?;

        let _ = run_i18n_codegen_if_enabled(&project_directory, &manifest)?;
        let resolved = resolve_native_entry(&project_directory, &manifest, &clever_manifest)?;

        let dev_directory = project_directory.join(".cuju").join("dev");
        fs::create_dir_all(&dev_directory).map_err(|error| {
            CliError::io(
                format!(
                    "failed to create dev output directory {}",
                    dev_directory.display()
                ),
                error,
            )
        })?;
        let executable_stem = sanitize_clever_package_name(&manifest.app.name);
        let output_binary = dev_directory.join(&executable_stem);
        let state_file = dev_directory.join("hot_reload_state.bin");
        clear_stale_state_file(&state_file)?;

        Ok(Self {
            project_directory,
            manifest,
            clever_manifest,
            entry_file: resolved.entry_file,
            used_entry_shim: resolved.used_entry_shim,
            output_binary,
            state_file,
        })
    }

    /// `--headless`: compiles, runs the app for `--frames` frames, and reads its summary line.
    fn run_headless(self, arguments: &DevArgs) -> Result<DevSummary, CliError> {
        let mut run_command = self.compile_direct_command(arguments)?;
        run_command
            .env("CUJU_HEADLESS", "1")
            .env("CUJU_FRAMES", arguments.frames.max(1).to_string());

        let label = format!("cuju dev headless {}", self.output_binary.display());
        let stdout = run_checked_command(run_command, &label)?;
        let (frames_rendered, last_title) =
            parse_host_headless_summary(&stdout).unwrap_or_else(|| {
                (
                    u64::from(arguments.frames.max(1)),
                    self.manifest.app.title.clone(),
                )
            });
        Ok(self.into_summary(true, frames_rendered, last_title))
    }

    /// `--hot-reload=false`: compiles once and runs the app in the foreground.
    fn run_direct(self, arguments: &DevArgs) -> Result<DevSummary, CliError> {
        let mut run_command = self.compile_direct_command(arguments)?;
        let status = run_command.status().map_err(|error| {
            CliError::process(
                "cuju dev",
                None,
                format!("failed to spawn {}: {error}", self.output_binary.display()),
            )
        })?;
        if !status.success() {
            return Err(CliError::process(
                "cuju dev",
                status.code(),
                format!(
                    "{} exited with status {status}",
                    self.output_binary.display()
                ),
            ));
        }
        let title = self.manifest.app.title.clone();
        Ok(self.into_summary(false, 0, title))
    }

    /// Interactive hot reload: runs the app under `clever-hot-reload` with a metadata watcher.
    fn run_hot_reload(
        self,
        hot_reload_binary: &Path,
        arguments: &DevArgs,
    ) -> Result<DevSummary, CliError> {
        let bridge_artifacts = DynamicBridgeArtifacts::resolve(
            &self.project_directory,
            &self.clever_manifest,
            false,
            &ProcessLinuxSystemLibraryEnvironment,
        )?;

        // Watch `cuju.toml`, `clever.toml`, `assets/`, and `locales/` in a background sidecar
        // thread so edits re-run `[i18n]` codegen and refresh `.cuju/entry_shim/` if needed.
        let mut sidecar = DevMetadataWatcher::spawn(self.project_directory.clone());

        let mut hot_reload_command = build_interactive_hot_reload_command(
            hot_reload_binary,
            &self.project_directory,
            &self.manifest,
            &bridge_artifacts.link_inputs,
            &self.output_binary,
            &self.entry_file,
            self.used_entry_shim,
            &bridge_artifacts.host_library,
            &self.state_file,
            arguments,
        );

        let status = hot_reload_command.status().map_err(|error| {
            sidecar.stop();
            CliError::process(
                "clever-hot-reload",
                None,
                format!("failed to spawn {}: {error}", hot_reload_binary.display()),
            )
        })?;
        sidecar.stop();

        if !status.success() {
            return Err(CliError::process(
                "clever-hot-reload",
                status.code(),
                format!("clever-hot-reload exited with status {status}"),
            ));
        }
        let title = self.manifest.app.title.clone();
        Ok(self.into_summary(false, 0, title))
    }

    /// Compiles the standalone dev executable (a single binary on Linux) and returns the command
    /// that runs it without hot reload.
    fn compile_direct_command(&self, arguments: &DevArgs) -> Result<Command, CliError> {
        let host_linkage = NativeHostLinkage::resolve_standalone_for_current_os(
            &self.project_directory,
            &self.clever_manifest,
            false,
            &ProcessLinuxSystemLibraryEnvironment,
        )?;
        compile_clever_native_executable(
            &self.project_directory,
            &self.entry_file,
            host_linkage.link_inputs(),
            &self.output_binary,
            false,
        )?;
        Ok(build_direct_dev_command(
            &self.project_directory,
            &self.manifest,
            &self.output_binary,
            self.used_entry_shim,
            host_linkage.runtime_host_library(),
            arguments,
        ))
    }

    fn into_summary(self, headless: bool, frames_rendered: u64, last_title: String) -> DevSummary {
        DevSummary {
            target: BuildTarget::Native,
            project_directory: self.project_directory,
            shim_entry: self.entry_file,
            headless,
            frames_rendered,
            last_title,
            web: None,
        }
    }
}

/// Removes any hot-reload snapshot (including `.prev` backup) left behind by a prior aborted
/// `cuju dev` session.
fn clear_stale_state_file(state_file: &Path) -> Result<(), CliError> {
    let mut previous_os_string = state_file.as_os_str().to_os_string();
    previous_os_string.push(".prev");
    let previous_state_file = PathBuf::from(previous_os_string);
    for candidate in [state_file, previous_state_file.as_path()] {
        match fs::remove_file(candidate) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(CliError::io(
                    format!(
                        "failed to clear stale hot-reload state {}",
                        candidate.display()
                    ),
                    error,
                ));
            }
        }
    }
    Ok(())
}

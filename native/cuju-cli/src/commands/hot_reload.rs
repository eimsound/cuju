//! `clever-hot-reload`: locating the binary and building its command line for `cuju dev`.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::DevArgs;
use crate::codegen::detect_cuju_repo_root;
use crate::error::CliError;
use crate::i18n_tool::find_executable_in_path;
use crate::manifest::CujuManifest;

use super::clever::{NativeLinkInputs, clever_binary};
use super::launch::apply_host_runtime_env;

/// Environment variable naming the `clever-hot-reload` binary explicitly.
pub(crate) const CUJU_HOT_RELOAD_BIN_ENV: &str = "CUJU_HOT_RELOAD_BIN";

const HOT_RELOAD_BINARY_NAME: &str = "clever-hot-reload";

/// The outcome of looking for `clever-hot-reload`.
#[derive(Debug)]
pub(crate) enum HotReloadToolLookup {
    Found(PathBuf),
    /// Nothing is configured and nothing was discovered. `sibling_build` is where a sibling
    /// `clever-hot-reload` checkout would put its build, when the Cuju checkout is known.
    NotFound {
        sibling_build: Option<PathBuf>,
    },
    /// `CUJU_HOT_RELOAD_BIN` names a file that does not exist. Never silently skipped.
    InvalidOverride(CliError),
}

impl HotReloadToolLookup {
    /// How to make `clever-hot-reload` available, for `NotFound` messages.
    pub(crate) fn install_guidance(sibling_build: Option<&Path>) -> String {
        let build_hint = match sibling_build {
            Some(path) => format!("build it at {}", path.display()),
            None => String::from(
                "build it at ../clever-hot-reload/build/clever-hot-reload next to the Cuju checkout",
            ),
        };
        format!(
            "set {CUJU_HOT_RELOAD_BIN_ENV}, add `{HOT_RELOAD_BINARY_NAME}` to PATH, or {build_hint}"
        )
    }

    /// The lookup as a `Result`; `NotFound` becomes an error carrying [`Self::install_guidance`].
    pub(crate) fn into_result(self) -> Result<PathBuf, CliError> {
        match self {
            Self::Found(path) => Ok(path),
            Self::NotFound { sibling_build } => Err(CliError::validation(format!(
                "could not locate `{HOT_RELOAD_BINARY_NAME}` binary ({})",
                Self::install_guidance(sibling_build.as_deref())
            ))),
            Self::InvalidOverride(error) => Err(error),
        }
    }
}

/// Looks for `clever-hot-reload` in order: `explicit` (the `CUJU_HOT_RELOAD_BIN` value), the
/// sibling checkout build `<parent of cuju_repository>/clever-hot-reload/build/clever-hot-reload`,
/// then `path_environment`. A non-blank `explicit` value is final: when it names no file, the
/// lookup is [`HotReloadToolLookup::InvalidOverride`] instead of falling through.
pub(crate) fn locate_clever_hot_reload(
    explicit: Option<&OsStr>,
    cuju_repository: Option<&Path>,
    path_environment: Option<&OsStr>,
) -> HotReloadToolLookup {
    if let Some(explicit) = explicit.map(|value| value.to_string_lossy())
        && !explicit.trim().is_empty()
    {
        let path = PathBuf::from(explicit.trim());
        if path.is_file() {
            return HotReloadToolLookup::Found(fs::canonicalize(&path).unwrap_or(path));
        }
        return HotReloadToolLookup::InvalidOverride(CliError::validation(format!(
            "{CUJU_HOT_RELOAD_BIN_ENV} `{}` does not exist (unset it to look next to the Cuju checkout and on PATH)",
            path.display()
        )));
    }

    let sibling_build = cuju_repository.and_then(Path::parent).map(|parent| {
        parent
            .join(HOT_RELOAD_BINARY_NAME)
            .join("build")
            .join(HOT_RELOAD_BINARY_NAME)
    });
    if let Some(sibling) = &sibling_build
        && sibling.is_file()
    {
        return HotReloadToolLookup::Found(
            fs::canonicalize(sibling).unwrap_or_else(|_| sibling.clone()),
        );
    }

    if let Some(found) = find_executable_in_path(HOT_RELOAD_BINARY_NAME, path_environment) {
        return HotReloadToolLookup::Found(found);
    }

    HotReloadToolLookup::NotFound { sibling_build }
}

/// [`locate_clever_hot_reload`] with this process's `CUJU_HOT_RELOAD_BIN`, Cuju checkout, and `PATH`.
pub(crate) fn locate_clever_hot_reload_from_environment() -> HotReloadToolLookup {
    let explicit = env::var_os(CUJU_HOT_RELOAD_BIN_ENV);
    let path_environment = env::var_os("PATH");
    locate_clever_hot_reload(
        explicit.as_deref(),
        detect_cuju_repo_root().as_deref(),
        path_environment.as_deref(),
    )
}

/// Locates the `clever-hot-reload` binary (`CUJU_HOT_RELOAD_BIN` -> sibling
/// `../clever-hot-reload/build/clever-hot-reload` next to the Cuju checkout -> `PATH`).
pub fn resolve_clever_hot_reload_bin() -> Result<PathBuf, CliError> {
    locate_clever_hot_reload_from_environment().into_result()
}

fn shell_single_quote(text: &str) -> String {
    let mut output = String::with_capacity(text.len() + 2);
    output.push('\'');
    for character in text.chars() {
        if character == '\'' {
            output.push_str("'\\''");
        } else {
            output.push(character);
        }
    }
    output.push('\'');
    output
}

/// `clever-hot-reload` relinks `link_inputs` (the bridge archive) on every edit, and the bridge
/// loads `host_library` at runtime through [`cuju_host_abi::CUJU_HOST_LIB_ENV`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_interactive_hot_reload_command(
    hot_reload_binary: &Path,
    project_directory: &Path,
    manifest: &CujuManifest,
    link_inputs: &NativeLinkInputs,
    output_binary: &Path,
    entry_file: &Path,
    used_entry_shim: bool,
    host_library: &Path,
    state_file: &Path,
    arguments: &DevArgs,
) -> Command {
    let clever_binary = clever_binary();
    let build_command =
        dev_build_shell_command(&clever_binary, entry_file, link_inputs, output_binary);

    let mut hot_reload_command = Command::new(hot_reload_binary);
    hot_reload_command
        .current_dir(project_directory)
        .arg("--caps=host");
    for link_path in link_inputs.ordered_paths() {
        hot_reload_command.arg("--link").arg(link_path);
    }
    hot_reload_command
        .arg("--dev")
        .arg("--build-cmd")
        .arg(&build_command)
        .arg("-o")
        .arg(output_binary);
    add_watch_paths(
        &mut hot_reload_command,
        project_directory,
        manifest,
        used_entry_shim,
    );
    hot_reload_command.arg(entry_file);

    hot_reload_command.env("CLEVER", &clever_binary);
    // The driver runs the build in the project directory. This only fails when the current
    // directory is gone, and then the build reports it.
    let _ = cuju_abi::absolutize_clever_env(&mut hot_reload_command);
    apply_host_runtime_env(
        &mut hot_reload_command,
        Some(host_library),
        Some(state_file),
        manifest,
        used_entry_shim,
        arguments,
    );
    hot_reload_command
}

/// The shell-quoted `clever c --exe --split-units --dev` line `clever-hot-reload` rebuilds with.
fn dev_build_shell_command(
    clever_binary: &str,
    entry_file: &Path,
    link_inputs: &NativeLinkInputs,
    output_binary: &Path,
) -> String {
    let mut build_command_parts = vec![
        shell_single_quote(clever_binary),
        String::from("c"),
        shell_single_quote(&entry_file.to_string_lossy()),
        String::from("--exe"),
        String::from("--split-units"),
        String::from("--caps=host"),
        String::from("--dev"),
        String::from("--no-opt"),
    ];
    for link_path in link_inputs.ordered_paths() {
        build_command_parts.push(String::from("--link"));
        build_command_parts.push(shell_single_quote(&link_path.to_string_lossy()));
    }
    build_command_parts.push(String::from("-o"));
    build_command_parts.push(shell_single_quote(&output_binary.to_string_lossy()));
    build_command_parts.join(" ")
}

/// `-w` for the inputs `clever-hot-reload` cannot see through the entry's imports: `src/` when
/// the entry is the generated shim, plus assets, locales, and `cuju.toml` when they exist.
fn add_watch_paths(
    hot_reload_command: &mut Command,
    project_directory: &Path,
    manifest: &CujuManifest,
    used_entry_shim: bool,
) {
    if used_entry_shim {
        let source_directory = project_directory.join("src");
        if source_directory.is_dir() {
            hot_reload_command.arg("-w").arg(&source_directory);
        }
    }
    let assets_directory = project_directory.join(&manifest.assets.directory);
    if assets_directory.is_dir() {
        hot_reload_command.arg("-w").arg(&assets_directory);
    }
    let locales_directory = project_directory.join(&manifest.i18n.locales_directory);
    if locales_directory.is_dir() {
        hot_reload_command.arg("-w").arg(&locales_directory);
    }
    let cuju_toml = project_directory.join("cuju.toml");
    if cuju_toml.is_file() {
        hot_reload_command.arg("-w").arg(&cuju_toml);
    }
}

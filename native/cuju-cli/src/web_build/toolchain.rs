//! Discovery of `clang`, `wasm-ld`, and the Web runtime ES module directory.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::{env, fs};

use super::module_graph::discover_web_runtime_modules;
use crate::codegen::detect_cuju_repo_root;
use crate::i18n_tool::find_executable_in_path;
use crate::manifest::CleverManifest;

/// Names the `clang` used for `--target=wasm32` compilation.
pub(super) const WASM_CLANG_OVERRIDE_ENV: &str = "CLEVER_CC";
/// Names the `wasm-ld` used to link Clever Wasm32 object files.
pub(super) const WASM_LD_OVERRIDE_ENV: &str = "CLEVER_WASM_LD";

/// Fixed LLVM `clang` locations, searched before `PATH`.
pub(super) const LLVM_CLANG_CANDIDATES: [&str; 2] = [
    "/opt/homebrew/opt/llvm/bin/clang",
    "/usr/local/opt/llvm/bin/clang",
];
/// Fixed LLVM `wasm-ld` locations, searched after `PATH`.
pub(super) const LLVM_WASM_LD_CANDIDATES: [&str; 2] = [
    "/opt/homebrew/opt/llvm/bin/wasm-ld",
    "/usr/local/opt/llvm/bin/wasm-ld",
];
/// `wasm-ld` names searched on `PATH`, in order.
const WASM_LD_PATH_NAMES: [&str; 4] = ["wasm-ld", "wasm-ld-19", "wasm-ld-18", "wasm-ld-20"];

/// A Web toolchain program and how it was chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WebToolLocation {
    pub(super) program: String,
    /// The override environment variable that named `program`, or `None` when it was found on a
    /// fixed LLVM path or `PATH`.
    pub(super) override_variable: Option<&'static str>,
}

impl WebToolLocation {
    fn discovered(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            override_variable: None,
        }
    }
}

/// A set, nonblank override names the program as is. Unset or blank means search.
fn explicit_override(
    variable: &'static str,
    override_value: Option<&str>,
) -> Option<WebToolLocation> {
    override_value
        .filter(|value| !value.trim().is_empty())
        .map(|value| WebToolLocation {
            program: value.to_owned(),
            override_variable: Some(variable),
        })
}

fn first_existing_file(candidates: &[&str]) -> Option<WebToolLocation> {
    candidates
        .iter()
        .find(|candidate| Path::new(candidate).is_file())
        .map(|candidate| WebToolLocation::discovered(*candidate))
}

/// Locates `clang` suitable for `--target=wasm32` compilation.
/// Search order: `CLEVER_CC` env var -> `/opt/homebrew/opt/llvm/bin/clang` ->
/// `/usr/local/opt/llvm/bin/clang` -> `clang` on `PATH`.
pub fn find_wasm_clang() -> Option<String> {
    locate_wasm_clang_from_environment().map(|location| location.program)
}

/// [`find_wasm_clang`], keeping whether `CLEVER_CC` chose the program.
pub(super) fn locate_wasm_clang_from_environment() -> Option<WebToolLocation> {
    let override_value = env::var(WASM_CLANG_OVERRIDE_ENV).ok();
    let path_environment = env::var_os("PATH");
    locate_wasm_clang(
        override_value.as_deref(),
        path_environment.as_deref(),
        &LLVM_CLANG_CANDIDATES,
    )
}

/// The `clang` lookup from explicit inputs: `override_value` (`CLEVER_CC`), then
/// `fixed_candidates`, then `clang` on `path_environment`.
pub(super) fn locate_wasm_clang(
    override_value: Option<&str>,
    path_environment: Option<&OsStr>,
    fixed_candidates: &[&str],
) -> Option<WebToolLocation> {
    explicit_override(WASM_CLANG_OVERRIDE_ENV, override_value)
        .or_else(|| first_existing_file(fixed_candidates))
        .or_else(|| {
            find_executable_in_path("clang", path_environment)
                .map(|path| WebToolLocation::discovered(path.to_string_lossy()))
        })
}

/// Locates `wasm-ld` for linking Clever Wasm32 object files.
/// Search order: `CLEVER_WASM_LD` env var -> `wasm-ld` / `wasm-ld-19` / `wasm-ld-18` /
/// `wasm-ld-20` on `PATH` -> Homebrew / `/usr/local` LLVM paths.
pub fn find_wasm_ld() -> Option<String> {
    locate_wasm_ld_from_environment().map(|location| location.program)
}

/// [`find_wasm_ld`], keeping whether `CLEVER_WASM_LD` chose the program.
pub(super) fn locate_wasm_ld_from_environment() -> Option<WebToolLocation> {
    let override_value = env::var(WASM_LD_OVERRIDE_ENV).ok();
    let path_environment = env::var_os("PATH");
    locate_wasm_ld(
        override_value.as_deref(),
        path_environment.as_deref(),
        &LLVM_WASM_LD_CANDIDATES,
    )
}

/// The `wasm-ld` lookup from explicit inputs: `override_value` (`CLEVER_WASM_LD`), then the
/// `wasm-ld` names on `path_environment`, then `fixed_candidates`.
pub(super) fn locate_wasm_ld(
    override_value: Option<&str>,
    path_environment: Option<&OsStr>,
    fixed_candidates: &[&str],
) -> Option<WebToolLocation> {
    explicit_override(WASM_LD_OVERRIDE_ENV, override_value)
        .or_else(|| {
            WASM_LD_PATH_NAMES.iter().find_map(|name| {
                find_executable_in_path(name, path_environment)
                    .map(|path| WebToolLocation::discovered(path.to_string_lossy()))
            })
        })
        .or_else(|| first_existing_file(fixed_candidates))
}

/// Locates `<cuju_repo>/web/src/` containing the zero-dependency Native DOM runtime JS modules.
pub fn find_web_runtime_dir(
    project_directory: Option<&Path>,
    clever_manifest: Option<&CleverManifest>,
) -> Option<PathBuf> {
    if let Ok(explicit) = env::var("CUJU_WEB_RUNTIME_DIR")
        && !explicit.trim().is_empty()
    {
        let path = PathBuf::from(explicit);
        if has_all_web_runtime_modules(&path) {
            return Some(fs::canonicalize(&path).unwrap_or(path));
        }
    }

    if let (Some(project), Some(manifest)) = (project_directory, clever_manifest)
        && let Some(cuju_relative) = manifest.path_dependencies.get("cuju")
    {
        let cuju_root = if cuju_relative.is_absolute() {
            cuju_relative.clone()
        } else {
            project.join(cuju_relative)
        };
        let web_source = cuju_root.join("web").join("src");
        if has_all_web_runtime_modules(&web_source) {
            return Some(fs::canonicalize(&web_source).unwrap_or(web_source));
        }
    }

    if let Some(repository_root) = detect_cuju_repo_root() {
        let web_source = repository_root.join("web").join("src");
        if has_all_web_runtime_modules(&web_source) {
            return Some(fs::canonicalize(&web_source).unwrap_or(web_source));
        }
    }

    if let Some(project) = project_directory {
        let local_web_source = project.join("web").join("src");
        if has_all_web_runtime_modules(&local_web_source) {
            return Some(fs::canonicalize(&local_web_source).unwrap_or(local_web_source));
        }
    }

    None
}

fn has_all_web_runtime_modules(directory: &Path) -> bool {
    discover_web_runtime_modules(directory).is_ok()
}

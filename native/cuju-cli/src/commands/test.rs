//! `cuju test`: format/type checks, optional proofs, and a headless `UiTestHarness` run.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use cuju_abi::compile_dynamic_library;
use cuju_testing::UiTestHarness;

use crate::cli::TestArgs;
use crate::codegen::generate_abi_shim;
use crate::error::CliError;
use crate::i18n_tool::run_i18n_codegen_if_enabled;
use crate::manifest::{CleverManifest, CujuManifest};

use super::canonical_project_dir;
use super::clever::{clever_binary, clever_command_in_project};
use super::process::{TempFileGuard, run_checked_command, unique_temp_path};

/// Result summary for `cuju test`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestSummary {
    pub project_directory: PathBuf,
    pub clever_files_checked: usize,
    pub proved: bool,
    pub parity_verified: bool,
    pub frames_stepped: u64,
    pub window_title: String,
}

/// Runs `[i18n]` hook (if enabled), `clever check`, `clever fmt --check`, optional persistent-cache
/// `clever prove`, compiles the ABI shim `.so`, and executes `cuju_testing::UiTestHarness` (with
/// state roundtrip and optional `stepFast == stepNaive` 0-diff pixel parity).
pub fn cmd_test(arguments: &TestArgs) -> Result<TestSummary, CliError> {
    let project_directory = canonical_project_dir(&arguments.project_directory)?;
    let manifest = CujuManifest::load_from_project(&project_directory)?;
    let clever_manifest = CleverManifest::load_from_project(&project_directory)?;

    let _ = run_i18n_codegen_if_enabled(&project_directory, &manifest)?;

    let clever_binary = clever_binary();
    let clever_files = collect_project_clvr_files(&project_directory)?;
    if clever_files.is_empty() {
        return Err(CliError::validation(format!(
            "no `.clvr` files found under {}/src",
            project_directory.display()
        )));
    }

    // 1-2. `clever check` and `clever fmt --check` on project sources
    check_project_sources(&clever_binary, &project_directory, &clever_files)?;

    // 3. Optional persistent-cache `clever prove`
    if arguments.prove {
        prove_with_persistent_cache(&clever_binary, &project_directory, &manifest.app.entry)?;
    }

    // 4. Generate & compile ABI shim `.so` into a cleaned-up temp path
    let shim = generate_abi_shim(&project_directory, &manifest, &clever_manifest)?;
    let temporary_library_guard = TempFileGuard(unique_temp_path("test_app", "so"));
    compile_dynamic_library(&shim.entry_file, &temporary_library_guard.0)?;

    // 5. Execute `UiTestHarness::new_dynamic` (+ optional `stepFast == stepNaive` parity)
    let (frames_stepped, window_title) =
        run_ui_harness(&temporary_library_guard.0, &manifest, arguments.parity)?;

    Ok(TestSummary {
        project_directory,
        clever_files_checked: clever_files.len(),
        proved: arguments.prove,
        parity_verified: arguments.parity,
        frames_stepped,
        window_title,
    })
}

/// `clever check` on each source, then `clever fmt --check` on all of them.
fn check_project_sources(
    clever_binary: &str,
    project_directory: &Path,
    clever_files: &[PathBuf],
) -> Result<(), CliError> {
    for file in clever_files {
        let mut check_command = clever_command_in_project(clever_binary, project_directory)?;
        check_command.arg("check").arg(file);
        run_checked_command(check_command, &format!("clever check {}", file.display()))?;
    }

    let mut format_command = clever_command_in_project(clever_binary, project_directory)?;
    format_command.arg("fmt").arg("--check");
    for file in clever_files {
        format_command.arg(file);
    }
    run_checked_command(format_command, "clever fmt --check")?;
    Ok(())
}

/// `clever prove` on the entry with a persistent proof cache; the proof output is discarded.
fn prove_with_persistent_cache(
    clever_binary: &str,
    project_directory: &Path,
    entry: &str,
) -> Result<(), CliError> {
    let prove_cache = resolve_prove_cache_dir()?;
    fs::create_dir_all(&prove_cache).map_err(|error| {
        CliError::io(
            format!("failed to create prove cache {}", prove_cache.display()),
            error,
        )
    })?;
    let temporary_proofs = TempFileGuard(unique_temp_path("prove", "proofs.json"));
    let entry_path = project_directory.join(entry);
    let mut prove_command = clever_command_in_project(clever_binary, project_directory)?;
    prove_command
        .arg("prove")
        .arg(&entry_path)
        .arg("--cache")
        .arg(&prove_cache)
        .arg("-o")
        .arg(&temporary_proofs.0);
    run_checked_command(prove_command, "clever prove")?;
    Ok(())
}

/// Pumps the initial and an idle retained frame, checks the title, and round-trips the state.
/// Returns the frame count and the final window title.
fn run_ui_harness(
    library_path: &Path,
    manifest: &CujuManifest,
    parity: bool,
) -> Result<(u64, String), CliError> {
    let mut harness = UiTestHarness::new_dynamic(
        library_path,
        manifest.app.width,
        manifest.app.height,
        1.0,
        manifest.app.dark_mode.unwrap_or(false),
    )?;
    if parity {
        harness = harness.with_parity_check(true);
    }

    // Frame 1: initial build
    let first_frame = harness.pump_frame()?;
    if first_frame.quad_count == 0 {
        return Err(CliError::validation(
            "UiTestHarness initial frame rendered 0 quads",
        ));
    }
    harness.assert_window_title(&manifest.app.title)?;

    // Frame 2: idle retained frame (exercises memo/patch + stepFast == stepNaive parity)
    let _second_frame = harness.pump_frame()?;

    // Frame 3: save_state -> load_state -> pump_frame roundtrip verification
    harness.assert_state_roundtrip()?;

    Ok((harness.frame_count(), harness.window_title().to_owned()))
}

fn collect_project_clvr_files(project_directory: &Path) -> Result<Vec<PathBuf>, CliError> {
    let source_directory = project_directory.join("src");
    let mut files = Vec::new();
    if source_directory.is_dir() {
        collect_clvr_recursive(&source_directory, &mut files)?;
    }
    files.sort();
    Ok(files)
}

fn collect_clvr_recursive(directory: &Path, output: &mut Vec<PathBuf>) -> Result<(), CliError> {
    let entries = fs::read_dir(directory)
        .map_err(|error| CliError::io(format!("failed to read {}", directory.display()), error))?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            CliError::io(
                format!("failed to read entry in {}", directory.display()),
                error,
            )
        })?;
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|file_name| file_name.to_str())
            && name.starts_with('.')
        {
            continue;
        }
        let file_type = entry
            .file_type()
            .map_err(|error| CliError::io(format!("failed to stat {}", path.display()), error))?;
        if file_type.is_dir() {
            collect_clvr_recursive(&path, output)?;
        } else if file_type.is_file()
            && path.extension().and_then(|extension| extension.to_str()) == Some("clvr")
        {
            output.push(path);
        }
    }
    Ok(())
}

fn resolve_prove_cache_dir() -> Result<PathBuf, CliError> {
    if let Ok(explicit) = env::var("CUJU_PROVE_CACHE")
        && !explicit.trim().is_empty()
    {
        return Ok(PathBuf::from(explicit));
    }
    if let Ok(xdg_cache_home) = env::var("XDG_CACHE_HOME")
        && !xdg_cache_home.trim().is_empty()
    {
        return Ok(PathBuf::from(xdg_cache_home)
            .join("cuju")
            .join("prove-cache"));
    }
    if let Ok(home) = env::var("HOME")
        && !home.trim().is_empty()
    {
        return Ok(PathBuf::from(home)
            .join(".cache")
            .join("cuju")
            .join("prove-cache"));
    }
    Ok(env::temp_dir().join("cuju-prove-cache"))
}

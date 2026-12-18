//! Web target diagnostics for `cuju doctor`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{env, fs};

use super::compile::WebTempDir;
use super::module_graph::discover_web_runtime_modules;
use super::toolchain::{
    WASM_CLANG_OVERRIDE_ENV, WASM_LD_OVERRIDE_ENV, WebToolLocation, find_web_runtime_dir,
    locate_wasm_clang_from_environment, locate_wasm_ld_from_environment,
};
use crate::commands::DoctorCheck;
use crate::manifest::CleverManifest;

/// Appended to every failed optional Web check: what needs the missing component.
pub(super) const WEB_TARGET_PURPOSE: &str =
    "optional: only `cuju build --target web` and `cuju dev --target web` need it";

/// Produces Web target diagnostic checks for `cuju doctor`. They are optional, since only
/// `--target web` needs them, except that a `CLEVER_CC` or `CLEVER_WASM_LD` naming a program
/// that does not work is a `[WARN]`.
pub fn probe_web_doctor_checks(project_directory: &Path) -> Vec<DoctorCheck> {
    vec![
        wasm_clang_check(locate_wasm_clang_from_environment()),
        wasm_ld_check(locate_wasm_ld_from_environment()),
        web_runtime_check(located_web_runtime(project_directory)),
    ]
}

fn web_check(name: &str, passed: bool, optional: bool, detail: String) -> DoctorCheck {
    DoctorCheck {
        name: name.to_owned(),
        passed,
        optional,
        detail,
    }
}

/// A located program failed its probe. When an override variable named it the user asked for
/// exactly that program, so it is a `[WARN]`; a discovered one is `[OPT]`.
fn failed_tool_check(name: &str, location: &WebToolLocation, problem: String) -> DoctorCheck {
    match location.override_variable {
        Some(variable) => web_check(
            name,
            false,
            false,
            format!(
                "{problem}; `{variable}` names this program: fix it, or unset it to search the default locations"
            ),
        ),
        None => web_check(
            name,
            false,
            true,
            format!("{problem}; {WEB_TARGET_PURPOSE}"),
        ),
    }
}

/// `clang` must actually compile a trivial translation unit for wasm32.
pub(super) fn wasm_clang_check(location: Option<WebToolLocation>) -> DoctorCheck {
    const NAME: &str = "web-clang";
    let Some(location) = location else {
        return web_check(
            NAME,
            false,
            true,
            format!(
                "`clang` not found; {WEB_TARGET_PURPOSE} (install clang or set {WASM_CLANG_OVERRIDE_ENV})"
            ),
        );
    };
    let clang_binary = &location.program;
    match compile_wasm_probe(clang_binary) {
        Ok(output) if output.status.success() => {
            let version = first_output_line(clang_binary, &["--version"]);
            web_check(
                NAME,
                true,
                true,
                format!("{clang_binary} (--target=wasm32 ok; {version})"),
            )
        }
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let summary = stderr.lines().next().unwrap_or("wasm32 target failed");
            failed_tool_check(
                NAME,
                &location,
                format!("{clang_binary} lacks working --target=wasm32 ({summary})"),
            )
        }
        Err(error) => failed_tool_check(
            NAME,
            &location,
            format!("failed to probe `{clang_binary}` for wasm32 ({error})"),
        ),
    }
}

fn compile_wasm_probe(clang_binary: &str) -> std::io::Result<Output> {
    let temporary_directory = WebTempDir::create_in(&env::temp_dir(), "doctor_wasm")?;
    let source = temporary_directory.file("probe.c");
    let object = temporary_directory.file("probe.o");
    fs::write(&source, "int _cuju_wasm_probe(void) { return 0; }\n")?;
    Command::new(clang_binary)
        .args([
            "--target=wasm32",
            "-mcpu=mvp",
            "-mmultivalue",
            "-Xclang",
            "-target-abi",
            "-Xclang",
            "experimental-mv",
            "-std=c11",
            "-ffreestanding",
            "-nostdlib",
            "-c",
            "-x",
            "c",
        ])
        .arg(source)
        .arg("-o")
        .arg(object)
        .output()
}

/// `wasm-ld --version` must succeed.
pub(super) fn wasm_ld_check(location: Option<WebToolLocation>) -> DoctorCheck {
    const NAME: &str = "wasm-ld";
    let Some(location) = location else {
        return web_check(
            NAME,
            false,
            true,
            format!(
                "`wasm-ld` not found; {WEB_TARGET_PURPOSE} (install `lld` or set {WASM_LD_OVERRIDE_ENV})"
            ),
        );
    };
    let linker_binary = &location.program;
    match Command::new(linker_binary).arg("--version").output() {
        Ok(output) if output.status.success() => {
            let version = extract_first_line(&output.stdout, &output.stderr);
            web_check(NAME, true, true, format!("{linker_binary}: {version}"))
        }
        Ok(output) => failed_tool_check(
            NAME,
            &location,
            format!(
                "`{linker_binary}` exited with {:?}: {}",
                output.status.code(),
                extract_first_line(&output.stdout, &output.stderr)
            ),
        ),
        Err(error) => failed_tool_check(
            NAME,
            &location,
            format!("`{linker_binary}` failed to run ({error})"),
        ),
    }
}

fn located_web_runtime(project_directory: &Path) -> Option<PathBuf> {
    let clever_manifest = CleverManifest::load_from_project(project_directory).ok();
    find_web_runtime_dir(Some(project_directory), clever_manifest.as_ref())
}

/// The located `web/src/` must hold every runtime module.
pub(super) fn web_runtime_check(directory: Option<PathBuf>) -> DoctorCheck {
    const NAME: &str = "web-runtime";
    let Some(directory) = directory else {
        return web_check(
            NAME,
            false,
            true,
            format!(
                "could not locate Cuju `web/src/` runtime modules; {WEB_TARGET_PURPOSE} (check `[deps].cuju` path or set CUJU_WEB_RUNTIME_DIR)"
            ),
        );
    };
    match discover_web_runtime_modules(&directory) {
        Ok(modules) => web_check(
            NAME,
            true,
            true,
            format!("found {} ({} modules)", directory.display(), modules.len()),
        ),
        Err(error) => web_check(
            NAME,
            false,
            true,
            format!(
                "invalid web runtime at {}: {error}; {WEB_TARGET_PURPOSE}",
                directory.display()
            ),
        ),
    }
}

fn first_output_line(program: &str, arguments: &[&str]) -> String {
    match Command::new(program).args(arguments).output() {
        Ok(output) => extract_first_line(&output.stdout, &output.stderr),
        Err(_) => String::from("unknown version"),
    }
}

fn extract_first_line(stdout: &[u8], stderr: &[u8]) -> String {
    let stdout_text = String::from_utf8_lossy(stdout);
    let stderr_text = String::from_utf8_lossy(stderr);
    stdout_text
        .lines()
        .chain(stderr_text.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("found")
        .to_owned()
}

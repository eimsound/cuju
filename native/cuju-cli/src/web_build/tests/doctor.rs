//! `cuju doctor` Web checks: a missing or broken discovered tool is `[OPT]` and says that only
//! `--target web` needs it; a broken program named by `CLEVER_CC` / `CLEVER_WASM_LD` is `[WARN]`.
//! Every input is passed explicitly, so no test reads or changes the process environment.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::commands::DoctorCheck;
use crate::web_build::compile::WebTempDir;
use crate::web_build::doctor::{
    WEB_TARGET_PURPOSE, wasm_clang_check, wasm_ld_check, web_runtime_check,
};
use crate::web_build::toolchain::{
    WASM_CLANG_OVERRIDE_ENV, WASM_LD_OVERRIDE_ENV, WebToolLocation, locate_wasm_clang,
    locate_wasm_ld,
};

/// Accepts any arguments and succeeds, like a working `clang` or `wasm-ld`.
const WORKING_TOOL: &str = "#!/bin/sh\necho fake-llvm 1.0\n";
/// Fails like a `clang` without the wasm32 target, or a broken `wasm-ld`.
const BROKEN_TOOL: &str = "#!/bin/sh\necho 'error: unknown target triple wasm32' >&2\nexit 1\n";

fn write_tool(path: &Path, script: &str) -> String {
    fs::create_dir_all(path.parent().expect("tool parent")).unwrap();
    fs::write(path, script).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

fn discovered(program: &str) -> Option<WebToolLocation> {
    Some(WebToolLocation {
        program: program.to_owned(),
        override_variable: None,
    })
}

fn overridden(variable: &'static str, program: &str) -> Option<WebToolLocation> {
    Some(WebToolLocation {
        program: program.to_owned(),
        override_variable: Some(variable),
    })
}

fn assert_optional_failure(check: &DoctorCheck) {
    assert!(!check.passed && check.optional, "{check:?}");
    assert_eq!(check.status_tag(), "[OPT] ", "{check:?}");
    assert!(check.detail.contains(WEB_TARGET_PURPOSE), "{check:?}");
    assert!(check.detail.contains("optional"), "{check:?}");
}

fn assert_override_warning(check: &DoctorCheck, variable: &str, program: &str) {
    assert!(!check.passed && !check.optional, "{check:?}");
    assert_eq!(check.status_tag(), "[WARN]", "{check:?}");
    assert!(check.detail.contains(variable), "{check:?}");
    assert!(check.detail.contains(program), "{check:?}");
}

struct Fixture {
    _temporary: WebTempDir,
    working: String,
    broken: String,
    missing: String,
}

fn fixture(label: &str) -> Fixture {
    let temporary = WebTempDir::create_in(&std::env::temp_dir(), label).expect("test directory");
    let working = write_tool(&temporary.file("working/tool"), WORKING_TOOL);
    let broken = write_tool(&temporary.file("broken/tool"), BROKEN_TOOL);
    let missing = temporary
        .file("missing/tool")
        .to_string_lossy()
        .into_owned();
    Fixture {
        _temporary: temporary,
        working,
        broken,
        missing,
    }
}

#[test]
fn web_clang_check_is_optional_unless_clever_cc_names_a_broken_program() {
    let tools = fixture("doctor_web_clang");

    let absent = wasm_clang_check(None);
    assert_optional_failure(&absent);
    assert!(
        absent.detail.contains(WASM_CLANG_OVERRIDE_ENV),
        "{absent:?}"
    );

    for program in [&tools.broken, &tools.missing] {
        let check = wasm_clang_check(discovered(program));
        assert_optional_failure(&check);
        assert!(check.detail.contains(program.as_str()), "{check:?}");

        let check = wasm_clang_check(overridden(WASM_CLANG_OVERRIDE_ENV, program));
        assert_override_warning(&check, WASM_CLANG_OVERRIDE_ENV, program);
    }
    let web_incapable = wasm_clang_check(discovered(&tools.broken));
    assert!(
        web_incapable
            .detail
            .contains("unknown target triple wasm32"),
        "{web_incapable:?}"
    );

    for location in [
        discovered(&tools.working),
        overridden(WASM_CLANG_OVERRIDE_ENV, &tools.working),
    ] {
        let check = wasm_clang_check(location);
        assert!(check.passed, "{check:?}");
        assert!(check.detail.contains("--target=wasm32 ok"), "{check:?}");
    }
}

#[test]
fn wasm_ld_check_is_optional_unless_clever_wasm_ld_names_a_broken_program() {
    let tools = fixture("doctor_wasm_ld");

    let absent = wasm_ld_check(None);
    assert_optional_failure(&absent);
    assert!(absent.detail.contains(WASM_LD_OVERRIDE_ENV), "{absent:?}");

    for program in [&tools.broken, &tools.missing] {
        let check = wasm_ld_check(discovered(program));
        assert_optional_failure(&check);
        assert!(check.detail.contains(program.as_str()), "{check:?}");

        let check = wasm_ld_check(overridden(WASM_LD_OVERRIDE_ENV, program));
        assert_override_warning(&check, WASM_LD_OVERRIDE_ENV, program);
    }

    for location in [
        discovered(&tools.working),
        overridden(WASM_LD_OVERRIDE_ENV, &tools.working),
    ] {
        let check = wasm_ld_check(location);
        assert!(check.passed, "{check:?}");
        assert!(check.detail.ends_with("fake-llvm 1.0"), "{check:?}");
    }
}

#[test]
fn web_runtime_check_failures_say_only_target_web_needs_it() {
    let temporary =
        WebTempDir::create_in(&std::env::temp_dir(), "doctor_web_runtime").expect("directory");
    let empty = temporary.file("web/src");
    fs::create_dir_all(&empty).unwrap();

    assert_optional_failure(&web_runtime_check(None));
    let invalid = web_runtime_check(Some(empty.clone()));
    assert_optional_failure(&invalid);
    assert!(
        invalid.detail.contains(&empty.display().to_string()),
        "{invalid:?}"
    );
}

/// A `PATH` holding one directory with an executable `name`, and that directory.
fn path_with_tool(temporary: &WebTempDir, name: &str) -> (OsString, PathBuf) {
    let directory = temporary.file("bin");
    let program = directory.join(name);
    write_tool(&program, WORKING_TOOL);
    (directory.clone().into_os_string(), program)
}

#[test]
fn a_nonblank_override_wins_and_a_blank_one_falls_back_to_the_search() {
    let temporary =
        WebTempDir::create_in(&std::env::temp_dir(), "doctor_web_lookup").expect("directory");
    let (clang_path, clang) = path_with_tool(&temporary, "clang");
    let clang_text = clang.to_string_lossy().into_owned();
    let empty_path = temporary.file("empty");
    fs::create_dir_all(&empty_path).unwrap();
    let no_fixed: [&str; 0] = [];

    // A nonblank override is used as is, even when it does not exist.
    let named = locate_wasm_clang(Some("/missing/clang"), Some(&clang_path), &no_fixed);
    assert_eq!(named, overridden(WASM_CLANG_OVERRIDE_ENV, "/missing/clang"));

    for override_value in [None, Some(""), Some("  ")] {
        assert_eq!(
            locate_wasm_clang(override_value, Some(&clang_path), &no_fixed),
            discovered(&clang_text),
            "{override_value:?}"
        );
        assert_eq!(
            locate_wasm_clang(override_value, Some(empty_path.as_os_str()), &no_fixed),
            None
        );
        assert_eq!(locate_wasm_clang(override_value, None, &no_fixed), None);
        // Fixed LLVM paths come before `PATH` for `clang`.
        assert_eq!(
            locate_wasm_clang(override_value, Some(empty_path.as_os_str()), &[&clang_text]),
            discovered(&clang_text)
        );
    }
}

#[test]
fn wasm_ld_lookup_honours_its_override_then_versioned_names_on_path() {
    let temporary =
        WebTempDir::create_in(&std::env::temp_dir(), "doctor_wasm_ld_lookup").expect("directory");
    let (linker_path, linker) = path_with_tool(&temporary, "wasm-ld-19");
    let linker_text = linker.to_string_lossy().into_owned();
    let empty_path = temporary.file("empty");
    fs::create_dir_all(&empty_path).unwrap();
    let no_fixed: [&str; 0] = [];

    assert_eq!(
        locate_wasm_ld(Some("/missing/wasm-ld"), Some(&linker_path), &no_fixed),
        overridden(WASM_LD_OVERRIDE_ENV, "/missing/wasm-ld")
    );
    for override_value in [None, Some(" ")] {
        assert_eq!(
            locate_wasm_ld(override_value, Some(&linker_path), &no_fixed),
            discovered(&linker_text)
        );
        assert_eq!(
            locate_wasm_ld(override_value, Some(empty_path.as_os_str()), &no_fixed),
            None
        );
        assert_eq!(
            locate_wasm_ld(override_value, None, &[&linker_text]),
            discovered(&linker_text)
        );
    }
}

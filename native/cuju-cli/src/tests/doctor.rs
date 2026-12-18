//! `cuju doctor`: the `clever` check reports the toolchain pinned by the project.
//!
//! `CUJU_CLEVER_BIN` and the working directory are process-wide, and the end-to-end tests that
//! run in parallel read `CUJU_CLEVER_BIN` too. So these tests never change them in this process:
//! each re-runs itself in a child process with its own environment and working directory, and
//! the child writes the `clever` check to a file.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::DoctorArgs;
use crate::codegen::detect_cuju_repo_root;
use crate::commands::{
    DoctorCheck, DoctorReport, HotReloadToolLookup, cmd_doctor, locate_clever_hot_reload,
};

use super::support::{make_temp_dir, write_executable_script};

/// Set in the child: the project to run `cuju doctor` on.
const CHILD_PROJECT_ENV: &str = "CUJU_CLI_TEST_DOCTOR_PROJECT";
/// Set in the child: where to write the `clever` check (`ok` or `fail`, a newline, `optional` or
/// `required`, a newline, the detail).
const CHILD_REPORT_ENV: &str = "CUJU_CLI_TEST_DOCTOR_REPORT";
/// Optionally set in the child: the name of the check to write instead of `clever`.
const CHILD_CHECK_NAME_ENV: &str = "CUJU_CLI_TEST_DOCTOR_CHECK";

/// A fake `clever` that prints its working directory as its version.
const PRINT_CWD_CLEVER: &str = "#!/bin/sh\npwd -P\n";
/// A fake `clever` that prints the toolchain directory it was given as its version.
const PRINT_TOOLCHAIN_CLEVER: &str = "#!/bin/sh\necho \"$CLEVER_TOOLCHAIN\"\n";

/// In the child process, runs `cuju doctor`, writes its `clever` check (or the check named by
/// [`CHILD_CHECK_NAME_ENV`]), and returns `true`.
fn report_clever_check_if_child() -> bool {
    let (Some(project), Some(report)) = (
        env::var_os(CHILD_PROJECT_ENV),
        env::var_os(CHILD_REPORT_ENV),
    ) else {
        return false;
    };
    let doctor = cmd_doctor(&DoctorArgs {
        project_directory: PathBuf::from(project),
    });
    let check_name = env::var(CHILD_CHECK_NAME_ENV).unwrap_or_else(|_| String::from("clever"));
    let check = doctor
        .checks
        .iter()
        .find(|item| item.name == check_name)
        .unwrap_or_else(|| panic!("doctor reports a `{check_name}` check"));
    let status = if check.passed { "ok" } else { "fail" };
    let requirement = if check.optional {
        "optional"
    } else {
        "required"
    };
    fs::write(report, format!("{status}\n{requirement}\n{}", check.detail))
        .expect("write child report");
    true
}

/// Re-runs the test `test_function` of this module in a child process started in `working_directory`
/// with `CUJU_CLEVER_BIN=clever_binary` plus `extra_environment`, and returns its `clever` check as
/// `(passed, detail)`.
fn clever_check_in_child(
    test_function: &str,
    working_directory: &Path,
    clever_binary: &OsStr,
    project: &Path,
    extra_environment: &[(&str, &str)],
) -> (bool, String) {
    let check = doctor_check_in_child(
        test_function,
        working_directory,
        clever_binary,
        project,
        extra_environment,
    );
    (check.passed, check.detail)
}

/// A doctor check as the child reported it.
struct ChildCheck {
    passed: bool,
    optional: bool,
    detail: String,
}

/// [`clever_check_in_child`] with the check's `optional` flag too.
fn doctor_check_in_child(
    test_function: &str,
    working_directory: &Path,
    clever_binary: &OsStr,
    project: &Path,
    extra_environment: &[(&str, &str)],
) -> ChildCheck {
    let (_, module) = module_path!()
        .split_once("::")
        .expect("crate-qualified module path");
    let report = working_directory.join("doctor_report.txt");
    let output = Command::new(env::current_exe().expect("test binary path"))
        .args([
            &format!("{module}::{test_function}"),
            "--exact",
            "--test-threads=1",
        ])
        .current_dir(working_directory)
        .env(CHILD_PROJECT_ENV, project)
        .env(CHILD_REPORT_ENV, &report)
        .env("CUJU_CLEVER_BIN", clever_binary)
        .envs(extra_environment.iter().copied())
        .output()
        .expect("re-run the test binary");
    assert!(
        output.status.success(),
        "child test failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let text = fs::read_to_string(&report).expect("child wrote the clever check");
    let mut lines = text.splitn(3, '\n');
    let status = lines.next().expect("status line");
    let requirement = lines.next().expect("requirement line");
    ChildCheck {
        passed: status == "ok",
        optional: requirement == "optional",
        detail: lines.next().expect("detail").to_owned(),
    }
}

#[test]
fn doctor_asks_clever_for_the_version_pinned_by_the_project() {
    if report_clever_check_if_child() {
        return;
    }
    let temporary = make_temp_dir("doctor_clever_cwd");
    let caller = temporary.0.join("caller");
    let project = temporary.0.join("project");
    fs::create_dir_all(&caller).unwrap();
    fs::create_dir_all(&project).unwrap();
    let clever = temporary.0.join("bin").join("clever");
    write_executable_script(&clever, PRINT_CWD_CLEVER);

    let (passed, detail) = clever_check_in_child(
        "doctor_asks_clever_for_the_version_pinned_by_the_project",
        &caller,
        clever.as_os_str(),
        &project,
        &[],
    );
    let expected = format!(
        "{}: {}",
        std::path::absolute(&clever).unwrap().display(),
        fs::canonicalize(&project).unwrap().display()
    );
    assert!(passed, "clever check failed: {detail}");
    assert_eq!(detail, expected, "clever must run in the project directory");
}

#[test]
fn doctor_resolves_a_relative_clever_bin_against_the_caller_dir() {
    if report_clever_check_if_child() {
        return;
    }
    let temporary = make_temp_dir("doctor_clever_relative");
    let caller = temporary.0.join("caller");
    let project = temporary.0.join("project");
    fs::create_dir_all(&project).unwrap();
    write_executable_script(&caller.join("tools").join("clever"), PRINT_CWD_CLEVER);

    let (passed, detail) = clever_check_in_child(
        "doctor_resolves_a_relative_clever_bin_against_the_caller_dir",
        &caller,
        OsStr::new("tools/clever"),
        &project,
        &[],
    );
    let canonical_caller = fs::canonicalize(&caller).unwrap();
    let expected = format!(
        "{}: {}",
        canonical_caller.join("tools").join("clever").display(),
        fs::canonicalize(&project).unwrap().display()
    );
    assert!(
        passed,
        "relative CUJU_CLEVER_BIN must still be found: {detail}"
    );
    assert_eq!(detail, expected);
}

#[test]
fn doctor_passes_a_relative_clever_toolchain_as_an_absolute_path() {
    if report_clever_check_if_child() {
        return;
    }
    let temporary = make_temp_dir("doctor_clever_toolchain");
    let caller = temporary.0.join("caller");
    let project = temporary.0.join("project");
    fs::create_dir_all(&caller).unwrap();
    fs::create_dir_all(&project).unwrap();
    let clever = temporary.0.join("bin").join("clever");
    write_executable_script(&clever, PRINT_TOOLCHAIN_CLEVER);

    let (passed, detail) = clever_check_in_child(
        "doctor_passes_a_relative_clever_toolchain_as_an_absolute_path",
        &caller,
        clever.as_os_str(),
        &project,
        &[("CLEVER_TOOLCHAIN", "tc")],
    );
    let expected = format!(
        "{}: {}",
        std::path::absolute(&clever).unwrap().display(),
        fs::canonicalize(&caller).unwrap().join("tc").display()
    );
    assert!(passed, "clever check failed: {detail}");
    assert_eq!(
        detail, expected,
        "a relative CLEVER_TOOLCHAIN must keep naming the caller's directory"
    );
}

#[test]
fn doctor_reports_the_static_host_archive_named_by_cuju_host_abi() {
    if report_clever_check_if_child() {
        return;
    }
    let temporary = make_temp_dir("doctor_static_host_archive");
    let caller = temporary.0.join("caller");
    let project = temporary.0.join("project");
    fs::create_dir_all(&caller).unwrap();
    fs::create_dir_all(&project).unwrap();
    // A `clever.toml` makes doctor use the project lookup, where a bad override is an error.
    fs::write(
        project.join("clever.toml"),
        "[package]\nname = \"doctor_static\"\n",
    )
    .unwrap();
    let clever = temporary.0.join("bin").join("clever");
    write_executable_script(&clever, PRINT_CWD_CLEVER);
    let static_library_name =
        cuju_host_abi::host_static_library_name_for_os(std::env::consts::OS).unwrap();
    let static_archive = temporary.0.join("artifacts").join(static_library_name);
    fs::create_dir_all(static_archive.parent().unwrap()).unwrap();
    fs::write(&static_archive, b"static-archive").unwrap();
    let static_archive_text = static_archive.to_string_lossy().into_owned();

    let (passed, detail) = clever_check_in_child(
        "doctor_reports_the_static_host_archive_named_by_cuju_host_abi",
        &caller,
        clever.as_os_str(),
        &project,
        &[
            (CHILD_CHECK_NAME_ENV, static_library_name),
            (
                cuju_host_abi::CUJU_HOST_STATIC_LIB_ENV,
                &static_archive_text,
            ),
        ],
    );
    assert!(passed, "{static_library_name} check failed: {detail}");
    assert_eq!(
        detail,
        format!(
            "found ({})",
            fs::canonicalize(&static_archive).unwrap().display()
        )
    );

    let missing_archive = temporary.0.join("missing").join(static_library_name);
    let missing_archive_text = missing_archive.to_string_lossy().into_owned();
    let (missing_passed, missing_detail) = clever_check_in_child(
        "doctor_reports_the_static_host_archive_named_by_cuju_host_abi",
        &caller,
        clever.as_os_str(),
        &project,
        &[
            (CHILD_CHECK_NAME_ENV, static_library_name),
            (
                cuju_host_abi::CUJU_HOST_STATIC_LIB_ENV,
                &missing_archive_text,
            ),
        ],
    );
    assert!(
        !missing_passed,
        "a missing override must fail: {missing_detail}"
    );
    assert!(
        missing_detail.contains(cuju_host_abi::CUJU_HOST_STATIC_LIB_ENV),
        "{missing_detail}"
    );
}

#[test]
fn doctor_tags_failed_optional_checks_apart_from_warnings() {
    let check = |name: &str, passed: bool, optional: bool| DoctorCheck {
        name: name.to_owned(),
        passed,
        optional,
        detail: format!("{name} detail"),
    };
    let report = DoctorReport {
        checks: vec![
            check("found", true, true),
            check("broken", false, false),
            check("absent", false, true),
        ],
        platforms: Vec::new(),
    };
    let text = report.to_string();
    assert!(text.contains("[OK]   found"), "{text}");
    assert!(text.contains("[WARN] broken"), "{text}");
    assert!(text.contains("[OPT]  absent"), "{text}");
    assert!(text.contains("[OPT] marks optional components"), "{text}");

    let all_present = DoctorReport {
        checks: vec![check("found", true, true), check("broken", false, false)],
        platforms: Vec::new(),
    };
    assert!(!all_present.to_string().contains("[OPT]"));
}

#[test]
fn doctor_reports_clever_hot_reload_as_optional_only_when_absent() {
    if report_clever_check_if_child() {
        return;
    }
    let test_function = "doctor_reports_clever_hot_reload_as_optional_only_when_absent";
    let temporary = make_temp_dir("doctor_hot_reload");
    let caller = temporary.0.join("caller");
    let project = temporary.0.join("project");
    let empty_path = temporary.0.join("empty-path");
    for directory in [&caller, &project, &empty_path] {
        fs::create_dir_all(directory).unwrap();
    }
    let clever = temporary.0.join("bin").join("clever");
    write_executable_script(&clever, PRINT_CWD_CLEVER);
    let hot_reload = temporary.0.join("tools").join("clever-hot-reload");
    write_executable_script(&hot_reload, "#!/bin/sh\necho clever-hot-reload 9.9.9\n");
    let hot_reload_text = hot_reload.to_string_lossy().into_owned();
    let missing_text = temporary
        .0
        .join("missing")
        .join("clever-hot-reload")
        .to_string_lossy()
        .into_owned();
    let empty_path_text = empty_path.to_string_lossy().into_owned();
    let run = |hot_reload_bin: &str| {
        doctor_check_in_child(
            test_function,
            &caller,
            clever.as_os_str(),
            &project,
            &[
                (CHILD_CHECK_NAME_ENV, "clever-hot-reload"),
                ("CUJU_HOT_RELOAD_BIN", hot_reload_bin),
                ("PATH", &empty_path_text),
            ],
        )
    };

    let present = run(&hot_reload_text);
    assert!(present.passed, "{}", present.detail);
    assert!(
        present.detail.ends_with("clever-hot-reload 9.9.9"),
        "{}",
        present.detail
    );

    let misconfigured = run(&missing_text);
    assert!(
        !misconfigured.passed && !misconfigured.optional,
        "{}",
        misconfigured.detail
    );
    assert!(
        misconfigured.detail.contains("CUJU_HOT_RELOAD_BIN"),
        "{}",
        misconfigured.detail
    );
    assert!(
        misconfigured.detail.contains(&missing_text),
        "{}",
        misconfigured.detail
    );

    // Unset: only the sibling of this crate's Cuju checkout can still provide it.
    let sibling_built = matches!(
        locate_clever_hot_reload(None, detect_cuju_repo_root().as_deref(), None),
        HotReloadToolLookup::Found(_)
    );
    let absent = run("");
    if sibling_built {
        assert!(absent.passed, "{}", absent.detail);
    } else {
        assert!(!absent.passed && absent.optional, "{}", absent.detail);
        for expected in [
            "not found",
            "without hot reload",
            "CUJU_HOT_RELOAD_BIN",
            "PATH",
        ] {
            assert!(
                absent.detail.contains(expected),
                "`{expected}` in {}",
                absent.detail
            );
        }
    }
}

#[test]
fn doctor_warns_about_a_bad_bridge_override_even_though_the_bridge_is_optional() {
    if report_clever_check_if_child() {
        return;
    }
    let temporary = make_temp_dir("doctor_bridge_override");
    let caller = temporary.0.join("caller");
    let project = temporary.0.join("project");
    fs::create_dir_all(&caller).unwrap();
    fs::create_dir_all(&project).unwrap();
    fs::write(
        project.join("clever.toml"),
        "[package]\nname = \"doctor_bridge\"\n",
    )
    .unwrap();
    let clever = temporary.0.join("bin").join("clever");
    write_executable_script(&clever, PRINT_CWD_CLEVER);
    let missing_text = temporary
        .0
        .join("missing")
        .join(cuju_host_abi::CUJU_HOST_BRIDGE_LIB_NAME)
        .to_string_lossy()
        .into_owned();
    let bridge = doctor_check_in_child(
        "doctor_warns_about_a_bad_bridge_override_even_though_the_bridge_is_optional",
        &caller,
        clever.as_os_str(),
        &project,
        &[
            (CHILD_CHECK_NAME_ENV, "cuju-host-bridge"),
            (cuju_host_abi::CUJU_HOST_BRIDGE_LIB_ENV, &missing_text),
        ],
    );
    assert!(!bridge.passed && !bridge.optional, "{}", bridge.detail);
    assert!(
        bridge
            .detail
            .contains(cuju_host_abi::CUJU_HOST_BRIDGE_LIB_ENV),
        "{}",
        bridge.detail
    );
}

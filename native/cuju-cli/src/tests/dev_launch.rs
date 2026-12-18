//! `cuju dev` launch choice: when hot reload runs, when it falls back to a direct run, and how
//! `clever-hot-reload` is found.
//!
//! `CUJU_HOT_RELOAD_BIN`, `PATH`, and `HOME` are process-wide, so tests that need them changed
//! re-run themselves in a child process (as `doctor.rs` does) instead of setting them here.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::{DevArgs, HotReloadMode};
use crate::codegen::detect_cuju_repo_root;
use crate::commands::{
    CUJU_HOT_RELOAD_BIN_ENV, HotReloadToolLookup, NativeDevLaunch, cmd_dev,
    locate_clever_hot_reload, plan_native_dev_launch, resolve_clever_hot_reload_bin,
};
use crate::error::CliError;

use super::support::{make_temp_dir, write_executable_script};

fn found(path: &str) -> impl FnOnce() -> HotReloadToolLookup {
    let path = PathBuf::from(path);
    move || HotReloadToolLookup::Found(path)
}

fn not_found() -> HotReloadToolLookup {
    HotReloadToolLookup::NotFound {
        sibling_build: Some(PathBuf::from(
            "/checkouts/clever-hot-reload/build/clever-hot-reload",
        )),
    }
}

fn invalid_override() -> HotReloadToolLookup {
    HotReloadToolLookup::InvalidOverride(CliError::validation(
        "CUJU_HOT_RELOAD_BIN `/missing/clever-hot-reload` does not exist",
    ))
}

fn never_looked_up() -> HotReloadToolLookup {
    panic!("this launch must not look for clever-hot-reload")
}

#[test]
fn headless_and_disabled_never_look_for_clever_hot_reload() {
    for mode in [
        HotReloadMode::Auto,
        HotReloadMode::Required,
        HotReloadMode::Disabled,
    ] {
        assert_eq!(
            plan_native_dev_launch(true, mode, never_looked_up).unwrap(),
            NativeDevLaunch::Headless,
            "{mode:?} with --headless"
        );
    }
    assert_eq!(
        plan_native_dev_launch(false, HotReloadMode::Disabled, never_looked_up).unwrap(),
        NativeDevLaunch::Direct {
            fallback_notice: None
        }
    );
}

#[test]
fn found_clever_hot_reload_is_used_by_auto_and_required() {
    for mode in [HotReloadMode::Auto, HotReloadMode::Required] {
        assert_eq!(
            plan_native_dev_launch(false, mode, found("/tools/clever-hot-reload")).unwrap(),
            NativeDevLaunch::HotReload {
                hot_reload_binary: PathBuf::from("/tools/clever-hot-reload")
            },
            "{mode:?}"
        );
    }
}

#[test]
fn auto_without_clever_hot_reload_runs_directly_and_says_why() {
    let launch = plan_native_dev_launch(false, HotReloadMode::Auto, not_found).unwrap();
    let NativeDevLaunch::Direct {
        fallback_notice: Some(notice),
    } = launch
    else {
        panic!("expected a direct run with a notice, got {launch:?}");
    };
    for expected in [
        "running without hot reload",
        "`clever-hot-reload` was not found",
        CUJU_HOT_RELOAD_BIN_ENV,
        "PATH",
        "/checkouts/clever-hot-reload/build/clever-hot-reload",
        "--hot-reload=false",
    ] {
        assert!(notice.contains(expected), "`{expected}` in {notice}");
    }
}

#[test]
fn required_without_clever_hot_reload_fails_with_guidance() {
    let error = plan_native_dev_launch(false, HotReloadMode::Required, not_found).unwrap_err();
    assert!(matches!(error, CliError::Validation(_)), "{error:?}");
    let message = error.to_string();
    for expected in [
        "--hot-reload=true",
        "`clever-hot-reload`",
        CUJU_HOT_RELOAD_BIN_ENV,
        "PATH",
        "/checkouts/clever-hot-reload/build/clever-hot-reload",
        "--hot-reload=false",
    ] {
        assert!(message.contains(expected), "`{expected}` in {message}");
    }
}

#[test]
fn a_bad_hot_reload_override_fails_auto_and_required_alike() {
    for mode in [HotReloadMode::Auto, HotReloadMode::Required] {
        let error = plan_native_dev_launch(false, mode, invalid_override).unwrap_err();
        assert!(
            error.to_string().contains(CUJU_HOT_RELOAD_BIN_ENV),
            "{mode:?}: {error}"
        );
    }
}

/// `<root>/cuju` as the Cuju checkout, with `<root>/clever-hot-reload/build/` as its sibling build.
struct LookupFixture {
    _temporary: super::support::TempDirGuard,
    cuju_repository: PathBuf,
    sibling_build: PathBuf,
    path_directory: PathBuf,
}

impl LookupFixture {
    fn new(label: &str) -> Self {
        let temporary = make_temp_dir(label);
        let cuju_repository = temporary.0.join("cuju");
        let path_directory = temporary.0.join("bin");
        fs::create_dir_all(&cuju_repository).unwrap();
        fs::create_dir_all(&path_directory).unwrap();
        let sibling_build = temporary
            .0
            .join("clever-hot-reload")
            .join("build")
            .join("clever-hot-reload");
        Self {
            _temporary: temporary,
            cuju_repository,
            sibling_build,
            path_directory,
        }
    }

    fn write_sibling(&self) -> PathBuf {
        write_executable_script(&self.sibling_build, "#!/bin/sh\nexit 0\n");
        fs::canonicalize(&self.sibling_build).unwrap()
    }

    fn write_on_path(&self) -> PathBuf {
        let on_path = self.path_directory.join("clever-hot-reload");
        write_executable_script(&on_path, "#!/bin/sh\nexit 0\n");
        on_path
    }

    fn locate(&self, explicit: Option<&str>) -> HotReloadToolLookup {
        let explicit = explicit.map(OsString::from);
        let path_environment = OsString::from(&self.path_directory);
        locate_clever_hot_reload(
            explicit.as_deref(),
            Some(&self.cuju_repository),
            Some(&path_environment),
        )
    }
}

#[test]
fn hot_reload_lookup_order_is_override_then_sibling_then_path() {
    let fixture = LookupFixture::new("hot_reload_lookup_order");
    match fixture.locate(None) {
        HotReloadToolLookup::NotFound { sibling_build } => {
            assert_eq!(
                sibling_build.as_deref(),
                Some(fixture.sibling_build.as_path())
            );
        }
        other => panic!("expected NotFound, got {other:?}"),
    }

    let on_path = fixture.write_on_path();
    assert!(matches!(fixture.locate(None), HotReloadToolLookup::Found(path) if path == on_path));

    let sibling = fixture.write_sibling();
    assert!(matches!(fixture.locate(None), HotReloadToolLookup::Found(path) if path == sibling));
    // A blank override counts as unset.
    assert!(
        matches!(fixture.locate(Some("  ")), HotReloadToolLookup::Found(path) if path == sibling)
    );

    let explicit = fixture.cuju_repository.join("my-clever-hot-reload");
    write_executable_script(&explicit, "#!/bin/sh\nexit 0\n");
    let explicit_text = explicit.to_string_lossy().into_owned();
    assert!(matches!(
        fixture.locate(Some(&explicit_text)),
        HotReloadToolLookup::Found(path) if path == fs::canonicalize(&explicit).unwrap()
    ));
}

#[test]
fn a_missing_hot_reload_override_is_an_error_even_when_others_exist() {
    let fixture = LookupFixture::new("hot_reload_lookup_bad_override");
    fixture.write_sibling();
    fixture.write_on_path();
    let missing = fixture.cuju_repository.join("missing-clever-hot-reload");
    let missing_text = missing.to_string_lossy().into_owned();
    let HotReloadToolLookup::InvalidOverride(error) = fixture.locate(Some(&missing_text)) else {
        panic!("a missing override must not fall through to the sibling or PATH");
    };
    let message = error.to_string();
    assert!(message.contains(CUJU_HOT_RELOAD_BIN_ENV), "{message}");
    assert!(message.contains(&missing_text), "{message}");
}

#[test]
fn hot_reload_lookup_without_a_cuju_checkout_still_gives_guidance() {
    let lookup = locate_clever_hot_reload(None, None, None);
    let HotReloadToolLookup::NotFound {
        sibling_build: None,
    } = lookup
    else {
        panic!("expected NotFound without a sibling, got {lookup:?}");
    };
    let message = lookup.into_result().unwrap_err().to_string();
    for expected in [
        "could not locate `clever-hot-reload`",
        CUJU_HOT_RELOAD_BIN_ENV,
        "PATH",
        "../clever-hot-reload/build/clever-hot-reload",
    ] {
        assert!(message.contains(expected), "`{expected}` in {message}");
    }
}

// --- Child-process tests: the real environment lookup and `cmd_dev` ---

/// Set in the child: what to run (`resolve` or `dev:<auto|required>`).
const CHILD_ACTION_ENV: &str = "CUJU_CLI_TEST_DEV_LAUNCH_ACTION";
/// Set in the child: the project for `dev:*`.
const CHILD_PROJECT_ENV: &str = "CUJU_CLI_TEST_DEV_LAUNCH_PROJECT";
/// Set in the child: where to write `ok\n<path>` or `err\n<message>`.
const CHILD_REPORT_ENV: &str = "CUJU_CLI_TEST_DEV_LAUNCH_REPORT";

/// In the child process, runs the requested action, writes its outcome, and returns `true`.
fn run_child_action_if_child() -> bool {
    let (Ok(action), Some(report)) = (env::var(CHILD_ACTION_ENV), env::var_os(CHILD_REPORT_ENV))
    else {
        return false;
    };
    let outcome = match action.as_str() {
        "resolve" => resolve_clever_hot_reload_bin().map(|path| path.display().to_string()),
        "dev:auto" | "dev:required" => {
            let hot_reload = if action == "dev:auto" {
                HotReloadMode::Auto
            } else {
                HotReloadMode::Required
            };
            cmd_dev(&DevArgs {
                project_directory: PathBuf::from(
                    env::var_os(CHILD_PROJECT_ENV).expect("child project"),
                ),
                hot_reload,
                ..DevArgs::default()
            })
            .map(|summary| format!("{summary:?}"))
        }
        other => panic!("unknown child action `{other}`"),
    };
    let text = match outcome {
        Ok(value) => format!("ok\n{value}"),
        Err(error) => format!("err\n{error}"),
    };
    fs::write(report, text).expect("write child report");
    true
}

/// Re-runs `test_function` in a child with `action` and `environment`, returning its outcome.
fn child_outcome(
    test_function: &str,
    working_directory: &Path,
    action: &str,
    environment: &[(&str, &OsString)],
) -> Result<String, String> {
    let (_, module) = module_path!()
        .split_once("::")
        .expect("crate-qualified module path");
    let report = working_directory.join("dev_launch_report.txt");
    let output = Command::new(env::current_exe().expect("test binary path"))
        .args([
            &format!("{module}::{test_function}"),
            "--exact",
            "--test-threads=1",
        ])
        .current_dir(working_directory)
        .env(CHILD_ACTION_ENV, action)
        .env(CHILD_REPORT_ENV, &report)
        .envs(environment.iter().map(|(key, value)| (*key, *value)))
        .output()
        .expect("re-run the test binary");
    assert!(
        output.status.success(),
        "child test failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let text = fs::read_to_string(&report).expect("child wrote its outcome");
    let (status, value) = text.split_once('\n').expect("status line");
    if status == "ok" {
        Ok(value.to_owned())
    } else {
        Err(value.to_owned())
    }
}

/// A minimal project: `cmd_dev` reads `cuju.toml` before it chooses how to launch.
fn minimal_project(root: &Path) -> PathBuf {
    let project = root.join("project");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("cuju.toml"), "[app]\nname = \"launch-demo\"\n").unwrap();
    project
}

#[test]
fn cmd_dev_rejects_a_bad_hot_reload_override_before_building() {
    if run_child_action_if_child() {
        return;
    }
    let temporary = make_temp_dir("dev_launch_bad_override");
    let project = minimal_project(&temporary.0);
    let missing = OsString::from(temporary.0.join("missing-clever-hot-reload"));
    let project_text = OsString::from(&project);
    for action in ["dev:auto", "dev:required"] {
        let error = child_outcome(
            "cmd_dev_rejects_a_bad_hot_reload_override_before_building",
            &temporary.0,
            action,
            &[
                (CUJU_HOT_RELOAD_BIN_ENV, &missing),
                (CHILD_PROJECT_ENV, &project_text),
            ],
        )
        .expect_err("a bad CUJU_HOT_RELOAD_BIN must fail");
        assert!(error.contains(CUJU_HOT_RELOAD_BIN_ENV), "{action}: {error}");
        assert!(
            !project.join(".cuju").exists(),
            "{action}: the launch is chosen before `.cuju/` is prepared"
        );
    }
}

#[test]
fn cmd_dev_required_without_clever_hot_reload_fails_with_guidance() {
    if run_child_action_if_child() {
        return;
    }
    let temporary = make_temp_dir("dev_launch_required_missing");
    let project = minimal_project(&temporary.0);
    let empty_path = temporary.0.join("empty-path");
    fs::create_dir_all(&empty_path).unwrap();
    // The sibling of the Cuju checkout this crate was built in is part of the lookup; when it is
    // built, `--hot-reload=true` would start a real session, so there is nothing to check here.
    if let HotReloadToolLookup::Found(path) =
        locate_clever_hot_reload(None, detect_cuju_repo_root().as_deref(), None)
    {
        eprintln!("not checking a missing clever-hot-reload: the sibling build {path:?} exists");
        return;
    }
    let error = child_outcome(
        "cmd_dev_required_without_clever_hot_reload_fails_with_guidance",
        &temporary.0,
        "dev:required",
        &[
            (CUJU_HOT_RELOAD_BIN_ENV, &OsString::new()),
            ("PATH", &OsString::from(&empty_path)),
            (CHILD_PROJECT_ENV, &OsString::from(&project)),
        ],
    )
    .expect_err("--hot-reload=true without clever-hot-reload must fail");
    for expected in [
        "--hot-reload=true",
        CUJU_HOT_RELOAD_BIN_ENV,
        "--hot-reload=false",
    ] {
        assert!(error.contains(expected), "`{expected}` in {error}");
    }
    assert!(!project.join(".cuju").exists());
}

#[test]
fn hot_reload_lookup_ignores_a_home_dev_cl_checkout() {
    if run_child_action_if_child() {
        return;
    }
    let temporary = make_temp_dir("dev_launch_home_fallback");
    let home = temporary.0.join("home");
    let home_build = home
        .join("dev")
        .join("cl")
        .join("clever-hot-reload")
        .join("build")
        .join("clever-hot-reload");
    write_executable_script(&home_build, "#!/bin/sh\nexit 0\n");
    let empty_path = temporary.0.join("empty-path");
    fs::create_dir_all(&empty_path).unwrap();
    let outcome = child_outcome(
        "hot_reload_lookup_ignores_a_home_dev_cl_checkout",
        &temporary.0,
        "resolve",
        &[
            (CUJU_HOT_RELOAD_BIN_ENV, &OsString::new()),
            ("PATH", &OsString::from(&empty_path)),
            ("HOME", &OsString::from(&home)),
        ],
    );
    let canonical_home_build = fs::canonicalize(&home_build).unwrap();
    match outcome {
        Ok(path) => assert!(
            Path::new(&path) != home_build && Path::new(&path) != canonical_home_build,
            "$HOME/dev/cl is not a lookup location, got {path}"
        ),
        Err(message) => assert!(message.contains(CUJU_HOT_RELOAD_BIN_ENV), "{message}"),
    }
}

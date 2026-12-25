//! Command helpers: `fun main` detection, hot-reload and direct launch commands, host library
//! lookup, the dev metadata watcher, and ABI shim generation for nested entries.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::{CliCommand, DevArgs, HotReloadMode, NewArgs, parse_args};
use crate::codegen::{
    CLEVER_TOOLCHAIN_VERSION, derive_app_import_module, detect_cuju_repo_root, generate_abi_shim,
    project_has_clever_main,
};
use crate::commands::{
    LINUX_HOST_SYSTEM_LIBRARIES, LINUX_MATH_LIBRARY, LinuxSystemLibrary,
    LinuxSystemLibraryEnvironment, NativeLinkInputs, ProjectMetadataTracker,
    apply_host_runtime_env, build_direct_dev_command, build_interactive_hot_reload_command,
    cmd_new, cmd_refresh_codegen, dev_build_shell_command_with_cuju, locate_linux_system_library,
    parse_host_headless_summary, refresh_codegen_and_touch_watched,
    resolve_cuju_host_bridge_lib_for_profile, resolve_cuju_host_lib_for_profile,
    resolve_cuju_host_static_lib_for_profile,
};
use crate::i18n_tool::escape_toml_string;
use crate::manifest::{CleverManifest, CujuManifest};

use super::support::{TempDirGuard, make_temp_dir};

#[test]
fn clever_main_detection_and_headless_summary_parser() {
    assert!(project_has_clever_main(
        "package demo\nfun main(io: Io, host: &mut CujuHost): U8 = 0u8\n"
    ));
    assert!(project_has_clever_main(
        "package demo\npartial fun main (io: Io, host: &mut CujuHost): U8 = 0u8\n"
    ));
    assert!(!project_has_clever_main(
        "package demo\n// fun main(io: Io): U8 = 0u8\n/* fun main(io: Io): U8 = 0u8 */\nconst S: String = \"fun main(io: Io)\"\nfun appInit(): U32 = 0u32\n"
    ));
    assert!(!project_has_clever_main(
        "package demo\nconst DOC: String = \"\"\"\nfun main(io: Io): U8 = 0u8\n\"\"\"\n"
    ));
    // Nested `fun main(` inside `impl` blocks or functions must NOT match top-level `fun main`.
    assert!(!project_has_clever_main(
        "package demo\nimpl Foo {\n  fun main(&mut this) {}\n}\n"
    ));
    assert!(!project_has_clever_main(
        "package demo\nfun outer() {\n  fun main() {}\n}\n"
    ));
    assert!(project_has_clever_main(
        "package demo\nimpl Foo {\n  fun main(&mut this) {}\n}\nfun main(io: Io, host: &mut CujuHost): U8 = 0u8\n"
    ));

    let parsed = parse_host_headless_summary(
        "noise line\ncuju-host headless ok: frames=3, size=640x400, title=\"Demo \\\"App\\\"\"\n",
    );
    assert_eq!(parsed, Some((3, String::from("Demo \"App\""))));
    assert_eq!(parse_host_headless_summary("unrelated output"), None);
}

type CommandEnvironments = BTreeMap<String, Option<String>>;

fn command_arguments(command: &Command) -> Vec<String> {
    command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
}

fn command_environments(command: &Command) -> CommandEnvironments {
    command
        .get_envs()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value.map(|entry| entry.to_string_lossy().into_owned()),
            )
        })
        .collect()
}

/// A project with `src/`, `assets/`, and a `cuju.toml` that sets title, size, and dark mode.
struct HotReloadFixture {
    _temporary_directory: TempDirGuard,
    project_directory: PathBuf,
    manifest: CujuManifest,
}

impl HotReloadFixture {
    fn new() -> Self {
        let temporary_directory = make_temp_dir("hr_cmd_spec");
        let project_directory = temporary_directory.0.join("proj");
        fs::create_dir_all(project_directory.join("src")).unwrap();
        fs::create_dir_all(project_directory.join("assets")).unwrap();
        fs::write(
            project_directory.join("cuju.toml"),
            "[app]\nname = \"hr-demo\"\ntitle = \"Manifest Title\"\nwidth = 1024\nheight = 768\ndark_mode = true\n",
        )
        .unwrap();
        let manifest = CujuManifest::load_from_project(&project_directory).unwrap();
        Self {
            _temporary_directory: temporary_directory,
            project_directory,
            manifest,
        }
    }

    fn command(
        &self,
        entry_relative_path: &str,
        used_entry_shim: bool,
        arguments: &DevArgs,
    ) -> Command {
        build_interactive_hot_reload_command(
            Path::new("/usr/bin/clever-hot-reload"),
            &self.project_directory,
            &self.manifest,
            &NativeLinkInputs {
                leading_system_libraries: vec![PathBuf::from("/opt/system/libm.so.6")],
                primary_archive: PathBuf::from("/opt/cuju/libcuju_host_bridge.a"),
                trailing_system_libraries: Vec::new(),
            },
            &self.project_directory.join(".cuju/dev/hr_demo"),
            &self.project_directory.join(entry_relative_path),
            used_entry_shim,
            Path::new("/opt/cuju/libcuju_host.so"),
            &self
                .project_directory
                .join(".cuju/dev/hot_reload_state.bin"),
            arguments,
        )
    }

    fn source_directory(&self) -> String {
        self.project_directory
            .join("src")
            .to_string_lossy()
            .into_owned()
    }
}

#[test]
fn interactive_hot_reload_command_for_entry_shim_watches_src_and_passes_manifest_env() {
    let fixture = HotReloadFixture::new();

    // Legacy entry_shim mode: MUST watch `<project_dir>/src` and pass manifest env values.
    let legacy_command =
        fixture.command(".cuju/entry_shim/src/main.clvr", true, &DevArgs::default());
    let legacy_arguments = command_arguments(&legacy_command);
    let link_arguments: Vec<&str> = legacy_arguments
        .windows(2)
        .filter(|window| window[0] == "--link")
        .map(|window| window[1].as_str())
        .collect();
    assert_eq!(link_arguments.len(), 2, "got: {link_arguments:?}");
    {
        assert!(
            link_arguments[0].contains("libm"),
            "system libm must be linked before libcuju_host_bridge.a, got: {link_arguments:?}"
        );
        assert_eq!(link_arguments[1], "/opt/cuju/libcuju_host_bridge.a");
        let build_command_index = legacy_arguments
            .iter()
            .position(|argument| argument == "--build-cmd")
            .expect("--build-cmd argument");
        let build_command = &legacy_arguments[build_command_index + 1];
        let libm_offset = build_command
            .find(link_arguments[0])
            .expect("libm path in --build-cmd");
        let bridge_offset = build_command
            .find("/opt/cuju/libcuju_host_bridge.a")
            .expect("bridge path in --build-cmd");
        assert!(
            libm_offset < bridge_offset,
            "system libm must precede libcuju_host_bridge.a in --build-cmd: {build_command}"
        );
    }
    let source_directory_text = fixture.source_directory();
    assert!(
        legacy_arguments
            .windows(2)
            .any(|window| window[0] == "-w" && window[1] == source_directory_text),
        "entry_shim mode must pass -w <project_dir>/src, got args: {legacy_arguments:?}"
    );
    let legacy_environments = command_environments(&legacy_command);
    assert_eq!(
        legacy_environments.get("CUJU_TITLE"),
        Some(&Some(String::from("Manifest Title")))
    );
    assert_eq!(
        legacy_environments.get("CUJU_WIDTH"),
        Some(&Some(String::from("1024")))
    );
    assert_eq!(
        legacy_environments.get("CUJU_HEIGHT"),
        Some(&Some(String::from("768")))
    );
    assert_eq!(
        legacy_environments.get("CUJU_DARK_MODE"),
        Some(&Some(String::from("1")))
    );
}

#[test]
fn entry_shim_sets_dark_mode_only_for_an_explicit_choice() {
    let mut fixture = HotReloadFixture::new();
    for (dark_mode, expected) in [
        (None, None),
        (Some(false), Some("0")),
        (Some(true), Some("1")),
    ] {
        fixture.manifest.app.dark_mode = dark_mode;
        let command = fixture.command(".cuju/entry_shim/src/main.clvr", true, &DevArgs::default());
        assert_eq!(
            command_environments(&command)
                .get("CUJU_DARK_MODE")
                .cloned()
                .flatten()
                .as_deref(),
            expected
        );
    }
}

#[test]
fn interactive_hot_reload_command_for_fun_main_sets_no_overrides_by_default() {
    let fixture = HotReloadFixture::new();

    // Native `fun main` mode with no CLI overrides: must NOT pass manifest overrides or redundant `-w src`.
    let native_command = fixture.command("src/main.clvr", false, &DevArgs::default());
    let native_arguments = command_arguments(&native_command);
    let source_directory_text = fixture.source_directory();
    assert!(
        !native_arguments
            .windows(2)
            .any(|window| window[0] == "-w" && window[1] == source_directory_text),
        "direct fun main mode should not duplicate -w <project_dir>/src, got args: {native_arguments:?}"
    );
    let native_environments = command_environments(&native_command);
    for key in [
        "CUJU_WIDTH",
        "CUJU_HEIGHT",
        "CUJU_TITLE",
        "CUJU_APP_ID",
        "CUJU_DARK_MODE",
        "CUJU_PERF_HUD",
        "CUJU_DISABLE_MEMO",
        "CUJU_DISABLE_PATCH",
    ] {
        assert!(
            !native_environments.contains_key(key),
            "direct fun main mode without CLI overrides must not set {key}, envs={native_environments:?}"
        );
    }
}

#[test]
fn interactive_hot_reload_command_for_fun_main_sets_only_explicit_overrides() {
    let fixture = HotReloadFixture::new();

    // Native `fun main` mode WITH explicit CLI overrides: only explicit overrides are set.
    let override_arguments = DevArgs {
        width: Some(800),
        height: Some(500),
        performance_hud: true,
        disable_memo: true,
        disable_patch: true,
        ..DevArgs::default()
    };
    let override_environments =
        command_environments(&fixture.command("src/main.clvr", false, &override_arguments));
    assert_eq!(
        override_environments.get("CUJU_WIDTH"),
        Some(&Some(String::from("800")))
    );
    assert_eq!(
        override_environments.get("CUJU_HEIGHT"),
        Some(&Some(String::from("500")))
    );
    assert_eq!(
        override_environments.get("CUJU_PERF_HUD"),
        Some(&Some(String::from("1")))
    );
    assert_eq!(
        override_environments.get("CUJU_DISABLE_MEMO"),
        Some(&Some(String::from("1")))
    );
    assert_eq!(
        override_environments.get("CUJU_DISABLE_PATCH"),
        Some(&Some(String::from("1")))
    );
    assert!(!override_environments.contains_key("CUJU_TITLE"));
    assert!(!override_environments.contains_key("CUJU_APP_ID"));
    assert!(!override_environments.contains_key("CUJU_DARK_MODE"));
}

#[test]
fn direct_dev_command_bypasses_clever_hot_reload_and_omits_state_file() {
    let temporary_directory = make_temp_dir("direct_dev_cmd_spec");
    let project_directory = temporary_directory.0.join("proj");
    fs::create_dir_all(project_directory.join("src")).unwrap();
    fs::write(
        project_directory.join("cuju.toml"),
        "[app]\nname = \"direct-demo\"\ntitle = \"Direct Title\"\nwidth = 1024\nheight = 768\ndark_mode = true\n",
    )
    .unwrap();
    let manifest = CujuManifest::load_from_project(&project_directory).unwrap();
    let output_binary = project_directory.join(".cuju/dev/direct_demo");
    let host_library = Path::new("/opt/cuju/libcuju_host.so");

    let dev_arguments = DevArgs {
        hot_reload: HotReloadMode::Disabled,
        width: Some(900),
        height: Some(600),
        performance_hud: true,
        disable_memo: true,
        disable_patch: true,
        ..DevArgs::default()
    };
    let command = build_direct_dev_command(
        &project_directory,
        &manifest,
        &output_binary,
        false,
        Some(host_library),
        &dev_arguments,
    );
    assert_eq!(command.get_program(), output_binary.as_os_str());
    assert_eq!(command.get_current_dir(), Some(project_directory.as_path()));
    assert_eq!(command.get_args().count(), 0);

    let environments = command_environments(&command);
    assert_eq!(
        environments.get("CUJU_HOST_LIB"),
        Some(&Some(host_library.to_string_lossy().into_owned()))
    );
    assert_eq!(
        environments.get("CUJU_WIDTH"),
        Some(&Some(String::from("900")))
    );
    assert_eq!(
        environments.get("CUJU_HEIGHT"),
        Some(&Some(String::from("600")))
    );
    assert_eq!(
        environments.get("CUJU_PERF_HUD"),
        Some(&Some(String::from("1")))
    );
    assert_eq!(
        environments.get("CUJU_DISABLE_MEMO"),
        Some(&Some(String::from("1")))
    );
    assert_eq!(
        environments.get("CUJU_DISABLE_PATCH"),
        Some(&Some(String::from("1")))
    );
    assert!(
        !environments.contains_key("CUJU_STATE_FILE"),
        "direct dev mode without hot-reload must not set CUJU_STATE_FILE, envs={environments:?}"
    );
    assert!(
        !environments.contains_key("CUJU_HEADLESS"),
        "direct interactive dev command must not set CUJU_HEADLESS, envs={environments:?}"
    );
}

#[test]
fn resolve_cuju_host_lib_prefer_release_selects_workspace_release_so() {
    if std::env::var_os("CUJU_HOST_LIB").is_some() {
        return;
    }
    let temporary_directory = make_temp_dir("release_host_lib");
    let fake_cuju = temporary_directory.0.join("fake_cuju");
    let project_directory = temporary_directory.0.join("app");
    fs::create_dir_all(fake_cuju.join("native/target/debug")).unwrap();
    fs::create_dir_all(fake_cuju.join("native/target/release")).unwrap();
    fs::create_dir_all(&project_directory).unwrap();

    let debug_shared_library = fake_cuju.join("native/target/debug/libcuju_host.so");
    let release_shared_library = fake_cuju.join("native/target/release/libcuju_host.so");
    fs::write(
        fake_cuju.join("clever.toml"),
        "[package]\nname = \"cuju\"\n",
    )
    .unwrap();
    fs::write(&debug_shared_library, b"debug-so").unwrap();
    fs::write(&release_shared_library, b"release-so").unwrap();
    fs::write(
        project_directory.join("clever.toml"),
        format!(
            "[package]\nname = \"rel_test\"\n[deps]\ncuju = {{ path = \"{}\" }}\n",
            escape_toml_string(&fake_cuju.to_string_lossy())
        ),
    )
    .unwrap();

    let clever_manifest = CleverManifest::load_from_project(&project_directory).unwrap();
    let resolved =
        resolve_cuju_host_lib_for_profile(&project_directory, &clever_manifest, false, true)
            .expect("prefer_release must find release libcuju_host.so");
    assert_eq!(resolved, fs::canonicalize(&release_shared_library).unwrap());
}

#[test]
fn resolve_cuju_host_bridge_lib_prefer_release_selects_workspace_release_archive() {
    if std::env::var_os("CUJU_HOST_BRIDGE_LIB").is_some() {
        return;
    }
    let temporary_directory = make_temp_dir("release_host_bridge_lib");
    let fake_cuju = temporary_directory.0.join("fake_cuju");
    let project_directory = temporary_directory.0.join("app");
    fs::create_dir_all(fake_cuju.join("native/cuju-host-bridge/target/debug")).unwrap();
    fs::create_dir_all(fake_cuju.join("native/cuju-host-bridge/target/release")).unwrap();
    fs::create_dir_all(&project_directory).unwrap();

    let debug_archive =
        fake_cuju.join("native/cuju-host-bridge/target/debug/libcuju_host_bridge.a");
    let release_archive =
        fake_cuju.join("native/cuju-host-bridge/target/release/libcuju_host_bridge.a");
    fs::write(
        fake_cuju.join("clever.toml"),
        "[package]\nname = \"cuju\"\n",
    )
    .unwrap();
    fs::write(&debug_archive, b"debug-a").unwrap();
    fs::write(&release_archive, b"release-a").unwrap();
    fs::write(
        project_directory.join("clever.toml"),
        format!(
            "[package]\nname = \"bridge_rel_test\"\n[deps]\ncuju = {{ path = \"{}\" }}\n",
            escape_toml_string(&fake_cuju.to_string_lossy())
        ),
    )
    .unwrap();

    let clever_manifest = CleverManifest::load_from_project(&project_directory).unwrap();
    let resolved =
        resolve_cuju_host_bridge_lib_for_profile(&project_directory, &clever_manifest, false, true)
            .expect("prefer_release must find release libcuju_host_bridge.a");
    assert_eq!(resolved, fs::canonicalize(&release_archive).unwrap());
}

#[test]
fn dev_metadata_watcher_caches_cuju_toml_and_tracks_clever_toml_and_cmd_new_rejects_ctrl() {
    // NIT-6: `cmd_new` rejects control characters in name
    let temporary_directory = make_temp_dir("nit_meta_and_new");
    for bad_name in ["bad\nname", "bad\rname", "bad\tname", "bad\x1bname"] {
        let error = cmd_new(&NewArgs {
            name: String::from(bad_name),
            directory: Some(temporary_directory.0.join("unused")),
            cuju_path: None,
            app_id: None,
        })
        .expect_err("control characters in project name must be rejected");
        assert!(error.to_string().contains("control characters"));
    }

    // NIT-1: `ProjectMetadataTracker` watches `clever.toml` and caches `cuju.toml`
    let project_directory = temporary_directory.0.join("proj");
    fs::create_dir_all(project_directory.join("assets")).unwrap();
    fs::write(
        project_directory.join("cuju.toml"),
        "[app]\nname = \"watcher-demo\"\n",
    )
    .unwrap();
    fs::write(
        project_directory.join("clever.toml"),
        "[package]\nname = \"watcher_demo\"\n",
    )
    .unwrap();

    let mut tracker = ProjectMetadataTracker::new(project_directory.clone());
    let snapshot_one = tracker.snapshot();
    assert_eq!(tracker.parse_count(), 1);
    assert!(snapshot_one.contains_key(&project_directory.join("cuju.toml")));
    assert!(snapshot_one.contains_key(&project_directory.join("clever.toml")));

    // Second snapshot with unchanged cuju.toml must NOT re-parse cuju.toml
    let snapshot_two = tracker.snapshot();
    assert_eq!(snapshot_one, snapshot_two);
    assert_eq!(tracker.parse_count(), 1);

    // Editing clever.toml changes snapshot without re-parsing cuju.toml
    fs::write(
        project_directory.join("clever.toml"),
        "[package]\nname = \"watcher_demo_renamed\"\n",
    )
    .unwrap();
    let snapshot_three = tracker.snapshot();
    assert_ne!(snapshot_two, snapshot_three);
    assert_eq!(tracker.parse_count(), 1);

    // Editing cuju.toml (different length) triggers re-parse
    fs::write(
        project_directory.join("cuju.toml"),
        "[app]\nname = \"watcher-demo\"\ntitle = \"Updated Title\"\n",
    )
    .unwrap();
    let snapshot_four = tracker.snapshot();
    assert_ne!(snapshot_three, snapshot_four);
    assert_eq!(tracker.parse_count(), 2);
    assert_eq!(
        tracker.cached_manifest().unwrap().app.title,
        "Updated Title"
    );

    // NIT-5: derive_app_import_module & missing [app].entry validation
    assert_eq!(
        derive_app_import_module("demo", "src/main.clvr").unwrap(),
        "demo"
    );
    assert_eq!(
        derive_app_import_module("demo", "main.clvr").unwrap(),
        "demo"
    );
    assert_eq!(
        derive_app_import_module("demo", "src/app/main.clvr").unwrap(),
        "demo.app"
    );
    assert_eq!(
        derive_app_import_module("org.demo", "src/ui/shell/main.clvr").unwrap(),
        "org.demo.ui.shell"
    );

    let cuju_repository = detect_cuju_repo_root().expect("detect local Cuju repo root");
    let nested_project = temporary_directory.0.join("nested_proj");
    fs::create_dir_all(nested_project.join("src/app")).unwrap();
    fs::write(
        nested_project.join("clever.toml"),
        format!(
            "[package]\nname = \"nested_demo\"\n[deps]\ncuju = {{ path = \"{}\" }}\n",
            escape_toml_string(&cuju_repository.to_string_lossy())
        ),
    )
    .unwrap();
    let nested_manifest = CujuManifest::parse_str(
        "[app]\nname = \"nested\"\nentry = \"src/app/main.clvr\"\n",
        Path::new("cuju.toml"),
    )
    .unwrap();
    let nested_clever = CleverManifest::load_from_project(&nested_project).unwrap();

    // Missing entry must fail cleanly
    let error = generate_abi_shim(&nested_project, &nested_manifest, &nested_clever)
        .expect_err("missing [app].entry must be rejected");
    assert!(error.to_string().contains("does not exist"));

    // Creating src/app/main.clvr succeeds and emits `import nested_demo.app.*`
    fs::write(
        nested_project.join("src/app/main.clvr"),
        "package nested_demo\n",
    )
    .unwrap();
    let shim = generate_abi_shim(&nested_project, &nested_manifest, &nested_clever)
        .expect("generate shim for nested entry");
    let shim_main = fs::read_to_string(&shim.entry_file).unwrap();
    let shim_state = fs::read_to_string(&shim.state_file).unwrap();
    assert!(shim_main.contains("import nested_demo.app.*"));
    assert!(shim_state.contains("import nested_demo.app.*"));
}

#[test]
fn direct_dev_command_for_a_single_binary_never_sets_cuju_host_lib() {
    let temporary_directory = make_temp_dir("direct_dev_single_binary");
    let project_directory = temporary_directory.0.join("proj");
    fs::create_dir_all(project_directory.join("src")).unwrap();
    fs::write(
        project_directory.join("cuju.toml"),
        "[app]\nname = \"single-demo\"\n",
    )
    .unwrap();
    let manifest = CujuManifest::load_from_project(&project_directory).unwrap();
    let output_binary = project_directory.join(".cuju/dev/single_demo");
    let command = build_direct_dev_command(
        &project_directory,
        &manifest,
        &output_binary,
        false,
        None,
        &DevArgs::default(),
    );
    assert_eq!(command.get_program(), output_binary.as_os_str());
    assert!(
        !command_environments(&command).contains_key(cuju_host_abi::CUJU_HOST_LIB_ENV),
        "a single binary links libcuju_host.a and must not be pointed at a dynamic host library"
    );
}

#[test]
fn apply_host_runtime_env_sets_cuju_host_lib_only_for_a_dynamic_host() {
    let temporary_directory = make_temp_dir("apply_host_runtime_env");
    let project_directory = temporary_directory.0.join("proj");
    fs::create_dir_all(&project_directory).unwrap();
    fs::write(
        project_directory.join("cuju.toml"),
        "[app]\nname = \"env-demo\"\n",
    )
    .unwrap();
    let manifest = CujuManifest::load_from_project(&project_directory).unwrap();
    let state_file = project_directory.join(".cuju/dev/hot_reload_state.bin");

    let mut single_binary_command = Command::new("true");
    apply_host_runtime_env(
        &mut single_binary_command,
        None,
        Some(&state_file),
        &manifest,
        false,
        &DevArgs::default(),
    );
    let single_binary_environments = command_environments(&single_binary_command);
    assert!(!single_binary_environments.contains_key(cuju_host_abi::CUJU_HOST_LIB_ENV));
    assert_eq!(
        single_binary_environments.get("CUJU_STATE_FILE"),
        Some(&Some(state_file.to_string_lossy().into_owned()))
    );

    let host_library = Path::new("/opt/cuju/libcuju_host.so");
    let mut dynamic_host_command = Command::new("true");
    apply_host_runtime_env(
        &mut dynamic_host_command,
        Some(host_library),
        None,
        &manifest,
        false,
        &DevArgs::default(),
    );
    let dynamic_host_environments = command_environments(&dynamic_host_command);
    assert_eq!(
        dynamic_host_environments.get(cuju_host_abi::CUJU_HOST_LIB_ENV),
        Some(&Some(host_library.to_string_lossy().into_owned()))
    );
    assert!(!dynamic_host_environments.contains_key("CUJU_STATE_FILE"));
}

#[test]
fn resolve_cuju_host_static_lib_prefer_release_selects_workspace_release_archive() {
    if std::env::var_os(cuju_host_abi::CUJU_HOST_STATIC_LIB_ENV).is_some() {
        return;
    }
    let temporary_directory = make_temp_dir("release_host_static_lib");
    let fake_cuju = temporary_directory.0.join("fake_cuju");
    let project_directory = temporary_directory.0.join("app");
    fs::create_dir_all(fake_cuju.join("native/target/debug")).unwrap();
    fs::create_dir_all(fake_cuju.join("native/target/release")).unwrap();
    fs::create_dir_all(&project_directory).unwrap();

    let static_library_name = cuju_host_abi::CUJU_HOST_STATIC_LIB_NAME;
    let debug_archive = fake_cuju
        .join("native/target/debug")
        .join(static_library_name);
    let release_archive = fake_cuju
        .join("native/target/release")
        .join(static_library_name);
    fs::write(
        fake_cuju.join("clever.toml"),
        "[package]\nname = \"cuju\"\n",
    )
    .unwrap();
    fs::write(&debug_archive, b"debug-static").unwrap();
    fs::write(&release_archive, b"release-static").unwrap();
    // A dynamic host library beside it must never be picked for the static archive lookup.
    fs::write(
        fake_cuju
            .join("native/target/release")
            .join(cuju_host_abi::CUJU_HOST_LIB_NAME),
        b"release-dynamic",
    )
    .unwrap();
    fs::write(
        project_directory.join("clever.toml"),
        format!(
            "[package]\nname = \"static_rel_test\"\n[deps]\ncuju = {{ path = \"{}\" }}\n",
            escape_toml_string(&fake_cuju.to_string_lossy())
        ),
    )
    .unwrap();

    let clever_manifest = CleverManifest::load_from_project(&project_directory).unwrap();
    let resolved =
        resolve_cuju_host_static_lib_for_profile(&project_directory, &clever_manifest, false, true)
            .expect("prefer_release must find the release static host archive");
    assert_eq!(resolved, fs::canonicalize(&release_archive).unwrap());
    assert_eq!(
        resolved.file_name().and_then(|name| name.to_str()),
        cuju_host_abi::host_static_library_name_for_os(std::env::consts::OS)
    );
}

/// A [`LinuxSystemLibraryEnvironment`] with fixed answers, so no test touches process state.
#[derive(Default)]
struct FakeSystemLibraryEnvironment {
    variables: BTreeMap<String, String>,
    pkg_config_directories: BTreeMap<String, PathBuf>,
    standard_directories: Vec<PathBuf>,
    ldconfig_listing: Option<String>,
}

impl LinuxSystemLibraryEnvironment for FakeSystemLibraryEnvironment {
    fn variable(&self, name: &str) -> Option<String> {
        self.variables.get(name).cloned()
    }

    fn pkg_config_library_directory(&self, module: &str) -> Option<PathBuf> {
        self.pkg_config_directories.get(module).cloned()
    }

    fn standard_library_directories(&self) -> Vec<PathBuf> {
        self.standard_directories.clone()
    }

    fn ldconfig_listing(&self) -> Option<String> {
        self.ldconfig_listing.clone()
    }
}

fn touch(path: &Path) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"shared-object").unwrap();
    path.to_path_buf()
}

const WAYLAND_CLIENT: &LinuxSystemLibrary = &LINUX_HOST_SYSTEM_LIBRARIES[0];

#[test]
fn linux_system_library_locator_prefers_an_existing_override() {
    let temporary_directory = make_temp_dir("system_library_override");
    let override_path = touch(&temporary_directory.0.join("custom/libwayland-client.so.0"));
    let standard_path = touch(
        &temporary_directory
            .0
            .join("standard/libwayland-client.so.0"),
    );
    let environment = FakeSystemLibraryEnvironment {
        variables: BTreeMap::from([(
            String::from("CUJU_LIBWAYLAND_CLIENT"),
            override_path.to_string_lossy().into_owned(),
        )]),
        standard_directories: vec![standard_path.parent().unwrap().to_path_buf()],
        ..FakeSystemLibraryEnvironment::default()
    };
    assert_eq!(
        locate_linux_system_library(WAYLAND_CLIENT, &environment).unwrap(),
        override_path
    );
}

#[test]
fn linux_system_library_locator_rejects_a_missing_override() {
    let temporary_directory = make_temp_dir("system_library_missing_override");
    let standard_path = touch(&temporary_directory.0.join("standard/libxkbcommon.so.0"));
    let missing_override = temporary_directory.0.join("nowhere/libxkbcommon.so.0");
    let environment = FakeSystemLibraryEnvironment {
        variables: BTreeMap::from([(
            String::from("CUJU_LIBXKBCOMMON"),
            missing_override.to_string_lossy().into_owned(),
        )]),
        standard_directories: vec![standard_path.parent().unwrap().to_path_buf()],
        ..FakeSystemLibraryEnvironment::default()
    };
    let error = locate_linux_system_library(&LINUX_HOST_SYSTEM_LIBRARIES[2], &environment)
        .expect_err("an override naming a missing file must not fall back silently");
    let message = error.to_string();
    assert!(message.contains("CUJU_LIBXKBCOMMON"), "{message}");
    assert!(message.contains("does not exist"), "{message}");
}

#[test]
fn linux_system_library_locator_searches_pkg_config_then_standard_directories_then_ldconfig() {
    let temporary_directory = make_temp_dir("system_library_search_order");
    let pkg_config_path = touch(&temporary_directory.0.join("pkg/libwayland-client.so.0"));
    let standard_path = touch(
        &temporary_directory
            .0
            .join("standard/libwayland-client.so.0"),
    );
    let ldconfig_path = touch(
        &temporary_directory
            .0
            .join("ldconfig/libwayland-client.so.0"),
    );
    let ldconfig_listing = format!(
        "3 libs found in cache `/etc/ld.so.cache'\n\tlibwayland-client.so.0 (libc6,x86-64) => {}\n",
        ldconfig_path.display()
    );

    let mut environment = FakeSystemLibraryEnvironment {
        pkg_config_directories: BTreeMap::from([(
            String::from("wayland-client"),
            pkg_config_path.parent().unwrap().to_path_buf(),
        )]),
        standard_directories: vec![
            temporary_directory.0.join("empty"),
            standard_path.parent().unwrap().to_path_buf(),
        ],
        ldconfig_listing: Some(ldconfig_listing),
        ..FakeSystemLibraryEnvironment::default()
    };
    assert_eq!(
        locate_linux_system_library(WAYLAND_CLIENT, &environment).unwrap(),
        pkg_config_path
    );
    environment.pkg_config_directories.clear();
    assert_eq!(
        locate_linux_system_library(WAYLAND_CLIENT, &environment).unwrap(),
        standard_path
    );
    environment.standard_directories.clear();
    assert_eq!(
        locate_linux_system_library(WAYLAND_CLIENT, &environment).unwrap(),
        ldconfig_path
    );
}

#[test]
fn linux_system_library_locator_reports_the_override_variable_when_nothing_is_found() {
    let temporary_directory = make_temp_dir("system_library_not_found");
    let environment = FakeSystemLibraryEnvironment {
        standard_directories: vec![temporary_directory.0.clone()],
        ldconfig_listing: Some(String::from(
            "\tlibunrelated.so.1 (libc6,x86-64) => /nonexistent/libunrelated.so.1\n",
        )),
        ..FakeSystemLibraryEnvironment::default()
    };
    let error = locate_linux_system_library(&LINUX_HOST_SYSTEM_LIBRARIES[1], &environment)
        .expect_err("a library found nowhere must be an error");
    let message = error.to_string();
    assert!(message.contains("libwayland-cursor.so.0"), "{message}");
    assert!(message.contains("CUJU_LIBWAYLAND_CURSOR"), "{message}");
}

#[test]
fn linux_single_binary_link_inputs_order_libm_archive_then_system_libraries() {
    let temporary_directory = make_temp_dir("single_binary_link_order");
    let library_directory = temporary_directory.0.join("lib");
    let math_library = touch(&library_directory.join(LINUX_MATH_LIBRARY.soname));
    let host_libraries: Vec<PathBuf> = LINUX_HOST_SYSTEM_LIBRARIES
        .iter()
        .map(|library| touch(&library_directory.join(library.soname)))
        .collect();
    let environment = FakeSystemLibraryEnvironment {
        standard_directories: vec![library_directory],
        ..FakeSystemLibraryEnvironment::default()
    };
    let static_archive = PathBuf::from("/opt/cuju/libcuju_host.a");

    let link_inputs = NativeLinkInputs::linux_single_binary(static_archive.clone(), &environment)
        .expect("every system library resolves");
    let ordered: Vec<&Path> = link_inputs.ordered_paths().collect();
    let mut expected: Vec<&Path> = vec![math_library.as_path(), static_archive.as_path()];
    expected.extend(host_libraries.iter().map(PathBuf::as_path));
    expected.push(math_library.as_path());
    assert_eq!(ordered, expected);
    assert!(
        ordered.iter().all(|path| path.is_absolute()),
        "every --link argument must be a real file path, never a -l flag: {ordered:?}"
    );

    let soname_list: Vec<&str> = LINUX_HOST_SYSTEM_LIBRARIES
        .iter()
        .map(|library| library.soname)
        .collect();
    assert_eq!(
        soname_list,
        [
            "libwayland-client.so.0",
            "libwayland-cursor.so.0",
            "libxkbcommon.so.0"
        ]
    );
}

#[test]
fn linux_single_binary_link_inputs_fail_when_a_system_library_is_missing() {
    let temporary_directory = make_temp_dir("single_binary_missing_library");
    let library_directory = temporary_directory.0.join("lib");
    touch(&library_directory.join(LINUX_MATH_LIBRARY.soname));
    let environment = FakeSystemLibraryEnvironment {
        standard_directories: vec![library_directory],
        ..FakeSystemLibraryEnvironment::default()
    };
    let error = NativeLinkInputs::linux_single_binary(
        PathBuf::from("/opt/cuju/libcuju_host.a"),
        &environment,
    )
    .expect_err("missing libwayland-client.so.0 must fail the single-binary link plan");
    assert!(error.to_string().contains("libwayland-client.so.0"));
}

#[test]
fn dynamic_bridge_link_inputs_keep_libm_first_and_need_no_trailing_libraries() {
    let temporary_directory = make_temp_dir("bridge_link_order");
    let library_directory = temporary_directory.0.join("lib");
    let math_library = touch(&library_directory.join(LINUX_MATH_LIBRARY.soname));
    let environment = FakeSystemLibraryEnvironment {
        standard_directories: vec![library_directory],
        ..FakeSystemLibraryEnvironment::default()
    };
    let bridge_archive = PathBuf::from("/opt/cuju/libcuju_host_bridge.a");
    let link_inputs = NativeLinkInputs::dynamic_bridge(bridge_archive.clone(), &environment);
    let ordered: Vec<&Path> = link_inputs.ordered_paths().collect();
    assert_eq!(ordered, [math_library.as_path(), bridge_archive.as_path()]);

    let without_libm = NativeLinkInputs::dynamic_bridge(
        bridge_archive.clone(),
        &FakeSystemLibraryEnvironment::default(),
    );
    assert_eq!(
        without_libm.ordered_paths().collect::<Vec<_>>(),
        [bridge_archive.as_path()]
    );
}

#[test]
fn clever_toolchain_version_matches_repo_clever_toolchain_ssot() {
    let repo_root = detect_cuju_repo_root().expect("detect local Cuju repo root");
    let expected = fs::read_to_string(repo_root.join("clever-toolchain"))
        .expect("read repo clever-toolchain")
        .trim()
        .to_owned();
    assert!(!CLEVER_TOOLCHAIN_VERSION.is_empty());
    assert_eq!(CLEVER_TOOLCHAIN_VERSION, expected);
}

#[test]
fn hot_reload_pre_build_refresh_hook_single_file_cuju_watches_grace_and_asset_locale_touch() {
    use std::time::{Duration, SystemTime};

    let cuju_repository = detect_cuju_repo_root().expect("detect local Cuju repo root");
    let temporary_directory = make_temp_dir("hr_refresh_hook");
    let project_directory = temporary_directory.0.join("proj");
    fs::create_dir_all(project_directory.join("src")).unwrap();
    fs::create_dir_all(project_directory.join("assets")).unwrap();
    fs::create_dir_all(project_directory.join("locales")).unwrap();
    fs::write(
        project_directory.join("clever.toml"),
        format!(
            "[package]\nname = \"hr_refresh\"\n[deps]\ncuju = {{ path = \"{}\" }}\n",
            escape_toml_string(&cuju_repository.to_string_lossy())
        ),
    )
    .unwrap();
    fs::write(
        project_directory.join("cuju.toml"),
        "[app]\nname = \"hr-refresh\"\ntitle = \"Initial Title\"\n[assets]\nembed = true\n",
    )
    .unwrap();
    fs::write(
        project_directory.join("src/main.clvr"),
        "package hr_refresh\nfun main(): U8 = 0u8\n",
    )
    .unwrap();
    let asset_logo = project_directory.join("assets/logo.svg");
    fs::write(&asset_logo, b"<svg width='8' height='8'/>").unwrap();
    let locale_en = project_directory.join("locales/en.ftl");
    fs::write(&locale_en, "hello = Hello\n").unwrap();

    // 1. CLI parses both `cuju dev --refresh-codegen <dir>` and `cuju codegen <dir>`
    assert_eq!(
        parse_args(["dev", "--refresh-codegen", "./proj"]).unwrap(),
        CliCommand::RefreshCodegen {
            project_directory: PathBuf::from("./proj"),
        }
    );
    assert_eq!(
        parse_args(["codegen", "./proj"]).unwrap(),
        CliCommand::RefreshCodegen {
            project_directory: PathBuf::from("./proj"),
        }
    );

    // 2. `cmd_refresh_codegen` generates `.cuju/app_config.clvr` and `.cuju/assets.clvr`.
    let resolved = cmd_refresh_codegen(&project_directory).expect("initial cmd_refresh_codegen");
    assert!(resolved.app_config_file.is_file());
    let assets_file = resolved.assets_file.expect("generated .cuju/assets.clvr");
    assert!(assets_file.is_file());

    // 3. `build_interactive_hot_reload_command` passes `--grace 5000` and explicit single-file
    //    `-w .cuju/app_config.clvr` and `-w .cuju/assets.clvr` watch roots, and
    //    `dev_build_shell_command_with_cuju` prepends `cuju dev --refresh-codegen` before `clever c`.
    let manifest = CujuManifest::load_from_project(&project_directory).unwrap();
    let link_inputs = NativeLinkInputs {
        leading_system_libraries: Vec::new(),
        primary_archive: PathBuf::from("/opt/cuju/libcuju_host_bridge.a"),
        trailing_system_libraries: Vec::new(),
    };
    let output_binary = project_directory.join(".cuju/dev/hr_refresh");
    let command = build_interactive_hot_reload_command(
        Path::new("/usr/bin/clever-hot-reload"),
        &project_directory,
        &manifest,
        &link_inputs,
        &output_binary,
        &resolved.entry_file,
        resolved.used_entry_shim,
        Path::new("/opt/cuju/libcuju_host.so"),
        &project_directory.join(".cuju/dev/hot_reload_state.bin"),
        &DevArgs::default(),
    );
    let arguments = command_arguments(&command);
    assert!(
        arguments
            .windows(2)
            .any(|window| window[0] == "--grace" && window[1] == "5000"),
        "expected `--grace 5000` in {arguments:?}"
    );
    let app_config_text = project_directory
        .join(".cuju/app_config.clvr")
        .to_string_lossy()
        .into_owned();
    let assets_clvr_text = project_directory
        .join(".cuju/assets.clvr")
        .to_string_lossy()
        .into_owned();
    assert!(
        arguments
            .windows(2)
            .any(|window| window[0] == "-w" && window[1] == app_config_text),
        "expected `-w .cuju/app_config.clvr` in {arguments:?}"
    );
    assert!(
        arguments
            .windows(2)
            .any(|window| window[0] == "-w" && window[1] == assets_clvr_text),
        "expected `-w .cuju/assets.clvr` in {arguments:?}"
    );

    let shell_command = dev_build_shell_command_with_cuju(
        Some(Path::new("/usr/bin/cuju")),
        &project_directory,
        "clever",
        &resolved.entry_file,
        &link_inputs,
        &output_binary,
    );
    let refresh_prefix = format!(
        "'/usr/bin/cuju' dev --refresh-codegen '{}' && 'clever' c ",
        project_directory.display()
    );
    assert!(
        shell_command.starts_with(&refresh_prefix),
        "expected pre-build refresh hook in --build-cmd, got: {shell_command}"
    );

    // 4. Editing `assets/logo.svg` (`embed = true`, identical asset path so `.cuju/assets.clvr`
    //    source text is unchanged) MUST still advance `.cuju/app_config.clvr` & `.cuju/assets.clvr`
    //    modification times via `refresh_codegen_and_touch_watched`.
    let old_time = SystemTime::now() - Duration::from_secs(10);
    for path in [&resolved.app_config_file, &assets_file] {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(old_time).unwrap();
    }
    fs::write(&asset_logo, b"<svg width='16' height='16'/>").unwrap();
    refresh_codegen_and_touch_watched(
        &project_directory,
        &manifest,
        std::slice::from_ref(&asset_logo),
    )
    .expect("refresh after embedded asset edit");
    assert!(
        fs::metadata(&resolved.app_config_file)
            .unwrap()
            .modified()
            .unwrap()
            > old_time,
        "embedded asset edit must bump .cuju/app_config.clvr mtime"
    );
    assert!(
        fs::metadata(&assets_file).unwrap().modified().unwrap() > old_time,
        "embedded asset edit must bump .cuju/assets.clvr mtime"
    );

    // 5. Editing `locales/en.ftl` also bumps `.cuju/app_config.clvr` mtime.
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&resolved.app_config_file)
        .unwrap();
    file.set_modified(old_time).unwrap();
    fs::write(&locale_en, "hello = Hello Updated\n").unwrap();
    refresh_codegen_and_touch_watched(
        &project_directory,
        &manifest,
        std::slice::from_ref(&locale_en),
    )
    .expect("refresh after locale .ftl edit");
    assert!(
        fs::metadata(&resolved.app_config_file)
            .unwrap()
            .modified()
            .unwrap()
            > old_time,
        "locale .ftl edit must bump watched .cuju/app_config.clvr mtime"
    );
}

#[test]
fn find_any_host_artifact_selects_newest_mtime_between_release_and_debug() {
    use std::time::{Duration, SystemTime};

    if std::env::var_os("CUJU_HOST_LIB").is_some() {
        return;
    }
    let temporary_directory = make_temp_dir("newest_mtime_host_lib");
    let fake_cuju = temporary_directory.0.join("fake_cuju");
    let project_directory = temporary_directory.0.join("app");
    fs::create_dir_all(fake_cuju.join("native/target/debug")).unwrap();
    fs::create_dir_all(fake_cuju.join("native/target/release")).unwrap();
    fs::create_dir_all(&project_directory).unwrap();

    let host_lib_name = cuju_host_abi::CUJU_HOST_LIB_NAME;
    let debug_library = fake_cuju.join("native/target/debug").join(host_lib_name);
    let release_library = fake_cuju.join("native/target/release").join(host_lib_name);
    fs::write(
        fake_cuju.join("clever.toml"),
        "[package]\nname = \"cuju\"\n",
    )
    .unwrap();
    fs::write(&debug_library, b"fresh-debug-so").unwrap();
    fs::write(&release_library, b"stale-release-so").unwrap();
    fs::write(
        project_directory.join("clever.toml"),
        format!(
            "[package]\nname = \"mtime_test\"\n[deps]\ncuju = {{ path = \"{}\" }}\n",
            escape_toml_string(&fake_cuju.to_string_lossy())
        ),
    )
    .unwrap();
    let clever_manifest = CleverManifest::load_from_project(&project_directory).unwrap();

    let base_time = SystemTime::now() - Duration::from_secs(60);
    let newer_time = base_time + Duration::from_secs(30);

    // Case 1: `debug` is newer than stale `release` -> `prefer_release = false` (`find_any`) picks `debug`!
    fs::OpenOptions::new()
        .write(true)
        .open(&release_library)
        .unwrap()
        .set_modified(base_time)
        .unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&debug_library)
        .unwrap()
        .set_modified(newer_time)
        .unwrap();
    let resolved_debug =
        resolve_cuju_host_lib_for_profile(&project_directory, &clever_manifest, false, false)
            .expect("find_any must resolve newest artifact");
    assert_eq!(resolved_debug, fs::canonicalize(&debug_library).unwrap());

    // Case 2: `release` is rebuilt more recently than `debug` -> `find_any` picks `release`!
    fs::OpenOptions::new()
        .write(true)
        .open(&release_library)
        .unwrap()
        .set_modified(newer_time + Duration::from_secs(10))
        .unwrap();
    let resolved_release =
        resolve_cuju_host_lib_for_profile(&project_directory, &clever_manifest, false, false)
            .expect("find_any must resolve newer release artifact");
    assert_eq!(
        resolved_release,
        fs::canonicalize(&release_library).unwrap()
    );
}

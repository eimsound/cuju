//! Native end-to-end runs: `new` -> `test --parity` -> `dev --headless` -> `build` -> `doctor`,
//! heap-owning app models across hot reload, and the legacy entry shim.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use cuju_abi::{CleverApp, compile_dynamic_library};
use cuju_platform::{InputEvent, PlatformCmd, RenderMode};
use cuju_testing::UiTestHarness;

use crate::cli::{
    BuildArgs, BuildTarget, DEFAULT_WEB_DEV_PORT, DevArgs, DoctorArgs, HotReloadMode, NewArgs,
    TestArgs,
};
use crate::codegen::{
    detect_cuju_repo_root, generate_abi_shim, project_has_clever_main, resolve_native_entry,
};
use crate::commands::{
    HotReloadToolLookup, cmd_build, cmd_dev, cmd_doctor, cmd_new, cmd_test,
    locate_clever_hot_reload_from_environment, parse_host_headless_summary,
    resolve_cuju_host_bridge_lib, resolve_cuju_host_lib,
};
use crate::manifest::{CleverManifest, CujuManifest};

use super::support::make_temp_dir;

#[test]
fn abi_shim_heap_owning_app_model_and_hot_reload_title_reemit() {
    let cuju_repository = detect_cuju_repo_root().expect("detect local Cuju repo root");
    let temporary_directory = make_temp_dir("heap_model_shim");
    let app_directory = temporary_directory.0.join("heap-demo");

    cmd_new(&NewArgs {
        name: String::from("heap-demo"),
        directory: Some(app_directory.clone()),
        cuju_path: Some(cuju_repository),
        app_id: Some(String::from("org.cuju.heap_demo")),
    })
    .expect("scaffold heap-demo");

    // Replace src/main.clvr with a heap-owning AppModel containing BOTH `String` and `Buf<U8>`
    let heap_main_source = r#"package heap_demo

import cuju.core.*
import cuju.basic.*

const HEAP_STATE_MAGIC: U32 = 0x4845_4150u32

data AppModel(val note: String, val payload: Buf<U8>, val clicks: U32)

fun appInit(): AppModel {
  var buf = Buf<U8>.withCapacity(4u64)
  buf.push(0x41u8)
  buf.push(0x42u8)
  AppModel(note = "Heap Note", payload = buf, clicks = 0u32)
}

fun appEncodeState(m: &AppModel, out: &mut Buf<U8>) {
  out.clear()
  writeU32Le(out, HEAP_STATE_MAGIC)
  writeU32Le(out, m.clicks)
  val noteUtf8 = m.note.utf8
  writeBytesPrefixed(out, noteUtf8)
  writeBytesPrefixed(out, m.payload)
}

private fun takeLenPrefixed(bytes: &Slice<U8>, cur: &mut U64): Bytes? {
  if (cur > bytes.len || 4u64 > bytes.len - cur) { return null }
  val len = bytes.loadLe32(cur).toU64()
  cur = cur + 4u64
  if (cur > bytes.len || len > bytes.len - cur) { return null }
  val out = bytes.sub(cur, len).toBuf()
  cur = cur + len
  out
}

fun appDecodeState(bytes: &Slice<U8>): AppModel? {
  if (bytes.len < 8u64) { return null }
  val magic = bytes.loadLe32(0u64)
  if (magic != HEAP_STATE_MAGIC) { return null }
  val clicks = bytes.loadLe32(4u64)
  var cur = 8u64
  val noteBytes = takeLenPrefixed(bytes, cur) ?: return null
  val note = String.fromUtf8(noteBytes) ?: return null
  val payload = takeLenPrefixed(bytes, cur) ?: return null
  if (cur != bytes.len) { return null }
  Some(AppModel(note = note, payload = payload, clicks = clicks))
}

impl Ui {
  fun appView(&mut this, m: &mut AppModel) {
    val t = theme()
    val viewportW = availableWidth()
    val viewportH = availableHeight()
    if (systemReducedMotion() && systemAccentRgba8() == 0x1122_33ffu32) {
      emitPlatformCmd(PlatformCmd.SetTitle(b"system appearance kept"))
    }
    if (loadImage("photo") { x"89504e47" }.bitmapId == 7u32) {
      emitPlatformCmd(PlatformCmd.SetTitle(b"image kept"))
    }
    column(Style(id = "heap.root", pad = 16.0f32, gap = 8.0f32, width = viewportW, height = viewportH)) {
      label("heap.note", m.note.share(), fontSize = t.fontSizeTitle, bold = true)
      val _inc = button("heap.inc", "Inc", primary = true, width = 80.0f32, height = 32.0f32) {
        m = AppModel(note = m.note.share(), payload = m.payload.share(), clicks = m.clicks +% 1u32)
      }
    }
  }
}
"#;
    fs::write(app_directory.join("src/main.clvr"), heap_main_source).unwrap();

    // Format so `cuju test` (`clever fmt --check`) passes cleanly
    let format_output = Command::new("clever")
        .arg("fmt")
        .arg(app_directory.join("src/main.clvr"))
        .output()
        .expect("run clever fmt on heap-demo");
    assert!(
        format_output.status.success(),
        "clever fmt failed: {}",
        String::from_utf8_lossy(&format_output.stderr)
    );

    // 1. Run `cuju test --parity` (verifies clever check, ABI shim .so compile, UiTestHarness
    //    stepFast == stepNaive parity, and save_state/load_state roundtrip for heap-owning AppModel!)
    let test_result = cmd_test(&TestArgs {
        project_directory: app_directory.clone(),
        parity: true,
        prove: false,
        headless: true,
    })
    .expect("cuju test --parity must succeed for heap-owning AppModel");
    assert_eq!(test_result.window_title, "heap-demo");
    assert!(test_result.frames_stepped >= 3);

    // Explicitly verify `clever check` passes on generated ABI shim
    let check_output = Command::new("clever")
        .arg("check")
        .arg(app_directory.join(".cuju/abi_shim/src/main.clvr"))
        .output()
        .expect("run clever check on generated ABI shim");
    assert!(
        check_output.status.success(),
        "clever check failed on heap-owning AppModel shim: {}",
        String::from_utf8_lossy(&check_output.stderr)
    );

    // 2. NIT-4: Verify live hot-reload `[app].title` edit re-emits `PlatformCmd::SetTitle` on `load_state`
    let first_shared_library = temporary_directory.0.join("heap_v1.so");
    compile_dynamic_library(
        &app_directory.join(".cuju/abi_shim/src/main.clvr"),
        &first_shared_library,
    )
    .expect("compile v1 shim");
    let mut app =
        CleverApp::new_dynamic(&first_shared_library, 640, 400, 1.0, false).expect("load v1 shim");
    let first_frame = app
        .step(&[], RenderMode::GpuScene)
        .expect("step v1 frame 1");
    let first_commands = first_frame.decode_platform_cmds().unwrap();
    assert!(
        first_commands.contains(&PlatformCmd::SetTitle {
            title: String::from("heap-demo"),
        }),
        "expected initial SetTitle, got {first_commands:?}"
    );

    // What frame 2's input says about the system appearance and the image the app asked for is still
    // known in frame 3, which has no input.
    let image_requests = |commands: &[PlatformCmd]| -> Vec<u32> {
        commands
            .iter()
            .filter_map(|command| match command {
                PlatformCmd::RequestImageDecode { request_id, .. } => Some(*request_id),
                _ => None,
            })
            .collect()
    };
    let first_requests = image_requests(&first_commands);
    assert_eq!(
        first_requests.len(),
        1,
        "expected one image request, got {first_commands:?}"
    );
    let image_decoded = InputEvent::ImageDecoded {
        request_id: first_requests[0],
        bitmap_id: 7,
        width: 4,
        height: 4,
        ok: true,
    };
    let image_title = PlatformCmd::SetTitle {
        title: String::from("image kept"),
    };
    let appearance = InputEvent::Appearance {
        dark: false,
        high_contrast: false,
        reduced_motion: true,
        accent_rgba8: 0x1122_33ff,
    };
    let system_title = PlatformCmd::SetTitle {
        title: String::from("system appearance kept"),
    };
    for input in [vec![appearance, image_decoded], vec![]] {
        let frame = app
            .step(&input, RenderMode::GpuScene)
            .expect("step v1 with system appearance");
        let commands = frame.decode_platform_cmds().unwrap();
        assert!(
            commands.contains(&system_title),
            "system appearance lost between frames, got {commands:?}"
        );
        assert!(
            commands.contains(&image_title) && image_requests(&commands).is_empty(),
            "image lost between frames, got {commands:?}"
        );
    }

    // Edit `[app].title` in `cuju.toml`, regenerate shim, compile v2 `.so`, hot-reload via `reload_dynamic`
    let updated_cuju_toml = fs::read_to_string(app_directory.join("cuju.toml"))
        .unwrap()
        .replace("title = \"heap-demo\"", "title = \"Heap Demo Reloaded\"");
    fs::write(app_directory.join("cuju.toml"), updated_cuju_toml).unwrap();
    let updated_manifest = CujuManifest::load_from_project(&app_directory).unwrap();
    let clever_manifest = CleverManifest::load_from_project(&app_directory).unwrap();
    let updated_shim =
        generate_abi_shim(&app_directory, &updated_manifest, &clever_manifest).unwrap();

    let second_shared_library = temporary_directory.0.join("heap_v2.so");
    compile_dynamic_library(&updated_shim.entry_file, &second_shared_library)
        .expect("compile v2 shim");
    app.reload_dynamic(&second_shared_library)
        .expect("hot-reload v1 -> v2 via save_state + load_state");
    let second_frame = app
        .step(&[], RenderMode::GpuScene)
        .expect("step v2 after hot-reload");
    let second_commands = second_frame.decode_platform_cmds().unwrap();
    assert!(
        second_commands.contains(&PlatformCmd::SetTitle {
            title: String::from("Heap Demo Reloaded"),
        }),
        "expected updated SetTitle after cuju_load_state hot-reload, got {second_commands:?}"
    );

    // The reloaded app may hold another file under the same key, so it asks for its image again.
    let second_requests = image_requests(&second_commands);
    assert!(
        second_requests.len() == 1
            && second_requests != first_requests
            && !second_commands.contains(&image_title),
        "expected a new image request after hot-reload, got {second_commands:?}"
    );
}

#[test]
fn end_to_end_pure_clever_app_new_test_parity_dev_headless_build_and_doctor() {
    let temporary_directory = make_temp_dir("e2e_pure_app");
    let app_directory = temporary_directory.0.join("pure-demo");

    // 1. `cuju new`
    scaffold_pure_demo(&app_directory);

    // 2. `cuju test --parity` (clever fmt --check, clever check, ABI shim .so compile,
    //    UiTestHarness with stepFast == stepNaive 0-diff parity + assert_state_roundtrip!)
    let test_result = cmd_test(&TestArgs {
        project_directory: app_directory.clone(),
        parity: true,
        prove: false,
        headless: true,
    })
    .expect("cuju test --parity must pass");
    assert_eq!(test_result.clever_files_checked, 1);
    assert!(test_result.parity_verified);
    assert!(test_result.frames_stepped >= 3);
    assert_eq!(test_result.window_title, "pure-demo");
    assert_state_codecs_have_zero_trap_sites(&app_directory);
    assert_theme_button_changes_the_theme(&app_directory);

    // 3. `cuju dev --headless --frames 2 --perf-hud` (also verifies stale hot_reload_state.bin is cleared)
    assert_dev_headless_clears_stale_state(&app_directory);

    // 4. `cuju build` -> standalone relocatable native executable + bundled `libcuju_host.so`
    let executable = assert_native_build(&app_directory);
    assert_standalone_executable_runs(&executable);

    // 4b. `clever-hot-reload --no-hot-reload` runs the starter headless through the bridge. Only
    //     with `clever-hot-reload` installed; `CUJU_REQUIRE_HOT_RELOAD=1` makes its absence a failure.
    let hot_reload_checked = match hot_reload_binary_or_skip(
        "end_to_end_pure_clever_app_new_test_parity_dev_headless_build_and_doctor (step 4b)",
    ) {
        Some(hot_reload_binary) => {
            assert_hot_reload_runs_starter_once(&hot_reload_binary, &app_directory);
            true
        }
        None => false,
    };

    // 5. `cuju doctor`
    assert_doctor_reports_project(&app_directory, hot_reload_checked);
}

/// `clever-hot-reload` when it is installed. Otherwise prints a skip notice (bypassing libtest's
/// capture, like the Wayland and Vulkan skips), or fails when `CUJU_REQUIRE_HOT_RELOAD` is set to
/// anything but `0`. A `CUJU_HOT_RELOAD_BIN` naming a missing file always fails.
fn hot_reload_binary_or_skip(step: &str) -> Option<PathBuf> {
    let sibling_build = match locate_clever_hot_reload_from_environment() {
        HotReloadToolLookup::Found(path) => return Some(path),
        HotReloadToolLookup::InvalidOverride(error) => panic!("{step}: {error}"),
        HotReloadToolLookup::NotFound { sibling_build } => sibling_build,
    };
    let required = env::var_os("CUJU_REQUIRE_HOT_RELOAD")
        .is_some_and(|value| !value.is_empty() && value != "0");
    let reason = HotReloadToolLookup::install_guidance(sibling_build.as_deref());
    assert!(
        !required,
        "{step} needs clever-hot-reload: CUJU_REQUIRE_HOT_RELOAD is set but it was not found ({reason})"
    );
    let _ = writeln!(
        io::stderr(),
        "SKIPPED {step}: clever-hot-reload not found ({reason}; CUJU_REQUIRE_HOT_RELOAD=1 makes this a failure)"
    );
    None
}

/// `cuju new pure-demo` plus a real asset to exercise AssetId scanning + build bundle generation.
fn scaffold_pure_demo(app_directory: &Path) {
    let cuju_repository = detect_cuju_repo_root().expect("detect local Cuju repo root");
    let created = cmd_new(&NewArgs {
        name: String::from("pure-demo"),
        directory: Some(app_directory.to_path_buf()),
        cuju_path: Some(cuju_repository),
        app_id: Some(String::from("org.cuju.pure_demo")),
    })
    .expect("cuju new must succeed");
    assert_eq!(created.package_name, "pure_demo");
    assert_eq!(created.app_id, "org.cuju.pure_demo");

    // Verify ZERO Cargo.toml and ZERO FrameHeader/FFI boilerplate in the user's project!
    assert!(
        !app_directory.join("Cargo.toml").exists(),
        "pure Clever app must NOT contain Cargo.toml"
    );
    let user_main = fs::read_to_string(app_directory.join("src/main.clvr"))
        .expect("read generated src/main.clvr");
    assert!(!user_main.contains("FrameHeader"));
    assert!(!user_main.contains("cuju_init"));
    assert!(!user_main.contains("cuju_step"));
    assert!(user_main.contains("impl Ui"));
    assert!(user_main.contains("fun appView"));
    assert!(user_main.contains("fun main(io: Io, host: &mut CujuHost): U8"));
    assert!(user_main.contains("cujuHostRun("));
    assert!(user_main.contains("Style("));
    assert!(project_has_clever_main(&user_main));
    assert_eq!(
        fs::read_to_string(app_directory.join("clever-toolchain"))
            .unwrap()
            .trim(),
        "0.4.2"
    );

    fs::create_dir_all(app_directory.join("assets/icons")).unwrap();
    fs::write(
        app_directory.join("assets/icons/logo.svg"),
        b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'/>",
    )
    .unwrap();
}

/// `clever checks --input` reports 0 trap sites on app state codecs and ABI shim state.clvr.
fn assert_state_codecs_have_zero_trap_sites(app_directory: &Path) {
    for (check_target, function_filter) in [
        (app_directory.join("src/main.clvr"), Some("appDecodeState")),
        (app_directory.join("src/main.clvr"), Some("appEncodeState")),
        (app_directory.join(".cuju/abi_shim/src/state.clvr"), None),
    ] {
        let mut command = Command::new("clever");
        command.arg("checks").arg(&check_target);
        if let Some(function_name) = function_filter {
            command.arg("--fn").arg(function_name);
        }
        command.arg("--input");
        let output = command.output().expect("invoke clever checks --input");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "clever checks failed for {}: {stderr}",
            check_target.display()
        );
        assert!(
            stdout.contains("total: 0 sites") || stderr.contains("total: 0 sites"),
            "expected `total: 0 sites` for {} ({function_filter:?}), got stdout={stdout:?} stderr={stderr:?}",
            check_target.display()
        );
    }
}

/// The starter looks as the desktop does until its theme button is pressed.
fn assert_theme_button_changes_the_theme(app_directory: &Path) {
    let shared_library = app_directory.join(".cuju/theme_button.so");
    compile_dynamic_library(
        &app_directory.join(".cuju/abi_shim/src/main.clvr"),
        &shared_library,
    )
    .expect("compile the ABI shim");
    let mut app = UiTestHarness::new_dynamic(&shared_library, 640, 400, 1.0, false)
        .expect("load the starter");
    let window_color =
        |harness: &UiTestHarness| harness.last_header().expect("header").clear_color_rgba8;

    app.pump_frame().expect("first frame");
    let light = window_color(&app);
    app.click_by_text("Theme: Light")
        .expect("press the theme button");
    app.pump_frame().expect("frame after the press");
    let dark = window_color(&app);
    assert_ne!(dark, light);

    let desktop_is_light = InputEvent::Appearance {
        dark: false,
        high_contrast: false,
        reduced_motion: false,
        accent_rgba8: 0,
    };
    app.send_events(&[desktop_is_light]).expect("desktop theme");
    assert_eq!(window_color(&app), dark);
    app.click_by_text("Theme: Dark")
        .expect("press the theme button again");
    app.pump_frame().expect("frame after the second press");
    assert_eq!(window_color(&app), light);
}

fn assert_dev_headless_clears_stale_state(app_directory: &Path) {
    let stale_state = app_directory.join(".cuju/dev/hot_reload_state.bin");
    fs::create_dir_all(stale_state.parent().unwrap()).unwrap();
    fs::write(&stale_state, b"stale-aborted-session").unwrap();
    assert!(stale_state.is_file());

    let dev_result = cmd_dev(&DevArgs {
        project_directory: app_directory.to_path_buf(),
        target: BuildTarget::Native,
        port: DEFAULT_WEB_DEV_PORT,
        // `--headless` never runs `clever-hot-reload`, even when hot reload is required.
        hot_reload: HotReloadMode::Required,
        headless: true,
        width: Some(640),
        height: Some(400),
        frames: 2,
        performance_hud: true,
        disable_memo: false,
        disable_patch: false,
    })
    .expect("cuju dev --headless --frames 2 --perf-hud must pass");
    assert!(dev_result.headless);
    assert_eq!(dev_result.frames_rendered, 2);
    assert_eq!(dev_result.last_title, "pure-demo");
    assert!(
        !stale_state.exists(),
        "cmd_dev must remove stale .cuju/dev/hot_reload_state.bin at startup"
    );
}

/// `cuju build --out-dir dist/custom` produces a single binary (Linux): no dynamic host library
/// in the summary, in the output directory, or among the executable's `ldd` dependencies.
/// Returns the built executable.
fn assert_native_build(app_directory: &Path) -> PathBuf {
    let build_output = app_directory.join("dist/custom");
    let build_result = cmd_build(&BuildArgs {
        project_directory: app_directory.to_path_buf(),
        target: BuildTarget::Native,
        release: false,
        output_directory: Some(build_output.clone()),
    })
    .expect("cuju build must succeed");
    assert!(build_result.executable.is_file());
    assert_eq!(
        build_result.host_library, None,
        "a Linux native build is a single binary and ships no dynamic host library"
    );
    let dynamic_host_library_name = cuju_host_abi::host_library_name_for_os("linux").unwrap();
    assert!(
        !build_output.join(dynamic_host_library_name).exists(),
        "single-binary output must not contain {dynamic_host_library_name}"
    );
    assert_ldd_has_no_dynamic_host_library(&build_result.executable);
    assert!(build_result.desktop_file.is_file());
    assert!(build_result.assets_manifest.is_file());
    assert!(
        build_result
            .assets_bundle
            .as_ref()
            .is_some_and(|path| path.is_file())
    );
    assert_eq!(build_result.asset_count, 1);
    assert!(build_output.join("assets/icons/logo.svg").is_file());
    assert!(build_output.join("packaging/Info.plist").is_file());
    assert!(
        build_output
            .join("packaging/pure_demo.exe.manifest")
            .is_file()
    );
    let desktop_text = fs::read_to_string(&build_result.desktop_file).unwrap();
    assert!(desktop_text.contains("StartupWMClass=org.cuju.pure_demo"));
    build_result.executable
}

/// `ldd <executable>` lists the system shared libraries by soname but never `libcuju_host.so`.
fn assert_ldd_has_no_dynamic_host_library(executable: &Path) {
    let ldd_output = Command::new("ldd")
        .arg(executable)
        .output()
        .expect("run ldd on the built executable");
    assert!(
        ldd_output.status.success(),
        "ldd failed: {}",
        String::from_utf8_lossy(&ldd_output.stderr)
    );
    let ldd_text = String::from_utf8_lossy(&ldd_output.stdout);
    let dynamic_host_library_name = cuju_host_abi::host_library_name_for_os("linux").unwrap();
    assert!(
        !ldd_text.contains(dynamic_host_library_name),
        "single binary must not depend on {dynamic_host_library_name}:\n{ldd_text}"
    );
    assert!(
        !ldd_text.contains("not found"),
        "every system shared library must resolve:\n{ldd_text}"
    );
    for soname in [
        "libwayland-client.so.0",
        "libwayland-cursor.so.0",
        "libxkbcommon.so.0",
    ] {
        assert!(
            ldd_text.contains(soname),
            "single binary must record DT_NEEDED {soname}:\n{ldd_text}"
        );
    }
}

/// Copies ONLY the built executable into a brand-new empty directory and runs it headless there
/// without `CUJU_HOST_LIB`: a single binary needs nothing beside it.
fn assert_isolated_single_binary_runs(executable: &Path) {
    let isolated_directory = make_temp_dir("isolated_single_binary");
    assert_eq!(
        fs::read_dir(&isolated_directory.0).unwrap().count(),
        0,
        "the isolated directory must start empty"
    );
    let isolated_executable = isolated_directory
        .0
        .join(executable.file_name().expect("executable file name"));
    fs::copy(executable, &isolated_executable).expect("copy the single binary");
    let isolated_entries: Vec<PathBuf> = fs::read_dir(&isolated_directory.0)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(isolated_entries, std::slice::from_ref(&isolated_executable));

    let isolated_output = Command::new(&isolated_executable)
        .current_dir(&isolated_directory.0)
        .env_remove(cuju_host_abi::CUJU_HOST_LIB_ENV)
        .env("CUJU_HEADLESS", "1")
        .env("CUJU_FRAMES", "2")
        .output()
        .expect("run the isolated single binary");
    assert!(
        isolated_output.status.success(),
        "isolated single binary failed: {}",
        String::from_utf8_lossy(&isolated_output.stderr)
    );
    assert_eq!(
        parse_host_headless_summary(&String::from_utf8_lossy(&isolated_output.stdout)),
        Some((2, String::from("pure-demo")))
    );
}

/// Runs the built executable WITHOUT `CUJU_HOST_LIB` (a single binary on Linux), alone in an empty
/// directory, then with a `CUJU_TITLE` override that must persist across frame 1.
fn assert_standalone_executable_runs(executable: &Path) {
    assert_isolated_single_binary_runs(executable);

    let executable_output = Command::new(executable)
        .env_remove("CUJU_HOST_LIB")
        .env("CUJU_HEADLESS", "1")
        .env("CUJU_FRAMES", "2")
        .output()
        .expect("run built standalone native executable");
    assert!(
        executable_output.status.success(),
        "standalone executable failed: {}",
        String::from_utf8_lossy(&executable_output.stderr)
    );
    let executable_stdout = String::from_utf8_lossy(&executable_output.stdout);
    let parsed_summary = parse_host_headless_summary(&executable_stdout)
        .expect("standalone executable must print cuju-host headless ok summary");
    assert_eq!(parsed_summary, (2, String::from("pure-demo")));

    // Verify `CUJU_TITLE` env override persists across frame 1 (not clobbered by CujuAppConfig.title)
    let override_output = Command::new(executable)
        .env_remove("CUJU_HOST_LIB")
        .env("CUJU_HEADLESS", "1")
        .env("CUJU_FRAMES", "2")
        .env("CUJU_TITLE", "Env Override Across Frame 1")
        .output()
        .expect("run built standalone executable with CUJU_TITLE override");
    assert!(
        override_output.status.success(),
        "standalone executable with CUJU_TITLE failed: {}",
        String::from_utf8_lossy(&override_output.stderr)
    );
    let override_stdout = String::from_utf8_lossy(&override_output.stdout);
    assert_eq!(
        parse_host_headless_summary(&override_stdout),
        Some((2, String::from("Env Override Across Frame 1")))
    );
}

/// Hot reload is the one mode still linking `libcuju_host_bridge.a` and loading
/// `libcuju_host.so`; the single-binary steps before it never build either, so build them here.
fn assert_hot_reload_runs_starter_once(hot_reload_binary: &Path, app_directory: &Path) {
    let clever_manifest = CleverManifest::load_from_project(app_directory).unwrap();
    let bridge_library =
        resolve_cuju_host_bridge_lib(app_directory, &clever_manifest, true).unwrap();
    let host_library = resolve_cuju_host_lib(app_directory, &clever_manifest, true).unwrap();
    let hot_reload_output_binary = app_directory.join(".cuju/dev/hr_smoke_bin");
    let hot_reload_output = Command::new(hot_reload_binary)
        .current_dir(app_directory)
        .arg("--no-hot-reload")
        .arg("--caps=host")
        .arg("--link")
        .arg(&bridge_library)
        .arg("--dev")
        .arg("-o")
        .arg(&hot_reload_output_binary)
        .arg(app_directory.join("src/main.clvr"))
        .env("CUJU_HEADLESS", "1")
        .env("CUJU_FRAMES", "2")
        .env("CUJU_HOST_LIB", &host_library)
        .output()
        .expect("run clever-hot-reload --no-hot-reload");
    assert!(
        hot_reload_output.status.success(),
        "clever-hot-reload --no-hot-reload failed: stdout={} stderr={}",
        String::from_utf8_lossy(&hot_reload_output.stdout),
        String::from_utf8_lossy(&hot_reload_output.stderr)
    );
    let hot_reload_stdout = String::from_utf8_lossy(&hot_reload_output.stdout);
    assert_eq!(
        parse_host_headless_summary(&hot_reload_stdout),
        Some((2, String::from("pure-demo")))
    );
}

/// After `cuju build`, every required check passes. Hot reload and the Web toolchain are optional:
/// each one either passes or is an `[OPT]` entry saying what it is for, never a `[WARN]`. When step
/// 4b ran, hot reload's tool, bridge, and dynamic host library must all pass.
fn assert_doctor_reports_project(app_directory: &Path, hot_reload_checked: bool) {
    let doctor_report = cmd_doctor(&DoctorArgs {
        project_directory: app_directory.to_path_buf(),
    });
    let report_text = doctor_report.to_string();
    assert!(report_text.contains("org.cuju.pure_demo"));
    assert!(report_text.contains("not needed ([i18n].enabled = false)"));
    let find = |name: &str| {
        doctor_report
            .checks
            .iter()
            .find(|check| check.name == name)
            .unwrap_or_else(|| panic!("expected a `{name}` check in:\n{report_text}"))
    };

    // `cuju build` linked `libcuju_host.a`; `web/src/` ships in the Cuju checkout.
    for name in ["clever", "libcuju_host.a", "cuju.toml", "web-runtime"] {
        assert!(
            find(name).passed,
            "expected an ok `{name}` check in:\n{report_text}"
        );
    }

    let hot_reload_names = ["clever-hot-reload", "cuju-host-bridge", "libcuju_host.so"];
    for name in hot_reload_names.into_iter().chain(["web-clang", "wasm-ld"]) {
        let check = find(name);
        if hot_reload_checked && hot_reload_names.contains(&name) {
            assert!(check.passed, "step 4b used `{name}`:\n{report_text}");
        }
        assert!(
            check.passed || (check.optional && check.detail.contains("optional")),
            "`{name}` must pass or be an optional entry:\n{report_text}"
        );
        assert_eq!(
            report_text.contains(&format!("[OPT]  {name}")),
            !check.passed,
            "`{name}` is listed as [OPT] exactly when it is missing:\n{report_text}"
        );
    }
    let hot_reload_tool = find("clever-hot-reload");
    if !hot_reload_tool.passed {
        assert!(
            hot_reload_tool.detail.contains("without hot reload")
                && hot_reload_tool.detail.contains("CUJU_HOT_RELOAD_BIN"),
            "a missing clever-hot-reload says what changes and how to add it:\n{report_text}"
        );
    }
}

#[test]
fn legacy_app_without_main_uses_entry_shim_fallback_and_runs_headless() {
    let cuju_repository = detect_cuju_repo_root().expect("detect local Cuju repo root");
    let temporary_directory = make_temp_dir("legacy_entry_shim");
    let app_directory = temporary_directory.0.join("legacy-demo");

    cmd_new(&NewArgs {
        name: String::from("legacy-demo"),
        directory: Some(app_directory.clone()),
        cuju_path: Some(cuju_repository),
        app_id: Some(String::from("org.cuju.legacy_demo")),
    })
    .expect("scaffold legacy-demo");

    // Strip `fun main(...)` to simulate a legacy app defining only appInit/appView/appEncodeState/appDecodeState
    let original_source = fs::read_to_string(app_directory.join("src/main.clvr")).unwrap();
    let legacy_source = original_source
        .split("fun main(")
        .next()
        .expect("strip fun main")
        .to_owned();
    assert!(!project_has_clever_main(&legacy_source));
    fs::write(app_directory.join("src/main.clvr"), legacy_source).unwrap();

    let manifest = CujuManifest::load_from_project(&app_directory).unwrap();
    let clever_manifest = CleverManifest::load_from_project(&app_directory).unwrap();
    let resolved = resolve_native_entry(&app_directory, &manifest, &clever_manifest)
        .expect("resolve legacy native entry via entry_shim");
    assert!(resolved.used_entry_shim);
    assert!(
        resolved
            .entry_file
            .ends_with(".cuju/entry_shim/src/main.clvr")
    );

    let dev_result = cmd_dev(&DevArgs {
        project_directory: app_directory,
        target: BuildTarget::Native,
        port: DEFAULT_WEB_DEV_PORT,
        hot_reload: HotReloadMode::Auto,
        headless: true,
        width: Some(640),
        height: Some(400),
        frames: 2,
        performance_hud: false,
        disable_memo: false,
        disable_patch: false,
    })
    .expect("legacy app without fun main must run cleanly via entry_shim");
    assert_eq!(dev_result.frames_rendered, 2);
    assert_eq!(dev_result.last_title, "legacy-demo");
}

//! Dynamically compiled `.so` hot-reload and shared-image trap tests.

use cuju_platform::RenderMode;

use super::support::{assert_has_title, click_events, make_unique_temp_dir, write_abi_fixture_pkg};
use crate::*;

#[test]
fn dynamic_so_compile_step_and_hot_reload_preserves_state() {
    let temporary_directory = make_unique_temp_dir("hot_reload");
    let version1_entry = write_abi_fixture_pkg(&temporary_directory.0.join("v1"), "Cuju Fixture");
    let version1_shared_library = temporary_directory
        .0
        .join(dynamic_library_filename("fixture_v1"));
    compile_dynamic_library(&version1_entry, &version1_shared_library).expect("compile v1 library");

    let version2_entry =
        write_abi_fixture_pkg(&temporary_directory.0.join("v2"), "Cuju Fixture v2");
    let version2_shared_library = temporary_directory
        .0
        .join(dynamic_library_filename("fixture_v2"));
    compile_dynamic_library(&version2_entry, &version2_shared_library).expect("compile v2 library");

    let mut app = CleverApp::new_dynamic(&version1_shared_library, 640, 480, 1.0, false)
        .expect("load dynamic v1 .so");
    let click = click_events(20.0, 20.0);

    let output1 = app
        .step(&[], RenderMode::GpuScene)
        .expect("dynamic v1 frame 1");
    assert_eq!(output1.header.frame_id, 1);
    assert_has_title(
        &output1.decode_platform_cmds().unwrap(),
        "Cuju Fixture (clicks=0)",
    );

    let output2 = app
        .step(&click, RenderMode::GpuScene)
        .expect("dynamic v1 frame 2");
    assert_eq!(output2.header.frame_id, 2);
    assert_has_title(
        &output2.decode_platform_cmds().unwrap(),
        "Cuju Fixture (clicks=1)",
    );

    let output3 = app
        .step(&click, RenderMode::GpuScene)
        .expect("dynamic v1 frame 3");
    assert_eq!(output3.header.frame_id, 3);
    assert_has_title(
        &output3.decode_platform_cmds().unwrap(),
        "Cuju Fixture (clicks=2)",
    );

    let saved_before_reload = app.save_state().expect("save_state before reload");
    app.reload_dynamic(&version2_shared_library)
        .expect("reload_dynamic to v2");
    assert_eq!(app.last_good_state(), saved_before_reload.as_slice());

    let output4 = app
        .step(&[], RenderMode::GpuScene)
        .expect("dynamic v2 boundary frame 4");
    assert_eq!(output4.header.frame_id, 4);
    assert_has_title(
        &output4.decode_platform_cmds().unwrap(),
        "Cuju Fixture v2 (clicks=2)",
    );

    // Next click increments preserved clickCount (2 -> 3) with v2 title prefix.
    let output5 = app
        .step(&click, RenderMode::GpuScene)
        .expect("dynamic v2 frame 5");
    assert_eq!(output5.header.frame_id, 5);
    assert_has_title(
        &output5.decode_platform_cmds().unwrap(),
        "Cuju Fixture v2 (clicks=3)",
    );
}

#[test]
fn shared_dynamic_so_trap_in_sibling_is_safe_for_step_reload_and_drop() {
    let temporary_directory = make_unique_temp_dir("shared_so_trap");
    let entry = write_abi_fixture_pkg(&temporary_directory.0.join("shared"), "Cuju Fixture");
    let shared_library = temporary_directory
        .0
        .join(dynamic_library_filename("fixture_shared"));
    compile_dynamic_library(&entry, &shared_library).expect("compile shared library");

    let mut app1 = CleverApp::new_dynamic(&shared_library, 800, 600, 1.0, false)
        .expect("load first dynamic instance");
    let mut app2 = CleverApp::new_dynamic(&shared_library, 640, 480, 1.0, true)
        .expect("load second dynamic instance from same .so");
    let click = click_events(20.0, 20.0);

    let output1 = app1.step(&[], RenderMode::GpuScene).expect("app1 frame 1");
    assert_eq!(output1.header.frame_id, 1);

    let output2 = app1
        .step(&click, RenderMode::GpuScene)
        .expect("app1 frame 2");
    assert_eq!(output2.header.frame_id, 2);
    assert_has_title(
        &output2.decode_platform_cmds().unwrap(),
        "Cuju Fixture (clicks=1)",
    );
    let app1_state_before_trap = app1.last_good_state().to_vec();

    let app2_output1 = app2.step(&[], RenderMode::GpuScene).expect("app2 frame 1");
    assert_eq!(app2_output1.header.frame_id, 1);

    // Trigger a trap in `app2`; its `clv_reset()` reclaims all ClvBlocks in the shared DSO.
    let trap_error = app2
        .step_raw(&[], 99)
        .expect_err("invalid render mode in app2 must trap");
    assert!(matches!(trap_error, AbiError::Trap(code) if code != 0));
    assert_eq!(app1.last_good_state(), app1_state_before_trap.as_slice());

    // `app1` must detect its stale generation, reallocate buffers, and continue with state intact.
    let output3 = app1
        .step(&click, RenderMode::GpuScene)
        .expect("app1 step after sibling trap must succeed");
    assert_eq!(output3.header.frame_id, 3);
    assert_has_title(
        &output3.decode_platform_cmds().unwrap(),
        "Cuju Fixture (clicks=2)",
    );

    // Trigger another trap in `app2` so `app1`'s buffers are stale right before `reload_dynamic`.
    let trap_error2 = app2
        .step_raw(&[], 99)
        .expect_err("second trap in app2 must trap");
    assert!(matches!(trap_error2, AbiError::Trap(code) if code != 0));

    // `reload_dynamic` must fall back to `last_good_state` without UAF or double-free.
    app1.reload_dynamic(&shared_library)
        .expect("app1 reload_dynamic after sibling trap must succeed");

    let output4 = app1
        .step(&[], RenderMode::GpuScene)
        .expect("app1 boundary step after reload_dynamic must succeed");
    assert_eq!(output4.header.frame_id, 4);
    let output5 = app1
        .step(&click, RenderMode::GpuScene)
        .expect("app1 click after reload_dynamic must succeed");
    assert_eq!(output5.header.frame_id, 5);
    assert_has_title(
        &output5.decode_platform_cmds().unwrap(),
        "Cuju Fixture (clicks=3)",
    );

    // Also verify dropping a sibling instance whose buffers were reclaimed by a trap is safe.
    let mut app3 = CleverApp::new_dynamic(&shared_library, 320, 240, 1.0, false)
        .expect("load third dynamic instance");
    let app3_output = app3.step(&[], RenderMode::GpuScene).expect("app3 frame 1");
    assert_eq!(app3_output.header.frame_id, 1);

    let trap_error3 = app2
        .step_raw(&[], 99)
        .expect_err("third trap in app2 must trap");
    assert!(matches!(trap_error3, AbiError::Trap(code) if code != 0));

    // Drop `app3` while its buffers are stale, then verify `app2` and `app1` still recover cleanly.
    drop(app3);

    let app2_output2 = app2
        .step(&click, RenderMode::GpuScene)
        .expect("app2 step after trap recovery");
    assert_eq!(app2_output2.header.frame_id, 2);
    assert_has_title(
        &app2_output2.decode_platform_cmds().unwrap(),
        "Cuju Fixture (clicks=1)",
    );

    drop(app1);
    drop(app2);
}

#[test]
fn dynamic_library_target_config_covers_all_five_platforms() {
    use std::ffi::OsString;
    use std::path::Path;

    let linux = DynamicLibraryTargetConfig::for_operating_system("linux").expect("linux config");
    assert_eq!(linux.filename_prefix, "lib");
    assert_eq!(linux.file_extension, "so");
    assert_eq!(
        linux.shared_linker_flags,
        &["-shared", "-fPIC", "-Wl,-Bsymbolic"]
    );
    assert_eq!(linux.extra_link_libraries, &["-lm"]);
    assert_eq!(linux.format_library_filename("cuju_app"), "libcuju_app.so");

    let android =
        DynamicLibraryTargetConfig::for_operating_system("android").expect("android config");
    assert_eq!(android.filename_prefix, "lib");
    assert_eq!(android.file_extension, "so");
    assert_eq!(
        android.shared_linker_flags,
        &["-shared", "-fPIC", "-Wl,-Bsymbolic"]
    );
    assert_eq!(android.extra_link_libraries, &["-lm"]);
    assert_eq!(
        android.format_library_filename("cuju_app"),
        "libcuju_app.so"
    );

    let macos = DynamicLibraryTargetConfig::for_operating_system("macos").expect("macos config");
    assert_eq!(macos.filename_prefix, "lib");
    assert_eq!(macos.file_extension, "dylib");
    assert_eq!(macos.shared_linker_flags, &["-dynamiclib"]);
    assert_eq!(macos.extra_link_libraries, &["-lm"]);
    assert_eq!(
        macos.format_library_filename("cuju_app"),
        "libcuju_app.dylib"
    );

    let ios = DynamicLibraryTargetConfig::for_operating_system("ios").expect("ios config");
    assert_eq!(ios.filename_prefix, "lib");
    assert_eq!(ios.file_extension, "dylib");
    assert_eq!(ios.shared_linker_flags, &["-dynamiclib"]);
    assert_eq!(ios.extra_link_libraries, &["-lm"]);
    assert_eq!(ios.format_library_filename("cuju_app"), "libcuju_app.dylib");

    let windows =
        DynamicLibraryTargetConfig::for_operating_system("windows").expect("windows config");
    assert_eq!(windows.filename_prefix, "");
    assert_eq!(windows.file_extension, "dll");
    assert_eq!(windows.shared_linker_flags, &["-shared"]);
    assert!(windows.extra_link_libraries.is_empty());
    assert_eq!(windows.format_library_filename("cuju_app"), "cuju_app.dll");

    assert!(DynamicLibraryTargetConfig::for_operating_system("unknown").is_none());
    assert_eq!(
        DynamicLibraryTargetConfig::for_operating_system(std::env::consts::OS),
        Some(DynamicLibraryTargetConfig::current())
    );
    assert_eq!(
        dynamic_library_extension(),
        DynamicLibraryTargetConfig::current().file_extension
    );

    let macos_arguments = macos.build_compiler_arguments(
        "-O0",
        Path::new("/tmp/app.c"),
        Path::new("/tmp/libapp.dylib"),
    );
    assert_eq!(
        macos_arguments,
        vec![
            OsString::from("-std=c11"),
            OsString::from("-O0"),
            OsString::from("-dynamiclib"),
            OsString::from("/tmp/app.c"),
            OsString::from("-lm"),
            OsString::from("-o"),
            OsString::from("/tmp/libapp.dylib"),
        ]
    );

    let windows_arguments =
        windows.build_compiler_arguments("-O2", Path::new("app.c"), Path::new("app.dll"));
    let mut expected_windows_arguments = vec![
        OsString::from("-std=c11"),
        OsString::from("-O2"),
        OsString::from("-shared"),
        OsString::from("app.c"),
    ];
    for symbol in REQUIRED_DYNAMIC_ABI_SYMBOLS {
        expected_windows_arguments.push(OsString::from(format!(
            "-Wl,/EXPORT:{}",
            symbol.to_str().expect("valid UTF-8 ABI symbol")
        )));
    }
    expected_windows_arguments.push(OsString::from("-o"));
    expected_windows_arguments.push(OsString::from("app.dll"));
    assert_eq!(windows_arguments, expected_windows_arguments);
}

#[test]
fn windows_compiler_arguments_export_required_and_defined_optional_symbols() {
    use std::ffi::OsString;
    use std::path::Path;

    let windows =
        DynamicLibraryTargetConfig::for_operating_system("windows").expect("windows config");
    let optional_symbol = OPTIONAL_DYNAMIC_ABI_SYMBOLS[0]
        .to_str()
        .expect("valid UTF-8 optional symbol");
    let optional_export_flag = OsString::from(format!("-Wl,/EXPORT:{optional_symbol}"));

    // Source without optional symbol definition (only comments, strings, macro, forward decl, static, and call).
    let source_without_optional = format!(
        r#"
        // uint32_t {optional_symbol}(void) {{ return 0; }}
        /* uint32_t {optional_symbol}(void) {{ return 0; }} */
        #define {optional_symbol}(x) {{ x }}
        extern uint32_t {optional_symbol}(void);
        static uint32_t helper(void) {{
            const char* label = "uint32_t {optional_symbol}(void) {{}}";
            return label[0];
        }}
        static uint32_t {optional_symbol}_local(void) {{ return 0; }}
        uint32_t cuju_abi_version(uint32_t* out) {{ *out = 1; return 0; }}
        "#
    );
    let arguments_without_optional = windows.build_compiler_arguments_for_c_source(
        "-O0",
        Path::new("app.c"),
        Path::new("app.dll"),
        Some(&source_without_optional),
    );
    for required_symbol in REQUIRED_DYNAMIC_ABI_SYMBOLS {
        let required_flag = OsString::from(format!(
            "-Wl,/EXPORT:{}",
            required_symbol.to_str().expect("valid UTF-8 symbol")
        ));
        assert!(
            arguments_without_optional.contains(&required_flag),
            "missing required Windows export flag {required_flag:?}"
        );
    }
    assert!(
        !arguments_without_optional.contains(&optional_export_flag),
        "absent optional symbol must not receive /EXPORT flag"
    );

    // Static definition of the optional symbol must NOT be exported either.
    let source_with_static_optional =
        format!("static uint32_t {optional_symbol}(void) {{ return 0; }}");
    let arguments_with_static_optional = windows.build_compiler_arguments_for_c_source(
        "-O0",
        Path::new("app.c"),
        Path::new("app.dll"),
        Some(&source_with_static_optional),
    );
    assert!(
        !arguments_with_static_optional.contains(&optional_export_flag),
        "static optional symbol must not receive /EXPORT flag"
    );

    // External top-level definition of the optional symbol MUST be exported on Windows.
    let source_with_defined_optional = format!(
        r#"
        static void helper(void) {{}}
        uint32_t {optional_symbol}(void** out)
        {{
            *out = 0;
            return 0;
        }}
        "#
    );
    let arguments_with_optional = windows.build_compiler_arguments_for_c_source(
        "-O0",
        Path::new("app.c"),
        Path::new("app.dll"),
        Some(&source_with_defined_optional),
    );
    assert!(
        arguments_with_optional.contains(&optional_export_flag),
        "defined optional symbol must receive /EXPORT flag on Windows"
    );

    // Non-Windows targets must never emit MSVC `/EXPORT` flags.
    for operating_system in ["linux", "android", "macos", "ios"] {
        let config = DynamicLibraryTargetConfig::for_operating_system(operating_system)
            .expect("supported OS");
        let non_windows_arguments = config.build_compiler_arguments_for_c_source(
            "-O0",
            Path::new("app.c"),
            Path::new("libapp.so"),
            Some(&source_with_defined_optional),
        );
        assert!(
            !non_windows_arguments
                .iter()
                .any(|argument| argument.to_string_lossy().contains("/EXPORT:")),
            "non-Windows target `{operating_system}` must not emit /EXPORT flags"
        );
    }
}

#[test]
fn reload_dynamic_with_broken_missing_symbol_or_bad_version_so_keeps_old_app_alive() {
    use std::fs;
    use std::process::Command;

    let temporary_directory = make_unique_temp_dir("safe_reload_order");
    let version1_entry = write_abi_fixture_pkg(&temporary_directory.0.join("v1"), "Alive App");
    let version1_shared_library = temporary_directory
        .0
        .join(dynamic_library_filename("alive_v1"));
    compile_dynamic_library(&version1_entry, &version1_shared_library).expect("compile v1");

    let mut app = CleverApp::new_dynamic(&version1_shared_library, 640, 480, 1.0, false)
        .expect("load dynamic v1");
    let click = click_events(20.0, 20.0);

    let output1 = app.step(&click, RenderMode::GpuScene).expect("v1 frame 1");
    assert_eq!(output1.header.frame_id, 1);
    assert_has_title(
        &output1.decode_platform_cmds().unwrap(),
        "Alive App (clicks=1)",
    );
    let saved_state_after_click1 = app.last_good_state().to_vec();

    // 1. Non-existent shared library path -> fails cleanly without unloading v1.
    let missing_path = temporary_directory
        .0
        .join(dynamic_library_filename("does_not_exist"));
    assert!(matches!(
        app.reload_dynamic(&missing_path),
        Err(AbiError::LibraryLoad(_))
    ));

    let c_compiler = std::env::var("CUJU_CC").unwrap_or_else(|_| String::from("clang"));
    let target_config = DynamicLibraryTargetConfig::current();

    // 2. Shared library missing required ABI symbols -> fails without unloading v1.
    let incomplete_c = temporary_directory.0.join("incomplete.c");
    let incomplete_so = temporary_directory
        .0
        .join(dynamic_library_filename("incomplete"));
    fs::write(
        &incomplete_c,
        "int placeholder_only(void) { return 42; }\n",
    )
    .expect("write incomplete.c");
    let mut compiler_args = Vec::new();
    for &flag in target_config.shared_linker_flags {
        compiler_args.push(flag.to_owned());
    }
    compiler_args.push(incomplete_c.to_string_lossy().into_owned());
    compiler_args.push(String::from("-o"));
    compiler_args.push(incomplete_so.to_string_lossy().into_owned());
    let status = Command::new(&c_compiler)
        .args(&compiler_args)
        .status()
        .expect("compile incomplete shared library");
    assert!(status.success());
    assert!(matches!(
        app.reload_dynamic(&incomplete_so),
        Err(AbiError::LibraryLoad(_))
    ));

    // 3. On Unix, a shared library with an unresolved external function reference must be
    //    rejected eagerly at `dlopen` time via `RTLD_NOW`, leaving v1 untouched.
    #[cfg(unix)]
    {
        let unresolved_c = temporary_directory.0.join("unresolved.c");
        let unresolved_so = temporary_directory
            .0
            .join(dynamic_library_filename("unresolved"));
        fs::write(
            &unresolved_c,
            "extern void cuju_nonexistent_external_symbol_for_rtld_now_test(void);\n\
             void call_missing(void) { cuju_nonexistent_external_symbol_for_rtld_now_test(); }\n",
        )
        .expect("write unresolved.c");
        let mut unresolved_cmd = Command::new(&c_compiler);
        for &flag in target_config.shared_linker_flags {
            unresolved_cmd.arg(flag);
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        unresolved_cmd.args(["-Wl,-undefined,dynamic_lookup"]);
        unresolved_cmd
            .arg(&unresolved_c)
            .arg("-o")
            .arg(&unresolved_so);
        let unresolved_status = unresolved_cmd
            .status()
            .expect("compile unresolved shared library");
        assert!(unresolved_status.success());
        assert!(matches!(
            app.reload_dynamic(&unresolved_so),
            Err(AbiError::LibraryLoad(_))
        ));
    }

    // 4. Shared library with incompatible `cuju_abi_version` -> fails without unloading v1.
    let mismatch_dir = temporary_directory.0.join("bad_ver");
    let mismatch_entry = write_abi_fixture_pkg(&mismatch_dir, "Bad Version");
    let bad_source = fs::read_to_string(&mismatch_entry)
        .expect("read fixture")
        .replace(
            "export fun cuju_abi_version(): U32 = 1u32",
            "export fun cuju_abi_version(): U32 = 999u32",
        );
    fs::write(&mismatch_entry, bad_source).expect("write bad version fixture");
    let mismatch_so = temporary_directory
        .0
        .join(dynamic_library_filename("bad_ver"));
    compile_dynamic_library(&mismatch_entry, &mismatch_so).expect("compile bad_ver .so");
    assert!(matches!(
        app.reload_dynamic(&mismatch_so),
        Err(AbiError::AbiVersionMismatch {
            expected: _,
            actual: 999
        })
    ));

    // Verify the original v1 app is STILL loaded, keeps clicks=1, and advances to clicks=2!
    assert_eq!(app.last_good_state(), saved_state_after_click1.as_slice());
    let output2 = app
        .step(&click, RenderMode::GpuScene)
        .expect("v1 must stay alive and step cleanly after failed reloads");
    assert_eq!(output2.header.frame_id, 2);
    assert_has_title(
        &output2.decode_platform_cmds().unwrap(),
        "Alive App (clicks=2)",
    );
}

#[cfg(unix)]
#[test]
fn compile_dynamic_library_refuses_planted_so_in_non_private_cache_dir() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let temporary_directory = make_unique_temp_dir("refuse_planted_cache");
    let package_dir = temporary_directory.0.join("pkg");
    let entry = write_abi_fixture_pkg(&package_dir, "Real Compiled App");

    // Pre-populate the package's `.cuju/cache/so` with mode 0700 via a real compile first so we
    // learn the exact cache filename `app_<key>.so`.
    let initial_out = temporary_directory
        .0
        .join(dynamic_library_filename("initial"));
    compile_dynamic_library(&entry, &initial_out).expect("initial compile");
    let cache_dir = package_dir.join(".cuju").join("cache").join("so");
    crate::app::validate_private_directory(&cache_dir)
        .expect("cache dir must be created with mode 0700");

    let cached_files: Vec<_> = fs::read_dir(&cache_dir)
        .expect("read cache dir")
        .filter_map(|item| item.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("app_"))
        })
        .collect();
    assert_eq!(cached_files.len(), 1);
    let cached_so = &cached_files[0];

    // Plant garbage bytes into the cached `.so` and weaken directory permissions to 0777.
    fs::write(cached_so, b"PLANTED-MALICIOUS-NOT-AN-ELF").expect("overwrite cached so");
    fs::set_permissions(&cache_dir, fs::Permissions::from_mode(0o777))
        .expect("weaken cache dir permissions to 0777");

    // Recompiling MUST refuse the planted `.so` in the 0777 directory and compile fresh valid code!
    let verified_out = temporary_directory
        .0
        .join(dynamic_library_filename("verified"));
    compile_dynamic_library(&entry, &verified_out)
        .expect("compile_dynamic_library must bypass unsafe 0777 cache dir");
    let mut app = CleverApp::new_dynamic(&verified_out, 320, 240, 1.0, false)
        .expect("freshly compiled .so must load cleanly, ignoring planted bytes");
    let frame = app.step(&[], RenderMode::GpuScene).expect("step");
    assert_has_title(
        &frame.decode_platform_cmds().unwrap(),
        "Real Compiled App (clicks=0)",
    );
}

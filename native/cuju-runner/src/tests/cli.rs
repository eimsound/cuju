//! CLI flag and environment variable parsing.

use std::collections::HashMap;
use std::path::PathBuf;

use cuju_platform::TitleBarStyle;

use crate::cli::{
    CliAction, DEFAULT_HEADLESS_FRAMES, DEFAULT_HEIGHT, DEFAULT_SCALE, DEFAULT_WIDTH, RunnerConfig,
    RunnerMode, parse_cli_args_with_env,
};
use crate::tests::support::env_lookup;

#[test]
fn cli_defaults_and_full_flags_parsing() {
    let empty_environment = HashMap::new();
    let action = parse_cli_args_with_env(Vec::<&str>::new(), env_lookup(&empty_environment))
        .expect("default args");
    let CliAction::Run(config) = action else {
        panic!("expected Run");
    };
    assert_eq!(config.mode, RunnerMode::Wayland);
    assert_eq!(config.width, DEFAULT_WIDTH);
    assert_eq!(config.height, DEFAULT_HEIGHT);
    assert_eq!(config.min_width, None);
    assert_eq!(config.min_height, None);
    assert_eq!(config.title, None);
    assert_eq!(config.app_id, None);
    assert_eq!(config.title_bar, TitleBarStyle::System);
    assert!((config.scale - DEFAULT_SCALE).abs() < 1e-6);
    assert_eq!(config.dark_mode, None);
    assert_eq!(config.frames, DEFAULT_HEADLESS_FRAMES);
    assert!(!config.test_paint_sink);
    assert!(!config.hot_reload);
    assert!(!config.disable_memo);
    assert!(!config.disable_patch);
    assert_eq!(config.auto_quit_milliseconds, None);

    let full_arguments = [
        "--headless",
        "--vulkan-headless",
        "--dump-ppm",
        "/tmp/frame.ppm",
        "--dump-png=/tmp/frame.png",
        "--test-paint-sink",
        "--hot-reload",
        "--entry",
        "custom/app.clvr",
        "--watch-dir",
        "core",
        "--watch-dir=custom",
        "--width",
        "1024",
        "--height=768",
        "--title",
        "My Custom Window",
        "--app-id=org.example.custom",
        "--title-bar",
        "custom",
        "--scale",
        "1.5",
        "--dark",
        "--frames",
        "4",
        "--disable-memo",
        "--disable-patch",
        "--auto-quit-ms",
        "750",
    ];
    let CliAction::Run(config) =
        parse_cli_args_with_env(full_arguments, env_lookup(&empty_environment))
            .expect("full flags")
    else {
        panic!("expected Run");
    };
    assert_eq!(config.mode, RunnerMode::HeadlessVulkan);
    assert_eq!(config.dump_ppm, Some(PathBuf::from("/tmp/frame.ppm")));
    assert_eq!(config.dump_png, Some(PathBuf::from("/tmp/frame.png")));
    assert!(config.test_paint_sink);
    assert!(config.hot_reload);
    assert_eq!(config.entry_clever_path, PathBuf::from("custom/app.clvr"));
    assert!(config.entry_explicit);
    assert_eq!(
        config.watch_directories,
        vec![PathBuf::from("core"), PathBuf::from("custom")]
    );
    assert_eq!(config.width, 1024);
    assert_eq!(config.height, 768);
    assert_eq!(config.title.as_deref(), Some("My Custom Window"));
    assert_eq!(config.app_id.as_deref(), Some("org.example.custom"));
    assert_eq!(config.title_bar, TitleBarStyle::Custom);
    assert!((config.scale - 1.5).abs() < 1e-6);
    assert_eq!(config.dark_mode, Some(true));
    assert_eq!(config.frames, 4);
    assert!(config.disable_memo);
    assert!(config.disable_patch);
    assert_eq!(config.auto_quit_milliseconds, Some(750));
}

#[test]
fn light_flag_forces_the_light_theme() {
    let CliAction::Run(config) =
        parse_cli_args_with_env(["--light"], env_lookup(&HashMap::new())).expect("--light")
    else {
        panic!("expected Run");
    };
    assert_eq!(config.dark_mode, Some(false));
}

#[test]
fn cli_default_hot_reload_paths_resolve_src_layout() {
    let config = RunnerConfig::default();
    let entry = config.resolved_entry_path();
    assert!(
        entry.ends_with("examples/gallery/src/main.clvr"),
        "expected gallery src entrypoint, got {}",
        entry.display()
    );
    assert!(
        entry.is_file(),
        "default entry must exist at {}",
        entry.display()
    );

    let watch_directories = config.resolved_watch_dirs(&entry);
    assert!(
        watch_directories
            .iter()
            .any(|directory| directory.ends_with("src") && directory.is_dir()),
        "watch dirs must include root src/: {watch_directories:?}"
    );
    assert!(
        watch_directories
            .iter()
            .any(|directory| directory.ends_with("examples/gallery") && directory.is_dir()),
        "watch dirs must include examples/gallery package root: {watch_directories:?}"
    );
}

#[test]
fn cli_env_vars_and_help_version() {
    let environment = HashMap::from([
        ("CUJU_DISABLE_MEMO", "1"),
        ("CUJU_DISABLE_PATCH", "true"),
        ("CUJU_AUTO_QUIT_MS", "600"),
    ]);

    let CliAction::Run(config) =
        parse_cli_args_with_env(["--headless"], env_lookup(&environment)).expect("env vars")
    else {
        panic!("expected Run");
    };
    assert_eq!(config.mode, RunnerMode::HeadlessSoftware);
    assert!(config.disable_memo);
    assert!(config.disable_patch);
    assert_eq!(config.auto_quit_milliseconds, Some(600));

    // CLI --auto-quit-ms overrides env CUJU_AUTO_QUIT_MS.
    let CliAction::Run(override_config) =
        parse_cli_args_with_env(["--auto-quit-ms", "250"], env_lookup(&environment))
            .expect("override auto quit")
    else {
        panic!("expected Run");
    };
    assert_eq!(override_config.auto_quit_milliseconds, Some(250));

    let empty_environment = HashMap::new();
    assert!(matches!(
        parse_cli_args_with_env(["-h"], env_lookup(&empty_environment)),
        Ok(CliAction::Help(ref text)) if text.contains("--headless") && text.contains("--disable-memo")
    ));
    assert!(matches!(
        parse_cli_args_with_env(["--version"], env_lookup(&empty_environment)),
        Ok(CliAction::Version(ref text)) if text.contains("cuju-runner")
    ));
}

#[test]
fn cli_rejects_invalid_flags_values_and_env_without_panicking() {
    let empty_environment = HashMap::new();
    let bad_cases: &[&[&str]] = &[
        &["--unknown-flag"],
        &["--width"],
        &["--width", "0"],
        &["--width", "abc"],
        &["--height", "0"],
        &["--scale", "0.0"],
        &["--scale", "-2.0"],
        &["--scale", "NaN"],
        &["--frames", "0"],
        &["--auto-quit-ms", "-5"],
        &["--dump-ppm"],
        &["--dump-png="],
        &["--headless=true"],
        &["--help=1"],
        &["--title-bar"],
        &["--title-bar", "frameless"],
        &["--title-bar="],
        &["--title"],
        &["--app-id"],
    ];
    for case in bad_cases {
        let error = parse_cli_args_with_env(*case, env_lookup(&empty_environment))
            .expect_err(&format!("case {case:?} must fail"));
        assert!(!error.to_string().is_empty());
    }

    let bad_environment = HashMap::from([("CUJU_DISABLE_MEMO", "maybe")]);
    assert!(parse_cli_args_with_env(Vec::<&str>::new(), env_lookup(&bad_environment)).is_err());

    let bad_quit_environment = HashMap::from([("CUJU_AUTO_QUIT_MS", "not-a-number")]);
    assert!(
        parse_cli_args_with_env(Vec::<&str>::new(), env_lookup(&bad_quit_environment)).is_err()
    );

    // Invalid environment variables must never block `-h`/`--help` or `-V`/`--version`.
    let invalid_environment = HashMap::from([
        ("CUJU_DISABLE_MEMO", "maybe"),
        ("CUJU_DISABLE_PATCH", "invalid"),
        ("CUJU_AUTO_QUIT_MS", "not-a-number"),
    ]);
    assert!(matches!(
        parse_cli_args_with_env(["-h"], env_lookup(&invalid_environment)),
        Ok(CliAction::Help(_))
    ));
    assert!(matches!(
        parse_cli_args_with_env(["--help"], env_lookup(&invalid_environment)),
        Ok(CliAction::Help(_))
    ));
    assert!(matches!(
        parse_cli_args_with_env(["-V"], env_lookup(&invalid_environment)),
        Ok(CliAction::Version(_))
    ));
    assert!(matches!(
        parse_cli_args_with_env(["--version"], env_lookup(&invalid_environment)),
        Ok(CliAction::Version(_))
    ));
}

#[test]
fn cli_perf_hud_flag_and_env_parsing() {
    let empty_environment = HashMap::new();

    // Default: performance_hud disabled
    let CliAction::Run(default_config) =
        parse_cli_args_with_env(Vec::<&str>::new(), env_lookup(&empty_environment))
            .expect("default")
    else {
        panic!("expected Run");
    };
    assert!(!default_config.performance_hud);

    // Explicit --perf-hud flag
    let CliAction::Run(flag_config) =
        parse_cli_args_with_env(["--headless", "--perf-hud"], env_lookup(&empty_environment))
            .expect("--perf-hud")
    else {
        panic!("expected Run");
    };
    assert!(flag_config.performance_hud);

    // CUJU_PERF_HUD=1 environment variable
    let environment_enabled = HashMap::from([("CUJU_PERF_HUD", "1")]);
    let CliAction::Run(environment_config) =
        parse_cli_args_with_env(["--headless"], env_lookup(&environment_enabled))
            .expect("CUJU_PERF_HUD=1")
    else {
        panic!("expected Run");
    };
    assert!(environment_config.performance_hud);

    // Invalid CUJU_PERF_HUD value rejected cleanly
    let environment_invalid = HashMap::from([("CUJU_PERF_HUD", "notabool")]);
    assert!(parse_cli_args_with_env(Vec::<&str>::new(), env_lookup(&environment_invalid)).is_err());

    // Help text documents --perf-hud and CUJU_PERF_HUD
    assert!(matches!(
        parse_cli_args_with_env(["--help"], env_lookup(&empty_environment)),
        Ok(CliAction::Help(ref text)) if text.contains("--perf-hud") && text.contains("CUJU_PERF_HUD")
    ));
}

#[test]
fn cli_exact_error_messages_and_help_version_format() {
    use crate::cli::{help_text, version_text};

    let expected_version = format!("cuju-runner {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(version_text(), expected_version);
    let help = help_text();
    assert!(help.starts_with(&format!("{expected_version}\n")));
    assert!(help.contains("[default: 1]"));
    assert!(help.contains("[default: 800]"));
    assert!(help.contains("[default: 600]"));

    let empty_environment = HashMap::new();
    let check_error = |arguments: &[&str], expected: &str| {
        let error = parse_cli_args_with_env(arguments, env_lookup(&empty_environment))
            .expect_err(&format!("expected err for {arguments:?}"));
        assert_eq!(error.message, expected);
    };
    check_error(
        &["--unknown"],
        "unrecognized argument `--unknown` (pass --help for usage)",
    );
    check_error(&["--help=1"], "`--help` does not take a value");
    check_error(
        &["--headless=true"],
        "flag `--headless` does not accept a value (got `true`)",
    );
    check_error(&["--width"], "option `--width` requires a value");
    check_error(
        &["--dump-png="],
        "option `--dump-png` requires a non-empty value",
    );
    check_error(&["--width", "0"], "invalid --width value `0`: must be >= 1");
    check_error(
        &["--width", "abc"],
        "invalid --width value `abc`: expected positive integer",
    );
    check_error(
        &["--scale", "abc"],
        "invalid --scale value `abc`: expected finite positive float",
    );
    check_error(
        &["--scale", "NaN"],
        "invalid --scale value `NaN`: scale must be finite and > 0",
    );
    check_error(
        &["--scale", "0.0"],
        "invalid --scale value `0.0`: scale must be finite and > 0",
    );
    check_error(
        &["--title-bar", "frameless"],
        "invalid --title-bar value `frameless`: expected `system` or `custom`",
    );
    check_error(
        &["--auto-quit-ms", "-5"],
        "invalid --auto-quit-ms value `-5`: expected non-negative integer milliseconds",
    );

    // Scientific notation scale & whitespace-only CUJU_AUTO_QUIT_MS
    let whitespace_environment = HashMap::from([("CUJU_AUTO_QUIT_MS", "   ")]);
    let CliAction::Run(config) =
        parse_cli_args_with_env(["--scale", "1.25e0"], env_lookup(&whitespace_environment))
            .expect("sci scale")
    else {
        panic!("expected Run");
    };
    assert_eq!(config.scale.to_bits(), 1.25f32.to_bits());
    assert_eq!(config.auto_quit_milliseconds, None);
}

#[test]
fn cli_help_text_exact_parity_with_original() {
    use crate::cli::{
        DEFAULT_HEADLESS_FRAMES, DEFAULT_HEIGHT, DEFAULT_HOT_RELOAD_ENTRY, DEFAULT_SCALE,
        DEFAULT_WIDTH, help_text,
    };

    let expected = format!(
        "cuju-runner {}\n\
Native Wayland + Vulkan and headless host runner for Cuju CleverLang UI apps.\n\n\
USAGE:\n    cuju-runner [OPTIONS]\n\n\
OPTIONS:\n\
    --headless                 Run offscreen with HeadlessPlatform + SoftwareRenderer\n\
    --vulkan-headless          Run offscreen with HeadlessPlatform + VulkanRenderer::new_headless\n\
    --dump-ppm <PATH>          Write rendered framebuffer as binary PPM (P6)\n\
    --dump-png <PATH>          Write rendered framebuffer as PNG\n\
    --test-paint-sink          Step in PaintSink mode, validate PaintSinkRecorder invariants, and summarize\n\
    --hot-reload               Compile entry .clvr to a temporary .so and hot-reload on file changes\n\
    --entry <PATH>             Clever entry file for --hot-reload [default: {DEFAULT_HOT_RELOAD_ENTRY}]\n\
    --watch-dir <DIR>          Directory to watch for .clvr changes (repeatable)\n\
    --width <U32>              Initial width in logical pixels [default: {DEFAULT_WIDTH}]\n\
    --height <U32>             Initial height in logical pixels [default: {DEFAULT_HEIGHT}]\n\
    --title <TEXT>             Initial window title\n\
    --app-id <ID>              Wayland/desktop application ID\n\
    --title-bar <STYLE>        Title bar style: system or custom (CSD) [default: system]\n\
    --scale <F32>              Display scale factor [default: {DEFAULT_SCALE}]\n\
    --dark                     Dark theme mode whatever the desktop uses\n\
    --light                    Light theme mode whatever the desktop uses\n\
    --frames <U32>             Number of frames to execute in headless mode [default: {DEFAULT_HEADLESS_FRAMES}]\n\
    --disable-memo             Set renderMode bit 8 (0x100, DISABLE_MEMO) [env: CUJU_DISABLE_MEMO=1]\n\
    --disable-patch            Set renderMode bit 9 (0x200, DISABLE_PATCH) [env: CUJU_DISABLE_PATCH=1]\n\
    --perf-hud                 Enable real-time Performance HUD overlay (toggle: F12 / Primary+Shift+P) [env: CUJU_PERF_HUD=1]\n\
    --auto-quit-ms <U64>       Cleanly exit live Wayland loop after <MS> milliseconds [env: CUJU_AUTO_QUIT_MS]\n\
    -h, --help                 Print help information\n\
    -V, --version              Print version information\n",
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(help_text(), expected);

    let empty_environment = HashMap::new();
    let CliAction::Help(from_flag) =
        parse_cli_args_with_env(["--help"], env_lookup(&empty_environment)).expect("--help")
    else {
        panic!("expected Help");
    };
    assert_eq!(from_flag, expected);
}

#[test]
fn cli_scale_exact_f32_from_str_parity() {
    let empty_environment = HashMap::new();
    let valid_cases = [
        "0.05",
        ".05",
        "0.01",
        "0.001",
        "0.0072",
        "0.005e1",
        "0.0335069483e4",
        "1.0000000596046448",
        "1.000000059604644775390625",
        "7.038531e-26",
        "1.5",
        "1.25e0",
        "0000.05",
        "1.401298464324817e-45",
        "3.4028234e38",
    ];
    for raw in valid_cases {
        let expected: f32 = raw.parse().expect("valid Rust f32 literal");
        let CliAction::Run(config) =
            parse_cli_args_with_env(["--scale", raw], env_lookup(&empty_environment))
                .unwrap_or_else(|error| panic!("--scale {raw} failed: {error}"))
        else {
            panic!("expected Run for --scale {raw}");
        };
        assert_eq!(
            config.scale.to_bits(),
            expected.to_bits(),
            "--scale `{raw}` bit mismatch: got {:?} (0x{:08x}), expected {:?} (0x{:08x})",
            config.scale,
            config.scale.to_bits(),
            expected,
            expected.to_bits(),
        );
    }

    // Leading-zero fractional strings that underflow to 0.0 must be rejected as `<= 0`
    let many_zeros = format!("0.{}1", "0".repeat(500));
    let many_zeros_scaled = format!("0.{}5e501", "0".repeat(500));
    let CliAction::Run(scaled_config) = parse_cli_args_with_env(
        ["--scale", &many_zeros_scaled],
        env_lookup(&empty_environment),
    )
    .expect("many zeros scaled back to 5.0") else {
        panic!("expected Run");
    };
    assert_eq!(scaled_config.scale.to_bits(), 5.0f32.to_bits());

    for non_positive_or_non_finite in [
        "0.0",
        "-0.0",
        "-0.05",
        "NaN",
        "inf",
        "-inf",
        "infinity",
        "3.4028236e38",
        many_zeros.as_str(),
    ] {
        let error = parse_cli_args_with_env(
            ["--scale", non_positive_or_non_finite],
            env_lookup(&empty_environment),
        )
        .expect_err(&format!("--scale {non_positive_or_non_finite} must fail"));
        assert!(
            error.message.contains("scale must be finite and > 0"),
            "unexpected error for `{non_positive_or_non_finite}`: {}",
            error.message
        );
    }

    for malformed in [".", "+", "-", "1e", "1e+", "abc", "1.2.3"] {
        let error = parse_cli_args_with_env(["--scale", malformed], env_lookup(&empty_environment))
            .expect_err(&format!("--scale {malformed} must fail"));
        assert!(
            error.message.contains("expected finite positive float"),
            "unexpected error for `{malformed}`: {}",
            error.message
        );
    }
}

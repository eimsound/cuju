//! Command-line argument parsing.

use std::path::PathBuf;

use crate::cli::{
    BuildArgs, BuildTarget, CliCommand, DEFAULT_WEB_DEV_PORT, DevArgs, DoctorArgs, HotReloadMode,
    NewArgs, TestArgs, parse_args, subcommand_help,
};
use crate::error::CliError;

#[test]
fn cli_parser_supports_help_version_and_new() {
    assert!(matches!(
        parse_args(["--help"]).unwrap(),
        CliCommand::Help(_)
    ));
    assert!(matches!(
        parse_args(["--version"]).unwrap(),
        CliCommand::Version(_)
    ));

    let command = parse_args([
        "new",
        "my-app",
        "--dir",
        "/tmp/my-app",
        "--cuju-path=/opt/cuju",
        "--app-id",
        "org.example.myapp",
    ])
    .unwrap();
    assert_eq!(
        command,
        CliCommand::New(NewArgs {
            name: String::from("my-app"),
            directory: Some(PathBuf::from("/tmp/my-app")),
            cuju_path: Some(PathBuf::from("/opt/cuju")),
            app_id: Some(String::from("org.example.myapp")),
        })
    );
}

#[test]
fn cli_parser_supports_dev_flags_and_hot_reload_values() {
    let command = parse_args([
        "dev",
        "./proj",
        "--headless",
        "--width=800",
        "--height",
        "480",
        "--frames",
        "3",
        "--perf-hud",
        "--disable-memo",
        "--disable-patch",
    ])
    .unwrap();
    assert_eq!(
        command,
        CliCommand::Dev(DevArgs {
            project_directory: PathBuf::from("./proj"),
            target: BuildTarget::Native,
            port: DEFAULT_WEB_DEV_PORT,
            hot_reload: HotReloadMode::Auto,
            headless: true,
            width: Some(800),
            height: Some(480),
            frames: 3,
            performance_hud: true,
            disable_memo: true,
            disable_patch: true,
        })
    );

    // No flag: automatic. `--hot-reload` and `--hot-reload=true` require it; `=false` disables it.
    assert_eq!(DevArgs::default().hot_reload, HotReloadMode::Auto);
    let command = parse_args(["dev", "./proj"]).unwrap();
    assert_eq!(
        command,
        CliCommand::Dev(DevArgs {
            project_directory: PathBuf::from("./proj"),
            hot_reload: HotReloadMode::Auto,
            ..DevArgs::default()
        })
    );

    let command = parse_args(["dev", "--hot-reload", "./proj"]).unwrap();
    assert_eq!(
        command,
        CliCommand::Dev(DevArgs {
            project_directory: PathBuf::from("./proj"),
            hot_reload: HotReloadMode::Required,
            ..DevArgs::default()
        })
    );

    let command = parse_args(["dev", "./proj", "--hot-reload=true"]).unwrap();
    assert_eq!(
        command,
        CliCommand::Dev(DevArgs {
            project_directory: PathBuf::from("./proj"),
            hot_reload: HotReloadMode::Required,
            ..DevArgs::default()
        })
    );

    let command = parse_args(["dev", "./proj", "--hot-reload=false"]).unwrap();
    assert_eq!(
        command,
        CliCommand::Dev(DevArgs {
            project_directory: PathBuf::from("./proj"),
            hot_reload: HotReloadMode::Disabled,
            ..DevArgs::default()
        })
    );

    let dev_help = subcommand_help("dev");
    assert!(dev_help.contains("--hot-reload=<BOOL>"));
    assert!(dev_help.contains("[default: on when clever-hot-reload is found]"));
    assert!(dev_help.contains("`true` fails without"));
    assert!(!dev_help.contains("--no-hot-reload"));

    let command = parse_args(["dev", "--hot-reload=false", "--hot-reload"]).unwrap();
    assert!(matches!(
        command,
        CliCommand::Dev(DevArgs {
            hot_reload: HotReloadMode::Required,
            ..
        })
    ));

    let command = parse_args([
        "dev",
        "./proj",
        "--target=web",
        "--port",
        "9090",
        "--headless",
    ])
    .unwrap();
    assert_eq!(
        command,
        CliCommand::Dev(DevArgs {
            project_directory: PathBuf::from("./proj"),
            target: BuildTarget::Web,
            port: 9090,
            headless: true,
            ..DevArgs::default()
        })
    );
}

#[test]
fn cli_parser_supports_test_build_and_doctor_flags() {
    let command = parse_args(["test", "./proj", "--parity", "--prove", "--headless"]).unwrap();
    assert_eq!(
        command,
        CliCommand::Test(TestArgs {
            project_directory: PathBuf::from("./proj"),
            parity: true,
            prove: true,
            headless: true,
        })
    );

    let command = parse_args(["build", "./proj", "--release", "--out-dir", "out/rel"]).unwrap();
    assert_eq!(
        command,
        CliCommand::Build(BuildArgs {
            project_directory: PathBuf::from("./proj"),
            target: BuildTarget::Native,
            release: true,
            output_directory: Some(PathBuf::from("out/rel")),
        })
    );

    let command = parse_args([
        "build",
        "./proj",
        "--target",
        "web",
        "--release",
        "--out-dir=out/web",
    ])
    .unwrap();
    assert_eq!(
        command,
        CliCommand::Build(BuildArgs {
            project_directory: PathBuf::from("./proj"),
            target: BuildTarget::Web,
            release: true,
            output_directory: Some(PathBuf::from("out/web")),
        })
    );

    let command = parse_args(["doctor", "./proj"]).unwrap();
    assert_eq!(
        command,
        CliCommand::Doctor(DoctorArgs {
            project_directory: PathBuf::from("./proj"),
        })
    );
}

#[test]
fn cli_parser_rejects_invalid_values_and_inline_help_values() {
    assert!(parse_args(["unknown-cmd"]).is_err());
    assert!(parse_args(["new"]).is_err());
    assert!(parse_args(["dev", "--frames", "0"]).is_err());
    assert!(parse_args(["build", "--target", "fuchsia"]).is_err());
    assert!(parse_args(["dev", "--target", "solaris"]).is_err());
    assert!(parse_args(["build", "--target="]).is_err());
    assert!(parse_args(["dev", "--port", "0"]).is_err());
    assert!(parse_args(["dev", "--port", "70000"]).is_err());
    assert!(parse_args(["dev", "--port", "not-a-port"]).is_err());
    assert!(matches!(
        parse_args(["dev", "--hot-reload="]),
        Err(CliError::Usage(_))
    ));
    assert!(matches!(
        parse_args(["dev", "--hot-reload=yes"]),
        Err(CliError::Usage(_))
    ));
    assert!(matches!(
        parse_args(["dev", "--no-hot-reload"]),
        Err(CliError::Usage(_))
    ));

    // NIT-8: reject `--help=foo` / `-h=foo` across top-level and all subcommands
    for bad_arguments in [
        vec!["--help=foo"],
        vec!["-h=foo"],
        vec!["--version=foo"],
        vec!["-V=foo"],
        vec!["new", "--help=foo"],
        vec!["new", "-h=foo"],
        vec!["dev", "--help=foo"],
        vec!["dev", "-h=foo"],
        vec!["test", "--help=foo"],
        vec!["test", "-h=foo"],
        vec!["build", "--help=foo"],
        vec!["build", "-h=foo"],
        vec!["doctor", "--help=foo"],
        vec!["doctor", "-h=foo"],
    ] {
        let error = parse_args(&bad_arguments)
            .expect_err(&format!("expected usage error for {bad_arguments:?}"));
        assert!(
            matches!(error, CliError::Usage(_)),
            "expected CliError::Usage for {bad_arguments:?}, got {error:?}"
        );
    }
}

#[test]
fn cli_help_and_version_text_exact_format_and_thread_safety() {
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(crate::cli::version_text(), format!("cuju {version}"));
    let help = crate::cli::help_text();
    assert!(help.starts_with(&format!("cuju {version}\n")));
    assert!(help.contains("\n    dev [project_dir] "));
    assert!(help.contains("Run `cuju <COMMAND> --help` for the options of a command.\n"));
    assert_eq!(subcommand_help("unknown"), help);
    assert!(subcommand_help("new").contains("cuju new <name>"));
    assert!(subcommand_help("test").contains("--parity"));
    assert!(subcommand_help("build").contains("--out-dir <DIR>"));
    assert!(subcommand_help("build").contains("windows"));
    assert!(subcommand_help("build").contains("android"));
    assert!(subcommand_help("build").contains("ios"));
    assert!(subcommand_help("doctor").contains("cuju.toml"));

    // Concurrent calls across threads must remain serialized and trap-free.
    let handles: Vec<_> = (0..4)
        .map(|i| {
            std::thread::spawn(move || {
                for _ in 0..25 {
                    let command = parse_args(["dev", "./p", "--frames", "2"]).expect("parse dev");
                    assert!(matches!(
                        command,
                        CliCommand::Dev(DevArgs { frames: 2, .. })
                    ));
                    let id = crate::manifest::default_app_id_for_name(&format!("app-{i}"));
                    assert_eq!(id, format!("org.cuju.app_{i}"));
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("thread join");
    }
}

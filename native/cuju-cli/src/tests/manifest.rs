//! `cuju.toml` and `clever.toml` parsing.

use std::path::{Path, PathBuf};

use cuju_platform::TitleBarStyle;

use crate::error::CliError;
use crate::manifest::{
    CleverManifest, CujuManifest, DEFAULT_APP_HEIGHT, DEFAULT_APP_MIN_HEIGHT,
    DEFAULT_APP_MIN_WIDTH, DEFAULT_APP_WIDTH, default_app_id_for_name,
    sanitize_clever_package_name, validate_safe_relative_path,
};

#[test]
fn parse_cuju_toml_minimal_applies_all_defaults() {
    let source = r#"
# Minimal app manifest
[app]
name = "hello-cuju"
"#;
    let manifest =
        CujuManifest::parse_str(source, Path::new("cuju.toml")).expect("parse minimal cuju.toml");
    assert_eq!(manifest.app.name, "hello-cuju");
    assert_eq!(manifest.app.app_id, "org.cuju.hello_cuju");
    assert_eq!(manifest.app.version, "0.1.0");
    assert_eq!(manifest.app.title, "hello-cuju");
    assert_eq!(manifest.app.entry, "src/main.clvr");
    assert_eq!(manifest.app.icon, None);
    assert_eq!(manifest.app.width, DEFAULT_APP_WIDTH);
    assert_eq!(manifest.app.height, DEFAULT_APP_HEIGHT);
    assert_eq!(manifest.app.min_width, DEFAULT_APP_MIN_WIDTH);
    assert_eq!(manifest.app.min_height, DEFAULT_APP_MIN_HEIGHT);
    assert_eq!(manifest.app.dark_mode, None);
    assert_eq!(manifest.app.title_bar, TitleBarStyle::System);

    assert_eq!(manifest.assets.directory, "assets");
    assert!(manifest.assets.embed);

    assert!(!manifest.i18n.enabled);
    assert_eq!(manifest.i18n.locales_directory, "locales");
    assert_eq!(manifest.i18n.output_directory, "src/i18n");
    assert_eq!(manifest.i18n.default_locale, "en");
    assert_eq!(manifest.i18n.generator, None);

    assert!(!manifest.permissions.network);
    assert!(!manifest.permissions.filesystem);
    assert!(manifest.permissions.open_url);
}

#[test]
fn parse_cuju_toml_full_all_sections() {
    let source = r#"
[app]
name = "DemoApp"
app_id = "org.example.demo-app"
version = "1.4.2"
title = "Demo \"App\" Title"
entry = "src/app/main.clvr"
icon = "icons/app.svg"
width = 1_280
height = 720
min_width = 400
min_height = 300
dark_mode = true

[assets]
dir = "res/assets"
embed = false

[i18n]
enabled = true
locales_dir = "i18n/locales"
out_dir = "src/generated_i18n"
default_locale = "zh-Hans"
generator = "tools/clever-i18n"

[permissions]
network = true
filesystem = true
open_url = false
"#;
    let manifest =
        CujuManifest::parse_str(source, Path::new("cuju.toml")).expect("parse full cuju.toml");
    assert_eq!(manifest.app.name, "DemoApp");
    assert_eq!(manifest.app.app_id, "org.example.demo-app");
    assert_eq!(manifest.app.version, "1.4.2");
    assert_eq!(manifest.app.title, "Demo \"App\" Title");
    assert_eq!(manifest.app.entry, "src/app/main.clvr");
    assert_eq!(manifest.app.icon.as_deref(), Some("icons/app.svg"));
    assert_eq!(manifest.app.width, 1280);
    assert_eq!(manifest.app.height, 720);
    assert_eq!(manifest.app.min_width, 400);
    assert_eq!(manifest.app.min_height, 300);
    assert_eq!(manifest.app.dark_mode, Some(true));
    assert_eq!(manifest.assets.directory, "res/assets");
    assert!(!manifest.assets.embed);
    assert!(manifest.i18n.enabled);
    assert_eq!(manifest.i18n.locales_directory, "i18n/locales");
    assert_eq!(manifest.i18n.output_directory, "src/generated_i18n");
    assert_eq!(manifest.i18n.default_locale, "zh-Hans");
    assert_eq!(
        manifest.i18n.generator.as_deref(),
        Some("tools/clever-i18n")
    );
    assert!(manifest.permissions.network);
    assert!(manifest.permissions.filesystem);
    assert!(!manifest.permissions.open_url);
}

#[test]
fn dark_mode_false_is_light_rather_than_the_desktop_theme() {
    let manifest = CujuManifest::parse_str(
        "[app]\nname = \"lit\"\ndark_mode = false\n",
        Path::new("cuju.toml"),
    )
    .expect("parse cuju.toml");
    assert_eq!(manifest.app.dark_mode, Some(false));
}

#[test]
fn parse_cuju_toml_rejects_malformed_and_path_traversal_app_id() {
    // Missing required [app].name
    let error = CujuManifest::parse_str("[app]\ntitle = \"OnlyTitle\"\n", Path::new("cuju.toml"))
        .expect_err("missing name must fail");
    assert!(error.to_string().contains("app].name"));

    // Unknown section with line number
    let error = CujuManifest::parse_str(
        "[app]\nname = \"ok\"\n\n[unknown]\nfoo = 1\n",
        Path::new("cuju.toml"),
    )
    .expect_err("unknown section must fail");
    assert!(matches!(error, CliError::Manifest { line: Some(4), .. }));

    // Path traversal & invalid app_ids
    for bad_id in [
        "../etc/passwd",
        "org.example/../../evil",
        "org..example.demo",
        "single_segment",
        ".org.example",
        "org.example.",
        "org.123bad.app",
    ] {
        let source = format!("[app]\nname = \"ok\"\napp_id = \"{bad_id}\"\n");
        let result = CujuManifest::parse_str(&source, Path::new("cuju.toml"));
        assert!(
            result.is_err(),
            "expected invalid app_id `{bad_id}` to fail"
        );
    }

    // Path traversal in entry / assets.dir
    let error = CujuManifest::parse_str(
        "[app]\nname = \"ok\"\nentry = \"../escape.clvr\"\n",
        Path::new("cuju.toml"),
    )
    .expect_err("traversal in entry must fail");
    assert!(matches!(error, CliError::Manifest { line: Some(3), .. }));

    // min_width > width
    let error = CujuManifest::parse_str(
        "[app]\nname = \"ok\"\nwidth = 400\nmin_width = 500\n",
        Path::new("cuju.toml"),
    )
    .expect_err("min_width > width must fail");
    assert!(matches!(error, CliError::Manifest { line: Some(4), .. }));
}

#[test]
fn parse_cuju_toml_title_bar_system_custom_and_invalid() {
    let custom = CujuManifest::parse_str(
        "[app]\nname = \"csd-app\"\ntitle_bar = \"custom\"\n",
        Path::new("cuju.toml"),
    )
    .expect("title_bar = custom must parse");
    assert_eq!(custom.app.title_bar, TitleBarStyle::Custom);

    let system = CujuManifest::parse_str(
        "[app]\nname = \"ssd-app\"\ntitle_bar = \"system\"\n",
        Path::new("cuju.toml"),
    )
    .expect("title_bar = system must parse");
    assert_eq!(system.app.title_bar, TitleBarStyle::System);

    let invalid_value_error = CujuManifest::parse_str(
        "[app]\nname = \"bad\"\ntitle_bar = \"frameless\"\n",
        Path::new("cuju.toml"),
    )
    .expect_err("invalid title_bar string must fail");
    assert!(matches!(
        invalid_value_error,
        CliError::Manifest { line: Some(3), .. }
    ));
    assert!(invalid_value_error.to_string().contains("title_bar"));

    let invalid_type_error = CujuManifest::parse_str(
        "[app]\nname = \"bad\"\ntitle_bar = true\n",
        Path::new("cuju.toml"),
    )
    .expect_err("non-string title_bar must fail");
    assert!(matches!(
        invalid_type_error,
        CliError::Manifest { line: Some(3), .. }
    ));
}

#[test]
fn parse_clever_toml_handles_quoted_dotted_deps_and_test_tables() {
    let source = r#"
[package]
name = "org.demo.app"

[deps]
cuju = { path = "../../cuju" }
"cuju.i18n" = { path = "../cuju-i18n", caps = [] }

[[test]]
name = "smoke"
entry = "tests/smoke.clvr"
"#;
    let manifest =
        CleverManifest::parse_str(source, Path::new("clever.toml")).expect("parse clever.toml");
    assert_eq!(manifest.package_name, "org.demo.app");
    assert_eq!(
        manifest.path_dependencies.get("cuju").map(PathBuf::as_path),
        Some(Path::new("../../cuju"))
    );
    assert_eq!(
        manifest
            .path_dependencies
            .get("cuju.i18n")
            .map(PathBuf::as_path),
        Some(Path::new("../cuju-i18n"))
    );
    assert_eq!(
        manifest.all_dependencies,
        vec![String::from("cuju"), String::from("cuju.i18n")]
    );
}

#[test]
fn parse_manifests_handles_edge_cases_escapes_lines_and_oversized_inputs() {
    // Top-level key rejected with line 1
    let error = CujuManifest::parse_str(
        "name = \"top\"\n[app]\nname = \"ok\"\n",
        Path::new("cuju.toml"),
    )
    .expect_err("top-level key must fail");
    assert!(matches!(error, CliError::Manifest { line: Some(1), .. }));
    assert!(error.to_string().contains("top-level keys are not allowed"));

    // Duplicate section and duplicate key with exact line numbers
    let duplicate_section_error = CujuManifest::parse_str(
        "[app]\nname = \"a\"\n[app]\ntitle = \"b\"\n",
        Path::new("cuju.toml"),
    )
    .expect_err("duplicate section must fail");
    assert!(matches!(
        duplicate_section_error,
        CliError::Manifest { line: Some(3), .. }
    ));
    assert!(
        duplicate_section_error
            .to_string()
            .contains("duplicate section `[app]`")
    );

    let duplicate_key_error = CujuManifest::parse_str(
        "[app]\nname = \"a\"\nname = \"b\"\n",
        Path::new("cuju.toml"),
    )
    .expect_err("duplicate key must fail");
    assert!(matches!(
        duplicate_key_error,
        CliError::Manifest { line: Some(3), .. }
    ));
    assert!(
        duplicate_key_error
            .to_string()
            .contains("duplicate key `name` in section `[app]`")
    );

    // Unicode escape \uXXXX and default min_width/min_height capping to small width/height
    let manifest = CujuManifest::parse_str(
        "[app]\nname = \"tiny\"\ntitle = \"Hi \\u4e2d\\u0021\"\nwidth = 200\nheight = 150\n",
        Path::new("cuju.toml"),
    )
    .expect("tiny manifest with unicode escape");
    assert_eq!(manifest.app.title, "Hi 中!");
    assert_eq!(manifest.app.min_width, 200);
    assert_eq!(manifest.app.min_height, 150);

    // Oversized manifest rejected cleanly without trapping
    let oversized = "[app]\nname = \"".to_string() + &"a".repeat(1_100_000) + "\"\n";
    let error = CujuManifest::parse_str(&oversized, Path::new("cuju.toml"))
        .expect_err("oversized manifest must fail cleanly");
    assert!(matches!(error, CliError::Manifest { .. }));
}

#[test]
fn manifest_r2_parity_utf8_echo_debug_quoting_ogham_ws_and_long_names() {
    // B1: long multi-byte UTF-8 app_id echoes full string with exact line number and no mid-UTF-8 truncation
    let long_cjk_identifier = "中".repeat(3_000);
    let utf8_source = format!("[app]\nname = \"a\"\napp_id = \"{long_cjk_identifier}\"\n");
    let utf8_error = CujuManifest::parse_str(&utf8_source, Path::new("cuju.toml"))
        .expect_err("long UTF-8 app_id must fail");
    match utf8_error {
        CliError::Manifest { line, message, .. } => {
            assert_eq!(line, Some(3));
            assert_eq!(
                message,
                format!("invalid app_id `{long_cjk_identifier}`: length must be between 1 and 255")
            );
        }
        other => panic!("expected CliError::Manifest, got {other:?}"),
    }

    // B2: relative path errors delegate `{raw:?}` formatting to Rust (escaping \u{3000}, \u{202e}, etc.)
    let raw_fullwidth = "/a\u{3000}b";
    let fullwidth_error = CujuManifest::parse_str(
        &format!("[app]\nname = \"a\"\nentry = \"{raw_fullwidth}\"\n"),
        Path::new("cuju.toml"),
    )
    .expect_err("absolute path with fullwidth space must fail");
    match fullwidth_error {
        CliError::Manifest { line, message, .. } => {
            assert_eq!(line, Some(3));
            assert_eq!(
                message,
                format!("app.entry must be a relative path, got {raw_fullwidth:?}")
            );
            assert!(message.contains("\\u{3000}"));
        }
        other => panic!("expected CliError::Manifest, got {other:?}"),
    }

    let raw_bidi = "/\u{202E}";
    let bidi_error = validate_safe_relative_path("app.entry", raw_bidi)
        .expect_err("absolute path with bidi override must fail");
    assert_eq!(
        bidi_error,
        format!("app.entry must be a relative path, got {raw_bidi:?}")
    );
    assert!(bidi_error.contains("\\u{202e}"));

    let raw_bidi_traversal = "../\u{202E}";
    let bidi_manifest_error = CujuManifest::parse_str(
        &format!("[app]\nname = \"a\"\nentry = \"{raw_bidi_traversal}\"\n"),
        Path::new("cuju.toml"),
    )
    .expect_err("bidi traversal path must fail");
    match bidi_manifest_error {
        CliError::Manifest { line, message, .. } => {
            assert_eq!(line, Some(3));
            assert_eq!(
                message,
                format!(
                    "app.entry contains forbidden empty or traversal segment in {raw_bidi_traversal:?}"
                )
            );
            assert!(message.contains("\\u{202e}"));
        }
        other => panic!("expected CliError::Manifest, got {other:?}"),
    }

    // B3: U+1680 (OGHAM SPACE MARK) treated as whitespace matching Rust `str::trim()`
    let ogham_error =
        CujuManifest::parse_str("[app]\nname = \"\u{1680}\"\n", Path::new("cuju.toml"))
            .expect_err("U+1680-only app.name must be rejected as empty");
    match ogham_error {
        CliError::Manifest { line, message, .. } => {
            assert_eq!(line, Some(2));
            assert_eq!(message, "app.name must not be empty");
        }
        other => panic!("expected CliError::Manifest, got {other:?}"),
    }

    let valid_ogham_manifest =
        CujuManifest::parse_str("[app]\n\u{1680}name = \"ok\"\n", Path::new("cuju.toml"))
            .expect("leading U+1680 before bare key must be accepted");
    assert_eq!(valid_ogham_manifest.app.name, "ok");

    // B4: no silent 65536-byte truncation in default_app_id_for_name / sanitize_clever_package_name
    let long_dashes = format!("{}abc", "-".repeat(70_000));
    assert_eq!(default_app_id_for_name(&long_dashes), "org.cuju.abc");
    assert_eq!(sanitize_clever_package_name(&long_dashes), "abc");
}

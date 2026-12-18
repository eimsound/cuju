//! Desktop packaging metadata and typed `AssetId` codegen, including asset scanner hardening.

use std::fs;
use std::path::{Path, PathBuf};

use cuju_platform::{AssetKind, asset_id_from_path};

use crate::clever_ffi::{
    render_bootstrap_js, render_bootstrap_js_from_config, render_entry_shim_clvr,
    render_index_html, render_index_html_from_config,
};
use crate::codegen::{
    ASSET_BUNDLE_MAGIC, ASSET_BUNDLE_VERSION, ScannedAsset, asset_const_name,
    derive_app_import_module, generate_app_config_clever_source, generate_assets_bundle_binary,
    generate_assets_clever_source, generate_assets_manifest_json, generate_desktop_entry,
    generate_macos_info_plist, generate_windows_manifest, project_has_clever_main,
    render_abi_shim_clvr, render_abi_shim_clvr_with_config, render_abi_shim_state_clvr,
    render_starter_clever_toml, render_starter_cuju_toml, render_starter_main_clvr,
    render_starter_main_clvr_with_app_id, scan_assets,
};
use crate::manifest::{
    AppThemePreference, CujuManifest, default_app_id_for_name, validate_safe_relative_path,
};
use crate::web_build::short_hash;

use super::support::make_temp_dir;

#[test]
fn desktop_info_plist_and_windows_manifest_generation_and_escaping() {
    let manifest = CujuManifest::parse_str(
        r#"
[app]
name = "My & App <1>"
app_id = "org.example.my_app"
version = "2.3.4-rc1"
title = "My & \"Great\" <App>"
icon = "icons/app&logo.svg"
"#,
        Path::new("cuju.toml"),
    )
    .unwrap();

    let desktop = generate_desktop_entry(&manifest, "/opt/My App/my$app", None);
    assert!(desktop.contains("[Desktop Entry]\n"));
    assert!(desktop.contains("Name=My & \"Great\" <App>\n"));
    assert!(desktop.contains("Exec=\"/opt/My App/my\\\\$app\"\n"));
    assert!(desktop.contains("StartupWMClass=org.example.my_app\n"));
    assert!(desktop.contains("X-Cuju-AppId=org.example.my_app\n"));
    assert!(desktop.contains("X-Cuju-Version=2.3.4-rc1\n"));

    // Two-level Desktop Entry Exec= escaping for `"`, `` ` ``, `$`, `\`, `%`, `=`, `\r`, `\n`, `\t`, and control-char stripping
    let desktop_special =
        generate_desktop_entry(&manifest, "/opt/a\"b`c$d\\e%f=g\rh\ni\tj\x00\x1bk", None);
    assert!(
        desktop_special.contains("Exec=\"/opt/a\\\\\"b\\\\`c\\\\$d\\\\\\\\e%%f=g\\rh\\ni\\tjk\"\n"),
        "unexpected Exec= line in:\n{desktop_special}"
    );
    let desktop_equals = generate_desktop_entry(&manifest, "/opt/app=1", None);
    assert!(desktop_equals.contains("Exec=\"/opt/app=1\"\n"));
    let desktop_carriage_return = generate_desktop_entry(&manifest, "/opt/app\r1", None);
    assert!(desktop_carriage_return.contains("Exec=\"/opt/app\\r1\"\n"));
    let desktop_plain = generate_desktop_entry(&manifest, "/usr/bin/my%app", None);
    assert!(desktop_plain.contains("Exec=/usr/bin/my%%app\n"));

    let plist = generate_macos_info_plist(&manifest, "my_app");
    assert!(plist.contains("<string>org.example.my_app</string>"));
    assert!(plist.contains("<string>My &amp; &quot;Great&quot; &lt;App&gt;</string>"));
    assert!(plist.contains("<string>icons/app&amp;logo.svg</string>"));
    assert!(plist.contains("<key>CFBundleVersion</key>\n  <string>2.3.4</string>"));
    assert!(plist.contains("<key>CFBundleShortVersionString</key>\n  <string>2.3.4-rc1</string>"));
    assert!(plist.contains("<key>NSHighResolutionCapable</key>"));

    let windows_manifest = generate_windows_manifest(&manifest);
    assert!(windows_manifest.contains("version=\"2.3.4.0\""));
    assert!(windows_manifest.contains("name=\"org.example.my_app\""));
    assert!(
        windows_manifest
            .contains("<description>My &amp; &quot;Great&quot; &lt;App&gt;</description>")
    );
    assert!(windows_manifest.contains("PerMonitorV2"));
    assert!(windows_manifest.contains("UTF-8"));

    // Build metadata (`+build1`) must preserve patch version in Windows quad version (NIT-7)
    let mut build_metadata_manifest = manifest.clone();
    build_metadata_manifest.app.version = String::from("1.2.3+build1");
    let windows_build_metadata = generate_windows_manifest(&build_metadata_manifest);
    assert!(windows_build_metadata.contains("version=\"1.2.3.0\""));
}

#[test]
fn asset_scanner_codegen_parity_bundle_and_symlink_rejection() {
    let temporary_directory = make_temp_dir("asset_scan");
    let project_directory = temporary_directory.0.join("proj");
    fs::create_dir_all(project_directory.join("assets/icons")).unwrap();
    fs::create_dir_all(project_directory.join("assets/fonts")).unwrap();
    fs::write(project_directory.join("assets/.gitkeep"), "").unwrap();
    fs::write(project_directory.join("assets/icons/logo.svg"), b"<svg/>").unwrap();
    fs::write(project_directory.join("assets/icons/logo.png"), b"\x89PNG").unwrap();
    fs::write(project_directory.join("assets/fonts/inter.ttf"), b"FONT").unwrap();

    let scanned = scan_assets(&project_directory, "assets").expect("scan valid assets");
    assert_eq!(scanned.len(), 3);

    // Deterministic sorted order & exact `cuju_platform::asset_id_from_path` parity
    assert_eq!(scanned[0].logical_path, "fonts/inter.ttf");
    assert_eq!(scanned[0].kind, AssetKind::Font);
    assert_eq!(scanned[0].asset_id, asset_id_from_path("fonts/inter.ttf"));
    assert_eq!(scanned[0].constant_name, "ASSET_FONTS_INTER");

    assert_eq!(scanned[1].logical_path, "icons/logo.png");
    assert_eq!(scanned[1].kind, AssetKind::Image);
    assert_eq!(scanned[1].asset_id, asset_id_from_path("icons/logo.png"));
    assert_eq!(scanned[1].constant_name, "ASSET_ICONS_LOGO");

    // Collision between icons/logo.png and icons/logo.svg disambiguated deterministically
    assert_eq!(scanned[2].logical_path, "icons/logo.svg");
    assert_eq!(scanned[2].kind, AssetKind::Svg);
    assert_eq!(scanned[2].asset_id, asset_id_from_path("icons/logo.svg"));
    assert_eq!(scanned[2].constant_name, "ASSET_ICONS_LOGO_2");

    let clever_source = generate_assets_clever_source("demo_app", &scanned);
    assert!(clever_source.contains("import cuju.app.AssetId"));
    assert!(clever_source.contains(&format!(
        "const ASSET_ICONS_LOGO: AssetId = AssetId(0x{:08x}u32)",
        asset_id_from_path("icons/logo.png")
    )));
    assert!(clever_source.contains(&format!(
        "const ASSET_ICONS_LOGO_2: AssetId = AssetId(0x{:08x}u32)",
        asset_id_from_path("icons/logo.svg")
    )));

    let json = generate_assets_manifest_json(&scanned);
    assert!(json.contains("\"logical_path\": \"icons/logo.svg\""));
    assert!(json.contains("\"kind\": \"svg\""));

    let bundle = generate_assets_bundle_binary(&scanned).expect("build binary bundle");
    assert_eq!(&bundle[0..4], &ASSET_BUNDLE_MAGIC.to_le_bytes());
    assert_eq!(&bundle[4..8], &ASSET_BUNDLE_VERSION.to_le_bytes());
    assert_eq!(&bundle[8..12], &3u32.to_le_bytes());

    assert_eq!(
        asset_const_name("icon/logo-dark.svg"),
        "ASSET_ICON_LOGO_DARK"
    );

    // Symlink escaping assets root must be rejected
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = temporary_directory.0.join("secret.txt");
        fs::write(&outside, b"top-secret").unwrap();
        symlink(&outside, project_directory.join("assets/escape.txt")).unwrap();
        let error =
            scan_assets(&project_directory, "assets").expect_err("symlink escape must be rejected");
        assert!(error.to_string().contains("escapes assets root"));
    }
}

#[test]
fn asset_scanner_rejects_root_symlink_escape_cycles_and_control_chars() {
    // 1. manifest::validate_safe_relative_path rejects control chars (\n, \r, \t, \0, \x1b)
    for bad in ["foo\nbar", "foo\rbar", "foo\tbar", "foo\0bar", "foo\x1bbar"] {
        assert!(
            validate_safe_relative_path("assets.dir", bad).is_err(),
            "expected control char path {bad:?} to be rejected"
        );
    }

    // Defense-in-depth: generate_assets_clever_source sanitizes control chars in doc comments
    let fake_asset = ScannedAsset {
        logical_path: String::from("evil\nfun pwn() {}"),
        constant_name: String::from("ASSET_EVIL"),
        asset_id: 1,
        kind: AssetKind::Raw,
        content_hash: 2,
        byte_length: 3,
        absolute_path: PathBuf::from("/tmp/evil"),
    };
    let generated = generate_assets_clever_source("demo", &[fake_asset]);
    assert!(
        !generated.contains("\nfun pwn()"),
        "control char broke out of doc comment:\n{generated}"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        // 2. Assets root itself is a symlink escaping project_root
        let temporary_directory = make_temp_dir("asset_sec");
        let outside_directory = temporary_directory.0.join("outside_assets");
        fs::create_dir_all(&outside_directory).unwrap();
        fs::write(outside_directory.join("secret.txt"), b"secret").unwrap();

        let project_root_escape = temporary_directory.0.join("proj_root_escape");
        fs::create_dir_all(&project_root_escape).unwrap();
        symlink(&outside_directory, project_root_escape.join("assets")).unwrap();
        let error = scan_assets(&project_root_escape, "assets")
            .expect_err("root assets symlink escaping project_root must fail");
        assert!(
            error.to_string().contains("escapes project root"),
            "unexpected error: {error}"
        );

        // 3. Internal symlink directory cycle must terminate with validation error
        let project_cycle = temporary_directory.0.join("proj_cycle");
        fs::create_dir_all(project_cycle.join("assets/sub")).unwrap();
        fs::write(project_cycle.join("assets/sub/ok.txt"), b"ok").unwrap();
        symlink(
            project_cycle.join("assets"),
            project_cycle.join("assets/sub/loop"),
        )
        .unwrap();
        let error = scan_assets(&project_cycle, "assets")
            .expect_err("internal symlink directory cycle must fail");
        assert!(
            error.to_string().contains("cycle"),
            "expected cycle error, got: {error}"
        );

        // 4. Control-character filename (newline) must be rejected
        let project_control_character = temporary_directory.0.join("proj_ctrl");
        fs::create_dir_all(project_control_character.join("assets")).unwrap();
        fs::write(
            project_control_character.join("assets/bad\nname.png"),
            b"\x89PNG",
        )
        .unwrap();
        let error = scan_assets(&project_control_character, "assets")
            .expect_err("control-character asset filename must fail");
        assert!(
            error.to_string().contains("control characters"),
            "expected control characters error, got: {error}"
        );
    }
}

#[test]
fn asset_bundle_large_payload_exceeds_clever_heap_limit_without_oom() {
    // 72 MiB > Clever's default 64 MiB C heap limit (`CLV_HEAP_LIMIT`).
    // Verifies both `generate_assets_bundle_binary` (metadata-only Clever encoding + Rust raw
    // payload streaming) and zero-copy `&Slice<U8>` `short_hash` never OOM Clever's heap.
    const LARGE_LENGTH: usize = 72 * 1024 * 1024;
    let temporary_directory = make_temp_dir("large_asset_bundle");
    let blob_path = temporary_directory.0.join("big.bin");

    let mut payload = vec![0x5Au8; LARGE_LENGTH];
    payload[0] = 0xDE;
    payload[LARGE_LENGTH / 2] = 0xAD;
    payload[LARGE_LENGTH - 1] = 0xEF;
    fs::write(&blob_path, &payload).unwrap();

    let expected_fnv_hash = cuju_platform::fnv1a64(&payload);
    let expected_short = format!(
        "{:08x}",
        ((expected_fnv_hash >> 32) ^ expected_fnv_hash) as u32
    );
    assert_eq!(short_hash(&payload), expected_short);

    let asset = ScannedAsset {
        logical_path: String::from("blobs/big.bin"),
        constant_name: String::from("ASSET_BLOBS_BIG"),
        asset_id: asset_id_from_path("blobs/big.bin"),
        kind: AssetKind::Raw,
        content_hash: expected_fnv_hash,
        byte_length: LARGE_LENGTH,
        absolute_path: blob_path,
    };

    let bundle = generate_assets_bundle_binary(&[asset])
        .expect("72 MiB asset bundle must not hit Clever 64 MiB heap limit");
    // 12-byte header + (4+4+8+4+13+4 = 37-byte entry prefix) + 72 MiB payload
    let expected_prefix_length = 12 + 4 + 4 + 8 + 4 + "blobs/big.bin".len() + 4;
    assert_eq!(bundle.len(), expected_prefix_length + LARGE_LENGTH);
    assert_eq!(&bundle[0..4], &ASSET_BUNDLE_MAGIC.to_le_bytes());
    assert_eq!(&bundle[4..8], &ASSET_BUNDLE_VERSION.to_le_bytes());
    assert_eq!(&bundle[8..12], &1u32.to_le_bytes());
    assert_eq!(
        &bundle[expected_prefix_length - 4..expected_prefix_length],
        &(LARGE_LENGTH as u32).to_le_bytes()
    );
    assert_eq!(bundle[expected_prefix_length], 0xDE);
    assert_eq!(bundle[expected_prefix_length + LARGE_LENGTH / 2], 0xAD);
    assert_eq!(bundle[expected_prefix_length + LARGE_LENGTH - 1], 0xEF);
}

#[test]
fn starter_abi_shim_escaping_and_module_derivation_parity() {
    let title = "Demo \"$App\"\nLine2";
    let starter = render_starter_main_clvr("demo_pkg", title, Some(true));
    assert!(project_has_clever_main(&starter));
    assert!(starter.contains("package demo_pkg\n"));
    assert!(starter.contains("themeMode = CujuThemeMode.Dark"));
    assert!(starter.contains("val appTitle = \"Demo \\\"\\$App\\\"\\nLine2\""));
    assert!(starter.contains(&format!("appId = \"{}\"", default_app_id_for_name(title))));

    let starter_explicit =
        render_starter_main_clvr_with_app_id("demo_pkg", "Title", "com.example.x", None);
    assert!(starter_explicit.contains("appId = \"com.example.x\""));
    assert!(starter_explicit.contains("themeMode = CujuThemeMode.System"));

    let starter_toml = render_starter_cuju_toml("App", "org.example.app");
    let starter_manifest = CujuManifest::parse_str(&starter_toml, Path::new("cuju.toml")).unwrap();
    assert_eq!(starter_manifest.app.dark_mode, None);

    let cuju_toml = render_starter_cuju_toml("App\u{0008}\u{000c}\u{0085}\"\\", "org.example.app");
    assert!(cuju_toml.contains("name = \"App\\b\\f\\u0085\\\"\\\\\""));
    assert!(cuju_toml.contains("app_id = \"org.example.app\""));

    let clever_toml = render_starter_clever_toml("demo_pkg", Path::new("/opt/cuju\"path"));
    assert_eq!(
        clever_toml,
        "[package]\nname = \"demo_pkg\"\n\n[deps]\ncuju = { path = \"/opt/cuju\\\"path\" }\n"
    );

    let abi_main = render_abi_shim_clvr("demo_pkg.ui", "My \"$Title\"");
    assert!(abi_main.contains("import demo_pkg.ui.*\n"));
    assert!(abi_main.contains("val appTitle = \"My \\\"\\$Title\\\"\""));

    let abi_state = render_abi_shim_state_clvr("demo_pkg.ui");
    assert!(abi_state.contains("import demo_pkg.ui.*\n"));
    assert!(abi_state.contains("fun readShimStateSlice(slice: &Slice<U8>): ShimState?"));
    // Inter-frame FULL codec is centralized in `cuju.core` (`encodeUiRuntimeFull`/`decodeUiRuntimeFull`),
    // while hot-reload SNAPSHOT continues to delegate to `encodeUiRuntime`/`decodeUiRuntime`.
    assert!(abi_state.contains("encodeUiRuntime(runtimeBytes, state.rt)"));
    assert!(abi_state.contains("decodeUiRuntime(runtimeBytes, 0u64)"));
    assert!(abi_state.contains("encodeUiRuntimeFull(output, state.rt)"));
    assert!(abi_state.contains("decodeUiRuntimeFull(bytes, cursor)"));
    assert!(!abi_state.contains("writeMemoTable"));
    assert!(!abi_state.contains("readArena"));
    assert!(!abi_state.contains("writeGpuSceneFull"));

    assert_eq!(
        derive_app_import_module("demo", "src/main.clvr").unwrap(),
        "demo"
    );
    assert_eq!(
        derive_app_import_module("demo", "src/ui/home/main.clvr").unwrap(),
        "demo.ui.home"
    );
    assert_eq!(
        derive_app_import_module("demo", "foo/src/main.clvr").unwrap(),
        "demo.foo.src"
    );
    assert!(derive_app_import_module("demo", "src/1bad/main.clvr").is_err());
}

#[test]
fn every_dark_mode_choice_reaches_the_entry_shim_and_the_web_page() {
    for (dark_mode_line, theme_mode, javascript_literal, color_scheme) in [
        ("", "System", "null", "light dark"),
        ("dark_mode = false\n", "Light", "false", "light"),
        ("dark_mode = true\n", "Dark", "true", "dark"),
    ] {
        let manifest = CujuManifest::parse_str(
            &format!("[app]\nname = \"themed\"\n{dark_mode_line}"),
            Path::new("cuju.toml"),
        )
        .unwrap();
        let shim = render_entry_shim_clvr("themed", &manifest);
        assert!(
            shim.contains(&format!("themeMode = CujuThemeMode.{theme_mode},")),
            "{shim}"
        );

        let bootstrap = render_bootstrap_js("app.wasm", "12345678", &manifest, "en", "ltr", false);
        assert!(
            bootstrap.contains(&format!("  darkMode: {javascript_literal},\n")),
            "{bootstrap}"
        );

        let html = render_index_html(&manifest, "en", "ltr", "bootstrap.js", None, None);
        let color_scheme_tag = format!("<meta name=\"color-scheme\" content=\"{color_scheme}\">");
        assert!(html.contains(&color_scheme_tag), "{html}");
    }
}

#[test]
fn native_and_web_config_ssot_derives_consistent_constants_and_defaults_from_cuju_toml() {
    let manifest = CujuManifest::parse_str(
        r#"
[app]
name = "unified-app"
app_id = "org.example.unified"
version = "3.2.1"
title = "Unified App"
width = 1280
height = 720
min_width = 480
min_height = 360
dark_mode = true
title_bar = "custom"

[i18n]
default_locale = "ar-EG"

[permissions]
network = true
"#,
        Path::new("cuju.toml"),
    )
    .expect("parse unified manifest");

    let config = manifest.resolved_app_config();
    assert_eq!(config.name, "unified-app");
    assert_eq!(config.app_id, "org.example.unified");
    assert_eq!(config.version, "3.2.1");
    assert_eq!(config.title, "Unified App");
    assert_eq!(config.width, 1280);
    assert_eq!(config.height, 720);
    assert_eq!(config.min_width, 480);
    assert_eq!(config.min_height, 360);
    assert_eq!(config.theme, AppThemePreference::Dark);
    assert_eq!(config.theme.clever_literal(), "CujuThemeMode.Dark");
    assert_eq!(config.theme.js_dark_mode_literal(), "true");
    assert_eq!(config.theme.html_color_scheme(), "dark");
    assert_eq!(config.theme.env_dark_mode(), Some("1"));
    assert_eq!(
        config.clever_title_bar_literal(),
        "CujuTitleBarStyle.Custom"
    );
    assert_eq!(config.locale, "ar-EG");
    assert_eq!(config.direction, "rtl");
    assert!(config.allow_network);

    // 1. Native generated `.cuju/app_config.clvr`
    let app_config_source = generate_app_config_clever_source("unified_app", &config);
    assert!(app_config_source.contains("package unified_app\n"));
    assert!(app_config_source.contains("const CUJU_APP_NAME: String = \"unified-app\"\n"));
    assert!(app_config_source.contains("const CUJU_APP_ID: String = \"org.example.unified\"\n"));
    assert!(app_config_source.contains("const CUJU_APP_VERSION: String = \"3.2.1\"\n"));
    assert!(app_config_source.contains("const CUJU_APP_TITLE: String = \"Unified App\"\n"));
    assert!(app_config_source.contains("const CUJU_APP_WIDTH: U32 = 1280u32\n"));
    assert!(app_config_source.contains("const CUJU_APP_HEIGHT: U32 = 720u32\n"));
    assert!(app_config_source.contains("const CUJU_APP_MIN_WIDTH: U32 = 480u32\n"));
    assert!(app_config_source.contains("const CUJU_APP_MIN_HEIGHT: U32 = 360u32\n"));
    assert!(app_config_source.contains("const CUJU_APP_LOCALE: String = \"ar-EG\"\n"));
    assert!(app_config_source.contains("const CUJU_APP_DIRECTION: String = \"rtl\"\n"));
    assert!(app_config_source.contains("const CUJU_APP_ALLOW_NETWORK: Bool = true\n"));
    assert!(app_config_source.contains("themeMode = CujuThemeMode.Dark,"));
    assert!(app_config_source.contains("titleBar = CujuTitleBarStyle.Custom"));

    // 2. Native entry_shim emits identical constants and wires them into cujuAppConfig(...)
    let entry_shim = render_entry_shim_clvr("unified_app", &manifest);
    assert!(entry_shim.contains("const CUJU_APP_TITLE: String = \"Unified App\"\n"));
    assert!(entry_shim.contains("const CUJU_APP_ID: String = \"org.example.unified\"\n"));
    assert!(entry_shim.contains("const CUJU_APP_WIDTH: U32 = 1280u32\n"));
    assert!(entry_shim.contains("const CUJU_APP_HEIGHT: U32 = 720u32\n"));
    assert!(entry_shim.contains("const CUJU_APP_MIN_WIDTH: U32 = 480u32\n"));
    assert!(entry_shim.contains("const CUJU_APP_MIN_HEIGHT: U32 = 360u32\n"));
    assert!(entry_shim.contains("const CUJU_APP_LOCALE: String = \"ar-EG\"\n"));
    assert!(entry_shim.contains("const CUJU_APP_DIRECTION: String = \"rtl\"\n"));
    assert!(entry_shim.contains("const CUJU_APP_ALLOW_NETWORK: Bool = true\n"));
    assert!(entry_shim.contains("themeMode = CujuThemeMode.Dark,"));
    assert!(entry_shim.contains("titleBar = CujuTitleBarStyle.Custom"));

    // 3. ABI shim (shared by `cuju test` and Web pure-Clever builds) uses manifest width/height
    let abi_shim = render_abi_shim_clvr_with_config("unified_app", &config);
    assert!(abi_shim.contains("const CUJU_APP_WIDTH: U32 = 1280u32\n"));
    assert!(abi_shim.contains("const CUJU_APP_HEIGHT: U32 = 720u32\n"));
    assert!(
        abi_shim.contains("val effW = if (widthPx > 0u32) { widthPx } else { CUJU_APP_WIDTH }")
    );
    assert!(
        abi_shim.contains("val effH = if (heightPx > 0u32) { heightPx } else { CUJU_APP_HEIGHT }")
    );
    assert!(abi_shim.contains("val appTitle = \"Unified App\""));

    // 4. Web bootstrap.js and index.html derive identical defaults from the same ResolvedAppConfig
    let bootstrap =
        render_bootstrap_js_from_config("app.deadbeef.wasm", "12345678", &config, false);
    assert!(
        bootstrap.contains("  appId: \"org.example.unified\",\n"),
        "{bootstrap}"
    );
    assert!(bootstrap.contains("  width: 1280,\n"), "{bootstrap}");
    assert!(bootstrap.contains("  height: 720,\n"), "{bootstrap}");
    assert!(bootstrap.contains("  minWidth: 480,\n"), "{bootstrap}");
    assert!(bootstrap.contains("  minHeight: 360,\n"), "{bootstrap}");
    assert!(bootstrap.contains("  darkMode: true,\n"), "{bootstrap}");
    assert!(bootstrap.contains("  locale: \"ar-EG\",\n"), "{bootstrap}");
    assert!(bootstrap.contains("  direction: \"rtl\",\n"), "{bootstrap}");
    assert!(bootstrap.contains("  allowNetwork: true,\n"), "{bootstrap}");
    assert!(
        bootstrap.contains("  appTitle: \"Unified App\",\n"),
        "{bootstrap}"
    );
    assert!(
        bootstrap.contains("    width: CONFIG.width,\n"),
        "{bootstrap}"
    );
    assert!(
        bootstrap.contains("    height: CONFIG.height,\n"),
        "{bootstrap}"
    );

    let html = render_index_html_from_config(&config, "bootstrap.12345678.js", None, None);
    assert!(html.contains("<html lang=\"ar-EG\" dir=\"rtl\">"), "{html}");
    assert!(
        html.contains("<meta name=\"color-scheme\" content=\"dark\">"),
        "{html}"
    );
    assert!(html.contains("<title>Unified App</title>"), "{html}");
}

/// The `appView` body of a rendered starter `src/main.clvr`.
fn starter_app_view(starter: &str) -> &str {
    let start = starter
        .find("  fun appView(")
        .expect("starter defines appView");
    let length = starter[start..]
        .find("\n  }\n")
        .expect("closing brace of appView");
    &starter[start..start + length]
}

/// Byte offset of `needle` in `haystack`, which must contain it exactly once.
fn unique_offset(haystack: &str, needle: &str) -> usize {
    assert_eq!(
        haystack.matches(needle).count(),
        1,
        "{needle:?} in:\n{haystack}"
    );
    haystack.find(needle).unwrap()
}

/// Values of every `<key> = <number>f32` argument in `source`, in order.
fn f32_arguments(source: &str, key: &str) -> Vec<f32> {
    let pattern = format!("{key} = ");
    source
        .match_indices(&pattern)
        .filter_map(|(index, prefix)| {
            let rest = &source[index + prefix.len()..];
            rest[..rest.find("f32")?].parse().ok()
        })
        .collect()
}

#[test]
fn starter_action_buttons_wrap_inside_the_narrowest_window() {
    let starter = render_starter_main_clvr("demo_pkg", "Demo", None);
    assert!(
        !starter.contains("row(Style(id = \"app.actions\""),
        "{starter}"
    );
    let actions_start = unique_offset(
        &starter,
        "wrap(Style(id = \"app.actions\", gap = 8.0f32, align = Align.Center)) {",
    );
    let actions_length = starter[actions_start..]
        .find("\n        }\n")
        .expect("closing brace of the action buttons");
    let actions = &starter[actions_start..actions_start + actions_length];

    // Source order is focus and wrap order: -, +, Reset, Theme.
    let button_ids: Vec<&str> = actions
        .match_indices("button(\"")
        .map(|(index, prefix)| {
            let rest = &actions[index + prefix.len()..];
            &rest[..rest.find('"').unwrap()]
        })
        .collect();
    assert_eq!(
        button_ids,
        [
            "app.btn.dec",
            "app.btn.inc",
            "app.btn.reset",
            "app.btn.theme"
        ]
    );
    assert!(
        actions.contains("button(\"app.btn.inc\", \"+\", primary = true,"),
        "{actions}"
    );

    let button_widths = f32_arguments(actions, "width");
    assert_eq!(button_widths, [56.0, 56.0, 80.0, 120.0]);
    assert_eq!(f32_arguments(actions, "height"), [32.0; 4]);

    // The root and the card each pad 16 px per side, so a window leaves `width - 64` px per
    // line: the narrowest one fits every button on a line of its own, the default one all four.
    let starter_toml = render_starter_cuju_toml("Demo", "org.example.demo");
    let manifest = CujuManifest::parse_str(&starter_toml, Path::new("cuju.toml")).unwrap();
    let narrowest_line = manifest.app.min_width as f32 - 64.0;
    for width in &button_widths {
        assert!(
            *width <= narrowest_line,
            "{width} px button exceeds {narrowest_line} px line"
        );
    }
    let one_line = button_widths.iter().sum::<f32>() + 8.0 * (button_widths.len() - 1) as f32;
    assert!(
        one_line > narrowest_line,
        "buttons no longer need to wrap at min_width"
    );
    assert!(
        one_line <= manifest.app.width as f32 - 64.0,
        "{one_line} px of buttons do not share one line at the default width"
    );
}

#[test]
fn starter_root_scrolls_and_the_card_grows_in_short_windows() {
    let starter = render_starter_main_clvr("demo_pkg", "Demo", None);
    let view = starter_app_view(&starter);

    // The root scrolls over the whole window instead of a fixed-height column that cuts off
    // what does not fit in a 240 px high window.
    let root = unique_offset(
        view,
        "val _ = scrollView(\"app.root\", viewportW, viewportH, gap = 12.0f32, padding = 16.0f32) {",
    );
    assert!(!view.contains("id = \"app.root\""), "{view}");

    // The card and the summary box keep their roomy size as a minimum and grow with their
    // content; only the buttons have a fixed height.
    let card = unique_offset(view, "box(\n        \"app.card\",");
    assert!(view.contains("          minHeight = cardH,\n"), "{view}");
    assert!(
        view.contains("              minHeight = 54.0f32,\n"),
        "{view}"
    );
    assert_eq!(f32_arguments(view, "height"), [32.0; 4], "{view}");
    assert!(!view.contains("height = cardH"), "{view}");

    // Everything sits in the card, in reading order.
    let order = [
        root,
        card,
        unique_offset(view, "label(\"app.title\""),
        unique_offset(view, "label(\"app.counter\""),
        unique_offset(view, "Style(id = \"app.actions\""),
        unique_offset(view, "\"app.summary.box\""),
        unique_offset(view, "\"app.summary.heading\","),
        unique_offset(view, "label(\"app.summary.clicks\""),
    ];
    assert!(
        order.windows(2).all(|pair| pair[0] < pair[1]),
        "{order:?}\n{view}"
    );

    // The starter keeps its 320x240 minimum window, where the card's content is taller than
    // the window: the card is at least as tall as the window minus the root padding.
    let starter_toml = render_starter_cuju_toml("Demo", "org.example.demo");
    let manifest = CujuManifest::parse_str(&starter_toml, Path::new("cuju.toml")).unwrap();
    assert_eq!(
        (manifest.app.min_width, manifest.app.min_height),
        (320, 240)
    );
    assert!(
        view.contains("val cardH = f32Max(180.0f32, viewportH - 32.0f32)"),
        "{view}"
    );
}

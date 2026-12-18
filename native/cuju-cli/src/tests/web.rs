//! Web target (`--target web`): direct-ABI detection, Wasm C directives, escaping, hashed
//! assets, and the end-to-end web build.

use std::fs;
use std::path::Path;

use cuju_platform::{AssetKind, asset_id_from_path};

use crate::cli::{BuildArgs, BuildTarget, DEFAULT_WEB_DEV_PORT, DevArgs, NewArgs};
use crate::codegen::{ScannedAsset, detect_cuju_repo_root};
use crate::commands::{cmd_build, cmd_dev, cmd_new};
use crate::locale::is_rtl_locale;
use crate::manifest::CujuManifest;
use crate::web_build::{
    DEFAULT_WASM_STACK_SIZE, MAX_WASM_STACK_SIZE, discover_web_runtime_modules,
    emit_hashed_web_assets, encode_url_path_segments, escape_css_str, escape_json_str,
    is_direct_abi_source, mime_type_for_path, render_bootstrap_js, render_fonts_css,
    render_web_assets_manifest_json, resolve_static_request_path, resolve_web_favicon,
    scan_wasm_c_directives, short_hash,
};

use super::support::make_temp_dir;

#[test]
fn web_direct_abi_detection_and_wasm_c_directives() {
    let direct_source = r#"
package demo
export fun cuju_init(w: U32, h: U32, s: U32, d: U32, out: &mut Buf<U8>): U32 = 0u32
export fun cuju_step(a: &Slice<U8>): U32 = 0u32
"#;
    assert!(is_direct_abi_source(direct_source));

    let commented_out = r#"
package demo
// export fun cuju_init() = 0u32
/* export fun cuju_step() = 0u32 */
const DOC: String = "export fun cuju_init() export fun cuju_step()"
fun appInit(): Int = 0
"#;
    assert!(!is_direct_abi_source(commented_out));

    let empty_directives = scan_wasm_c_directives("/* no directives */");
    assert!(!empty_directives.use_simd128);
    assert_eq!(empty_directives.stack_size, DEFAULT_WASM_STACK_SIZE);

    let simd_directives = scan_wasm_c_directives(
        "/* clever: this module uses Vec; compile with -msimd128 */\n/* clever:wasm-stack-size=524288 */\n",
    );
    assert!(simd_directives.use_simd128);
    assert_eq!(simd_directives.stack_size, 524_288);

    // Small stack-size directive is clamped to >= DEFAULT_WASM_STACK_SIZE (262144)
    let small_stack_directives = scan_wasm_c_directives("/* clever:wasm-stack-size=65536 */");
    assert_eq!(small_stack_directives.stack_size, DEFAULT_WASM_STACK_SIZE);

    assert!(is_rtl_locale("ar"));
    assert!(is_rtl_locale("ar-EG"));
    assert!(is_rtl_locale("he-IL"));
    assert!(is_rtl_locale("uz-Arab"));
    assert!(!is_rtl_locale("en-US"));
    assert!(!is_rtl_locale("zh-Hans"));
    assert!(!is_rtl_locale("ku-Latn"));

    assert_eq!(
        mime_type_for_path(Path::new("app.1234abcd.wasm")),
        "application/wasm"
    );
    assert_eq!(
        mime_type_for_path(Path::new("bootstrap.js")),
        "text/javascript; charset=utf-8"
    );
    assert_eq!(
        mime_type_for_path(Path::new("fonts.css")),
        "text/css; charset=utf-8"
    );
    assert_eq!(mime_type_for_path(Path::new("icon.svg")), "image/svg+xml");
    assert_eq!(mime_type_for_path(Path::new("font.woff2")), "font/woff2");
}

#[test]
fn e2e_web_build_and_dev_headless_for_pure_clever_and_direct_abi_gallery() {
    let repository_root = detect_cuju_repo_root().expect("test must run inside cuju workspace");
    let temporary_directory = make_temp_dir("e2e_web_cli");

    // 1. Pure-Clever `cuju new` project with font + image assets -> `cuju build --target web`
    let app_directory = temporary_directory.0.join("web_starter");
    cmd_new(&NewArgs {
        name: String::from("web-starter"),
        directory: Some(app_directory.clone()),
        cuju_path: Some(repository_root.clone()),
        app_id: None,
    })
    .expect("cuju new web-starter");

    fs::create_dir_all(app_directory.join("assets/fonts")).unwrap();
    fs::create_dir_all(app_directory.join("assets/icons")).unwrap();
    fs::write(app_directory.join("assets/fonts/inter.woff2"), b"wOF2FAKE").unwrap();
    fs::write(app_directory.join("assets/icons/logo.svg"), b"<svg/>").unwrap();

    // Configure icon in cuju.toml to verify favicon emission
    let cuju_toml_path = app_directory.join("cuju.toml");
    let cuju_toml = fs::read_to_string(&cuju_toml_path).unwrap();
    let updated_toml = cuju_toml.replace(
        "min_height = 240\n",
        "min_height = 240\nicon = \"assets/icons/logo.svg\"\n",
    );
    fs::write(&cuju_toml_path, updated_toml).unwrap();

    let web_output = temporary_directory.0.join("out_starter");
    let starter_build = cmd_build(&BuildArgs {
        project_directory: app_directory.clone(),
        target: BuildTarget::Web,
        release: false,
        output_directory: Some(web_output.clone()),
    })
    .expect("cuju build --target web on starter app must succeed");
    assert_eq!(starter_build.target, BuildTarget::Web);
    let starter_web = starter_build.web.as_ref().expect("web summary present");
    assert!(!starter_web.direct_abi);
    assert!(starter_web.wasm_file.is_file());
    assert!(starter_web.bootstrap_file.is_file());
    assert!(starter_web.index_html.is_file());
    assert!(starter_web.assets_manifest.is_file());
    assert!(
        starter_web
            .fonts_css
            .as_ref()
            .is_some_and(|path| path.is_file())
    );
    assert_eq!(starter_web.asset_count, 2);
    let expected_modules = discover_web_runtime_modules(&repository_root.join("web/src"))
        .expect("discover web runtime");
    assert!(!expected_modules.is_empty());
    for module in &expected_modules {
        assert!(
            starter_web.runtime_directory.join(module).is_file(),
            "missing runtime module {module}"
        );
    }

    let html = fs::read_to_string(&starter_web.index_html).unwrap();
    assert!(html.contains("<title>web-starter</title>"));
    assert!(html.contains("<html lang=\"en\" dir=\"ltr\">"));
    assert!(html.contains("rel=\"icon\""));
    assert!(html.contains("rel=\"stylesheet\" href=\"./fonts."));
    assert!(html.contains("id=\"cuju-root\""));

    let manifest_json = fs::read_to_string(&starter_web.assets_manifest).unwrap();
    assert!(manifest_json.contains("\"logical_path\": \"fonts/inter.woff2\""));
    assert!(manifest_json.contains("\"logical_path\": \"icons/logo.svg\""));

    // 2. `cuju dev --target web --headless` builds + serves + verifies HTTP/Wasm/SPA/traversal
    let dev_result = cmd_dev(&DevArgs {
        project_directory: app_directory.clone(),
        target: BuildTarget::Web,
        port: DEFAULT_WEB_DEV_PORT,
        headless: true,
        ..DevArgs::default()
    })
    .expect("cuju dev --target web --headless must succeed");
    assert_eq!(dev_result.target, BuildTarget::Web);
    assert!(dev_result.headless);
    assert!(dev_result.web.is_some());

    // 3. Direct-ABI `examples/gallery` -> `cuju build --target web --out-dir <tmp>`
    let gallery_directory = repository_root.join("examples").join("gallery");
    let gallery_output = temporary_directory.0.join("out_gallery");
    let gallery_build = cmd_build(&BuildArgs {
        project_directory: gallery_directory,
        target: BuildTarget::Web,
        release: false,
        output_directory: Some(gallery_output),
    })
    .expect("cuju build --target web on examples/gallery must succeed");
    let gallery_web = gallery_build.web.as_ref().expect("gallery web summary");
    assert!(
        gallery_web.direct_abi,
        "examples/gallery must compile directly without ABI shim"
    );
    assert!(gallery_web.wasm_file.is_file());
    assert!(gallery_web.wasm_bytes > 4096);
    assert!(gallery_web.index_html.is_file());
}

#[test]
fn web_direct_abi_handles_chars_triple_strings_and_requires_call_or_generic_delimiter() {
    // Char literal containing `"` and `'\''` must not swallow subsequent real exports
    let with_character_literals = r#"
package demo
const QUOTE: U8 = '"'
const APOS: U8 = '\''
export fun cuju_init (w: U32): U32 = 0u32
export fun cuju_step<T>(a: T): U32 = 0u32
"#;
    assert!(is_direct_abi_source(with_character_literals));

    // Triple-quoted raw strings containing export text must be ignored
    let in_triple_string = r####"
package demo
const DOC: String = """
export fun cuju_init(w: U32): U32 = 0u32
export fun cuju_step(a: U32): U32 = 0u32
"""
fun appInit(): Int = 0
"####;
    assert!(!is_direct_abi_source(in_triple_string));

    // Identifier not followed by `(` or `<` must not match
    let missing_parentheses = r#"
package demo
export fun cuju_init = 0u32
export fun cuju_step = 0u32
"#;
    assert!(!is_direct_abi_source(missing_parentheses));
}

#[test]
fn web_wasm_c_directives_bounded_aligned_and_restricted_to_top_level_comments() {
    // Default
    let default_directives =
        scan_wasm_c_directives("/* plain header */\nint f(void) { return 0; }\n");
    assert!(!default_directives.use_simd128);
    assert_eq!(default_directives.stack_size, DEFAULT_WASM_STACK_SIZE);

    // Valid mid-range + 16-byte upward alignment
    let aligned_directives = scan_wasm_c_directives("/* clever:wasm-stack-size=300001 */\n");
    assert_eq!(aligned_directives.stack_size, 300_016);
    assert_eq!(aligned_directives.stack_size % 16, 0);

    // Oversized values (4 GiB, u64::MAX, overflow > u64::MAX) clamp to MAX_WASM_STACK_SIZE (64 MiB)
    for huge in [
        format!("/* clever:wasm-stack-size={} */\n", u64::MAX),
        String::from("/* clever:wasm-stack-size=4294967296 */\n"),
        String::from("/* clever:wasm-stack-size=99999999999999999999999999999 */\n"),
    ] {
        let directives = scan_wasm_c_directives(&huge);
        assert_eq!(
            directives.stack_size, MAX_WASM_STACK_SIZE,
            "failed clamp for {huge}"
        );
    }

    // Non-numeric / malformed directives are ignored
    for bad in [
        "/* clever:wasm-stack-size=abc */\n",
        "/* clever:wasm-stack-size=-524288 */\n",
        "/* clever:wasm-stack-size= */\n",
        "/* clever:wasm-stack-size=524288px */\n",
        "/* clever:wasm-stack-size=524288 */ int x;\n",
    ] {
        let directives = scan_wasm_c_directives(bad);
        assert_eq!(
            directives.stack_size, DEFAULT_WASM_STACK_SIZE,
            "expected default for {bad}"
        );
    }

    // In-body string literals & in-body comments must NEVER trigger directives
    let false_positives = r#"
/* Generated header */
#include <stdint.h>
static const char *g = "/* clever:wasm-stack-size=1048576 */";
static const char *ml = "hello\
/* clever:wasm-stack-size=2097152 */";
int main(void) {
    const char *s = "/* clever:wasm-stack-size=4194304 */";
    const char *v = "/* clever: this module uses Vec; compile with -msimd128 */";
/* clever:wasm-stack-size=8388608 */
/* clever: this module uses Vec; compile with -msimd128 */
    return (int)(s[0] + v[0] + g[0] + ml[0]);
}
"#;
    let false_positive_directives = scan_wasm_c_directives(false_positives);
    assert!(!false_positive_directives.use_simd128);
    assert_eq!(
        false_positive_directives.stack_size,
        DEFAULT_WASM_STACK_SIZE
    );

    // Realistic `clever wasm-c` prelude followed by top-level extras comments
    let real_layout = "\
/* Generated by the Clever Zero compiler */\n\
#include <stdint.h>\n\
static inline uint32_t clv_ld32(const uint8_t *p) { return *p; }\n\
/* clever: this module uses Vec; compile with -msimd128 */\n\
/* clever:wasm-stack-size=524288 */\n\
uint32_t clv_x0_main(void) { return 0; }\n";
    let real_directives = scan_wasm_c_directives(real_layout);
    assert!(real_directives.use_simd128);
    assert_eq!(real_directives.stack_size, 524_288);
}

#[test]
fn web_escaping_url_encoding_favicon_and_stale_asset_cleanup() {
    // JSON/JS escaping: </script>, U+2028, U+2029, controls
    let escaped_javascript = escape_json_str("</script>\u{2028}\u{2029}\x0c\"\\");
    assert!(!escaped_javascript.contains("</script>"));
    assert!(escaped_javascript.contains("\\u003c/script\\u003e"));
    assert!(escaped_javascript.contains("\\u2028"));
    assert!(escaped_javascript.contains("\\u2029"));
    assert!(escaped_javascript.contains("\\u000c"));

    // CSS escaping: strips \x0c and all control characters, escapes quotes/backslashes
    let escaped_css = escape_css_str("My\"Font\\A\x0c\x07\x1b\x7f\n\r\t\0");
    assert_eq!(escaped_css, "My\\\"Font\\\\A");
    assert!(!escaped_css.chars().any(|character| character.is_control()));

    // URL path segment percent-encoding preserves slashes & safe chars, encodes special chars
    assert_eq!(
        encode_url_path_segments("fonts/My Font (Bold) \"v1\" #2?a%b.1234abcd.woff2"),
        "fonts/My%20Font%20%28Bold%29%20%22v1%22%20%232%3Fa%25b.1234abcd.woff2"
    );

    // Emit assets with special font filename -> verify manifest JSON, fonts CSS, bootstrap JS, stale cleanup, favicon ext
    let temporary_directory = make_temp_dir("web_escaping_assets");
    let project_directory = temporary_directory.0.join("proj");
    let output_directory = temporary_directory.0.join("dist");
    fs::create_dir_all(project_directory.join("assets/fonts")).unwrap();
    fs::create_dir_all(&output_directory).unwrap();

    let tricky_font_relative_path = "fonts/My Font (1) \"Test\" #a?b%c.woff2";
    let tricky_font_absolute_path = project_directory
        .join("assets")
        .join(tricky_font_relative_path);
    fs::write(&tricky_font_absolute_path, b"wOF2_V1").unwrap();

    let initial_scanned_assets = vec![ScannedAsset {
        constant_name: String::from("FONT_TRICKY"),
        logical_path: String::from(tricky_font_relative_path),
        absolute_path: tricky_font_absolute_path.clone(),
        asset_id: asset_id_from_path(tricky_font_relative_path),
        kind: AssetKind::Font,
        content_hash: 0x1122_3344_5566_7788,
        byte_length: 7,
    }];
    let initial_emitted_assets =
        emit_hashed_web_assets(&output_directory, &initial_scanned_assets).unwrap();
    assert_eq!(initial_emitted_assets.len(), 1);
    assert!(
        initial_emitted_assets[0]
            .url
            .starts_with("./assets/fonts/My%20Font%20%281%29")
    );
    assert!(!initial_emitted_assets[0].url.contains(' '));
    assert!(!initial_emitted_assets[0].url.contains('#'));
    assert!(!initial_emitted_assets[0].url.contains('?'));

    // Emitted URL resolves back to the actual file via HTTP server percent-decoding!
    let canonical_output_directory = fs::canonicalize(&output_directory).unwrap();
    let http_path = initial_emitted_assets[0].url.trim_start_matches('.');
    let resolved = resolve_static_request_path(&canonical_output_directory, http_path).unwrap();
    assert_eq!(fs::read(&resolved).unwrap(), b"wOF2_V1");

    // fonts.css & manifest JSON
    let fonts_css = render_fonts_css(&initial_emitted_assets).expect("fonts css");
    assert!(fonts_css.contains("font-family: \"My Font (1) \\\"Test\\\" #a?b%c\";"));
    assert!(fonts_css.contains(&format!("src: url(\"{}\")", initial_emitted_assets[0].url)));

    let manifest_json = render_web_assets_manifest_json(&initial_emitted_assets);
    assert!(manifest_json.contains("\\\"Test\\\""));

    // bootstrap.js quotes font URL with JSON.stringify & escapes </script> / U+2028 / U+2029 in title
    let mut manifest =
        CujuManifest::parse_str("[app]\nname = \"demo\"\n", Path::new("cuju.toml")).unwrap();
    manifest.app.title = String::from("Test </script>\u{2028}\u{2029} App");
    let bootstrap = render_bootstrap_js(
        "app.deadbeef.wasm",
        "12345678",
        &manifest,
        "en",
        "ltr",
        true,
    );
    assert!(bootstrap.contains("source: `url(${JSON.stringify(item.url)})`"));
    assert!(!bootstrap.contains("</script>"));
    assert!(bootstrap.contains("\\u003c/script\\u003e\\u2028\\u2029"));

    // Stale hashed assets in output_directory/assets/ are cleaned across rebuilds
    fs::write(&tricky_font_absolute_path, b"wOF2_V2_NEW").unwrap();
    let rebuilt_emitted_assets =
        emit_hashed_web_assets(&output_directory, &initial_scanned_assets).unwrap();
    assert_ne!(initial_emitted_assets[0].url, rebuilt_emitted_assets[0].url);
    assert!(
        !resolved.exists(),
        "stale hashed asset from v1 must be cleaned on rebuild"
    );
    let rebuilt_resolved_path = resolve_static_request_path(
        &canonical_output_directory,
        rebuilt_emitted_assets[0].url.trim_start_matches('.'),
    )
    .unwrap();
    assert_eq!(fs::read(&rebuilt_resolved_path).unwrap(), b"wOF2_V2_NEW");

    // Favicon extension restricted to ASCII alphanumerics
    let invalid_extension_icon = project_directory.join("icon.p-n+g");
    fs::write(&invalid_extension_icon, b"PNGDATA").unwrap();
    manifest.app.icon = Some(String::from("icon.p-n+g"));
    let canonical_project_directory = fs::canonicalize(&project_directory).unwrap();
    let (favicon_href, _) = resolve_web_favicon(
        &project_directory,
        &canonical_project_directory,
        &manifest,
        &output_directory,
        &[],
    )
    .unwrap()
    .expect("favicon emitted");
    assert!(
        favicon_href.ends_with(".png"),
        "non-alphanumeric favicon extension must fall back to .png, got {favicon_href}"
    );
}

#[test]
fn web_short_hash_and_is_rtl_locale_edge_cases() {
    for sample in [
        b"".as_slice(),
        b"a",
        b"foobar",
        b"\x00\xff\x80hello\xe2\x80\x94world",
    ] {
        let hash = cuju_platform::fnv1a64(sample);
        let expected = format!("{:08x}", ((hash >> 32) ^ hash) as u32);
        assert_eq!(short_hash(sample), expected);
    }

    assert!(is_rtl_locale("\u{3000}ar_EG\u{00a0}"));
    assert!(is_rtl_locale("uz_ARAB"));
    assert!(is_rtl_locale("ar-1234"));
    assert!(is_rtl_locale("ar--EG"));
    assert!(!is_rtl_locale("ku-LATN"));
    assert!(!is_rtl_locale("   "));
    assert!(!is_rtl_locale("---"));
}

#[test]
fn rtl_locale_sets_match_clever_i18n_canonical_definition() {
    // Previously drifted languages excluded by clever-i18n (default Latin/mixed unless explicit RTL script)
    for non_rtl_language in ["ku", "ha", "khw", "ks", "pbt"] {
        assert!(
            !is_rtl_locale(non_rtl_language),
            "expected `{non_rtl_language}` to be LTR per clever-i18n"
        );
    }
    // Explicit RTL script overrides still return RTL
    assert!(is_rtl_locale("ku-Arab"));
    assert!(is_rtl_locale("ha-Arab"));
    assert!(!is_rtl_locale("ar-Latn"));

    // All 20 canonical RTL languages from clever-i18n/runtime/src/locale.clvr
    for rtl_language in [
        "ar", "he", "iw", "fa", "ur", "ps", "sd", "yi", "ji", "ug", "dv", "syr", "ckb", "azb",
        "glk", "mzn", "nqo", "pnb", "prs", "arc",
    ] {
        assert!(
            is_rtl_locale(rtl_language),
            "expected `{rtl_language}` to be RTL per clever-i18n"
        );
    }

    // All 12 canonical RTL scripts from clever-i18n/runtime/src/locale.clvr (including Tfng and Yezi)
    for rtl_script in [
        "Arab", "Hebr", "Syrc", "Thaa", "Nkoo", "Adlm", "Tfng", "Mend", "Rohg", "Samr", "Mand",
        "Yezi",
    ] {
        let locale = format!("zh-{rtl_script}");
        assert!(
            is_rtl_locale(&locale),
            "expected `{locale}` to be RTL per clever-i18n"
        );
    }
    assert!(is_rtl_locale("ber-Tfng"));
    assert!(is_rtl_locale("zgh-Tfng"));
    assert!(is_rtl_locale("zh-Yezi"));
    // Bare 4-letter script code without a primary language subtag is not a language subtag
    assert!(!is_rtl_locale("tfng"));
}

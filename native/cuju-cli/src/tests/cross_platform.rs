//! Wave 3-B cross-platform CLI tests:
//! - `--target` parsing parity across all 7 targets (`native`, `linux`, `windows`, `macos`,
//!   `android`, `ios`, `web`) and invalid target rejection
//! - Platform packaging & scaffold generators (Windows, macOS, Android, iOS), strict XML/plist
//!   well-formedness + `xmllint --noout`, POSIX `bash -n` + zero unescaped backticks in double
//!   quotes, PowerShell `param(...)` placement, baked canonical roots, `cuju_host_abi` SSOT
//!   alignment, and Android JNI method name + parameter signature parity with
//!   `native/cuju-android/src/platform.rs`
//! - Web `index.html` mobile viewport & `--cuju-safe-area-inset-*` CSS hardening
//! - Pure cross-platform `cuju doctor` readiness evaluation, NDK numeric version sorting, & report
//!   formatting

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::{BuildArgs, BuildTarget, CliCommand, DevArgs, parse_args};
use crate::codegen::detect_cuju_repo_root;
use crate::commands::{
    ALL_KNOWN_RUST_TARGETS, CrossPlatformEnvironmentSnapshot, HostOperatingSystem,
    LinuxStagedPackage, PackageHostLinkage, ResolvedScriptRoots, TargetReadiness,
    build_cross_platform_checks, cmd_build, cmd_dev, evaluate_cross_platform_readiness,
    format_platform_readiness_section, parse_rustup_installed_targets, render_linux_build_script,
    render_linux_package_manifest_json, render_posix_script_root_preamble,
    render_windows_build_script, resolve_script_roots_with_repo_fallback,
    select_latest_ndk_version_directory,
};
use crate::error::CliError;
use crate::i18n_tool::find_executable_in_path;
use crate::manifest::{CleverManifest, CujuManifest};
use crate::web_build::render_index_html_from_config;

use super::support::{make_temp_dir, write_executable_script};

fn create_minimal_project(
    root: &Path,
    app_name: &str,
    app_id: &str,
    title: &str,
    version: &str,
    allow_network: bool,
) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("assets/icons")).unwrap();
    fs::write(root.join("assets/icons/logo.svg"), b"<svg/>").unwrap();
    fs::write(
        root.join("src/main.clvr"),
        "package demo_app\nfun main(): U8 = 0u8\n",
    )
    .unwrap();
    fs::write(
        root.join("clever.toml"),
        "[package]\nname = \"demo_app\"\n\n[deps]\ncuju = { path = \".\" }\n",
    )
    .unwrap();
    let escaped_name = crate::i18n_tool::escape_toml_string(app_name);
    let escaped_app_id = crate::i18n_tool::escape_toml_string(app_id);
    let escaped_title = crate::i18n_tool::escape_toml_string(title);
    let escaped_version = crate::i18n_tool::escape_toml_string(version);
    fs::write(
        root.join("cuju.toml"),
        format!(
            "[app]\nname = \"{escaped_name}\"\napp_id = \"{escaped_app_id}\"\nversion = \"{escaped_version}\"\ntitle = \"{escaped_title}\"\n\n[permissions]\nnetwork = {allow_network}\n"
        ),
    )
    .unwrap();
}

/// Strict XML 1.0 well-formedness validator verifying:
/// - Leading `<?xml ...?>` declaration
/// - Zero `--` sequences inside `<!-- ... -->` XML comments
/// - Properly closed comments, DOCTYPEs, processing instructions, and quoted attributes
/// - No raw unescaped `&` outside entity references in text or attribute values
/// - Balanced tag stack with a single root element
/// - Also runs `xmllint --noout` when `xmllint` is installed on `PATH`.
fn assert_strict_xml_well_formed(label: &str, path: &Path) {
    let content = fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("failed to read {label} ({}): {error}", path.display()));
    assert!(
        content.trim_start().starts_with("<?xml "),
        "{label} must begin with an XML declaration"
    );

    let bytes = content.as_bytes();
    let mut index = 0usize;
    let mut tag_stack: Vec<String> = Vec::new();
    let mut root_elements_closed = 0usize;

    while index < bytes.len() {
        if bytes[index] == b'<' {
            if content[index..].starts_with("<!--") {
                let comment_start = index + 4;
                let end_relative = content[comment_start..]
                    .find("-->")
                    .unwrap_or_else(|| panic!("{label}: unterminated XML comment at byte {index}"));
                let comment_body = &content[comment_start..comment_start + end_relative];
                assert!(
                    !comment_body.contains("--"),
                    "{label}: illegal `--` inside XML comment: `<!--{comment_body}-->`"
                );
                assert!(
                    !comment_body.ends_with('-'),
                    "{label}: XML comment body must not end with `-`: `<!--{comment_body}-->`"
                );
                index = comment_start + end_relative + 3;
            } else if content[index..].starts_with("<?") {
                let end_relative = content[index + 2..].find("?>").unwrap_or_else(|| {
                    panic!("{label}: unterminated XML processing instruction at byte {index}")
                });
                index = index + 2 + end_relative + 2;
            } else if content[index..].starts_with("<!DOCTYPE") {
                let end_relative = content[index + 2..]
                    .find('>')
                    .unwrap_or_else(|| panic!("{label}: unterminated XML DOCTYPE at byte {index}"));
                index = index + 2 + end_relative + 1;
            } else if content[index..].starts_with("</") {
                let end_relative = content[index + 2..]
                    .find('>')
                    .unwrap_or_else(|| panic!("{label}: unterminated closing tag at byte {index}"));
                let closing_name = content[index + 2..index + 2 + end_relative].trim();
                let opened = tag_stack.pop().unwrap_or_else(|| {
                    panic!("{label}: unexpected closing tag </{closing_name}> with empty stack")
                });
                assert_eq!(
                    opened, closing_name,
                    "{label}: mismatched XML tag <{opened}> vs </{closing_name}>"
                );
                if tag_stack.is_empty() {
                    root_elements_closed += 1;
                }
                index = index + 2 + end_relative + 1;
            } else {
                // Opening or self-closing tag
                let mut cursor = index + 1;
                let name_start = cursor;
                while cursor < bytes.len()
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'>'
                    && bytes[cursor] != b'/'
                {
                    cursor += 1;
                }
                let tag_name = &content[name_start..cursor];
                assert!(
                    !tag_name.is_empty(),
                    "{label}: empty XML tag name at byte {index}"
                );

                // Parse attributes until `>` or `/>`
                let mut self_closing = false;
                while cursor < bytes.len() {
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if cursor < bytes.len() && bytes[cursor] == b'>' {
                        cursor += 1;
                        break;
                    }
                    if content[cursor..].starts_with("/>") {
                        self_closing = true;
                        cursor += 2;
                        break;
                    }
                    // Attribute name
                    let attribute_start = cursor;
                    while cursor < bytes.len()
                        && bytes[cursor] != b'='
                        && !bytes[cursor].is_ascii_whitespace()
                        && bytes[cursor] != b'>'
                    {
                        cursor += 1;
                    }
                    assert!(
                        cursor > attribute_start,
                        "{label}: invalid attribute inside <{tag_name}> at byte {cursor}"
                    );
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    assert_eq!(
                        bytes.get(cursor).copied(),
                        Some(b'='),
                        "{label}: expected `=` in attribute of <{tag_name}>"
                    );
                    cursor += 1;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    let quote = bytes.get(cursor).copied().unwrap_or_else(|| {
                        panic!("{label}: missing opening quote in <{tag_name}>")
                    });
                    assert!(
                        quote == b'"' || quote == b'\'',
                        "{label}: attribute value must be quoted in <{tag_name}>"
                    );
                    cursor += 1;
                    let value_start = cursor;
                    while cursor < bytes.len() && bytes[cursor] != quote {
                        assert_ne!(
                            bytes[cursor], b'<',
                            "{label}: unescaped `<` inside attribute value of <{tag_name}>"
                        );
                        cursor += 1;
                    }
                    assert_eq!(
                        bytes.get(cursor).copied(),
                        Some(quote),
                        "{label}: unterminated attribute value in <{tag_name}>"
                    );
                    assert_xml_entities_valid(label, &content[value_start..cursor]);
                    cursor += 1;
                }

                if self_closing {
                    if tag_stack.is_empty() {
                        root_elements_closed += 1;
                    }
                } else {
                    tag_stack.push(tag_name.to_owned());
                }
                index = cursor;
            }
        } else {
            let text_start = index;
            while index < bytes.len() && bytes[index] != b'<' {
                index += 1;
            }
            assert_xml_entities_valid(label, &content[text_start..index]);
        }
    }

    assert!(
        tag_stack.is_empty(),
        "{label}: unclosed XML tags remaining: {tag_stack:?}"
    );
    assert_eq!(
        root_elements_closed, 1,
        "{label}: XML document must have exactly 1 root element"
    );

    if let Some(xmllint_path) =
        find_executable_in_path("xmllint", std::env::var_os("PATH").as_deref())
    {
        let output = Command::new(xmllint_path)
            .args(["--noout"])
            .arg(path)
            .output()
            .expect("invoke xmllint --noout");
        assert!(
            output.status.success(),
            "xmllint --noout failed for {label} ({}):\n{}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn assert_xml_entities_valid(label: &str, text: &str) {
    let mut remaining = text;
    while let Some(ampersand_index) = remaining.find('&') {
        let after = &remaining[ampersand_index + 1..];
        let semicolon_index = after.find(';').unwrap_or_else(|| {
            panic!("{label}: unescaped `&` without terminating `;` in `{text}`")
        });
        let entity = &after[..semicolon_index];
        let valid_named = matches!(entity, "amp" | "lt" | "gt" | "quot" | "apos");
        let valid_numeric = entity.strip_prefix("#x").is_some_and(|hex_digits| {
            !hex_digits.is_empty() && hex_digits.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) || entity.strip_prefix('#').is_some_and(|decimal_digits| {
            !decimal_digits.is_empty() && decimal_digits.bytes().all(|byte| byte.is_ascii_digit())
        });
        assert!(
            valid_named || valid_numeric,
            "{label}: invalid XML entity `&{entity};` in `{text}`"
        );
        remaining = &after[semicolon_index + 1..];
    }
}

/// Validates a generated POSIX shell script with `bash -n` and asserts zero unescaped backticks
/// inside double-quoted strings (preventing accidental command substitution in `echo "..."` etc.).
fn assert_valid_shell_script(label: &str, script_path: &Path) {
    let content = fs::read_to_string(script_path)
        .unwrap_or_else(|error| panic!("failed to read {label}: {error}"));
    assert!(
        content.starts_with("#!/usr/bin/env bash\n"),
        "{label} must start with bash shebang"
    );

    // Scan double-quoted strings outside comments and single-quoted strings for unescaped backticks
    let bytes = content.as_bytes();
    let mut index = 0usize;
    let mut in_single_quote = false;
    let mut in_double_quote = false;
    let mut line_number = 1usize;
    let mut at_token_start = true;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'\n' {
            line_number += 1;
            at_token_start = true;
            index += 1;
            continue;
        }
        if !in_single_quote && !in_double_quote {
            if byte == b'#' && at_token_start {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                continue;
            }
            if byte == b'\'' {
                in_single_quote = true;
                at_token_start = false;
            } else if byte == b'"' {
                in_double_quote = true;
                at_token_start = false;
            } else if byte == b'\\' && index + 1 < bytes.len() {
                at_token_start = false;
                index += 1;
            } else {
                at_token_start = byte.is_ascii_whitespace() || matches!(byte, b';' | b'|' | b'&');
            }
        } else if in_single_quote {
            if byte == b'\'' {
                in_single_quote = false;
            }
        } else if in_double_quote {
            if byte == b'\\' && index + 1 < bytes.len() {
                index += 1;
            } else if byte == b'"' {
                in_double_quote = false;
            } else if byte == b'`' {
                panic!(
                    "{label}: unescaped backtick inside double-quoted string on line {line_number}"
                );
            }
        }
        index += 1;
    }
    assert!(
        !in_single_quote && !in_double_quote,
        "{label}: unterminated quote in shell script"
    );

    if let Some(bash_path) = find_executable_in_path("bash", std::env::var_os("PATH").as_deref()) {
        let output = Command::new(bash_path)
            .args(["-n"])
            .arg(script_path)
            .output()
            .expect("invoke bash -n");
        assert!(
            output.status.success(),
            "bash -n failed for {label} ({}):\n{}",
            script_path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// Syntax- and type-checks generated `cuju_app_jni.c` using `clang -fsyntax-only -Wall -Wextra -Werror`
/// against minimal Android NDK / JNI stub headers when `clang` is available on `PATH`.
fn assert_valid_android_app_jni_c_syntax(source_path: &Path, scratch_root: &Path) {
    let Some(clang_path) = find_executable_in_path("clang", std::env::var_os("PATH").as_deref())
    else {
        return;
    };

    let stub_include_directory = scratch_root.join("android_ndk_stubs");
    let android_header_directory = stub_include_directory.join("android");
    fs::create_dir_all(&android_header_directory).expect("create stub header directory");
    fs::write(
        stub_include_directory.join("jni.h"),
        r#"#ifndef CUJU_STUB_JNI_H
#define CUJU_STUB_JNI_H
#define JNIEXPORT
#define JNICALL
typedef unsigned char jboolean;
typedef void *jobject;
typedef void *jstring;
struct JNINativeInterface_;
typedef const struct JNINativeInterface_ *JNIEnv;
struct JNINativeInterface_ {
    const char *(*GetStringUTFChars)(JNIEnv *, jstring, jboolean *);
    void (*ReleaseStringUTFChars)(JNIEnv *, jstring, const char *);
};
#endif
"#,
    )
    .expect("write jni.h stub");
    fs::write(
        android_header_directory.join("looper.h"),
        r#"#ifndef CUJU_STUB_ANDROID_LOOPER_H
#define CUJU_STUB_ANDROID_LOOPER_H
#define ALOOPER_PREPARE_ALLOW_NON_CALLBACKS (1 << 0)
struct ALooper;
typedef struct ALooper ALooper;
ALooper *ALooper_prepare(int options);
#endif
"#,
    )
    .expect("write android/looper.h stub");
    fs::write(
        android_header_directory.join("log.h"),
        r#"#ifndef CUJU_STUB_ANDROID_LOG_H
#define CUJU_STUB_ANDROID_LOG_H
typedef enum android_LogPriority {
    ANDROID_LOG_WARN = 5,
    ANDROID_LOG_ERROR = 6
} android_LogPriority;
int __android_log_print(int priority, const char *tag, const char *format, ...);
#endif
"#,
    )
    .expect("write android/log.h stub");

    let output = Command::new(clang_path)
        .args(["-fsyntax-only", "-Wall", "-Wextra", "-Werror", "-I"])
        .arg(&stub_include_directory)
        .arg(source_path)
        .output()
        .expect("invoke clang -fsyntax-only");
    assert!(
        output.status.success(),
        "clang -fsyntax-only failed for {}:\n{}",
        source_path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn canonical_rust_jni_parameter_type(raw_rust_type: &str) -> &'static str {
    let trimmed = raw_rust_type.trim();
    match trimmed {
        "jint" | "abi::jint" => "int",
        "jlong" | "abi::jlong" => "long",
        "jfloat" | "abi::jfloat" => "float",
        "jboolean" | "abi::jboolean" => "boolean",
        "jstring" | "abi::jstring" => "String",
        "jobject" | "abi::jobject" => "object",
        other => panic!("unexpected Rust JNI parameter type `{other}`"),
    }
}

fn canonical_java_jni_parameter_type(raw_java_type: &str) -> &'static str {
    match raw_java_type.trim() {
        "int" => "int",
        "long" => "long",
        "float" => "float",
        "boolean" => "boolean",
        "String" => "String",
        "Surface" => "object",
        other => panic!("unexpected Java JNI parameter type `{other}`"),
    }
}

fn parse_rust_android_jni_signatures(source: &str) -> BTreeMap<String, Vec<&'static str>> {
    let mut signatures = BTreeMap::new();
    let prefix = "pub unsafe extern \"C\" fn Java_org_cuju_CujuActivity_";
    let mut search_offset = 0usize;
    while let Some(relative_position) = source[search_offset..].find(prefix) {
        let signature_start = search_offset + relative_position + prefix.len();
        let open_paren = source[signature_start..]
            .find('(')
            .expect("JNI fn opening paren")
            + signature_start;
        let close_paren = source[open_paren + 1..]
            .find(')')
            .expect("JNI fn closing paren")
            + open_paren
            + 1;
        let method_name = source[signature_start..open_paren].trim().to_owned();
        let parameter_block = &source[open_paren + 1..close_paren];
        let parameters: Vec<&'static str> = parameter_block
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .skip(2) // Skip `JNIEnv` and `jobject` (`Activity`)
            .map(|parameter| {
                let (_, parameter_type) = parameter
                    .split_once(':')
                    .expect("Rust JNI parameter must have `name: Type`");
                canonical_rust_jni_parameter_type(parameter_type)
            })
            .collect();
        signatures.insert(method_name, parameters);
        search_offset = close_paren + 1;
    }
    signatures
}

fn parse_java_android_jni_signatures(source: &str) -> BTreeMap<String, Vec<&'static str>> {
    let mut signatures = BTreeMap::new();
    let prefix = "private native void ";
    let mut search_offset = 0usize;
    while let Some(relative_position) = source[search_offset..].find(prefix) {
        let signature_start = search_offset + relative_position + prefix.len();
        let open_paren = source[signature_start..]
            .find('(')
            .expect("Java native opening paren")
            + signature_start;
        let close_paren = source[open_paren + 1..]
            .find(')')
            .expect("Java native closing paren")
            + open_paren
            + 1;
        let method_name = source[signature_start..open_paren].trim().to_owned();
        let parameter_block = &source[open_paren + 1..close_paren];
        let parameters: Vec<&'static str> = parameter_block
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(|parameter| {
                let java_type = parameter
                    .split_whitespace()
                    .next()
                    .expect("Java JNI parameter type");
                canonical_java_jni_parameter_type(java_type)
            })
            .collect();
        signatures.insert(method_name, parameters);
        search_offset = close_paren + 1;
    }
    signatures
}

#[test]
fn cli_parser_supports_all_seven_targets_and_rejects_invalid_targets() {
    let expected_targets = [
        ("native", BuildTarget::Native),
        ("linux", BuildTarget::Linux),
        ("windows", BuildTarget::Windows),
        ("macos", BuildTarget::Macos),
        ("android", BuildTarget::Android),
        ("ios", BuildTarget::Ios),
        ("web", BuildTarget::Web),
    ];

    assert_eq!(expected_targets.len(), BuildTarget::ALL.len());

    // Single source of truth: BuildTarget::rust_target_triples() covers ALL_KNOWN_RUST_TARGETS
    let mut combined_triples: Vec<&str> = Vec::new();
    for target in [
        BuildTarget::Linux,
        BuildTarget::Windows,
        BuildTarget::Macos,
        BuildTarget::Android,
        BuildTarget::Ios,
        BuildTarget::Web,
    ] {
        combined_triples.extend_from_slice(target.rust_target_triples());
    }
    assert_eq!(combined_triples.as_slice(), &ALL_KNOWN_RUST_TARGETS);

    for (raw_target, expected) in expected_targets {
        assert_eq!(expected.as_str(), raw_target);
        assert_eq!(expected.to_string(), raw_target);

        let build_separate = parse_args(["build", "./proj", "--target", raw_target]).unwrap();
        assert_eq!(
            build_separate,
            CliCommand::Build(BuildArgs {
                project_directory: PathBuf::from("./proj"),
                target: expected,
                release: false,
                output_directory: None,
            })
        );

        let build_inline =
            parse_args(["build", &format!("--target={raw_target}"), "--release"]).unwrap();
        assert_eq!(
            build_inline,
            CliCommand::Build(BuildArgs {
                project_directory: PathBuf::from("."),
                target: expected,
                release: true,
                output_directory: None,
            })
        );

        let dev_command = parse_args(["dev", "./proj", "--target", raw_target]).unwrap();
        assert_eq!(
            dev_command,
            CliCommand::Dev(DevArgs {
                project_directory: PathBuf::from("./proj"),
                target: expected,
                ..DevArgs::default()
            })
        );
    }

    for invalid_target in ["win32", "darwin", "fuchsia", "wasm", "LINUX", "Web", ""] {
        let build_error = parse_args(["build", "--target", invalid_target]).expect_err(&format!(
            "expected invalid target `{invalid_target}` to fail"
        ));
        assert!(matches!(build_error, CliError::Usage(_)));

        let dev_error = parse_args(["dev", "--target", invalid_target]).expect_err(&format!(
            "expected invalid dev target `{invalid_target}` to fail"
        ));
        assert!(matches!(dev_error, CliError::Usage(_)));
    }
}

#[test]
fn dev_rejects_non_host_mobile_targets_with_helpful_error() {
    let temporary_directory = make_temp_dir("dev_non_host_target");
    let project_directory = temporary_directory.0.join("proj");
    create_minimal_project(
        &project_directory,
        "demo-app",
        "org.example.demo",
        "Demo App",
        "1.0.0",
        false,
    );

    for target in [BuildTarget::Android, BuildTarget::Ios] {
        let error = cmd_dev(&DevArgs {
            project_directory: project_directory.clone(),
            target,
            ..DevArgs::default()
        })
        .expect_err("non-host mobile target must not execute directly in cuju dev");
        let message = error.to_string();
        assert!(
            message.contains(&format!("cuju build --target {}", target.as_str())),
            "expected build hint in error message, got: {message}"
        );
    }
}

#[test]
fn windows_packaging_generates_escaped_manifest_json_and_valid_powershell_script() {
    let temporary_directory = make_temp_dir("pkg_windows");
    let project_directory = temporary_directory.0.join("proj");
    let custom_out_directory = temporary_directory.0.join("external_out/windows_stage");
    create_minimal_project(
        &project_directory,
        "My Tricky-App <1> \"Quotes\" & 'Single'",
        "org.example.tricky_app",
        "My & \"Great\" <Windows> 'App'",
        "2.4.7-beta.1",
        false,
    );

    let summary = cmd_build(&BuildArgs {
        project_directory: project_directory.clone(),
        target: BuildTarget::Windows,
        release: true,
        output_directory: Some(custom_out_directory.clone()),
    })
    .expect("cuju build --target windows must succeed");

    let canonical_project = fs::canonicalize(&project_directory).unwrap();
    let expected_native_root = fs::canonicalize(detect_cuju_repo_root().unwrap().join("native"))
        .expect("cuju native root");

    assert_eq!(summary.target, BuildTarget::Windows);
    assert_eq!(summary.output_directory, custom_out_directory);
    assert_eq!(summary.asset_count, 1);

    let package = summary
        .platform_package
        .as_ref()
        .expect("windows platform package summary");
    assert_eq!(package.target, BuildTarget::Windows);
    assert_eq!(
        package.target_triple,
        BuildTarget::Windows.primary_rust_target_triple()
    );
    assert_eq!(
        package.host_linkage,
        PackageHostLinkage::DynamicHost {
            host_library_name: cuju_host_abi::host_library_name_for_os("windows")
                .unwrap()
                .to_owned(),
            bridge_library_name: cuju_host_abi::host_bridge_library_name_for_os("windows")
                .unwrap()
                .to_owned(),
        }
    );

    let executable_stem =
        crate::manifest::sanitize_clever_package_name("My Tricky-App <1> \"Quotes\" & 'Single'");
    let manifest_path = summary
        .output_directory
        .join(format!("{executable_stem}.exe.manifest"));
    assert_strict_xml_well_formed("Windows .exe.manifest", &manifest_path);
    let manifest_xml = fs::read_to_string(&manifest_path).expect("read Windows .exe.manifest");
    assert!(manifest_xml.contains("version=\"2.4.7.0\""));
    assert!(manifest_xml.contains("PerMonitorV2"));
    assert!(manifest_xml.contains("<longPathAware xmlns=\"http://schemas.microsoft.com/SMI/2016/WindowsSettings\">true</longPathAware>"));
    assert!(manifest_xml.contains("{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"));
    assert!(manifest_xml.contains("<activeCodePage xmlns=\"http://schemas.microsoft.com/SMI/2019/WindowsSettings\">UTF-8</activeCodePage>"));
    assert!(manifest_xml.contains(
        "<description>My &amp; &quot;Great&quot; &lt;Windows&gt; &apos;App&apos;</description>"
    ));

    let package_manifest_json =
        fs::read_to_string(summary.output_directory.join("package_manifest.json"))
            .expect("read package_manifest.json");
    assert!(package_manifest_json.contains("\"target_triple\": \"x86_64-pc-windows-msvc\""));
    assert!(package_manifest_json.contains(&format!(
        "\"host_library\": \"{}\"",
        cuju_host_abi::host_library_name_for_os("windows").unwrap()
    )));
    assert!(package_manifest_json.contains(&format!(
        "\"host_bridge_library\": \"{}\"",
        cuju_host_abi::host_bridge_library_name_for_os("windows").unwrap()
    )));
    assert!(package_manifest_json.contains("\\\"Great\\\""));

    let powershell_script = fs::read_to_string(summary.output_directory.join("build_windows.ps1"))
        .expect("read build_windows.ps1");
    // PowerShell grammar: `param(` must be the very first executable statement (only comments before it)
    let param_index = powershell_script
        .find("param(")
        .expect("build_windows.ps1 must contain param(");
    let error_action_index = powershell_script
        .find("$ErrorActionPreference")
        .expect("build_windows.ps1 must set $ErrorActionPreference");
    assert!(
        param_index < error_action_index,
        "param(...) must precede $ErrorActionPreference in build_windows.ps1"
    );
    for line in powershell_script[..param_index].lines() {
        let trimmed = line.trim();
        assert!(
            trimmed.is_empty() || trimmed.starts_with('#'),
            "only comments may precede param(...) in build_windows.ps1, found: {trimmed:?}"
        );
    }

    // Baked canonical project_root & cuju_native_root defaults (never guessing `..\..` or `Join-Path $ProjectRoot 'native'`)
    assert!(powershell_script.contains(&canonical_project.to_string_lossy().into_owned()));
    assert!(powershell_script.contains(&expected_native_root.to_string_lossy().into_owned()));
    assert!(!powershell_script.contains("Join-Path $PSScriptRoot '..\\..'"));
    assert!(!powershell_script.contains("Join-Path $ProjectRoot 'native'"));
    assert!(powershell_script.contains("x86_64-pc-windows-msvc"));
    assert!(
        powershell_script.contains(cuju_host_abi::host_library_name_for_os("windows").unwrap())
    );
    assert!(
        powershell_script
            .contains(cuju_host_abi::host_bridge_library_name_for_os("windows").unwrap())
    );
    assert!(
        summary
            .output_directory
            .join("assets/icons/logo.svg")
            .is_file()
    );
    assert!(summary.assets_manifest.is_file());
}

#[test]
fn macos_packaging_generates_app_bundle_plist_and_valid_staging_script() {
    let temporary_directory = make_temp_dir("pkg_macos");
    let project_directory = temporary_directory.0.join("proj");
    let custom_out_directory = temporary_directory.0.join("external_out/macos_stage");
    create_minimal_project(
        &project_directory,
        "Space & Hyphen-App <\"2\">",
        "org.example.space_app",
        "Space & \"macOS\" <App>",
        "1.5.0-beta.2+build.9",
        false,
    );

    let summary = cmd_build(&BuildArgs {
        project_directory: project_directory.clone(),
        target: BuildTarget::Macos,
        release: false,
        output_directory: Some(custom_out_directory.clone()),
    })
    .expect("cuju build --target macos must succeed");

    let canonical_project = fs::canonicalize(&project_directory).unwrap();
    let expected_native_root = fs::canonicalize(detect_cuju_repo_root().unwrap().join("native"))
        .expect("cuju native root");

    assert_eq!(summary.target, BuildTarget::Macos);
    assert_eq!(summary.output_directory, custom_out_directory);
    let package = summary
        .platform_package
        .as_ref()
        .expect("macos platform package summary");
    assert_eq!(
        package.target_triple,
        BuildTarget::Macos.primary_rust_target_triple()
    );
    assert_eq!(
        package.host_linkage,
        PackageHostLinkage::DynamicHost {
            host_library_name: cuju_host_abi::host_library_name_for_os("macos")
                .unwrap()
                .to_owned(),
            bridge_library_name: cuju_host_abi::host_bridge_library_name_for_os("macos")
                .unwrap()
                .to_owned(),
        }
    );

    // Bundle filename is strictly sanitized (no spaces, quotes, angle brackets, or path separators)
    let app_bundle_directory = summary.output_directory.join("Space_Hyphen-App_2.app");
    assert!(app_bundle_directory.join("Contents/MacOS").is_dir());
    assert!(app_bundle_directory.join("Contents/Frameworks").is_dir());
    assert!(
        app_bundle_directory
            .join("Contents/Resources/assets/icons/logo.svg")
            .is_file()
    );

    let info_plist_path = app_bundle_directory.join("Contents/Info.plist");
    assert_strict_xml_well_formed("macOS Info.plist", &info_plist_path);
    let info_plist = fs::read_to_string(&info_plist_path).expect("Info.plist");
    assert!(info_plist.contains("<key>CFBundleName</key>"));
    assert!(
        info_plist
            .contains("<key>CFBundleIdentifier</key>\n  <string>org.example.space-app</string>")
    );
    assert!(info_plist.contains("<key>CFBundleDisplayName</key>\n  <string>Space &amp; &quot;macOS&quot; &lt;App&gt;</string>"));
    // CFBundleVersion strips SemVer prerelease/build metadata while CFBundleShortVersionString keeps it
    assert!(info_plist.contains("<key>CFBundleVersion</key>\n  <string>1.5.0</string>"));
    assert!(info_plist.contains(
        "<key>CFBundleShortVersionString</key>\n  <string>1.5.0-beta.2+build.9</string>"
    ));
    assert!(info_plist.contains("<key>CFBundleExecutable</key>"));
    assert!(info_plist.contains("<key>CFBundlePackageType</key>\n  <string>APPL</string>"));
    assert!(info_plist.contains("<key>NSHighResolutionCapable</key>\n  <true/>"));
    assert!(info_plist.contains("<key>LSMinimumSystemVersion</key>\n  <string>12.0</string>"));
    assert!(info_plist.contains("<key>NSSupportsAutomaticGraphicsSwitching</key>\n  <true/>"));

    let package_manifest_json =
        fs::read_to_string(summary.output_directory.join("package_manifest.json"))
            .expect("package_manifest.json");
    assert!(package_manifest_json.contains("<exe_dir>/../Frameworks/libcuju_host.dylib"));
    assert!(package_manifest_json.contains("@executable_path/../Frameworks"));
    assert!(package_manifest_json.contains(cuju_host_abi::CUJU_HOST_LIB_ENV));
    assert!(package_manifest_json.contains("x86_64-apple-darwin"));

    let macos_script_path = summary.output_directory.join("build_macos.sh");
    assert_valid_shell_script("build_macos.sh", &macos_script_path);
    let macos_script = fs::read_to_string(&macos_script_path).expect("build_macos.sh");
    assert!(macos_script.contains(cuju_host_abi::host_library_name_for_os("macos").unwrap()));
    assert!(
        macos_script.contains(cuju_host_abi::host_bridge_library_name_for_os("macos").unwrap())
    );
    assert!(macos_script.contains("aarch64-apple-darwin"));
    assert!(macos_script.contains("MACOS_RUST_TARGET"));
    assert!(macos_script.contains("x86_64-apple-darwin"));
    assert!(macos_script.contains("<exe_dir>/../Frameworks/libcuju_host.dylib"));
    assert!(
        macos_script.contains("install_name_tool -add_rpath \"@executable_path/../Frameworks\"")
    );
    assert!(macos_script.contains(cuju_host_abi::CUJU_HOST_LIB_ENV));
    assert!(macos_script.contains(&canonical_project.to_string_lossy().into_owned()));
    assert!(macos_script.contains(&expected_native_root.to_string_lossy().into_owned()));
    assert!(!macos_script.contains("$SCRIPT_DIRECTORY/../.."));
    assert!(!macos_script.contains("$PROJECT_ROOT/native"));
}

#[test]
fn android_packaging_generates_valid_gradle_manifest_script_and_exact_jni_signatures() {
    let temporary_directory = make_temp_dir("pkg_android");
    let project_directory = temporary_directory.0.join("proj");
    let custom_out_directory = temporary_directory.0.join("external_out/android_stage");
    // Use tricky name with spaces, hyphens, quotes, `$`, `<>&`, and a Java keyword segment in app_id
    create_minimal_project(
        &project_directory,
        "Demo $App \"<Android>\" - 1",
        "org.example.class.demo_app",
        "Android & \"Demo\" <App>",
        "3.2.1",
        true,
    );

    let summary = cmd_build(&BuildArgs {
        project_directory: project_directory.clone(),
        target: BuildTarget::Android,
        release: true,
        output_directory: Some(custom_out_directory.clone()),
    })
    .expect("cuju build --target android must succeed");

    let canonical_project = fs::canonicalize(&project_directory).unwrap();
    let expected_native_root = fs::canonicalize(detect_cuju_repo_root().unwrap().join("native"))
        .expect("cuju native root");

    assert_eq!(summary.target, BuildTarget::Android);
    assert_eq!(summary.output_directory, custom_out_directory);
    let package = summary
        .platform_package
        .as_ref()
        .expect("android platform package summary");
    assert_eq!(
        package.host_linkage,
        PackageHostLinkage::DynamicHost {
            host_library_name: cuju_host_abi::host_library_name_for_os("android")
                .unwrap()
                .to_owned(),
            bridge_library_name: cuju_host_abi::host_bridge_library_name_for_os("android")
                .unwrap()
                .to_owned(),
        }
    );

    // Gradle files & AGP 8 compatibility
    let gradle_properties =
        fs::read_to_string(summary.output_directory.join("gradle.properties")).unwrap();
    assert!(gradle_properties.contains("android.useAndroidX=true"));
    assert!(gradle_properties.contains("org.gradle.jvmargs=-Xmx2048m"));

    let settings_gradle =
        fs::read_to_string(summary.output_directory.join("settings.gradle.kts")).unwrap();
    assert!(settings_gradle.contains("include(\":app\")"));
    assert!(!settings_gradle.contains("$App"));

    let app_gradle =
        fs::read_to_string(summary.output_directory.join("app/build.gradle.kts")).unwrap();
    // Java keyword `class` is safely rewritten to `class_app`
    assert!(app_gradle.contains("applicationId = \"org.example.class_app.demo_app\""));
    assert!(app_gradle.contains("minSdk = 26"));
    assert!(app_gradle.contains("targetSdk = 35"));
    assert!(app_gradle.contains("abiFilters += listOf(\"arm64-v8a\", \"x86_64\")"));
    assert!(
        !app_gradle.contains("splits {"),
        "AGP 8 forbids conflicting `splits {{ abi }}` alongside `ndk.abiFilters`"
    );
    assert!(app_gradle.contains("versionCode = 30201"));
    assert!(app_gradle.contains("externalNativeBuild {"));
    assert!(app_gradle.contains("cmake {"));
    assert!(app_gradle.contains("path = file(\"src/main/cpp/CMakeLists.txt\")"));

    // Native CMake build wiring for Clever-generated `cuju_app.c` + JNI launcher `cuju_app_jni.c` + `libcuju_host_bridge.a`
    let android_bridge_library = cuju_host_abi::host_bridge_library_name_for_os("android").unwrap();
    let cmake_lists = fs::read_to_string(
        summary
            .output_directory
            .join("app/src/main/cpp/CMakeLists.txt"),
    )
    .expect("app/src/main/cpp/CMakeLists.txt");
    assert!(cmake_lists.contains("add_library(cuju_host_bridge STATIC IMPORTED)"));
    assert!(cmake_lists.contains(&format!(
        "prebuilt/${{ANDROID_ABI}}/{android_bridge_library}"
    )));
    assert!(cmake_lists.contains("add_library(cuju_app SHARED"));
    assert!(cmake_lists.contains("cuju_app.c"));
    assert!(cmake_lists.contains("cuju_app_jni.c"));
    assert!(
        !cmake_lists.contains("main=cuju_app_main"),
        "clever c --caps=host exports clever_main directly without a -Dmain rename hack"
    );
    assert!(cmake_lists.contains("find_library(ANDROID_LIB android)"));
    assert!(cmake_lists.contains("find_library(ANDROID_LOG_LIB log)"));
    assert!(cmake_lists.contains("${ANDROID_LIB}"));
    assert!(cmake_lists.contains("${ANDROID_LOG_LIB}"));
    assert!(cmake_lists.contains("cuju_host_bridge"));

    let android_app_c_stub =
        fs::read_to_string(summary.output_directory.join("app/src/main/cpp/cuju_app.c"))
            .expect("app/src/main/cpp/cuju_app.c");
    assert!(android_app_c_stub.contains("uint8_t clever_main("));

    let android_app_jni_c_path = summary
        .output_directory
        .join("app/src/main/cpp/cuju_app_jni.c");
    assert!(
        package.generated_files.contains(&android_app_jni_c_path),
        "cuju_app_jni.c must be recorded in generated_files"
    );
    let android_app_jni_c =
        fs::read_to_string(&android_app_jni_c_path).expect("app/src/main/cpp/cuju_app_jni.c");
    assert!(android_app_jni_c.contains("Java_org_cuju_CujuActivity_nativeStartCujuApp("));
    assert!(android_app_jni_c.contains("pthread_mutex_lock(&launch_mutex)"));
    assert!(android_app_jni_c.contains("launch_started == 0"));
    assert!(android_app_jni_c.contains("PTHREAD_CREATE_DETACHED"));
    assert!(android_app_jni_c.contains("ReleaseStringUTFChars"));
    assert!(android_app_jni_c.contains("ALooper_prepare(ALOOPER_PREPARE_ALLOW_NON_CALLBACKS)"));
    let setenv_index = android_app_jni_c
        .find("setenv(\"CUJU_STORAGE_DIR\"")
        .expect("cuju_app_jni.c must set CUJU_STORAGE_DIR");
    let pthread_create_index = android_app_jni_c
        .find("pthread_create(")
        .expect("cuju_app_jni.c must spawn a detached pthread");
    assert!(
        setenv_index < pthread_create_index,
        "CUJU_STORAGE_DIR must be populated before pthread_create starts concurrent threads"
    );
    let alooper_prepare_index = android_app_jni_c
        .find("ALooper_prepare(ALOOPER_PREPARE_ALLOW_NON_CALLBACKS)")
        .expect("cuju_app_jni.c must prepare ALooper");
    let clever_main_call_index = android_app_jni_c
        .find("(void)clever_main(")
        .expect("cuju_app_jni.c must invoke clever_main");
    assert!(
        alooper_prepare_index < clever_main_call_index,
        "ALooper_prepare must run before clever_main on the app thread"
    );
    assert_valid_android_app_jni_c_syntax(&android_app_jni_c_path, &temporary_directory.0);
    assert!(
        summary
            .output_directory
            .join("app/src/main/cpp/prebuilt/arm64-v8a")
            .is_dir()
    );
    assert!(
        summary
            .output_directory
            .join("app/src/main/cpp/prebuilt/x86_64")
            .is_dir()
    );

    // AndroidManifest.xml (strict XML + xmllint check catches `--` in comments!)
    let android_manifest_path = summary
        .output_directory
        .join("app/src/main/AndroidManifest.xml");
    assert_strict_xml_well_formed("AndroidManifest.xml", &android_manifest_path);
    let manifest_xml = fs::read_to_string(&android_manifest_path).unwrap();
    assert!(manifest_xml.contains("android.hardware.vulkan.version"));
    assert!(manifest_xml.contains("android.permission.INTERNET"));
    assert!(manifest_xml.contains(
        "android:configChanges=\"orientation|screenSize|screenLayout|smallestScreenSize|keyboardHidden|uiMode\""
    ));
    assert!(manifest_xml.contains("android:hardwareAccelerated=\"true\""));
    assert!(manifest_xml.contains("android:label=\"Android &amp; &quot;Demo&quot; &lt;App&gt;\""));

    // JNI directory layout & assets
    assert!(
        summary
            .output_directory
            .join("app/src/main/jniLibs/arm64-v8a")
            .is_dir()
    );
    assert!(
        summary
            .output_directory
            .join("app/src/main/jniLibs/x86_64")
            .is_dir()
    );
    assert!(
        summary
            .output_directory
            .join("app/src/main/assets/icons/logo.svg")
            .is_file()
    );

    // App package launcher Activity + base `org.cuju.CujuActivity`
    let main_activity_java = fs::read_to_string(
        summary
            .output_directory
            .join("app/src/main/java/org/example/class_app/demo_app/MainActivity.java"),
    )
    .expect("app-package MainActivity.java");
    assert!(main_activity_java.contains("package org.example.class_app.demo_app;"));
    assert!(main_activity_java.contains("extends CujuActivity"));

    let cuju_activity_java = fs::read_to_string(
        summary
            .output_directory
            .join("app/src/main/java/org/cuju/CujuActivity.java"),
    )
    .expect("org.cuju.CujuActivity.java");
    assert!(cuju_activity_java.contains("package org.cuju;"));
    let load_host_index = cuju_activity_java
        .find("System.loadLibrary(\"cuju_host\");")
        .expect("CujuActivity.java must load cuju_host");
    let load_app_index = cuju_activity_java
        .find("System.loadLibrary(\"cuju_app\");")
        .expect("CujuActivity.java must load cuju_app");
    assert!(
        load_host_index < load_app_index,
        "CujuActivity.java must load cuju_host before cuju_app"
    );
    let lifecycle_created_index = cuju_activity_java
        .find("nativeOnLifecycle(LIFECYCLE_CREATED);")
        .expect("CujuActivity.java must dispatch LIFECYCLE_CREATED");
    let after_lifecycle_created = &cuju_activity_java[lifecycle_created_index..];
    let get_files_directory_offset = after_lifecycle_created
        .find("getFilesDir()")
        .expect("CujuActivity.java must call getFilesDir() after LIFECYCLE_CREATED");
    let start_app_call_offset = after_lifecycle_created
        .find("nativeStartCujuApp(")
        .expect("CujuActivity.java must call nativeStartCujuApp after LIFECYCLE_CREATED");
    assert!(
        get_files_directory_offset < start_app_call_offset,
        "CujuActivity.java must resolve getFilesDir() before invoking nativeStartCujuApp"
    );
    assert!(cuju_activity_java.contains("SurfaceHolder.Callback"));
    assert!(cuju_activity_java.contains("WindowInsetsCompat.Type.systemBars()"));
    assert!(cuju_activity_java.contains("WindowInsetsCompat.Type.displayCutout()"));
    assert!(cuju_activity_java.contains("WindowInsetsCompat.Type.ime()"));
    assert!(cuju_activity_java.contains("MotionEvent"));
    assert!(cuju_activity_java.contains("KeyEvent"));
    assert!(cuju_activity_java.contains("setComposingText"));
    assert!(cuju_activity_java.contains("commitText"));
    assert!(cuju_activity_java.contains("cujuGetClipboardText"));
    assert!(cuju_activity_java.contains("cujuSetClipboardText"));
    assert!(cuju_activity_java.contains("cujuOpenUrl"));

    // Verify 100% parity (method names, arities, AND parameter types) with `native/cuju-android/src/platform.rs`
    // plus the `nativeStartCujuApp(String)` bootstrap implemented in `cuju_app_jni.c`!
    let repository_root = detect_cuju_repo_root().expect("cuju repository root");
    let android_platform_source =
        fs::read_to_string(repository_root.join("native/cuju-android/src/platform.rs"))
            .expect("read native/cuju-android/src/platform.rs");
    let expected_jni_signatures = parse_rust_android_jni_signatures(&android_platform_source);
    let mut generated_jni_signatures = parse_java_android_jni_signatures(&cuju_activity_java);
    assert_eq!(
        generated_jni_signatures.remove("nativeStartCujuApp"),
        Some(vec!["String"]),
        "CujuActivity.java must declare nativeStartCujuApp(String) matching cuju_app_jni.c"
    );
    assert!(
        expected_jni_signatures.len() >= 11,
        "expected >= 11 JNI entrypoints in cuju-android, found: {expected_jni_signatures:?}"
    );
    assert_eq!(
        generated_jni_signatures, expected_jni_signatures,
        "CujuActivity.java JNI method names, arities, and parameter types must match native/cuju-android/src/platform.rs exactly"
    );

    let build_script_path = summary.output_directory.join("build_android.sh");
    assert_valid_shell_script("build_android.sh", &build_script_path);
    let build_script = fs::read_to_string(&build_script_path).unwrap();
    assert!(build_script.contains(
        "cargo ndk --manifest-path \"$CUJU_NATIVE_ROOT/Cargo.toml\" -P 26 -t arm64-v8a -t x86_64"
    ));
    assert!(build_script.contains("-p cuju-host"));
    assert!(build_script.contains("cuju-host-bridge/Cargo.toml"));
    assert!(
        build_script.contains("${CARGO_TARGET_DIR:-$CUJU_NATIVE_ROOT/cuju-host-bridge/target}")
    );
    assert!(build_script.contains("aarch64-linux-android"));
    assert!(build_script.contains("x86_64-linux-android"));
    assert!(build_script.contains("app/src/main/cpp/prebuilt/"));
    assert!(build_script.contains(cuju_host_abi::host_library_name_for_os("android").unwrap()));
    assert!(build_script.contains(android_bridge_library));
    assert!(build_script.contains("clever c"));
    assert!(build_script.contains("--caps=host"));
    assert!(build_script.contains("src/main.clvr"));
    assert!(build_script.contains(&canonical_project.to_string_lossy().into_owned()));
    assert!(build_script.contains(&expected_native_root.to_string_lossy().into_owned()));
    assert!(!build_script.contains("$SCRIPT_DIRECTORY/../.."));
    assert!(!build_script.contains("$PROJECT_ROOT/native"));
}

/// Returns the brace-balanced body (excluding the outer braces) of the first Java member whose
/// declaration starts with `declaration_prefix` inside `source`.
fn java_member_body<'a>(source: &'a str, declaration_prefix: &str) -> &'a str {
    let declaration_index = source
        .find(declaration_prefix)
        .unwrap_or_else(|| panic!("Java source must declare `{declaration_prefix}`"));
    let open_brace = source[declaration_index..]
        .find('{')
        .expect("Java member opening brace")
        + declaration_index;
    let mut depth = 0usize;
    for (offset, character) in source[open_brace..].char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &source[open_brace + 1..open_brace + offset];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced braces in Java member `{declaration_prefix}`");
}

/// Drops `//` line comments so structural assertions only see executable Java code.
fn java_code_without_line_comments(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn android_activity_input_connection_forwards_ime_text_once_without_synthetic_key_events() {
    // Regression: `new BaseInputConnection(view, false)` runs in fallback mode, where
    // `commitText` / `finishComposingText` / `setComposingRegion` call `sendCurrentText()` and
    // re-send the editable text as synthetic KeyEvents. Those reach `dispatchKeyEvent` ->
    // `nativeOnKeyEvent` (which emits `TextInput` from `getUnicodeChar()`) after the same text
    // was already forwarded through `nativeOnImeCommit`, so `abc123` arrived as `aabbcc112233`
    // and shifted capitals (SHIFT+key synthetic sequences) could land out of order.
    let temporary_directory = make_temp_dir("pkg_android_ime");
    let project_directory = temporary_directory.0.join("proj");
    create_minimal_project(
        &project_directory,
        "ImeDemo",
        "org.example.ime_demo",
        "IME Demo",
        "1.0.0",
        false,
    );
    let summary = cmd_build(&BuildArgs {
        project_directory,
        target: BuildTarget::Android,
        release: false,
        output_directory: Some(temporary_directory.0.join("android_stage")),
    })
    .expect("cuju build --target android must succeed");
    let cuju_activity_java = fs::read_to_string(
        summary
            .output_directory
            .join("app/src/main/java/org/cuju/CujuActivity.java"),
    )
    .expect("org.cuju.CujuActivity.java");

    let input_connection_code = java_code_without_line_comments(java_member_body(
        &cuju_activity_java,
        "public InputConnection onCreateInputConnection(",
    ));
    let input_connection = input_connection_code.as_str();
    assert!(
        input_connection.contains("new BaseInputConnection(this, true)"),
        "InputConnection must disable BaseInputConnection fallback mode (fullEditor = true):\n{input_connection}"
    );
    assert!(
        !input_connection.contains("new BaseInputConnection(this, false)"),
        "fallback-mode BaseInputConnection re-dispatches committed text as KeyEvents"
    );
    for key_synthesis in [
        "sendKeyEvent",
        "KeyCharacterMap",
        "nativeOnKeyEvent",
        "new KeyEvent",
    ] {
        assert!(
            !input_connection.contains(key_synthesis),
            "InputConnection must not turn IME text into key events (`{key_synthesis}`)"
        );
    }

    // Composition stays a preedit until the IME commits or finishes it.
    let set_composing = java_member_body(input_connection, "public boolean setComposingText(");
    assert_eq!(set_composing.matches("nativeOnImePreedit(").count(), 1);
    assert!(set_composing.contains("super.setComposingText(text, newCursorPosition)"));
    assert!(!set_composing.contains("nativeOnImeCommit("));

    // Each commit is forwarded exactly once, then the scratch Editable is emptied so neither the
    // framework nor the IME can replay that text (no time/adjacent-string dedup involved).
    let commit = java_member_body(input_connection, "public boolean commitText(");
    assert_eq!(commit.matches("nativeOnImeCommit(").count(), 1);
    let forward_index = commit.find("nativeOnImeCommit(").unwrap();
    let super_index = commit
        .find("super.commitText(text, newCursorPosition)")
        .expect("commitText must keep framework bookkeeping via super.commitText");
    let clear_index = commit
        .find("clearForwardedEditable();")
        .expect("commitText must clear the forwarded Editable");
    assert!(forward_index < super_index && super_index < clear_index);

    // Finishing a composition commits the *native* pending preedit (single source of truth), so a
    // stale Java Editable after a native focus-switch cancel can never be re-committed.
    let finish = java_member_body(input_connection, "public boolean finishComposingText(");
    assert_eq!(finish.matches("nativeOnImeFinishComposing();").count(), 1);
    assert!(!finish.contains("nativeOnImeCommit("));
    assert!(!finish.contains("nativeOnImePreedit("));
    assert!(finish.contains("super.finishComposingText()"));
    assert!(finish.contains("clearForwardedEditable();"));
    let clear_helper = java_member_body(input_connection, "private void clearForwardedEditable(");
    assert!(clear_helper.contains("getEditable()"));
    assert!(clear_helper.contains(".clear();"));
    assert!(cuju_activity_java.contains("import android.text.Editable;"));

    // Hardware / IME-sent key events (backspace, enter, physical keyboards) keep their single
    // KeyEvent path with the printable character.
    let dispatch_key = java_member_body(
        &cuju_activity_java,
        "public boolean dispatchKeyEvent(KeyEvent keyEvent)",
    );
    assert_eq!(dispatch_key.matches("nativeOnKeyEvent(").count(), 1);
    assert!(dispatch_key.contains("keyEvent.getRepeatCount()"));
    assert!(dispatch_key.contains("keyEvent.getUnicodeChar()"));
    assert!(!dispatch_key.contains("nativeOnImeCommit("));

    let jni_signatures = parse_java_android_jni_signatures(&cuju_activity_java);
    assert_eq!(
        jni_signatures.get("nativeOnImeFinishComposing"),
        Some(&Vec::new()),
        "CujuActivity.java must declare nativeOnImeFinishComposing()"
    );
}

#[test]
fn ios_packaging_generates_valid_plist_clean_delegates_xcodegen_and_build_script() {
    let temporary_directory = make_temp_dir("pkg_ios");
    let project_directory = temporary_directory.0.join("proj");
    let custom_out_directory = temporary_directory.0.join("external_out/ios_stage");
    create_minimal_project(
        &project_directory,
        "iOS \"Demo\" & <App>-1",
        "org.example.ios_demo",
        "iOS & \"ProMotion\" <App> ??/",
        "1.2.3-rc.1+build.42",
        false,
    );

    let summary = cmd_build(&BuildArgs {
        project_directory: project_directory.clone(),
        target: BuildTarget::Ios,
        release: false,
        output_directory: Some(custom_out_directory.clone()),
    })
    .expect("cuju build --target ios must succeed");

    let canonical_project = fs::canonicalize(&project_directory).unwrap();
    let expected_native_root = fs::canonicalize(detect_cuju_repo_root().unwrap().join("native"))
        .expect("cuju native root");
    let ios_host_library = cuju_host_abi::host_library_name_for_os("ios").unwrap();
    let ios_bridge_library = cuju_host_abi::host_bridge_library_name_for_os("ios").unwrap();

    assert_eq!(summary.target, BuildTarget::Ios);
    assert_eq!(summary.output_directory, custom_out_directory);
    let package = summary
        .platform_package
        .as_ref()
        .expect("ios platform package summary");
    assert_eq!(
        package.host_linkage,
        PackageHostLinkage::DynamicHost {
            host_library_name: ios_host_library.to_owned(),
            bridge_library_name: ios_bridge_library.to_owned(),
        }
    );

    let info_plist_path = summary.output_directory.join("Info.plist");
    assert_strict_xml_well_formed("iOS Info.plist", &info_plist_path);
    let info_plist = fs::read_to_string(&info_plist_path).unwrap();
    assert!(info_plist.contains("<key>UIApplicationSceneManifest</key>"));
    assert!(
        info_plist.contains("<key>UIApplicationSupportsMultipleScenes</key>\n    <false/>"),
        "single-scene iOS scaffold must set UIApplicationSupportsMultipleScenes to false"
    );
    assert!(info_plist.contains("<key>UIWindowSceneSessionRoleApplication</key>"));
    assert!(info_plist.contains(
        "<key>UISceneDelegateClassName</key>\n          <string>CujuSceneDelegate</string>"
    ));
    assert!(info_plist.contains("<key>UILaunchScreen</key>\n  <dict/>"));
    assert!(
        !info_plist.contains("UILaunchStoryboardName"),
        "storyboard-less iOS scaffold must not reference nonexistent LaunchScreen storyboard"
    );
    assert!(info_plist.contains("<key>CADisableMinimumFrameDurationOnPhone</key>\n  <true/>"));
    assert!(
        info_plist.contains("<string>iOS &amp; &quot;ProMotion&quot; &lt;App&gt; ??/</string>")
    );
    assert!(
        info_plist
            .contains("<key>CFBundleIdentifier</key>\n  <string>org.example.ios-demo</string>")
    );
    // CFBundleVersion strips SemVer prerelease/build metadata while CFBundleShortVersionString keeps it
    assert!(info_plist.contains("<key>CFBundleVersion</key>\n  <string>1.2.3</string>"));
    assert!(
        info_plist.contains(
            "<key>CFBundleShortVersionString</key>\n  <string>1.2.3-rc.1+build.42</string>"
        )
    );

    let app_delegate_header =
        fs::read_to_string(summary.output_directory.join("Sources/CujuAppDelegate.h")).unwrap();
    assert!(app_delegate_header.contains("- (void)scheduleCleverApplicationLaunchIfNeeded;"));

    let app_delegate_source =
        fs::read_to_string(summary.output_directory.join("Sources/CujuAppDelegate.m")).unwrap();
    assert!(app_delegate_source.contains("UIApplicationMain"));
    assert!(app_delegate_source.contains("CujuSceneDelegate"));
    assert!(app_delegate_source.contains("extern uint8_t clever_main("));
    assert!(app_delegate_source.contains("clever_main("));
    assert!(app_delegate_source.contains("dispatch_once(&launchToken"));
    assert!(
        app_delegate_source.contains("performSelector:@selector(runCleverApplicationEntrypoint)")
    );
    assert!(app_delegate_source.contains("afterDelay:0.0"));
    assert!(
        !app_delegate_source.contains("dispatch_get_global_queue"),
        "CujuAppDelegate.m must never launch clever_main on a background GCD queue"
    );
    assert!(
        !app_delegate_source.contains("dispatch_async(dispatch_get_main_queue("),
        "CujuAppDelegate.m must never hold the serial main GCD queue across clever_main"
    );
    assert!(
        !app_delegate_source.contains("dispatch_get_main_queue"),
        "CujuAppDelegate.m must schedule on the main run loop rather than dispatch_get_main_queue"
    );

    let ios_app_c_stub = fs::read_to_string(summary.output_directory.join("Generated/cuju_app.c"))
        .expect("Generated/cuju_app.c");
    assert!(ios_app_c_stub.contains("uint8_t clever_main("));

    let scene_delegate_header =
        fs::read_to_string(summary.output_directory.join("Sources/CujuSceneDelegate.h")).unwrap();
    assert!(scene_delegate_header.contains("CujuSceneDelegate"));
    assert!(
        !scene_delegate_header.contains("CujuMetalHostView"),
        "CujuSceneDelegate.h must not declare a competing Metal host view"
    );
    assert!(
        !scene_delegate_header.contains("UIWindow *"),
        "CujuSceneDelegate.h must not declare a competing UIWindow property"
    );

    let scene_delegate_source =
        fs::read_to_string(summary.output_directory.join("Sources/CujuSceneDelegate.m")).unwrap();
    assert!(scene_delegate_source.contains("UIWindowScene"));
    assert!(scene_delegate_source.contains("scheduleCleverApplicationLaunchIfNeeded"));
    assert!(scene_delegate_source.contains("cuju-ios"));
    assert!(scene_delegate_source.contains("cuju_host_"));
    // Must not allocate competing UIWindow / UIViewController / Metal view / CADisplayLink or leave stale TODOs
    for forbidden_fragment in [
        "[[UIWindow ",
        "UIWindow *",
        "CujuRootViewController",
        "CujuMetalHostView",
        "CADisplayLink",
        "TODO:",
        "cuju_ios_scene_attach",
        "cuju_ios_scene_frame_tick",
        "cuju_ios_safe_area_changed",
        "cuju_ios_keyboard_frame_changed",
    ] {
        assert!(
            !scene_delegate_source.contains(forbidden_fragment),
            "CujuSceneDelegate.m must not contain competing/stale fragment `{forbidden_fragment}`"
        );
    }

    let project_yaml = fs::read_to_string(summary.output_directory.join("project.yml")).unwrap();
    assert!(project_yaml.contains("platform: iOS"));
    assert!(project_yaml.contains("INFOPLIST_FILE: Info.plist"));
    assert!(
        !project_yaml.contains("\n    info:\n"),
        "project.yml must not use `info: {{ path: Info.plist }}` which overwrites hand-generated Info.plist"
    );
    assert!(project_yaml.contains("      - path: Generated\n      - path: Resources"));
    assert!(
        !project_yaml.contains("-Dmain=cuju_app_main"),
        "project.yml must not rename main since clever c --caps=host exports clever_main directly"
    );
    assert!(project_yaml.contains("LIBRARY_SEARCH_PATHS:"));
    assert!(project_yaml.contains("OTHER_LDFLAGS:"));
    assert!(project_yaml.contains(&format!("Libraries/{ios_bridge_library}")));
    assert!(project_yaml.contains(&format!("Frameworks/{ios_host_library}")));
    assert!(project_yaml.contains("embed: true"));
    assert!(project_yaml.contains("@executable_path/Frameworks"));
    assert!(project_yaml.contains("Metal.framework"));
    assert!(!project_yaml.contains("libcuju_host.a"));

    let build_script_path = summary.output_directory.join("build_ios.sh");
    assert_valid_shell_script("build_ios.sh", &build_script_path);
    let build_script = fs::read_to_string(&build_script_path).unwrap();
    assert!(build_script.contains("aarch64-apple-ios"));
    assert!(build_script.contains("aarch64-apple-ios-sim"));
    assert!(build_script.contains(ios_host_library));
    assert!(build_script.contains(ios_bridge_library));
    assert!(build_script.contains("-p cuju-host"));
    assert!(build_script.contains("${CARGO_TARGET_DIR:-$CUJU_NATIVE_ROOT/target}"));
    assert!(
        build_script.contains("${CARGO_TARGET_DIR:-$CUJU_NATIVE_ROOT/cuju-host-bridge/target}")
    );
    assert!(build_script.contains("clever c"));
    assert!(build_script.contains("--caps=host"));
    assert!(build_script.contains("src/main.clvr"));
    let clever_compile_index = build_script
        .find("clever c ")
        .expect("build_ios.sh must run clever c");
    let xcodegen_index = build_script
        .find("xcodegen generate")
        .expect("build_ios.sh must run xcodegen generate");
    assert!(
        clever_compile_index < xcodegen_index,
        "build_ios.sh must generate Generated/cuju_app.c before running xcodegen generate"
    );
    assert!(build_script.contains(&canonical_project.to_string_lossy().into_owned()));
    assert!(build_script.contains(&expected_native_root.to_string_lossy().into_owned()));
    assert!(!build_script.contains("libcuju_host.a"));
    assert!(!build_script.contains("$SCRIPT_DIRECTORY/../.."));
    assert!(!build_script.contains("$PROJECT_ROOT/native"));
    assert!(
        summary
            .output_directory
            .join("Resources/assets/icons/logo.svg")
            .is_file()
    );
    assert!(summary.output_directory.join("Generated").is_dir());
    assert!(summary.output_directory.join("Frameworks").is_dir());
    assert!(summary.output_directory.join("Libraries").is_dir());
}

fn extract_plist_string_value<'a>(plist_content: &'a str, key: &str) -> &'a str {
    let key_marker = format!("<key>{key}</key>");
    let key_offset = plist_content
        .find(&key_marker)
        .unwrap_or_else(|| panic!("missing plist key `{key}` in:\n{plist_content}"));
    let after_key = &plist_content[key_offset + key_marker.len()..];
    let string_open = after_key
        .find("<string>")
        .unwrap_or_else(|| panic!("missing <string> after `{key}` in:\n{plist_content}"));
    let value_start = string_open + "<string>".len();
    let value_end = after_key[value_start..]
        .find("</string>")
        .unwrap_or_else(|| panic!("missing </string> after `{key}` in:\n{plist_content}"));
    &after_key[value_start..value_start + value_end]
}

#[test]
fn apple_bundle_version_normalization_is_identical_across_macos_and_ios() {
    let version_cases = [
        ("1.70000.0", "1.70000.0"),
        ("2.4.7-beta.1+build.9", "2.4.7"),
        ("0.1.0", "0.1.0"),
    ];

    for (raw_version, expected_bundle_version) in version_cases {
        let temporary_directory = make_temp_dir("apple_version_ssot");
        let project_directory = temporary_directory.0.join("proj");
        let macos_output_directory = temporary_directory.0.join("out_macos");
        let ios_output_directory = temporary_directory.0.join("out_ios");
        create_minimal_project(
            &project_directory,
            "VersionSyncApp",
            "org.example.versionsync",
            "Version Sync App",
            raw_version,
            false,
        );

        let macos_summary = cmd_build(&BuildArgs {
            project_directory: project_directory.clone(),
            target: BuildTarget::Macos,
            release: false,
            output_directory: Some(macos_output_directory.clone()),
        })
        .expect("macos packaging must succeed");
        let ios_summary = cmd_build(&BuildArgs {
            project_directory: project_directory.clone(),
            target: BuildTarget::Ios,
            release: false,
            output_directory: Some(ios_output_directory.clone()),
        })
        .expect("ios packaging must succeed");

        let macos_plist_path = macos_summary
            .output_directory
            .join("VersionSyncApp.app/Contents/Info.plist");
        let ios_plist_path = ios_summary.output_directory.join("Info.plist");
        assert_strict_xml_well_formed("macOS Info.plist", &macos_plist_path);
        assert_strict_xml_well_formed("iOS Info.plist", &ios_plist_path);

        let macos_plist = fs::read_to_string(&macos_plist_path).expect("read macOS Info.plist");
        let ios_plist = fs::read_to_string(&ios_plist_path).expect("read iOS Info.plist");

        let macos_bundle_version = extract_plist_string_value(&macos_plist, "CFBundleVersion");
        let ios_bundle_version = extract_plist_string_value(&ios_plist, "CFBundleVersion");
        assert_eq!(
            macos_bundle_version, ios_bundle_version,
            "macOS and iOS CFBundleVersion must match for raw version `{raw_version}`"
        );
        assert_eq!(
            macos_bundle_version, expected_bundle_version,
            "unexpected normalized CFBundleVersion for raw version `{raw_version}`"
        );
        assert_eq!(
            extract_plist_string_value(&macos_plist, "CFBundleShortVersionString"),
            raw_version
        );
        assert_eq!(
            extract_plist_string_value(&ios_plist, "CFBundleShortVersionString"),
            raw_version
        );
    }
}

#[test]
fn undetectable_cuju_native_root_emits_explicit_required_check() {
    let temporary_directory = make_temp_dir("undetectable_native_root");
    let project_directory = temporary_directory.0.join("standalone_app");
    create_minimal_project(
        &project_directory,
        "standalone",
        "org.example.standalone",
        "Standalone App",
        "1.0.0",
        false,
    );
    let clever_manifest = CleverManifest::load_from_project(&project_directory).unwrap();
    let roots = resolve_script_roots_with_repo_fallback(&project_directory, &clever_manifest, None);
    assert_eq!(roots.cuju_native_root, None);

    let posix_preamble = render_posix_script_root_preamble(&roots);
    assert!(posix_preamble.contains("CUJU_NATIVE_ROOT=\"${CUJU_NATIVE_ROOT:-}\""));
    assert!(posix_preamble.contains("exit 1"));

    let manifest = CujuManifest::load_from_project(&project_directory).unwrap();
    let powershell_script = render_windows_build_script(
        &manifest,
        BuildTarget::Windows.primary_rust_target_triple(),
        &ResolvedScriptRoots {
            project_root: roots.project_root,
            cuju_native_root: None,
        },
        "standalone.exe",
        "standalone.exe.manifest",
        cuju_host_abi::host_library_name_for_os("windows").unwrap(),
        cuju_host_abi::host_bridge_library_name_for_os("windows").unwrap(),
        false,
    );
    assert!(powershell_script.contains("else { '' }"));
    assert!(powershell_script.contains("throw \"CUJU_NATIVE_ROOT must point"));
}

#[test]
fn web_index_html_includes_mobile_viewport_pwa_meta_and_safe_area_css_variables() {
    let manifest = CujuManifest::parse_str(
        "[app]\nname = \"mobile-web\"\ntitle = \"Mobile & <Web>\"\ndark_mode = true\n",
        Path::new("cuju.toml"),
    )
    .unwrap();
    let config = manifest.resolved_app_config();
    let html = render_index_html_from_config(&config, "bootstrap.12345678.js", None, None);

    assert!(
        html.contains(
            "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0, viewport-fit=cover\">"
        ),
        "missing viewport-fit=cover in:\n{html}"
    );
    assert!(html.contains("<meta name=\"mobile-web-app-capable\" content=\"yes\">"));
    assert!(html.contains("<meta name=\"apple-mobile-web-app-capable\" content=\"yes\">"));
    assert!(html.contains(
        "<meta name=\"apple-mobile-web-app-status-bar-style\" content=\"black-translucent\">"
    ));
    assert!(html.contains("--cuju-safe-area-inset-top: env(safe-area-inset-top, 0px);"));
    assert!(html.contains("--cuju-safe-area-inset-right: env(safe-area-inset-right, 0px);"));
    assert!(html.contains("--cuju-safe-area-inset-bottom: env(safe-area-inset-bottom, 0px);"));
    assert!(html.contains("--cuju-safe-area-inset-left: env(safe-area-inset-left, 0px);"));
    assert!(html.contains("overscroll-behavior: none;"));
    assert!(html.contains("height: 100%;"));
    assert!(html.contains("height: 100dvh;"));
    assert!(html.contains("<div id=\"cuju-root\"></div>"));
}

#[test]
fn android_ndk_version_directories_sort_numerically() {
    let candidates = vec![
        PathBuf::from("/opt/android-sdk/ndk/9.0.0"),
        PathBuf::from("/opt/android-sdk/ndk/27.0.12077973"),
        PathBuf::from("/opt/android-sdk/ndk/26.3.11579264"),
        PathBuf::from("/opt/android-sdk/ndk/27.0.2"),
    ];
    let selected = select_latest_ndk_version_directory(&candidates).expect("latest NDK directory");
    assert_eq!(
        selected,
        PathBuf::from("/opt/android-sdk/ndk/27.0.12077973"),
        "27.0.12077973 must sort after 9.0.0 and 27.0.2 numerically"
    );
}

#[test]
fn doctor_cross_platform_readiness_handles_all_hosts_and_missing_non_host_sdks() {
    let parsed_targets = parse_rustup_installed_targets(
        "x86_64-unknown-linux-gnu (default)\nx86_64-pc-windows-msvc\naarch64-linux-android\nwasm32-unknown-unknown\n\n",
    );
    assert_eq!(parsed_targets.len(), 4);
    assert!(parsed_targets.contains("x86_64-unknown-linux-gnu"));
    assert!(parsed_targets.contains("x86_64-pc-windows-msvc"));
    assert!(parsed_targets.contains("aarch64-linux-android"));
    assert!(parsed_targets.contains("wasm32-unknown-unknown"));
    assert_eq!(ALL_KNOWN_RUST_TARGETS.len(), 8);

    // 1. Linux host without Xcode/MSVC/NDK: Linux & Web are Ready, Windows & Android are CrossCheckOnly,
    // macOS & iOS are Missing, AND non-host SDK checks (xcode, msvc) remain `passed: true`.
    let linux_snapshot = CrossPlatformEnvironmentSnapshot {
        host_os: HostOperatingSystem::Linux,
        rustup_available: true,
        installed_rust_targets: parsed_targets,
        has_clang: true,
        has_lld: true,
        has_wasm_clang: true,
        has_wasm_ld: true,
        has_wasm_opt: false,
        has_web_runtime: true,
        has_cargo_ndk: false,
        android_sdk_directory: None,
        android_ndk_directory: None,
        has_xcrun: false,
        has_msvc_compiler: false,
        has_fxc: false,
        has_linux_vulkan: true,
        has_wayland_scanner: true,
    };

    let linux_checks = build_cross_platform_checks(&linux_snapshot);
    assert!(
        linux_checks.iter().all(|check| check.passed),
        "missing non-host SDKs on Linux must not fail doctor checks: {linux_checks:?}"
    );

    let linux_platforms = evaluate_cross_platform_readiness(&linux_snapshot);
    assert_eq!(linux_platforms.len(), 6);
    let status_of = |target: BuildTarget| {
        linux_platforms
            .iter()
            .find(|platform| platform.target == target)
            .expect("platform entry")
            .status
    };
    assert_eq!(status_of(BuildTarget::Linux), TargetReadiness::Ready);
    assert_eq!(
        status_of(BuildTarget::Windows),
        TargetReadiness::CrossCheckOnly
    );
    assert_eq!(status_of(BuildTarget::Macos), TargetReadiness::Missing);
    assert_eq!(
        status_of(BuildTarget::Android),
        TargetReadiness::CrossCheckOnly
    );
    assert_eq!(status_of(BuildTarget::Ios), TargetReadiness::Missing);
    assert_eq!(status_of(BuildTarget::Web), TargetReadiness::Ready);

    let formatted = format_platform_readiness_section(&linux_platforms);
    assert!(formatted.contains("Cross-platform targets:"));
    assert!(formatted.contains("[ready]"));
    assert!(formatted.contains("[cross-check-only]"));
    assert!(formatted.contains("[missing]"));
    assert!(formatted.contains("rustup target add aarch64-apple-darwin"));
    assert!(formatted.contains("cargo install cargo-ndk"));

    // 2. macOS host with Xcode + iOS + Android NDK fully configured
    let all_targets: BTreeSet<String> = ALL_KNOWN_RUST_TARGETS
        .iter()
        .map(|target| (*target).to_owned())
        .collect();
    let macos_snapshot = CrossPlatformEnvironmentSnapshot {
        host_os: HostOperatingSystem::Macos,
        rustup_available: true,
        installed_rust_targets: all_targets,
        has_clang: true,
        has_lld: true,
        has_wasm_clang: true,
        has_wasm_ld: true,
        has_wasm_opt: true,
        has_web_runtime: true,
        has_cargo_ndk: true,
        android_sdk_directory: Some(PathBuf::from("/opt/android-sdk")),
        android_ndk_directory: Some(PathBuf::from("/opt/android-sdk/ndk/27.0")),
        has_xcrun: true,
        has_msvc_compiler: false,
        has_fxc: false,
        has_linux_vulkan: false,
        has_wayland_scanner: false,
    };
    let macos_platforms = evaluate_cross_platform_readiness(&macos_snapshot);
    let macos_status = |target: BuildTarget| {
        macos_platforms
            .iter()
            .find(|platform| platform.target == target)
            .unwrap()
            .status
    };
    assert_eq!(
        macos_status(BuildTarget::Linux),
        TargetReadiness::CrossCheckOnly
    );
    assert_eq!(
        macos_status(BuildTarget::Windows),
        TargetReadiness::CrossCheckOnly
    );
    assert_eq!(macos_status(BuildTarget::Macos), TargetReadiness::Ready);
    assert_eq!(macos_status(BuildTarget::Android), TargetReadiness::Ready);
    assert_eq!(macos_status(BuildTarget::Ios), TargetReadiness::Ready);
    assert_eq!(macos_status(BuildTarget::Web), TargetReadiness::Ready);

    // 3. Windows host with MSVC + fxc
    let mut windows_targets = BTreeSet::new();
    windows_targets.insert(String::from("x86_64-pc-windows-msvc"));
    let windows_snapshot = CrossPlatformEnvironmentSnapshot {
        host_os: HostOperatingSystem::Windows,
        rustup_available: true,
        installed_rust_targets: windows_targets,
        has_clang: false,
        has_lld: false,
        has_wasm_clang: false,
        has_wasm_ld: false,
        has_wasm_opt: false,
        has_web_runtime: false,
        has_cargo_ndk: false,
        android_sdk_directory: None,
        android_ndk_directory: None,
        has_xcrun: false,
        has_msvc_compiler: true,
        has_fxc: true,
        has_linux_vulkan: false,
        has_wayland_scanner: false,
    };
    let windows_platforms = evaluate_cross_platform_readiness(&windows_snapshot);
    assert_eq!(
        windows_platforms
            .iter()
            .find(|platform| platform.target == BuildTarget::Windows)
            .unwrap()
            .status,
        TargetReadiness::Ready
    );
    assert_eq!(
        windows_platforms
            .iter()
            .find(|platform| platform.target == BuildTarget::Web)
            .unwrap()
            .status,
        TargetReadiness::Missing
    );
}

fn staged_linux_package<'a>(release: bool, executable_name: &'a str) -> LinuxStagedPackage<'a> {
    LinuxStagedPackage {
        target_triple: BuildTarget::Linux.primary_rust_target_triple(),
        profile: if release { "release" } else { "debug" },
        release,
        app_name: "Staged \"Linux\" App",
        app_id: "org.cuju.staged_linux",
        version: "1.2.3",
        entry_source: "src/main.clvr",
        executable_name,
        static_library_name: cuju_host_abi::host_static_library_name_for_os("linux").unwrap(),
    }
}

#[test]
fn staged_linux_package_manifest_declares_a_single_binary_without_a_dynamic_host_library() {
    let manifest_json = render_linux_package_manifest_json(&staged_linux_package(true, "staged"));
    assert!(manifest_json.contains("\"host_linkage\": \"single_binary\""));
    assert!(manifest_json.contains(&format!(
        "\"host_static_library\": \"{}\"",
        cuju_host_abi::host_static_library_name_for_os("linux").unwrap()
    )));
    assert!(manifest_json.contains("\"profile\": \"release\""));
    assert!(manifest_json.contains("\"app_name\": \"Staged \\\"Linux\\\" App\""));
    for soname in [
        "libm.so.6",
        "libwayland-client.so.0",
        "libwayland-cursor.so.0",
        "libxkbcommon.so.0",
    ] {
        assert!(
            manifest_json.contains(&format!("\"{soname}\"")),
            "{soname} missing from:\n{manifest_json}"
        );
    }
    let dynamic_host_library = cuju_host_abi::host_library_name_for_os("linux").unwrap();
    let bridge_library = cuju_host_abi::host_bridge_library_name_for_os("linux").unwrap();
    assert!(!manifest_json.contains(dynamic_host_library));
    assert!(!manifest_json.contains(bridge_library));
    assert!(!manifest_json.contains("\"host_library\""));
}

/// Runs the generated `build_linux.sh` against a fake Cuju native root with fake `cargo` and
/// `clever` on `PATH` and override variables for every system library, then checks the exact
/// ordered `--link` arguments it handed to `clever`.
#[test]
fn staged_linux_build_script_links_libm_static_archive_then_system_libraries() {
    let Some(bash_path) = find_executable_in_path("bash", std::env::var_os("PATH").as_deref())
    else {
        return;
    };
    let temporary_directory = make_temp_dir("staged_linux_script");
    let project_root = temporary_directory.0.join("project");
    let native_root = temporary_directory.0.join("cuju/native");
    let output_directory = temporary_directory.0.join("out");
    let fake_bin = temporary_directory.0.join("bin");
    let system_directory = temporary_directory.0.join("system");
    for directory in [
        project_root.join("src"),
        native_root.join("target/debug"),
        output_directory.clone(),
        fake_bin.clone(),
        system_directory.clone(),
    ] {
        fs::create_dir_all(&directory).unwrap();
    }
    fs::write(project_root.join("src/main.clvr"), "package staged\n").unwrap();
    fs::write(native_root.join("Cargo.toml"), "[workspace]\n").unwrap();
    let static_library_name = cuju_host_abi::host_static_library_name_for_os("linux").unwrap();
    let static_archive = native_root.join("target/debug").join(static_library_name);
    fs::write(&static_archive, b"static-archive").unwrap();

    let cargo_log = temporary_directory.0.join("cargo_arguments.txt");
    let clever_log = temporary_directory.0.join("clever_arguments.txt");
    write_executable_script(
        &fake_bin.join("cargo"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n",
            cargo_log.display()
        ),
    );
    write_executable_script(
        &fake_bin.join("clever"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n",
            clever_log.display()
        ),
    );

    let system_library = |soname: &str| {
        let path = system_directory.join(soname);
        fs::write(&path, b"shared-object").unwrap();
        path
    };
    let math_library = system_library("libm.so.6");
    let wayland_client = system_library("libwayland-client.so.0");
    let wayland_cursor = system_library("libwayland-cursor.so.0");
    let xkbcommon = system_library("libxkbcommon.so.0");

    let script_roots = ResolvedScriptRoots {
        project_root: project_root.clone(),
        cuju_native_root: Some(native_root.clone()),
    };
    let script_path = output_directory.join("build_linux.sh");
    fs::write(
        &script_path,
        render_linux_build_script(&staged_linux_package(false, "staged_app"), &script_roots),
    )
    .unwrap();
    assert_valid_shell_script("build_linux.sh", &script_path);

    let path_environment = std::env::join_paths(std::iter::once(fake_bin.clone()).chain(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
    ))
    .unwrap();
    let output = Command::new(&bash_path)
        .arg(&script_path)
        .env("PATH", path_environment)
        .env("CUJU_LIBM", &math_library)
        .env("CUJU_LIBWAYLAND_CLIENT", &wayland_client)
        .env("CUJU_LIBWAYLAND_CURSOR", &wayland_cursor)
        .env("CUJU_LIBXKBCOMMON", &xkbcommon)
        .output()
        .expect("run build_linux.sh");
    assert!(
        output.status.success(),
        "build_linux.sh failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let cargo_arguments = fs::read_to_string(&cargo_log).unwrap();
    assert!(cargo_arguments.lines().any(|line| line == "cuju-host"));
    assert!(
        !cargo_arguments.contains("cuju-host-bridge"),
        "a single-binary build never builds the bridge: {cargo_arguments}"
    );

    let clever_arguments: Vec<String> = fs::read_to_string(&clever_log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    let link_arguments: Vec<&str> = clever_arguments
        .windows(2)
        .filter(|window| window[0] == "--link")
        .map(|window| window[1].as_str())
        .collect();
    let expected: Vec<String> = [
        &math_library,
        &static_archive,
        &wayland_client,
        &wayland_cursor,
        &xkbcommon,
        &math_library,
    ]
    .iter()
    .map(|path| path.to_string_lossy().into_owned())
    .collect();
    assert_eq!(link_arguments, expected);
    assert!(clever_arguments.iter().any(|argument| argument == "--dev"));
    assert!(
        clever_arguments
            .iter()
            .any(|argument| argument == &output_directory.join("staged_app").to_string_lossy())
    );
    assert!(
        !output_directory
            .join(cuju_host_abi::host_library_name_for_os("linux").unwrap())
            .exists(),
        "build_linux.sh must not copy a dynamic host library"
    );

    // A missing override is an error, never a silent fallback.
    let failing_output =
        Command::new(&bash_path)
            .arg(&script_path)
            .env(
                "PATH",
                std::env::join_paths(std::iter::once(fake_bin.clone()).chain(
                    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
                ))
                .unwrap(),
            )
            .env("CUJU_LIBM", &math_library)
            .env(
                "CUJU_LIBWAYLAND_CLIENT",
                system_directory.join("missing.so.0"),
            )
            .output()
            .expect("run build_linux.sh with a missing override");
    assert!(!failing_output.status.success());
    assert!(String::from_utf8_lossy(&failing_output.stderr).contains("CUJU_LIBWAYLAND_CLIENT"));
}

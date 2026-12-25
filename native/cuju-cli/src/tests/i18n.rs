//! Zero-global-install `clever-i18n` discovery (ADR-014) and the synthesized generator config.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use crate::i18n_tool::{
    I18nToolSource, cache_dir_for_source_pkg, escape_toml_string,
    resolve_clever_i18n_generator_with_env, synthesize_clever_i18n_config,
};
use crate::manifest::CujuManifest;

use super::support::{make_temp_dir, write_fake_executable};

#[test]
fn i18n_discovery_priority_explicit_env_nested_prebuilt_cargo_source_and_cycles() {
    let temporary_directory = make_temp_dir("i18n_discovery");
    let app_directory = temporary_directory.0.join("app");
    let cuju_i18n_directory = temporary_directory.0.join("cuju-i18n");
    let clever_i18n_repository = temporary_directory.0.join("clever-i18n");
    let clever_i18n_runtime = clever_i18n_repository.join("runtime");

    fs::create_dir_all(&app_directory).unwrap();
    fs::create_dir_all(&cuju_i18n_directory).unwrap();
    fs::create_dir_all(&clever_i18n_runtime).unwrap();

    // Nested dependency chain: app -> cuju.i18n -> i18n (runtime subdir!)
    fs::write(
        app_directory.join("clever.toml"),
        "[package]\nname = \"demo_app\"\n\n[deps]\n\"cuju.i18n\" = { path = \"../cuju-i18n\" }\n",
    )
    .unwrap();
    fs::write(
        cuju_i18n_directory.join("clever.toml"),
        "[package]\nname = \"cuju.i18n\"\n\n[deps]\ni18n = { path = \"../clever-i18n/runtime\" }\n",
    )
    .unwrap();
    fs::write(
        clever_i18n_runtime.join("clever.toml"),
        "[package]\nname = \"i18n\"\n",
    )
    .unwrap();
    fs::write(
        clever_i18n_repository.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/clever-i18n-cli\"]\n",
    )
    .unwrap();

    let manifest = CujuManifest::parse_str(
        "[app]\nname = \"demo\"\n[i18n]\nenabled = true\n",
        Path::new("cuju.toml"),
    )
    .unwrap();

    // Case A: Only Cargo.toml exists in parent dir `clever-i18n/` -> DependencyCargoSource
    let cargo_resolution = resolve_clever_i18n_generator_with_env(
        &app_directory,
        &manifest,
        None,
        Some(OsStr::new("")),
    )
    .expect("should detect Cargo source dep in parent of runtime/");
    assert_eq!(cargo_resolution.binary_path, None);
    let canonical_repository = fs::canonicalize(&clever_i18n_repository).unwrap();
    assert_eq!(
        cargo_resolution.source,
        I18nToolSource::DependencyCargoSource {
            package_root: canonical_repository.clone()
        }
    );
    let cache_directory_one = cache_dir_for_source_pkg(&canonical_repository).unwrap();
    let cache_directory_two = cache_dir_for_source_pkg(&canonical_repository).unwrap();
    assert_eq!(cache_directory_one, cache_directory_two);
    assert!(
        cache_directory_one
            .to_string_lossy()
            .contains("clever-i18n-")
    );

    // Case B: Prebuilt `clever-i18n/bin/clever-i18n` exists -> DependencyPrebuilt wins over Cargo.toml
    let prebuilt_binary = clever_i18n_repository.join("bin").join("clever-i18n");
    write_fake_executable(&prebuilt_binary);
    let prebuilt_resolution = resolve_clever_i18n_generator_with_env(
        &app_directory,
        &manifest,
        None,
        Some(OsStr::new("")),
    )
    .expect("should resolve nested prebuilt bin/clever-i18n");
    assert_eq!(
        prebuilt_resolution.binary_path,
        Some(fs::canonicalize(&prebuilt_binary).unwrap())
    );
    assert_eq!(
        prebuilt_resolution.source,
        I18nToolSource::DependencyPrebuilt {
            package_root: canonical_repository
        }
    );

    // Case C: `CUJU_I18N_BIN` overrides dependency auto-discovery
    let environment_binary = temporary_directory.0.join("env_bin").join("clever-i18n");
    write_fake_executable(&environment_binary);
    let environment_resolution = resolve_clever_i18n_generator_with_env(
        &app_directory,
        &manifest,
        Some(environment_binary.to_str().unwrap()),
        Some(OsStr::new("")),
    )
    .expect("CUJU_I18N_BIN must resolve");
    assert_eq!(
        environment_resolution.binary_path,
        Some(environment_binary.clone())
    );
    assert_eq!(environment_resolution.source, I18nToolSource::EnvVar);

    // Case D: Explicit `[i18n].generator` overrides `CUJU_I18N_BIN`
    let explicit_binary = app_directory.join("tools").join("my-i18n");
    write_fake_executable(&explicit_binary);
    let mut manifest_explicit = manifest.clone();
    manifest_explicit.i18n.generator = Some(String::from("tools/my-i18n"));
    let explicit_resolution = resolve_clever_i18n_generator_with_env(
        &app_directory,
        &manifest_explicit,
        Some(environment_binary.to_str().unwrap()),
        Some(OsStr::new("")),
    )
    .expect("explicit generator must take highest priority");
    assert_eq!(explicit_resolution.binary_path, Some(explicit_binary));
    assert_eq!(explicit_resolution.source, I18nToolSource::ExplicitConfig);

    // Case E: Cyclic dep graph (`cycle_a -> cycle_b -> cycle_a`) terminates safely and falls back to PATH
    let cycle_first = temporary_directory.0.join("cycle_a");
    let cycle_second = temporary_directory.0.join("cycle_b");
    fs::create_dir_all(&cycle_first).unwrap();
    fs::create_dir_all(&cycle_second).unwrap();
    fs::write(
        cycle_first.join("clever.toml"),
        "[package]\nname = \"cyc_a\"\n[deps]\ncyc_b = { path = \"../cycle_b\" }\n",
    )
    .unwrap();
    fs::write(
        cycle_second.join("clever.toml"),
        "[package]\nname = \"cyc_b\"\n[deps]\ncyc_a = { path = \"../cycle_a\" }\n",
    )
    .unwrap();

    // Without PATH -> actionable error pointing to `cuju doctor`
    let error =
        resolve_clever_i18n_generator_with_env(&cycle_first, &manifest, None, Some(OsStr::new("")))
            .expect_err("missing generator must return actionable error");
    assert!(error.to_string().contains("cuju doctor"));

    // With PATH fallback -> SystemPath
    let fake_path_directory = temporary_directory.0.join("fake_path");
    let path_binary = fake_path_directory.join("clever-i18n");
    write_fake_executable(&path_binary);
    let path_resolution = resolve_clever_i18n_generator_with_env(
        &cycle_first,
        &manifest,
        None,
        Some(fake_path_directory.as_os_str()),
    )
    .expect("PATH fallback must resolve");
    assert_eq!(path_resolution.binary_path, Some(path_binary));
    assert_eq!(path_resolution.source, I18nToolSource::SystemPath);
}

#[test]
fn i18n_synthesized_config_single_file_ftl_relative_root_and_cache_bust() {
    // 1. TOML control-char escaping
    assert_eq!(
        escape_toml_string("a\\b\"c\nd\re\tf\u{0008}g\u{000c}h\x00\x1b"),
        "a\\\\b\\\"c\\nd\\re\\tf\\bg\\fh\\u0000\\u001b"
    );

    // 2. Reject control characters in [i18n].generator
    for bad_generator in [
        "bin/gen\nfoo",
        "bin/gen\rfoo",
        "bin/gen\tfoo",
        "bin/gen\0foo",
    ] {
        let toml = format!(
            "[app]\nname = \"ok\"\n[i18n]\nenabled = true\ngenerator = \"{}\"\n",
            escape_toml_string(bad_generator)
        );
        let result = CujuManifest::parse_str(&toml, Path::new("cuju.toml"));
        assert!(
            result.is_err(),
            "expected control chars in [i18n].generator ({bad_generator:?}) to fail"
        );
    }

    // 3. Single-file `<locale>.ftl` + directory `<locale>/` discovery & relative project_root absolutization
    let temporary_directory = make_temp_dir("i18n_synth");
    let project_directory = temporary_directory.0.join("app");
    fs::create_dir_all(project_directory.join("locales/en")).unwrap();
    fs::create_dir_all(project_directory.join("locales/zh-Hans")).unwrap();
    fs::write(
        project_directory.join("locales/en/main.ftl"),
        "hello = Hello\n",
    )
    .unwrap();
    fs::write(
        project_directory.join("locales/zh-Hans/main.ftl"),
        "hello = 你好\n",
    )
    .unwrap();
    fs::write(
        project_directory.join("locales/fr.ftl"),
        "hello = Bonjour\n",
    )
    .unwrap();
    // Duplicate of directory locale `en` as `en.ftl` + non-ftl file that must be ignored
    fs::write(project_directory.join("locales/en.ftl"), "hello = Hello\n").unwrap();
    fs::write(project_directory.join("locales/README.md"), "# locales\n").unwrap();
    fs::write(
        project_directory.join("clever.toml"),
        "[package]\nname = \"i18n_demo\"\n",
    )
    .unwrap();

    let manifest = CujuManifest::parse_str(
        "[app]\nname = \"demo\"\n[i18n]\nenabled = true\ndefault_locale = \"en\"\n",
        Path::new("cuju.toml"),
    )
    .unwrap();

    // Build a genuine relative PathBuf from current_dir to `project_directory` without mutating process cwd
    let current_working_directory = std::env::current_dir().unwrap();
    let canonical_project_directory = fs::canonicalize(&project_directory).unwrap();
    let depth = current_working_directory.components().count();
    let mut relative_project_directory = PathBuf::new();
    for _ in 0..depth {
        relative_project_directory.push("..");
    }
    for component in canonical_project_directory.components() {
        if let std::path::Component::Normal(segment) = component {
            relative_project_directory.push(segment);
        }
    }
    assert!(
        !relative_project_directory.is_absolute(),
        "test setup requires relative path"
    );

    let config_path = synthesize_clever_i18n_config(&relative_project_directory, &manifest)
        .expect("synthesize clever-i18n.toml from relative root");
    assert!(config_path.is_absolute());
    let config_text = fs::read_to_string(&config_path).unwrap();
    assert!(
        config_text.contains("locales = [\"en\", \"fr\", \"zh-Hans\"]\n"),
        "expected deduplicated sorted dir + .ftl locales, got:\n{config_text}"
    );
    let expected_locales = format!(
        "locales_dir = \"{}\"\n",
        escape_toml_string(
            &canonical_project_directory
                .join("locales")
                .to_string_lossy()
        )
    );
    let expected_output = format!(
        "output = \"{}\"\n",
        escape_toml_string(
            &canonical_project_directory
                .join("src/i18n/messages.clvr")
                .to_string_lossy()
        )
    );
    assert!(
        config_text.contains(&expected_locales),
        "expected absolute locales_dir ({expected_locales:?}) in:\n{config_text}"
    );
    assert!(
        config_text.contains(&expected_output),
        "expected absolute output ({expected_output:?}) in:\n{config_text}"
    );

    // 4. NIT-3: local `.rs` source edits in path-dep `clever-i18n` bust cache hash
    let source_package = temporary_directory.0.join("clever-i18n-src");
    fs::create_dir_all(source_package.join("crates/clever-i18n-cli/src")).unwrap();
    fs::write(
        source_package.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/clever-i18n-cli\"]\n",
    )
    .unwrap();
    fs::write(
        source_package.join("crates/clever-i18n-cli/Cargo.toml"),
        "[package]\nname = \"clever-i18n-cli\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    let main_rust_file = source_package.join("crates/clever-i18n-cli/src/main.rs");
    fs::write(&main_rust_file, "fn main() { println!(\"v1\"); }\n").unwrap();
    let cache_version_one = cache_dir_for_source_pkg(&source_package).unwrap();

    fs::write(&main_rust_file, "fn main() { println!(\"v2\"); }\n").unwrap();
    let cache_version_two = cache_dir_for_source_pkg(&source_package).unwrap();
    assert_ne!(
        cache_version_one, cache_version_two,
        "editing a .rs source file in clever-i18n must bust the cache dir hash"
    );
}

#[test]
fn i18n_prebuilt_discovery_picks_newest_mtime_between_target_release_and_debug() {
    use std::time::{Duration, SystemTime};

    let temporary_directory = make_temp_dir("i18n_mtime");
    let app_directory = temporary_directory.0.join("app");
    let clever_i18n_repository = temporary_directory.0.join("clever-i18n");
    fs::create_dir_all(&app_directory).unwrap();
    fs::create_dir_all(clever_i18n_repository.join("target/release")).unwrap();
    fs::create_dir_all(clever_i18n_repository.join("target/debug")).unwrap();

    fs::write(
        app_directory.join("clever.toml"),
        "[package]\nname = \"demo_app\"\n[deps]\ni18n = { path = \"../clever-i18n\" }\n",
    )
    .unwrap();
    fs::write(
        clever_i18n_repository.join("clever.toml"),
        "[package]\nname = \"i18n\"\n",
    )
    .unwrap();

    let binary_name = if cfg!(windows) {
        "clever-i18n.exe"
    } else {
        "clever-i18n"
    };
    let release_binary = clever_i18n_repository
        .join("target/release")
        .join(binary_name);
    let debug_binary = clever_i18n_repository
        .join("target/debug")
        .join(binary_name);
    write_fake_executable(&release_binary);
    write_fake_executable(&debug_binary);

    let older = SystemTime::now() - Duration::from_secs(60);
    let newer = older + Duration::from_secs(30);
    fs::OpenOptions::new()
        .write(true)
        .open(&release_binary)
        .unwrap()
        .set_modified(older)
        .unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&debug_binary)
        .unwrap()
        .set_modified(newer)
        .unwrap();

    let manifest = CujuManifest::parse_str(
        "[app]\nname = \"demo\"\n[i18n]\nenabled = true\n",
        Path::new("cuju.toml"),
    )
    .unwrap();

    let resolved_debug = resolve_clever_i18n_generator_with_env(
        &app_directory,
        &manifest,
        None,
        Some(OsStr::new("")),
    )
    .expect("resolve newer debug clever-i18n");
    assert_eq!(
        resolved_debug.binary_path,
        Some(fs::canonicalize(&debug_binary).unwrap())
    );

    fs::OpenOptions::new()
        .write(true)
        .open(&release_binary)
        .unwrap()
        .set_modified(newer + Duration::from_secs(10))
        .unwrap();
    let resolved_release = resolve_clever_i18n_generator_with_env(
        &app_directory,
        &manifest,
        None,
        Some(OsStr::new("")),
    )
    .expect("resolve newer release clever-i18n");
    assert_eq!(
        resolved_release.binary_path,
        Some(fs::canonicalize(&release_binary).unwrap())
    );
}

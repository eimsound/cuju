use std::env;
use std::path::PathBuf;

use cuju_clever_build::CleverBuildConfig;

fn main() {
    if env::var_os("CARGO_FEATURE_STATIC_APP").is_none() {
        // Nothing to build without `static-app`; without any `rerun-if` directive Cargo would
        // rerun this script whenever any file of the package changes.
        println!("cargo:rerun-if-changed=build.rs");
        return;
    }

    println!("cargo:rerun-if-env-changed=CUJU_APP_ENTRY");

    let manifest_directory =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set"));
    let repository_root = manifest_directory.join("../..");

    // Always watch the repository's root toolchain pin and manifest even when CUJU_APP_ENTRY
    // points to an external package directory.
    println!(
        "cargo:rerun-if-changed={}",
        repository_root.join("clever-toolchain").display()
    );
    let root_manifest = repository_root.join("clever.toml");
    if root_manifest.is_file() {
        println!("cargo:rerun-if-changed={}", root_manifest.display());
    }

    let entry_clever_file = match env::var("CUJU_APP_ENTRY") {
        Ok(raw) if !raw.trim().is_empty() => {
            let path = PathBuf::from(raw);
            if path.is_relative() {
                manifest_directory.join(path)
            } else {
                path
            }
        }
        _ => manifest_directory.join("../../examples/gallery/src/main.clvr"),
    };

    cuju_clever_build::build(&CleverBuildConfig {
        entry: entry_clever_file,
        library_name: "cuju_app".to_string(),
        rust_file_name: "cuju_bindings.rs".to_string(),
        symbol_prefix: None,
        extra_watch_directories: vec![repository_root.join("src")],
    });
}

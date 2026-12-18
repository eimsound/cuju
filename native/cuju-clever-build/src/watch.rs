//! Cargo `rerun-if-changed` / `rerun-if-env-changed` watch discovery for CleverLang sources.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::clever_cmd::CLEVER_ENV_VARS;

fn should_skip_dir(path: &Path) -> bool {
    path.file_name()
        .and_then(|file_name| file_name.to_str())
        .is_some_and(|name| name.starts_with('.') || matches!(name, "target" | "build" | "out"))
}

/// Recursively collects `.clvr` files, `clever.toml` manifests, and `clever-toolchain` pins
/// under `directory`, skipping hidden directories, symlinks, and common build output folders.
pub fn collect_dir_watches(directory: &Path, watched: &mut BTreeSet<PathBuf>) {
    if !directory.is_dir() {
        return;
    }

    for metadata_file in ["clever.toml", "clever-toolchain"] {
        let candidate = directory.join(metadata_file);
        if candidate.is_file() {
            watched.insert(candidate);
        }
    }

    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|directory_entry| directory_entry.path()))
        .collect();
    paths.sort();

    for path in paths {
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            if !should_skip_dir(&path) {
                collect_dir_watches(&path, watched);
            }
        } else if metadata.is_file()
            && path.extension().and_then(|extension| extension.to_str()) == Some("clvr")
        {
            watched.insert(path);
        }
    }
}

/// Finds the nearest package root for `entry_clever_file` by walking upwards for `clever.toml`.
/// Falls back to `entry_clever_file`'s parent directory if no manifest is present.
pub fn detect_entry_package_root(entry_clever_file: &Path) -> Option<PathBuf> {
    let entry_directory = entry_clever_file.parent()?;
    if entry_directory.join("clever.toml").is_file() {
        return Some(entry_directory.to_path_buf());
    }
    for ancestor in entry_directory.ancestors().skip(1) {
        if ancestor.join("clever.toml").is_file() {
            return Some(ancestor.to_path_buf());
        }
    }
    Some(entry_directory.to_path_buf())
}

/// Collects every file path that should trigger a Cargo rebuild when building `entry_clever_file`.
pub fn collect_watches(
    entry_clever_file: &Path,
    extra_watch_directories: &[PathBuf],
) -> BTreeSet<PathBuf> {
    let mut watched = BTreeSet::new();
    watched.insert(entry_clever_file.to_path_buf());

    if let Some(entry_directory) = entry_clever_file.parent() {
        for ancestor in entry_directory.ancestors() {
            let toolchain = ancestor.join("clever-toolchain");
            if toolchain.is_file() {
                watched.insert(toolchain);
            }
        }
    }

    if let Some(package_root) = detect_entry_package_root(entry_clever_file) {
        let package_manifest = package_root.join("clever.toml");
        if package_manifest.is_file() {
            watched.insert(package_manifest);
        }
        let package_toolchain = package_root.join("clever-toolchain");
        if package_toolchain.is_file() {
            watched.insert(package_toolchain);
        }
        let package_source = package_root.join("src");
        if package_source.is_dir() {
            collect_dir_watches(&package_source, &mut watched);
        } else if let Some(entry_directory) = entry_clever_file.parent() {
            collect_dir_watches(entry_directory, &mut watched);
        }
    }

    for extra in extra_watch_directories {
        if extra.is_dir() {
            collect_dir_watches(extra, &mut watched);
        } else if extra.is_file() {
            watched.insert(extra.clone());
        }
    }

    watched
}

/// Emits `cargo:rerun-if-env-changed` and `cargo:rerun-if-changed` directives for
/// `entry_clever_file` and `extra_watch_directories`.
pub fn emit_cargo_watches(entry_clever_file: &Path, extra_watch_directories: &[PathBuf]) {
    for variable_name in CLEVER_ENV_VARS {
        println!("cargo:rerun-if-env-changed={variable_name}");
    }
    for path in collect_watches(entry_clever_file, extra_watch_directories) {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

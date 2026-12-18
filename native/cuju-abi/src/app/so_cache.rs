//! Content-hash keys, package source discovery, toolchain fingerprint, and pruning for the `.so` build cache.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use std::{env, fs};

use super::backend::{OPTIONAL_DYNAMIC_ABI_SYMBOLS, REQUIRED_DYNAMIC_ABI_SYMBOLS};
use super::clever_cmd::clever_command;
use super::compile::DynamicLibraryTargetConfig;

const MAX_CACHED_SO_FILES: usize = 12;

fn fnv1a64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

struct DualHash {
    hash1: u64,
    hash2: u64,
}

impl DualHash {
    fn new() -> Self {
        Self {
            hash1: 0xcbf2_9ce4_8422_2325,
            hash2: 0x8422_2325_cbf2_9ce4,
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        self.hash1 = fnv1a64_update(self.hash1, bytes);
        self.hash2 = fnv1a64_update(self.hash2 ^ 0x9e37_79b9_7f4a_7c15, bytes);
    }

    fn update_tag(&mut self, tag: &str, bytes: &[u8]) {
        self.update(tag.as_bytes());
        self.update(&(bytes.len() as u64).to_le_bytes());
        self.update(bytes);
    }

    fn hex(self) -> String {
        format!("{:016x}{:016x}", self.hash1, self.hash2)
    }
}

/// The version that will compile `entry_clever_file`. Never remembered across calls: it depends on
/// the package, and its `clever-toolchain` can change while a hot-reload session runs.
pub(crate) fn clever_version_fingerprint(clever_binary: &str, entry_clever_file: &Path) -> String {
    clever_command(clever_binary, entry_clever_file)
        .and_then(|(mut command, _)| command.arg("--version").output())
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| clever_binary.to_owned())
}

fn find_nearest_clever_pkg_root(entry_clever_file: &Path) -> Option<PathBuf> {
    let start = entry_clever_file.parent()?;
    for ancestor in start.ancestors() {
        if ancestor.join("clever.toml").is_file() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

pub(super) fn resolve_so_cache_dir(entry_clever_file: &Path) -> PathBuf {
    if let Ok(explicit) = env::var("CUJU_SO_CACHE_DIR")
        && !explicit.trim().is_empty()
    {
        return PathBuf::from(explicit);
    }
    let canonical_entry =
        fs::canonicalize(entry_clever_file).unwrap_or_else(|_| entry_clever_file.to_path_buf());
    for ancestor in canonical_entry.ancestors() {
        if ancestor
            .file_name()
            .is_some_and(|file_name| file_name == ".cuju")
        {
            return ancestor.join("cache").join("so");
        }
    }
    if let Some(package_root) = find_nearest_clever_pkg_root(&canonical_entry) {
        return package_root.join(".cuju").join("cache").join("so");
    }
    env::temp_dir().join("cuju_so_cache")
}

fn parse_clever_toml_path_deps(toml_text: &str) -> Vec<String> {
    let mut dependencies = Vec::new();
    let mut in_dependencies = false;
    for raw_line in toml_text.lines() {
        let mut line_characters = String::with_capacity(raw_line.len());
        let mut in_string = false;
        let mut escaped = false;
        for character in raw_line.chars() {
            if in_string {
                line_characters.push(character);
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == '"' {
                    in_string = false;
                }
            } else if character == '#' {
                break;
            } else {
                if character == '"' {
                    in_string = true;
                }
                line_characters.push(character);
            }
        }
        let trimmed = line_characters.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let section = trimmed[1..trimmed.len() - 1].trim();
            in_dependencies = section == "deps" || section == "dependencies";
            continue;
        }
        if !in_dependencies {
            continue;
        }
        if let Some(index) = trimmed.find("path") {
            let after = trimmed[index + 4..].trim_start();
            if let Some(after_equals) = after.strip_prefix('=') {
                let after_equals = after_equals.trim_start();
                if let Some(rest) = after_equals.strip_prefix('"') {
                    let mut value = String::new();
                    let mut escaped_value = false;
                    for character in rest.chars() {
                        if escaped_value {
                            value.push(character);
                            escaped_value = false;
                        } else if character == '\\' {
                            escaped_value = true;
                        } else if character == '"' {
                            if !value.is_empty() {
                                dependencies.push(value);
                            }
                            break;
                        } else {
                            value.push(character);
                        }
                    }
                }
            }
        }
    }
    dependencies
}

fn collect_pkg_clvr_files(
    directory: &Path,
    output: &mut BTreeMap<PathBuf, Vec<u8>>,
) -> Result<(), ()> {
    let entries = fs::read_dir(directory).map_err(|_| ())?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|directory_entry| directory_entry.path()))
        .collect();
    paths.sort();
    for path in paths {
        let Some(name) = path.file_name().and_then(|file_name| file_name.to_str()) else {
            continue;
        };
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(_) => return Err(()),
        };
        if metadata.file_type().is_symlink() {
            let canonical_path = fs::canonicalize(&path).map_err(|_| ())?;
            if canonical_path.is_file()
                && (name.ends_with(".clvr") || name == "clever.toml")
                && let Ok(bytes) = fs::read(&canonical_path)
            {
                output.entry(canonical_path).or_insert(bytes);
            }
            continue;
        }
        if metadata.is_dir() {
            if matches!(
                name,
                ".git" | "target" | "dist" | "out" | "node_modules" | ".cuju"
            ) {
                continue;
            }
            collect_pkg_clvr_files(&path, output)?;
        } else if metadata.is_file() && (name.ends_with(".clvr") || name == "clever.toml") {
            let canonical_path = fs::canonicalize(&path).unwrap_or(path);
            if let std::collections::btree_map::Entry::Vacant(slot) = output.entry(canonical_path) {
                let bytes = fs::read(slot.key()).map_err(|_| ())?;
                slot.insert(bytes);
            }
        }
    }
    Ok(())
}

fn hash_dynamic_library_abi_inputs(
    hasher: &mut DualHash,
    target_config: DynamicLibraryTargetConfig,
    required_symbols: &[&CStr],
    optional_symbols: &[&CStr],
) {
    for flag in target_config.shared_linker_flags {
        hasher.update_tag("shared-linker-flag", flag.as_bytes());
    }
    for library in target_config.extra_link_libraries {
        hasher.update_tag("extra-link-library", library.as_bytes());
    }
    for symbol in required_symbols {
        hasher.update_tag("required-abi-symbol", symbol.to_bytes());
    }
    for symbol in optional_symbols {
        hasher.update_tag("optional-abi-symbol", symbol.to_bytes());
    }
}

pub(super) fn compute_so_cache_key(
    entry_clever_file: &Path,
    clever_binary: &str,
    clever_optimize: bool,
    c_compiler_binary: &str,
    c_compiler_optimization_flag: &str,
) -> Option<String> {
    let canonical_entry = fs::canonicalize(entry_clever_file).ok()?;
    let entry_bytes = fs::read(&canonical_entry).ok()?;

    let mut files: BTreeMap<PathBuf, Vec<u8>> = BTreeMap::new();
    files.insert(canonical_entry.clone(), entry_bytes);

    if let Some(root_package) = find_nearest_clever_pkg_root(&canonical_entry) {
        let mut queue: VecDeque<PathBuf> = VecDeque::new();
        let mut visited: HashSet<PathBuf> = HashSet::new();
        let canonical_root = fs::canonicalize(&root_package).unwrap_or(root_package);
        visited.insert(canonical_root.clone());
        queue.push_back(canonical_root);

        while let Some(package_directory) = queue.pop_front() {
            collect_pkg_clvr_files(&package_directory, &mut files).ok()?;
            let toml_path = package_directory.join("clever.toml");
            if let Ok(toml_text) = fs::read_to_string(&toml_path) {
                for dependency_relative in parse_clever_toml_path_deps(&toml_text) {
                    let dependency_directory = package_directory.join(dependency_relative);
                    if let Ok(canonical_dependency) = fs::canonicalize(&dependency_directory)
                        && canonical_dependency.is_dir()
                        && visited.insert(canonical_dependency.clone())
                    {
                        queue.push_back(canonical_dependency);
                    }
                }
            }
        }
    }

    let mut hasher = DualHash::new();
    hasher.update_tag("cuju-so-cache-v1", b"1");
    hasher.update_tag("target-os", env::consts::OS.as_bytes());
    hasher.update_tag("target-arch", env::consts::ARCH.as_bytes());
    hasher.update_tag(
        "clever-ver",
        clever_version_fingerprint(clever_binary, entry_clever_file).as_bytes(),
    );
    hasher.update_tag(
        "clever-opt",
        if clever_optimize { b"opt" } else { b"no-opt" },
    );
    hasher.update_tag("cc-bin", c_compiler_binary.as_bytes());
    hasher.update_tag("cc-opt", c_compiler_optimization_flag.as_bytes());
    hash_dynamic_library_abi_inputs(
        &mut hasher,
        DynamicLibraryTargetConfig::current(),
        REQUIRED_DYNAMIC_ABI_SYMBOLS,
        OPTIONAL_DYNAMIC_ABI_SYMBOLS,
    );
    hasher.update_tag("entry", canonical_entry.to_string_lossy().as_bytes());
    for (path, bytes) in &files {
        hasher.update_tag("file-path", path.to_string_lossy().as_bytes());
        hasher.update_tag("file-bytes", bytes);
    }
    Some(hasher.hex())
}

pub(super) fn prune_so_cache_dir(cache_directory: &Path, file_extension: &str) {
    let Ok(read_directory) = fs::read_dir(cache_directory) else {
        return;
    };
    let expected_suffix = format!(".{file_extension}");
    let mut entries: Vec<(u128, PathBuf)> = read_directory
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            if !name.starts_with("app_") || !name.ends_with(&expected_suffix) {
                return None;
            }
            let modified_time = entry
                .metadata()
                .ok()
                .and_then(|metadata| metadata.modified().ok())
                .and_then(|timestamp| timestamp.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |duration| duration.as_nanos());
            Some((modified_time, path))
        })
        .collect();
    if entries.len() <= MAX_CACHED_SO_FILES {
        return;
    }
    entries.sort_by_key(|(modified_time, _)| *modified_time);
    let to_remove = entries.len() - MAX_CACHED_SO_FILES;
    for (_, path) in entries.into_iter().take(to_remove) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_key_hash_changes_when_exported_abi_symbols_change() {
        let target_config = DynamicLibraryTargetConfig::for_operating_system("windows")
            .expect("windows target config");

        let mut baseline = DualHash::new();
        hash_dynamic_library_abi_inputs(
            &mut baseline,
            target_config,
            REQUIRED_DYNAMIC_ABI_SYMBOLS,
            OPTIONAL_DYNAMIC_ABI_SYMBOLS,
        );

        let mut with_extra_required = DualHash::new();
        let mut extended_required = REQUIRED_DYNAMIC_ABI_SYMBOLS.to_vec();
        extended_required.push(c"cuju_future_required_symbol");
        hash_dynamic_library_abi_inputs(
            &mut with_extra_required,
            target_config,
            &extended_required,
            OPTIONAL_DYNAMIC_ABI_SYMBOLS,
        );

        let mut with_extra_optional = DualHash::new();
        let mut extended_optional = OPTIONAL_DYNAMIC_ABI_SYMBOLS.to_vec();
        extended_optional.push(c"cuju_future_optional_symbol");
        hash_dynamic_library_abi_inputs(
            &mut with_extra_optional,
            target_config,
            REQUIRED_DYNAMIC_ABI_SYMBOLS,
            &extended_optional,
        );

        let baseline_hex = baseline.hex();
        assert_ne!(baseline_hex, with_extra_required.hex());
        assert_ne!(baseline_hex, with_extra_optional.hex());
    }
}

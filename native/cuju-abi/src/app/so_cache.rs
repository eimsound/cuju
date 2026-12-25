//! Content-hash keys, package source discovery, toolchain fingerprint, and pruning for the `.so` build cache.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::ffi::{CStr, OsStr};
use std::io;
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

#[cfg(unix)]
pub(crate) fn current_effective_uid() -> u32 {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    // SAFETY: `geteuid` takes no arguments, is thread-safe, and always succeeds on POSIX.
    unsafe { geteuid() }
}

#[cfg(not(unix))]
pub(crate) fn current_effective_uid() -> u32 {
    0
}

pub(crate) fn resolve_fallback_so_cache_dir_with_env(
    xdg_cache_home: Option<&OsStr>,
    home: Option<&OsStr>,
    temporary_root: &Path,
    uid: u32,
) -> PathBuf {
    if let Some(raw_xdg) = xdg_cache_home {
        let trimmed = raw_xdg.to_string_lossy();
        let trimmed = trimmed.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("cuju").join("so_cache");
        }
    }
    if let Some(raw_home) = home {
        let trimmed = raw_home.to_string_lossy();
        let trimmed = trimmed.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed)
                .join(".cache")
                .join("cuju")
                .join("so_cache");
        }
    }
    temporary_root.join(format!("cuju_so_cache_{uid}"))
}

/// Validates that `directory` is a real directory (never a symlink) owned by `expected_uid` with
/// private `0700`-compatible permissions (`(mode & 0o077) == 0` on Unix).
pub fn validate_private_directory_for_uid(
    directory: &Path,
    expected_uid: u32,
) -> Result<(), String> {
    let metadata = fs::symlink_metadata(directory)
        .map_err(|error| format!("failed to stat directory {}: {error}", directory.display()))?;
    if metadata.file_type().is_symlink() {
        return Err(format!(
            "refusing symlink directory {}",
            directory.display()
        ));
    }
    if !metadata.is_dir() {
        return Err(format!("{} is not a directory", directory.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != expected_uid {
            return Err(format!(
                "directory {} is owned by uid {}, expected uid {}",
                directory.display(),
                metadata.uid(),
                expected_uid
            ));
        }
        if (metadata.mode() & 0o077) != 0 {
            return Err(format!(
                "directory {} has non-private mode {:04o} (group/other bits must be 0)",
                directory.display(),
                metadata.mode() & 0o777
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = expected_uid;
    Ok(())
}

/// Validates that `directory` is a real, non-symlink directory owned by the current effective UID
/// with private `0700` permissions on Unix.
pub fn validate_private_directory(directory: &Path) -> Result<(), String> {
    validate_private_directory_for_uid(directory, current_effective_uid())
}

/// Creates `directory` with mode `0700` on Unix if missing, then verifies ownership and private
/// permissions via [`validate_private_directory`].
pub fn ensure_private_directory(directory: &Path) -> Result<(), String> {
    match fs::symlink_metadata(directory) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = fs::DirBuilder::new();
                builder.recursive(true).mode(0o700);
                builder.create(directory).map_err(|create_error| {
                    format!(
                        "failed to create private directory {}: {create_error}",
                        directory.display()
                    )
                })?;
            }
            #[cfg(not(unix))]
            {
                fs::create_dir_all(directory).map_err(|create_error| {
                    format!(
                        "failed to create private directory {}: {create_error}",
                        directory.display()
                    )
                })?;
            }
        }
        Err(error) => {
            return Err(format!(
                "failed to stat directory {}: {error}",
                directory.display()
            ));
        }
    }
    validate_private_directory(directory)
}

/// Creates a brand-new private directory (`0700` on Unix, failing if `directory` already exists)
/// and verifies ownership and private permissions via [`validate_private_directory`].
pub fn create_new_private_directory(directory: &Path) -> Result<(), String> {
    if let Some(parent) = directory.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        fs::create_dir_all(parent).map_err(|error| {
            format!(
                "failed to create parent directory {}: {error}",
                parent.display()
            )
        })?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder.create(directory).map_err(|error| {
            format!(
                "failed to create new private directory {}: {error}",
                directory.display()
            )
        })?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(directory).map_err(|error| {
            format!(
                "failed to create new private directory {}: {error}",
                directory.display()
            )
        })?;
    }
    validate_private_directory(directory)
}

pub(super) fn validate_cached_library_file(file_path: &Path) -> bool {
    let Ok(metadata) = fs::symlink_metadata(file_path) else {
        return false;
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.uid() == current_effective_uid() && (metadata.mode() & 0o022) == 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub(super) fn resolve_so_cache_dir(entry_clever_file: &Path) -> PathBuf {
    if let Ok(explicit) = env::var("CUJU_SO_CACHE_DIR")
        && !explicit.trim().is_empty()
    {
        return PathBuf::from(explicit.trim());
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
    resolve_fallback_so_cache_dir_with_env(
        env::var_os("XDG_CACHE_HOME").as_deref(),
        env::var_os("HOME").as_deref(),
        &env::temp_dir(),
        current_effective_uid(),
    )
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

    #[test]
    fn fallback_so_cache_dir_prefers_xdg_then_home_then_per_uid_never_shared_tmp() {
        let temporary_root = Path::new("/tmp");
        assert_eq!(
            resolve_fallback_so_cache_dir_with_env(
                Some(OsStr::new("/run/user/1000/xdg-cache")),
                Some(OsStr::new("/home/alice")),
                temporary_root,
                1000,
            ),
            PathBuf::from("/run/user/1000/xdg-cache/cuju/so_cache")
        );
        assert_eq!(
            resolve_fallback_so_cache_dir_with_env(
                Some(OsStr::new("   ")),
                Some(OsStr::new("/home/alice")),
                temporary_root,
                1000,
            ),
            PathBuf::from("/home/alice/.cache/cuju/so_cache")
        );
        let uid_fallback =
            resolve_fallback_so_cache_dir_with_env(None, None, temporary_root, 4242);
        assert_eq!(uid_fallback, PathBuf::from("/tmp/cuju_so_cache_4242"));
        assert_ne!(uid_fallback, PathBuf::from("/tmp/cuju_so_cache"));
    }

    #[cfg(unix)]
    #[test]
    fn private_directory_validation_enforces_mode_0700_uid_and_rejects_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        use std::time::SystemTime;

        let nanoseconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let sandbox = env::temp_dir().join(format!(
            "cuju_so_cache_sec_test_{}_{nanoseconds}",
            std::process::id()
        ));
        fs::create_dir_all(&sandbox).expect("create sandbox");

        let private_directory = sandbox.join("private_cache");
        ensure_private_directory(&private_directory).expect("create 0700 cache dir");
        validate_private_directory(&private_directory).expect("0700 dir owned by uid must pass");

        // Wrong expected UID must be rejected.
        let wrong_uid = current_effective_uid().wrapping_add(1);
        assert!(
            validate_private_directory_for_uid(&private_directory, wrong_uid).is_err(),
            "directory owned by another uid must fail validation"
        );

        // Symlink pointing to a valid 0700 directory must still be rejected.
        let symlink_directory = sandbox.join("symlink_cache");
        symlink(&private_directory, &symlink_directory).expect("create symlink");
        assert!(
            validate_private_directory(&symlink_directory).is_err(),
            "symlink cache directory must be rejected"
        );
        assert!(
            ensure_private_directory(&symlink_directory).is_err(),
            "ensure_private_directory must refuse existing symlink"
        );

        // World-readable/writable (0755 and 0777) directories must be rejected.
        let world_directory = sandbox.join("world_cache");
        fs::create_dir(&world_directory).expect("create world dir");
        for mode in [0o755, 0o775, 0o777] {
            fs::set_permissions(&world_directory, fs::Permissions::from_mode(mode))
                .expect("chmod world dir");
            assert!(
                validate_private_directory(&world_directory).is_err(),
                "mode {mode:04o} must be rejected"
            );
            assert!(
                ensure_private_directory(&world_directory).is_err(),
                "ensure_private_directory must refuse pre-existing mode {mode:04o}"
            );
        }

        // Pre-existing path must fail `create_new_private_directory`.
        assert!(create_new_private_directory(&private_directory).is_err());
        let fresh_staging = sandbox.join("fresh_staging");
        create_new_private_directory(&fresh_staging).expect("create_new_private_directory");
        validate_private_directory(&fresh_staging).expect("fresh staging dir is valid 0700");

        let _ = fs::remove_dir_all(&sandbox);
    }
}

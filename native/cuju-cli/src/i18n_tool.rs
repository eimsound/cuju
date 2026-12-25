//! Zero-global-install `clever-i18n` generator discovery, on-demand cache build, and hook runner
//! (`ADR-014`).

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use cuju_platform::fnv1a64;

use crate::error::CliError;
use crate::manifest::{CleverManifest, CujuManifest, validate_locale_tag};

static CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// How `clever-i18n` was resolved for a Cuju project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum I18nToolSource {
    /// Explicit `[i18n].generator` path in `cuju.toml`.
    ExplicitConfig,
    /// Explicit `CUJU_I18N_BIN` environment variable.
    EnvVar,
    /// Prebuilt binary discovered inside the project's `clever.toml` dependency graph
    /// (`bin/clever-i18n`, `target/release/clever-i18n`, or `target/debug/clever-i18n`).
    DependencyPrebuilt { package_root: PathBuf },
    /// Source-only `clever-i18n` dependency (`Cargo.toml` found); builds on demand into cache via
    /// [`ensure_built_in_cache`].
    DependencyCargoSource { package_root: PathBuf },
    /// Fallback `clever-i18n` executable on system `PATH`.
    SystemPath,
}

impl I18nToolSource {
    /// Short human-readable label for `cuju doctor` output.
    pub fn label(&self) -> &'static str {
        match self {
            Self::ExplicitConfig => "explicit (cuju.toml [i18n].generator)",
            Self::EnvVar => "explicit (CUJU_I18N_BIN)",
            Self::DependencyPrebuilt { .. } => "dependency-auto (prebuilt)",
            Self::DependencyCargoSource { .. } => {
                "dependency-auto (Cargo source, cached on demand)"
            }
            Self::SystemPath => "PATH fallback",
        }
    }
}

/// Resolution result returned by [`resolve_clever_i18n_generator`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedI18nTool {
    /// Path to an executable `clever-i18n` binary if already available, or `None` when
    /// `source` is [`I18nToolSource::DependencyCargoSource`] awaiting [`ensure_built_in_cache`].
    pub binary_path: Option<PathBuf>,
    pub source: I18nToolSource,
}

impl ResolvedI18nTool {
    /// Returns the executable binary path, building and caching it first if `source` is a
    /// source-only Cargo dependency.
    pub fn ensure_executable(&self) -> Result<PathBuf, CliError> {
        if let Some(ref binary) = self.binary_path {
            return Ok(binary.clone());
        }
        match &self.source {
            I18nToolSource::DependencyCargoSource { package_root } => {
                ensure_built_in_cache(package_root)
            }
            _ => Err(CliError::i18n(
                "resolved clever-i18n entry had no executable binary path",
            )),
        }
    }
}

/// Resolves the `clever-i18n` generator following `ADR-014`'s strict priority chain:
/// 1. Explicit `manifest.i18n.generator` or `CUJU_I18N_BIN` env var;
/// 2. Recursive `clever.toml` `[deps]` path dependency graph walk (with cycle detection)
///    inspecting `cuju.i18n`/`cuju-i18n` -> `i18n`/`clever.i18n`/`clever-i18n` (both dep dir and parent
///    dir) for `bin/clever-i18n`, `target/release/clever-i18n`, `target/debug/clever-i18n`, or
///    `Cargo.toml`;
/// 3. Fallback to `clever-i18n` on system `PATH`;
/// 4. Actionable error pointing to `cuju doctor`.
pub fn resolve_clever_i18n_generator(
    project_root: &Path,
    manifest: &CujuManifest,
) -> Result<ResolvedI18nTool, CliError> {
    resolve_clever_i18n_generator_with_env(
        project_root,
        manifest,
        env::var("CUJU_I18N_BIN").ok().as_deref(),
        env::var_os("PATH").as_deref(),
    )
}

/// Deterministic variant of [`resolve_clever_i18n_generator`] accepting explicit `CUJU_I18N_BIN`
/// and `PATH` values for isolated unit testing.
pub fn resolve_clever_i18n_generator_with_env(
    project_root: &Path,
    manifest: &CujuManifest,
    environment_binary: Option<&str>,
    path_environment: Option<&std::ffi::OsStr>,
) -> Result<ResolvedI18nTool, CliError> {
    // 1a. Explicit `cuju.toml` `[i18n].generator`
    if let Some(ref raw_generator) = manifest.i18n.generator {
        let candidate = resolve_relative_to(project_root, Path::new(raw_generator));
        if is_executable_file(&candidate) {
            return Ok(ResolvedI18nTool {
                binary_path: Some(candidate),
                source: I18nToolSource::ExplicitConfig,
            });
        }
        return Err(CliError::i18n(format!(
            "configured [i18n].generator `{}` (resolved: `{}`) does not exist or is not executable; run `cuju doctor` to inspect tool resolution",
            raw_generator,
            candidate.display()
        )));
    }

    // 1b. Explicit `CUJU_I18N_BIN` environment variable
    if let Some(raw_environment) = environment_binary {
        let trimmed = raw_environment.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if is_executable_file(&candidate) {
                return Ok(ResolvedI18nTool {
                    binary_path: Some(candidate),
                    source: I18nToolSource::EnvVar,
                });
            }
            return Err(CliError::i18n(format!(
                "CUJU_I18N_BIN=`{trimmed}` does not exist or is not executable; run `cuju doctor` to diagnose"
            )));
        }
    }

    // 2. Walk `clever.toml` `[deps]` path dependency graph recursively (with cycle detection)
    if let Some(found) = discover_in_clever_dep_graph(project_root) {
        return Ok(found);
    }

    // 3. Fallback to `clever-i18n` on system `PATH`
    if let Some(on_path) = find_executable_in_path("clever-i18n", path_environment) {
        return Ok(ResolvedI18nTool {
            binary_path: Some(on_path),
            source: I18nToolSource::SystemPath,
        });
    }

    // 4. Clear actionable error pointing to `cuju doctor`
    Err(CliError::i18n(
        "could not locate `clever-i18n` generator. To resolve this:\n\
         1. Add `cuju.i18n` or `i18n` as a path dependency in `clever.toml` (auto-discovered without global install), OR\n\
         2. Set `[i18n].generator = \"/path/to/clever-i18n\"` in `cuju.toml` or export `CUJU_I18N_BIN`, OR\n\
         3. Install `clever-i18n` onto your `PATH`.\n\
         Run `cuju doctor` for detailed diagnostics.",
    ))
}

/// Walks the `clever.toml` `[deps]` path dependency graph starting at `project_root` with cycle
/// detection, prioritizing prebuilt binaries over Cargo source roots.
fn discover_in_clever_dep_graph(project_root: &Path) -> Option<ResolvedI18nTool> {
    let mut queue: VecDeque<PathBuf> = VecDeque::new();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut cargo_source_fallback: Option<PathBuf> = None;

    let canonical_root = canonical_or_owned(project_root);
    visited.insert(canonical_root.clone());
    queue.push_back(canonical_root);

    while let Some(directory) = queue.pop_front() {
        let clever_toml = directory.join("clever.toml");
        let Ok(parsed) = CleverManifest::load(&clever_toml) else {
            continue;
        };

        for (dependency_key, relative_path) in &parsed.path_dependencies {
            let raw_dependency_directory = resolve_relative_to(&directory, relative_path);
            let dependency_directory = canonical_or_owned(&raw_dependency_directory);

            // Inspect target package manifest if present so we can match both dep key and package name.
            let target_package_name =
                CleverManifest::load(&dependency_directory.join("clever.toml"))
                    .ok()
                    .map(|manifest| manifest.package_name);

            let is_clever_i18n = is_clever_i18n_name(dependency_key)
                || target_package_name
                    .as_deref()
                    .is_some_and(is_clever_i18n_name);
            let is_cuju_i18n = is_cuju_i18n_name(dependency_key)
                || target_package_name
                    .as_deref()
                    .is_some_and(is_cuju_i18n_name);

            if is_clever_i18n || is_cuju_i18n {
                // Check both the dep dir and its parent dir (e.g. `clever-i18n/runtime` -> `clever-i18n/`).
                let mut candidate_roots = vec![dependency_directory.clone()];
                if let Some(parent) = dependency_directory.parent()
                    && !parent.as_os_str().is_empty()
                {
                    candidate_roots.push(parent.to_path_buf());
                }

                for package_root in candidate_roots {
                    if let Some(binary) = find_prebuilt_in_pkg_root(&package_root) {
                        return Some(ResolvedI18nTool {
                            binary_path: Some(binary),
                            source: I18nToolSource::DependencyPrebuilt { package_root },
                        });
                    }
                    if is_clever_i18n
                        && cargo_source_fallback.is_none()
                        && has_clever_i18n_cargo_manifest(&package_root)
                    {
                        cargo_source_fallback = Some(package_root);
                    }
                }
            }

            if dependency_directory.is_dir() && visited.insert(dependency_directory.clone()) {
                queue.push_back(dependency_directory);
            }
        }
    }

    cargo_source_fallback.map(|package_root| ResolvedI18nTool {
        binary_path: None,
        source: I18nToolSource::DependencyCargoSource { package_root },
    })
}

fn is_clever_i18n_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "i18n" | "clever.i18n" | "clever-i18n" | "clever_i18n"
    )
}

fn is_cuju_i18n_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cuju.i18n" | "cuju-i18n" | "cuju_i18n"
    )
}

fn find_prebuilt_in_pkg_root(package_root: &Path) -> Option<PathBuf> {
    let binary_name = exe_name("clever-i18n");
    let explicit_staged = package_root.join("bin").join(&binary_name);
    if is_executable_file(&explicit_staged) {
        return Some(explicit_staged);
    }
    let cargo_candidates = [
        package_root
            .join("target")
            .join("release")
            .join(&binary_name),
        package_root.join("target").join("debug").join(&binary_name),
    ];
    let mut best: Option<(Option<SystemTime>, PathBuf)> = None;
    for candidate in cargo_candidates {
        if !is_executable_file(&candidate) {
            continue;
        }
        let modified = fs::metadata(&candidate)
            .ok()
            .and_then(|metadata| metadata.modified().ok());
        let should_replace = match &best {
            None => true,
            Some((best_modified, _)) => match (modified, *best_modified) {
                (Some(current_time), Some(best_time)) => current_time > best_time,
                (Some(_), None) => true,
                _ => false,
            },
        };
        if should_replace {
            best = Some((modified, candidate));
        }
    }
    best.map(|(_, path)| path)
}

fn has_clever_i18n_cargo_manifest(package_root: &Path) -> bool {
    let cargo_toml = package_root.join("Cargo.toml");
    let Ok(contents) = fs::read_to_string(&cargo_toml) else {
        return false;
    };
    contents.contains("clever-i18n")
}

/// Computes the deterministic cache directory `${XDG_CACHE_HOME:-$HOME/.cache}/cuju/tools/clever-i18n-<hash>/`
/// for a source-only `clever-i18n` package root.
pub fn cache_dir_for_source_pkg(package_root: &Path) -> Result<PathBuf, CliError> {
    let cache_base = if let Ok(xdg_cache_home) = env::var("XDG_CACHE_HOME")
        && !xdg_cache_home.trim().is_empty()
    {
        PathBuf::from(xdg_cache_home)
    } else if let Ok(home) = env::var("HOME")
        && !home.trim().is_empty()
    {
        PathBuf::from(home).join(".cache")
    } else {
        env::temp_dir()
    };

    let canonical_root = canonical_or_owned(package_root);
    let mut hash_input = Vec::new();
    hash_input.extend_from_slice(canonical_root.to_string_lossy().as_bytes());
    hash_input.push(0);
    if let Ok(toml_bytes) = fs::read(canonical_root.join("Cargo.toml")) {
        hash_input.extend_from_slice(&toml_bytes);
    }
    hash_input.push(0);
    if let Ok(lock_bytes) = fs::read(canonical_root.join("Cargo.lock")) {
        hash_input.extend_from_slice(&lock_bytes);
    }
    hash_input.push(0);

    // Fingerprint local Rust source files and workspace member manifests under `src/` and
    // `crates/` so edits to a path-dependency `clever-i18n` checkout bust the cache.
    let mut source_files = Vec::new();
    for subdirectory in ["src", "crates"] {
        let root = canonical_root.join(subdirectory);
        if root.is_dir() {
            let mut visited = HashSet::new();
            collect_rust_source_files(&canonical_root, &root, &mut visited, &mut source_files);
        }
    }
    source_files.sort();
    for relative_path in source_files {
        hash_input.extend_from_slice(relative_path.to_string_lossy().as_bytes());
        hash_input.push(0);
        let full = canonical_root.join(&relative_path);
        if let Ok(bytes) = fs::read(&full) {
            hash_input.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            hash_input.extend_from_slice(&bytes);
        } else if let Ok(metadata) = fs::metadata(&full) {
            hash_input.extend_from_slice(&metadata.len().to_le_bytes());
        }
        hash_input.push(0);
    }

    let hash = fnv1a64(&hash_input);
    Ok(cache_base
        .join("cuju")
        .join("tools")
        .join(format!("clever-i18n-{hash:016x}")))
}

fn collect_rust_source_files(
    package_root: &Path,
    directory: &Path,
    visited: &mut HashSet<PathBuf>,
    output: &mut Vec<PathBuf>,
) {
    let canonical_directory = canonical_or_owned(directory);
    if !visited.insert(canonical_directory) {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|file_name| file_name.to_str()) else {
            continue;
        };
        if name.starts_with('.') || name == "target" {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_rust_source_files(package_root, &path, visited, output);
        } else if file_type.is_file()
            && (name == "Cargo.toml"
                || path.extension().and_then(|extension| extension.to_str()) == Some("rs"))
            && let Ok(relative_path) = path.strip_prefix(package_root)
        {
            output.push(relative_path.to_path_buf());
        }
    }
}

/// Builds `clever-i18n-cli` from a source-only dependency `package_root` into
/// `${XDG_CACHE_HOME:-$HOME/.cache}/cuju/tools/clever-i18n-<hash>/` and reuses the cached binary on
/// subsequent invocations.
pub fn ensure_built_in_cache(package_root: &Path) -> Result<PathBuf, CliError> {
    let manifest_path = package_root.join("Cargo.toml");
    if !manifest_path.is_file() {
        return Err(CliError::i18n(format!(
            "cannot build clever-i18n from {}: Cargo.toml not found",
            package_root.display()
        )));
    }

    let cache_directory = cache_dir_for_source_pkg(package_root)?;
    let binary_name = exe_name("clever-i18n");
    let cached_binary = cache_directory.join("bin").join(&binary_name);
    if is_executable_file(&cached_binary) {
        return Ok(cached_binary);
    }

    let target_directory = cache_directory.join("target");
    fs::create_dir_all(cache_directory.join("bin")).map_err(|error| {
        CliError::io(
            format!(
                "failed to create clever-i18n cache directory {}",
                cache_directory.display()
            ),
            error,
        )
    })?;

    let cargo_binary = env::var("CARGO").unwrap_or_else(|_| String::from("cargo"));
    let output = Command::new(&cargo_binary)
        .arg("build")
        .arg("--release")
        .arg("--manifest-path")
        .arg(&manifest_path)
        .arg("--package")
        .arg("clever-i18n-cli")
        .arg("--bin")
        .arg("clever-i18n")
        .arg("--target-dir")
        .arg(&target_directory)
        .output()
        .map_err(|error| {
            CliError::i18n(format!(
                "failed to invoke `{cargo_binary}` to build clever-i18n from {}: {error}",
                package_root.display()
            ))
        })?;

    if !output.status.success() {
        return Err(CliError::process(
            format!("{cargo_binary} build --release --package clever-i18n-cli"),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }

    let built_binary = target_directory.join("release").join(&binary_name);
    if !is_executable_file(&built_binary) {
        return Err(CliError::i18n(format!(
            "cargo build succeeded but expected binary `{}` was not produced",
            built_binary.display()
        )));
    }

    let sequence = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let staging_binary = cache_directory.join("bin").join(format!(
        ".{binary_name}.tmp.{}.{sequence}.{nanoseconds}",
        std::process::id()
    ));
    let mut staging_guard = StagingFileGuard(Some(staging_binary.clone()));

    fs::copy(&built_binary, &staging_binary).map_err(|error| {
        CliError::io(
            format!(
                "failed to copy built clever-i18n binary to staging path {}",
                staging_binary.display()
            ),
            error,
        )
    })?;
    fs::rename(&staging_binary, &cached_binary).map_err(|error| {
        CliError::io(
            format!(
                "failed to atomically install clever-i18n binary into cache {}",
                cached_binary.display()
            ),
            error,
        )
    })?;
    staging_guard.disarm();
    Ok(cached_binary)
}

struct StagingFileGuard(Option<PathBuf>);

impl StagingFileGuard {
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for StagingFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

/// Runs `clever-i18n gen` before `dev` / `test` / `build` whenever `manifest.i18n.enabled == true`.
/// Returns `Ok(None)` when `[i18n]` is disabled, or `Ok(Some(tool_path))` when codegen ran.
pub fn run_i18n_codegen_if_enabled(
    project_root: &Path,
    manifest: &CujuManifest,
) -> Result<Option<PathBuf>, CliError> {
    if !manifest.i18n.enabled {
        return Ok(None);
    }

    let resolved = resolve_clever_i18n_generator(project_root, manifest)?;
    let binary_path = resolved.ensure_executable()?;

    let explicit_config = project_root.join("clever-i18n.toml");
    let config_path = if explicit_config.is_file() {
        explicit_config
    } else {
        synthesize_clever_i18n_config(project_root, manifest)?
    };

    let output = Command::new(&binary_path)
        .arg("gen")
        .arg("--config")
        .arg(&config_path)
        .current_dir(project_root)
        .output()
        .map_err(|error| {
            CliError::i18n(format!(
                "failed to invoke `{}`: {error}",
                binary_path.display()
            ))
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let combined = if stderr.trim().is_empty() {
            stdout.into_owned()
        } else {
            stderr.into_owned()
        };
        return Err(CliError::process(
            format!(
                "{} gen --config {}",
                binary_path.display(),
                config_path.display()
            ),
            output.status.code(),
            combined,
        ));
    }

    Ok(Some(binary_path))
}

pub(crate) fn synthesize_clever_i18n_config(
    project_root: &Path,
    manifest: &CujuManifest,
) -> Result<PathBuf, CliError> {
    let absolute_project_root = absolutize_project_root(project_root);
    let absolute_locales_directory = absolute_project_root.join(&manifest.i18n.locales_directory);
    let mut locales = BTreeSet::new();
    locales.insert(manifest.i18n.default_locale.clone());

    if let Ok(entries) = fs::read_dir(&absolute_locales_directory) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|file_name| file_name.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                if validate_locale_tag(name).is_ok() {
                    locales.insert(name.to_owned());
                }
            } else if path.is_file()
                && let Some(stem) = name.strip_suffix(".ftl")
                && !stem.is_empty()
                && validate_locale_tag(stem).is_ok()
            {
                locales.insert(stem.to_owned());
            }
        }
    }

    let relative_output_path = Path::new(&manifest.i18n.output_directory);
    let output_file = if relative_output_path
        .extension()
        .and_then(|extension| extension.to_str())
        == Some("clvr")
    {
        absolute_project_root.join(relative_output_path)
    } else {
        absolute_project_root
            .join(relative_output_path)
            .join("messages.clvr")
    };

    let package_name = CleverManifest::load_from_project(&absolute_project_root)
        .ok()
        .map(|manifest| manifest.package_name);

    let locales_list: Vec<String> = locales
        .into_iter()
        .map(|locale| format!("\"{}\"", escape_toml_string(&locale)))
        .collect();

    let mut toml = format!(
        "[i18n]\n\
         default_locale = \"{}\"\n\
         locales = [{}]\n\
         locales_dir = \"{}\"\n\
         use_isolating = true\n\
         missing_key_policy = \"fallback\"\n\
         \n\
         [codegen]\n",
        escape_toml_string(&manifest.i18n.default_locale),
        locales_list.join(", "),
        escape_toml_string(&absolute_locales_directory.to_string_lossy()),
    );
    if let Some(package_name) = package_name {
        toml.push_str(&format!(
            "package = \"{}\"\n",
            escape_toml_string(&package_name)
        ));
    }
    toml.push_str(&format!(
        "output = \"{}\"\n\
         locale_enum = \"AppLocale\"\n",
        escape_toml_string(&output_file.to_string_lossy()),
    ));

    let cuju_directory = absolute_project_root.join(".cuju");
    fs::create_dir_all(&cuju_directory).map_err(|error| {
        CliError::io(
            format!(
                "failed to create {} for synthesized clever-i18n.toml",
                cuju_directory.display()
            ),
            error,
        )
    })?;
    let config_path = cuju_directory.join("clever-i18n.toml");
    fs::write(&config_path, toml).map_err(|error| {
        CliError::io(format!("failed to write {}", config_path.display()), error)
    })?;
    Ok(config_path)
}

fn absolutize_project_root(project_root: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(project_root) {
        return canonical;
    }
    if project_root.is_absolute() {
        return project_root.to_path_buf();
    }
    env::current_dir()
        .map(|current_directory| current_directory.join(project_root))
        .unwrap_or_else(|_| project_root.to_path_buf())
}

pub(crate) fn escape_toml_string(text: &str) -> String {
    crate::clever_ffi::escape_toml_str(text)
}

fn resolve_relative_to(base: &Path, target: &Path) -> PathBuf {
    if target.is_absolute() {
        target.to_path_buf()
    } else {
        base.join(target)
    }
}

fn canonical_or_owned(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_owned()
    }
}

/// Finds an executable file named `program` in a `PATH`-formatted environment variable.
pub fn find_executable_in_path(
    program: &str,
    path_environment: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let raw = path_environment?;
    let binary = exe_name(program);
    for directory in env::split_paths(raw) {
        let candidate = directory.join(&binary);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Returns `true` when `path` is a regular file with executable permissions.
pub fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (metadata.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

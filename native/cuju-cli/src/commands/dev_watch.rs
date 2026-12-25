//! Metadata watcher used by interactive `cuju dev`: re-runs `[i18n]` codegen and refreshes the
//! native entry when `cuju.toml`, `clever.toml`, assets, or locales change.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use crate::codegen::resolve_native_entry;
use crate::error::CliError;
use crate::i18n_tool::run_i18n_codegen_if_enabled;
use crate::manifest::{CleverManifest, CujuManifest};

/// Lightweight watcher polling `cuju.toml`, `clever.toml`, `assets/`, and `locales/` during
/// interactive `cuju dev` and re-running `[i18n]` + ABI shim/asset codegen whenever metadata or
/// non-`.clvr` inputs change.
pub(super) struct DevMetadataWatcher {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl DevMetadataWatcher {
    pub(super) fn spawn(project_directory: PathBuf) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_background = Arc::clone(&stop);
        let handle = thread::Builder::new()
            .name(String::from("cuju-dev-meta-watch"))
            .spawn(move || {
                let mut tracker = ProjectMetadataTracker::new(project_directory.clone());
                let mut baseline = tracker.snapshot();
                while !stop_background.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(200));
                    if stop_background.load(Ordering::Acquire) {
                        break;
                    }
                    let current = tracker.snapshot();
                    if current != baseline {
                        let changed_paths = diff_snapshot_paths(&baseline, &current);
                        baseline = current;
                        if let Some(manifest) = tracker.cached_manifest().cloned()
                            && let Err(error) = refresh_codegen_and_touch_watched(
                                &project_directory,
                                &manifest,
                                &changed_paths,
                            )
                        {
                            eprintln!("cuju dev: codegen refresh failed: {error}");
                        }
                    }
                }
            })
            .ok();
        Self { stop, handle }
    }

    pub(super) fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for DevMetadataWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) struct ProjectMetadataTracker {
    project_directory: PathBuf,
    last_cuju_toml_stamp: Option<(u64, Option<SystemTime>)>,
    cuju_toml_initialized: bool,
    cached_manifest: Option<CujuManifest>,
    parse_count: usize,
}

impl ProjectMetadataTracker {
    pub(crate) fn new(project_directory: PathBuf) -> Self {
        Self {
            project_directory,
            last_cuju_toml_stamp: None,
            cuju_toml_initialized: false,
            cached_manifest: None,
            parse_count: 0,
        }
    }

    pub(crate) fn snapshot(&mut self) -> BTreeMap<PathBuf, (u64, Option<SystemTime>)> {
        let mut output = BTreeMap::new();
        let cuju_toml = self.project_directory.join("cuju.toml");
        record_stamp(&cuju_toml, &mut output);
        record_stamp(&self.project_directory.join("clever.toml"), &mut output);
        record_stamp(
            &self.project_directory.join("clever-i18n.toml"),
            &mut output,
        );

        let cuju_stamp = output.get(&cuju_toml).copied();
        if !self.cuju_toml_initialized || cuju_stamp != self.last_cuju_toml_stamp {
            self.cuju_toml_initialized = true;
            self.last_cuju_toml_stamp = cuju_stamp;
            if cuju_stamp.is_some() {
                self.parse_count += 1;
                self.cached_manifest =
                    CujuManifest::load_from_project(&self.project_directory).ok();
            } else {
                self.cached_manifest = None;
            }
        }

        if let Some(manifest) = &self.cached_manifest {
            scan_tree_stamps(
                &self.project_directory.join(&manifest.assets.directory),
                &mut output,
            );
            scan_tree_stamps(
                &self
                    .project_directory
                    .join(&manifest.i18n.locales_directory),
                &mut output,
            );
        }
        output
    }

    pub(crate) fn cached_manifest(&self) -> Option<&CujuManifest> {
        self.cached_manifest.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn parse_count(&self) -> usize {
        self.parse_count
    }
}

fn scan_tree_stamps(directory: &Path, output: &mut BTreeMap<PathBuf, (u64, Option<SystemTime>)>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|file_name| file_name.to_str())
            && name.starts_with('.')
        {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            scan_tree_stamps(&path, output);
        } else if file_type.is_file() {
            record_stamp(&path, output);
        }
    }
}

fn record_stamp(path: &Path, output: &mut BTreeMap<PathBuf, (u64, Option<SystemTime>)>) {
    if let Ok(metadata) = fs::metadata(path)
        && metadata.is_file()
    {
        output.insert(
            path.to_path_buf(),
            (metadata.len(), metadata.modified().ok()),
        );
    }
}

fn diff_snapshot_paths(
    previous: &BTreeMap<PathBuf, (u64, Option<SystemTime>)>,
    current: &BTreeMap<PathBuf, (u64, Option<SystemTime>)>,
) -> Vec<PathBuf> {
    let mut changed = Vec::new();
    for (path, current_stamp) in current {
        if previous.get(path) != Some(current_stamp) {
            changed.push(path.clone());
        }
    }
    for path in previous.keys() {
        if !current.contains_key(path) {
            changed.push(path.clone());
        }
    }
    changed
}

fn file_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let metadata = fs::metadata(path).ok()?;
    metadata
        .is_file()
        .then(|| (metadata.len(), metadata.modified().ok()))
}

fn bump_file_mtime(path: &Path) {
    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    if !metadata.is_file() {
        return;
    }
    let now = SystemTime::now();
    let target_time = match metadata.modified().ok() {
        Some(previous) if previous >= now => previous + Duration::from_millis(2),
        Some(previous) if now.duration_since(previous).unwrap_or_default() < Duration::from_millis(2) => {
            previous + Duration::from_millis(2)
        }
        _ => now,
    };
    if let Ok(file) = OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(target_time);
    }
}

/// Re-runs `[i18n]` and `.cuju/` entry/asset codegen, then ensures at least one watched `.clvr`
/// file stamp advances whenever `assets/` (including `embed = true` content edits) or
/// `locales/*.ftl` changes so `clever-hot-reload` reliably triggers a rebuild.
pub(crate) fn refresh_codegen_and_touch_watched(
    project_directory: &Path,
    manifest: &CujuManifest,
    changed_paths: &[PathBuf],
) -> Result<(), CliError> {
    let clever_manifest = CleverManifest::load_from_project(project_directory)?;
    let app_config_path = project_directory.join(".cuju").join("app_config.clvr");
    let assets_clvr_path = project_directory.join(".cuju").join("assets.clvr");
    let before_app_config = file_stamp(&app_config_path);
    let before_assets_clvr = file_stamp(&assets_clvr_path);

    let i18n_error = run_i18n_codegen_if_enabled(project_directory, manifest).err();
    let resolved = resolve_native_entry(project_directory, manifest, &clever_manifest)?;

    let assets_directory = project_directory.join(&manifest.assets.directory);
    let locales_directory = project_directory.join(&manifest.i18n.locales_directory);
    let assets_changed = changed_paths
        .iter()
        .any(|path| path.starts_with(&assets_directory));
    let locales_changed = changed_paths.iter().any(|path| {
        path.starts_with(&locales_directory)
            && path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension == "ftl")
    });

    let app_config_stamp_changed = file_stamp(&app_config_path) != before_app_config;
    let assets_clvr_stamp_changed = file_stamp(&assets_clvr_path) != before_assets_clvr;

    if ((assets_changed && (manifest.assets.embed || !assets_clvr_stamp_changed))
        || locales_changed)
        && !app_config_stamp_changed
    {
        // `.cuju/app_config.clvr` is always present and passed via `-w` to `clever-hot-reload`.
        bump_file_mtime(&resolved.app_config_file);
        if let Some(ref assets_file) = resolved.assets_file {
            bump_file_mtime(assets_file);
        }
        if resolved.used_entry_shim {
            bump_file_mtime(&resolved.entry_file);
        }
    }

    if let Some(error) = i18n_error {
        return Err(error);
    }
    Ok(())
}

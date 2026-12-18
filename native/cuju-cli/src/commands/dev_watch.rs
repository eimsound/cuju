//! Metadata watcher used by interactive `cuju dev`: re-runs `[i18n]` codegen and refreshes the
//! native entry when `cuju.toml`, `clever.toml`, assets, or locales change.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use crate::codegen::resolve_native_entry;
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
                        baseline = current;
                        if let (Some(manifest), Ok(clever_manifest)) = (
                            tracker.cached_manifest().cloned(),
                            CleverManifest::load_from_project(&project_directory),
                        ) {
                            if let Err(error) =
                                run_i18n_codegen_if_enabled(&project_directory, &manifest)
                            {
                                eprintln!("cuju dev: i18n codegen failed: {error}");
                            }
                            if let Err(error) = resolve_native_entry(
                                &project_directory,
                                &manifest,
                                &clever_manifest,
                            ) {
                                eprintln!("cuju dev: native entry refresh failed: {error}");
                            }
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

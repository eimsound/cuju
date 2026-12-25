//! Background `.clvr` file watcher and `.so` hot-reloader using pure `std` (zero extra crates).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cuju_abi::{
    AbiError, compile_dynamic_library, create_new_private_directory, dynamic_library_filename,
    validate_private_directory,
};
use cuju_platform::{PlatformError, PlatformWaker};

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

/// Configuration for [`HotReloader`].
#[derive(Clone, Debug)]
pub struct HotReloaderConfig {
    pub entry_clever_path: PathBuf,
    pub watch_directories: Vec<PathBuf>,
    pub poll_interval: Duration,
    pub debounce: Duration,
}

impl HotReloaderConfig {
    /// Creates a config with sensible defaults (150ms poll interval, 120ms debounce).
    pub fn new(entry_clever_path: PathBuf, watch_directories: Vec<PathBuf>) -> Self {
        Self {
            entry_clever_path,
            watch_directories,
            poll_interval: Duration::from_millis(150),
            debounce: Duration::from_millis(120),
        }
    }
}

/// Event emitted by [`HotReloader`] after attempting to recompile the Clever entry module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotReloadEvent {
    /// A new shared library was compiled and is ready for `CleverApp::reload_dynamic`.
    Compiled {
        generation: u64,
        shared_library_path: PathBuf,
    },
    /// Recompilation failed; the host must keep running the previously loaded `.so`.
    CompileFailed { generation: u64, error: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    length: u64,
    modified: Option<SystemTime>,
}

struct StopSignal {
    stopped: Mutex<bool>,
    flag: AtomicBool,
    condition_variable: Condvar,
}

impl StopSignal {
    fn new() -> Self {
        Self {
            stopped: Mutex::new(false),
            flag: AtomicBool::new(false),
            condition_variable: Condvar::new(),
        }
    }

    fn is_stopped(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    fn signal(&self) {
        self.flag.store(true, Ordering::Release);
        if let Ok(mut guard) = self.stopped.lock() {
            *guard = true;
            self.condition_variable.notify_all();
        }
    }

    /// Sleeps up to `duration`, returning `true` early if stop was signaled.
    fn wait_timeout(&self, duration: Duration) -> bool {
        if self.is_stopped() {
            return true;
        }
        let Ok(guard) = self.stopped.lock() else {
            return true;
        };
        if *guard {
            return true;
        }
        let (guard, _) = self
            .condition_variable
            .wait_timeout_while(guard, duration, |stopped| !*stopped)
            .unwrap_or_else(|poison_error| poison_error.into_inner());
        *guard
    }
}

/// Manages temporary `.so` build artifacts and a background `.clvr` polling thread.
pub struct HotReloader {
    config: HotReloaderConfig,
    temporary_directory: PathBuf,
    /// Watched files as they were before the first compile, so an edit made while it runs is noticed
    /// once the watcher starts.
    initial_snapshot: BTreeMap<PathBuf, FileStamp>,
    generation: Arc<AtomicU64>,
    stop: Arc<StopSignal>,
    thread: Option<JoinHandle<()>>,
}

impl HotReloader {
    /// Creates a new [`HotReloader`] with a dedicated private (`0700`) temporary directory cleaned up on drop.
    pub fn new(config: HotReloaderConfig) -> Result<Self, PlatformError> {
        let temporary_directory = create_hot_reload_staging_dir(&std::env::temp_dir())?;

        Ok(Self {
            initial_snapshot: scan_clvr_files(&config.entry_clever_path, &config.watch_directories),
            config,
            temporary_directory,
            generation: Arc::new(AtomicU64::new(0)),
            stop: Arc::new(StopSignal::new()),
            thread: None,
        })
    }

    /// Returns the configured entry `.clvr` path.
    pub fn entry_clvr(&self) -> &Path {
        &self.config.entry_clever_path
    }

    /// Returns the watched directories.
    pub fn watch_dirs(&self) -> &[PathBuf] {
        &self.config.watch_directories
    }

    /// Returns the temporary output directory holding generated `libcuju_app_gen_<n>.so` files.
    pub fn temp_dir(&self) -> &Path {
        &self.temporary_directory
    }

    /// Compiles the current `entry_clever_path` into the next uniquely-named generation library.
    pub fn compile_next_generation(&self) -> Result<(u64, PathBuf), AbiError> {
        validate_private_directory(&self.temporary_directory).map_err(|error| {
            AbiError::CompileFailed(format!("unsafe hot-reload staging directory: {error}"))
        })?;
        let generation = self.generation.fetch_add(1, Ordering::AcqRel);
        let shared_library_path =
            self.temporary_directory
                .join(dynamic_library_filename(&format!(
                    "cuju_app_gen_{generation}"
                )));
        compile_dynamic_library(&self.config.entry_clever_path, &shared_library_path)?;
        Ok((generation, shared_library_path))
    }

    /// Starts the background file-watcher thread.
    ///
    /// Whenever any `.clvr` file in `watch_directories` (or `entry_clever_path`) changes after
    /// [`HotReloader::new`] and stabilizes past `debounce`, recompiles `entry_clever_path` into a fresh
    /// `.so` and delivers [`HotReloadEvent`] on the UI thread via `waker`.
    pub fn start_watching<F>(
        &mut self,
        waker: Arc<dyn PlatformWaker>,
        on_event: F,
    ) -> Result<(), PlatformError>
    where
        F: Fn(HotReloadEvent) + Send + Sync + 'static,
    {
        if self.thread.is_some() {
            return Ok(());
        }

        let entry_clever_path = self.config.entry_clever_path.clone();
        let watch_directories = self.config.watch_directories.clone();
        let poll_interval = self.config.poll_interval.max(Duration::from_millis(10));
        let debounce = self.config.debounce;
        let temporary_directory = self.temporary_directory.clone();
        let generation = Arc::clone(&self.generation);
        let stop = Arc::clone(&self.stop);
        let on_event = Arc::new(on_event);
        let initial_snapshot = self.initial_snapshot.clone();

        let handle = thread::Builder::new()
            .name(String::from("cuju-hot-reload"))
            .spawn(move || {
                let mut baseline = initial_snapshot;
                let mut pending_snapshot: Option<BTreeMap<PathBuf, FileStamp>> = None;
                let mut last_change_at: Option<Instant> = None;

                while !stop.is_stopped() {
                    let wait_for = if pending_snapshot.is_some() {
                        poll_interval.min(Duration::from_millis(40))
                    } else {
                        poll_interval
                    };
                    if stop.wait_timeout(wait_for) {
                        break;
                    }

                    let current = scan_clvr_files(&entry_clever_path, &watch_directories);
                    match &pending_snapshot {
                        None => {
                            if current != baseline {
                                pending_snapshot = Some(current);
                                last_change_at = Some(Instant::now());
                            }
                        }
                        Some(pending) => {
                            if &current != pending {
                                pending_snapshot = Some(current);
                                last_change_at = Some(Instant::now());
                            } else if last_change_at
                                .is_some_and(|changed_at| changed_at.elapsed() >= debounce)
                            {
                                baseline = pending_snapshot.take().unwrap_or(current);
                                last_change_at = None;
                                if stop.is_stopped() {
                                    break;
                                }

                                let next_generation = generation.fetch_add(1, Ordering::AcqRel);
                                let shared_library_path =
                                    temporary_directory.join(dynamic_library_filename(&format!(
                                        "cuju_app_gen_{next_generation}"
                                    )));
                                let event = if let Err(security_error) =
                                    validate_private_directory(&temporary_directory)
                                {
                                    HotReloadEvent::CompileFailed {
                                        generation: next_generation,
                                        error: format!(
                                            "unsafe hot-reload staging directory: {security_error}"
                                        ),
                                    }
                                } else {
                                    match compile_dynamic_library(
                                        &entry_clever_path,
                                        &shared_library_path,
                                    ) {
                                        Ok(()) => HotReloadEvent::Compiled {
                                            generation: next_generation,
                                            shared_library_path,
                                        },
                                        Err(error) => {
                                            let _ = fs::remove_file(&shared_library_path);
                                            HotReloadEvent::CompileFailed {
                                                generation: next_generation,
                                                error: error.to_string(),
                                            }
                                        }
                                    }
                                };

                                if stop.is_stopped() {
                                    break;
                                }
                                let callback = Arc::clone(&on_event);
                                let _ = waker.post(Box::new(move || callback(event)));
                                let _ = waker.wake();
                            }
                        }
                    }
                }
            })
            .map_err(|error| {
                PlatformError::Backend(format!(
                    "failed to spawn hot-reload watcher thread: {error}"
                ))
            })?;

        self.thread = Some(handle);
        Ok(())
    }

    /// Signals the background watcher thread to exit and joins it promptly.
    pub fn stop(&mut self) {
        self.stop.signal();
        if let Some(handle) = self.thread.take()
            && handle.thread().id() != thread::current().id()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for HotReloader {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.temporary_directory);
    }
}

fn create_hot_reload_staging_dir(temporary_root: &Path) -> Result<PathBuf, PlatformError> {
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let sequence = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    #[cfg(unix)]
    let uid = {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        unsafe { geteuid() }
    };
    #[cfg(not(unix))]
    let uid = 0u32;
    let temporary_directory = temporary_root.join(format!(
        "cuju_hot_reload_{uid}_{}_{sequence}_{nanoseconds}",
        std::process::id()
    ));
    create_new_private_directory(&temporary_directory).map_err(|error| {
        PlatformError::InitializationFailed(format!(
            "failed to create private hot-reload staging dir {}: {error}",
            temporary_directory.display()
        ))
    })?;
    Ok(temporary_directory)
}

fn scan_clvr_files(
    entry_clever_path: &Path,
    watch_directories: &[PathBuf],
) -> BTreeMap<PathBuf, FileStamp> {
    let mut output = BTreeMap::new();
    record_if_watched_file(entry_clever_path, &mut output);
    if let Some(entry_directory) = entry_clever_path.parent() {
        for ancestor in entry_directory.ancestors().take(4) {
            let manifest = ancestor.join("clever.toml");
            if manifest.is_file() {
                record_if_watched_file(&manifest, &mut output);
                break;
            }
        }
    }
    for directory in watch_directories {
        scan_dir_recursive(directory, &mut output);
    }
    output
}

fn scan_dir_recursive(directory: &Path, output: &mut BTreeMap<PathBuf, FileStamp>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if let Some(name) = path.file_name().and_then(|file_name| file_name.to_str())
                && (name.starts_with('.') || matches!(name, "target" | "build" | "out"))
            {
                continue;
            }
            scan_dir_recursive(&path, output);
        } else if file_type.is_file() {
            record_if_watched_file(&path, output);
        }
    }
}

fn record_if_watched_file(path: &Path, output: &mut BTreeMap<PathBuf, FileStamp>) {
    let is_clever_source =
        path.extension().and_then(|extension| extension.to_str()) == Some("clvr");
    let is_manifest =
        path.file_name().and_then(|file_name| file_name.to_str()) == Some("clever.toml");
    if !is_clever_source && !is_manifest {
        return;
    }
    if let Ok(metadata) = fs::metadata(path)
        && metadata.is_file()
    {
        output.insert(
            path.to_path_buf(),
            FileStamp {
                length: metadata.len(),
                modified: metadata.modified().ok(),
            },
        );
    }
}

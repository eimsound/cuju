//! Backend-erased host session: open, state persistence, poll/present, and close.

mod backend;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(target_os = "android")]
use cuju_android::AndroidPlatform;
#[cfg(target_os = "ios")]
use cuju_ios::{IosMetalRenderer, IosPlatform};
#[cfg(target_os = "macos")]
use cuju_macos::{MacPlatform, MetalRenderer};
use cuju_platform::HostAppConfig;
use cuju_runner::{RunnerMode, min_window_size};
use cuju_testing::{HeadlessPlatform, SoftwareRenderer};
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_vulkan::VulkanRenderer;
#[cfg(target_os = "linux")]
use cuju_wayland::WaylandPlatform;
#[cfg(target_os = "windows")]
use cuju_windows::{D3D11Renderer, WindowsPlatform};

use crate::CUJU_HOST_RELOAD;
use crate::env_overrides::resolve_env_config;
use crate::reload::{configure_reload_signal, is_reload_requested};
use crate::runner::BackendRunner;
#[cfg(target_os = "android")]
use crate::session::backend::build_android_backend;
#[cfg(target_os = "ios")]
use crate::session::backend::build_ios_backend;
#[cfg(target_os = "macos")]
use crate::session::backend::build_macos_backend;
#[cfg(target_os = "linux")]
use crate::session::backend::build_wayland_backend;
#[cfg(target_os = "windows")]
use crate::session::backend::build_windows_backend;
#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "ios"
))]
use crate::session::backend::poll_native;
use crate::session::backend::{build_headless_backend, poll_headless};

static STATE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) enum HostBackend {
    HeadlessSoftware(BackendRunner<HeadlessPlatform, SoftwareRenderer>),
    #[cfg(any(target_os = "linux", target_os = "android"))]
    HeadlessVulkan(BackendRunner<HeadlessPlatform, VulkanRenderer>),
    #[cfg(target_os = "linux")]
    Wayland(BackendRunner<WaylandPlatform, VulkanRenderer>),
    #[cfg(target_os = "windows")]
    Windows(BackendRunner<WindowsPlatform, D3D11Renderer>),
    #[cfg(target_os = "macos")]
    MacOs(BackendRunner<MacPlatform, MetalRenderer>),
    #[cfg(target_os = "android")]
    Android(BackendRunner<AndroidPlatform, VulkanRenderer>),
    #[cfg(target_os = "ios")]
    Ios(BackendRunner<IosPlatform, IosMetalRenderer>),
}

pub(crate) fn prev_state_file_path(state_file: &Path) -> PathBuf {
    let mut os_string = state_file.as_os_str().to_os_string();
    os_string.push(".prev");
    PathBuf::from(os_string)
}

pub(super) struct HostSession {
    pub(super) backend: HostBackend,
    is_headless: bool,
    maximum_frames: u64,
    screenshot_path: Option<PathBuf>,
    state_file: Option<PathBuf>,
    loaded_state: Option<Vec<u8>>,
    state_checked_on_disk: bool,
    first_frame_presented: bool,
    prepared_poll: Vec<u8>,
}

impl HostSession {
    pub(super) fn open(app_config: &HostAppConfig) -> Result<Self, String> {
        let environment_config = resolve_env_config(app_config);
        configure_reload_signal(environment_config.state_file.is_some());
        let minimum_size = min_window_size(
            environment_config.minimum_width,
            environment_config.minimum_height,
        );

        let is_headless = environment_config.mode.is_headless();
        let backend = match environment_config.mode {
            RunnerMode::HeadlessSoftware => {
                let runner = build_headless_backend(
                    &environment_config,
                    minimum_size,
                    SoftwareRenderer::default(),
                )?;
                HostBackend::HeadlessSoftware(runner)
            }
            RunnerMode::HeadlessVulkan => {
                #[cfg(any(target_os = "linux", target_os = "android"))]
                {
                    let vulkan_renderer =
                        VulkanRenderer::new_headless().map_err(|error| error.to_string())?;
                    let runner =
                        build_headless_backend(&environment_config, minimum_size, vulkan_renderer)?;
                    HostBackend::HeadlessVulkan(runner)
                }
                #[cfg(not(any(target_os = "linux", target_os = "android")))]
                {
                    return Err(String::from(
                        "headless Vulkan backend is only available on Linux and Android targets",
                    ));
                }
            }
            RunnerMode::Wayland => {
                #[cfg(target_os = "linux")]
                {
                    let runner = build_wayland_backend(&environment_config, minimum_size)?;
                    HostBackend::Wayland(runner)
                }
                #[cfg(target_os = "windows")]
                {
                    let runner = build_windows_backend(&environment_config, minimum_size)?;
                    HostBackend::Windows(runner)
                }
                #[cfg(target_os = "macos")]
                {
                    let runner = build_macos_backend(&environment_config, minimum_size)?;
                    HostBackend::MacOs(runner)
                }
                #[cfg(target_os = "android")]
                {
                    let runner = build_android_backend(&environment_config, minimum_size)?;
                    HostBackend::Android(runner)
                }
                #[cfg(target_os = "ios")]
                {
                    let runner = build_ios_backend(&environment_config, minimum_size)?;
                    HostBackend::Ios(runner)
                }
                #[cfg(not(any(
                    target_os = "linux",
                    target_os = "windows",
                    target_os = "macos",
                    target_os = "android",
                    target_os = "ios"
                )))]
                {
                    return Err(String::from(
                        "no interactive native backend available on this target",
                    ));
                }
            }
        };

        Ok(Self {
            backend,
            is_headless,
            maximum_frames: environment_config.maximum_frames,
            screenshot_path: environment_config.screenshot_path,
            state_file: environment_config.state_file,
            loaded_state: None,
            state_checked_on_disk: false,
            first_frame_presented: false,
            prepared_poll: Vec::new(),
        })
    }

    fn ensure_state_loaded_from_disk(&mut self) -> Result<(), String> {
        if self.state_checked_on_disk {
            return Ok(());
        }
        let Some(ref path) = self.state_file else {
            self.loaded_state = None;
            self.state_checked_on_disk = true;
            return Ok(());
        };
        let previous_path = prev_state_file_path(path);
        match fs::read(path) {
            Ok(bytes) => {
                if let Err(rename_error) = fs::rename(path, &previous_path) {
                    let _ = fs::remove_file(&previous_path);
                    fs::rename(path, &previous_path).map_err(|retry_error| {
                        format!(
                            "failed to rotate state file {} to {} ({rename_error}): {retry_error}",
                            path.display(),
                            previous_path.display()
                        )
                    })?;
                }
                self.loaded_state = Some(bytes);
                self.state_checked_on_disk = true;
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match fs::read(&previous_path) {
                    Ok(bytes) => {
                        // Recovered from `<state_file>.prev` after a prior reload crashed before
                        // presenting Frame 1. Keep `.prev` intact on disk until Frame 1 succeeds.
                        self.loaded_state = Some(bytes);
                        self.state_checked_on_disk = true;
                        Ok(())
                    }
                    Err(previous_error)
                        if previous_error.kind() == std::io::ErrorKind::NotFound =>
                    {
                        self.loaded_state = None;
                        self.state_checked_on_disk = true;
                        Ok(())
                    }
                    Err(previous_error) => Err(format!(
                        "failed to read fallback state file {}: {previous_error}",
                        previous_path.display()
                    )),
                }
            }
            Err(error) => Err(format!(
                "failed to read state file {}: {error}",
                path.display()
            )),
        }
    }

    pub(super) fn load_state_len(&mut self) -> Result<u64, String> {
        self.ensure_state_loaded_from_disk()?;
        Ok(self
            .loaded_state
            .as_ref()
            .map_or(0, |bytes| bytes.len() as u64))
    }

    pub(super) fn load_state(&mut self, output: &mut [u8]) -> Result<u64, String> {
        self.ensure_state_loaded_from_disk()?;
        let Some(data) = self.loaded_state.take() else {
            return Ok(0);
        };
        if output.len() < data.len() {
            self.loaded_state = Some(data);
            return Err(String::from("output buffer too small for saved state"));
        }
        output[..data.len()].copy_from_slice(&data);
        // Do NOT delete `<state_file>.prev` here: it is retained until Frame 1 presents cleanly.
        Ok(data.len() as u64)
    }

    pub(super) fn save_state(&self, data: &[u8]) -> Result<(), String> {
        let Some(ref path) = self.state_file else {
            return Ok(());
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|error| {
                format!("failed to create state dir {}: {error}", parent.display())
            })?;
        }
        let sequence = STATE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut temporary_os_string = path.as_os_str().to_os_string();
        temporary_os_string.push(format!(".tmp.{}.{sequence}", std::process::id()));
        let temporary_path = PathBuf::from(temporary_os_string);
        fs::write(&temporary_path, data).map_err(|error| {
            format!(
                "failed to write temp state {}: {error}",
                temporary_path.display()
            )
        })?;
        if let Err(error) = fs::rename(&temporary_path, path) {
            let _ = fs::remove_file(&temporary_path);
            return Err(format!(
                "failed to atomically rename state file to {}: {error}",
                path.display()
            ));
        }
        Ok(())
    }

    fn fatal_error(&self) -> Option<String> {
        match &self.backend {
            HostBackend::HeadlessSoftware(runner) => runner
                .inner
                .borrow()
                .engine
                .fatal_error()
                .map(str::to_owned),
            #[cfg(any(target_os = "linux", target_os = "android"))]
            HostBackend::HeadlessVulkan(runner) => runner
                .inner
                .borrow()
                .engine
                .fatal_error()
                .map(str::to_owned),
            #[cfg(target_os = "linux")]
            HostBackend::Wayland(runner) => runner
                .inner
                .borrow()
                .engine
                .fatal_error()
                .map(str::to_owned),
            #[cfg(target_os = "windows")]
            HostBackend::Windows(runner) => runner
                .inner
                .borrow()
                .engine
                .fatal_error()
                .map(str::to_owned),
            #[cfg(target_os = "macos")]
            HostBackend::MacOs(runner) => runner
                .inner
                .borrow()
                .engine
                .fatal_error()
                .map(str::to_owned),
            #[cfg(target_os = "android")]
            HostBackend::Android(runner) => runner
                .inner
                .borrow()
                .engine
                .fatal_error()
                .map(str::to_owned),
            #[cfg(target_os = "ios")]
            HostBackend::Ios(runner) => runner
                .inner
                .borrow()
                .engine
                .fatal_error()
                .map(str::to_owned),
        }
    }

    pub(super) fn poll_len(&mut self) -> Result<u64, String> {
        if let Some(error) = self.fatal_error() {
            return Err(error);
        }
        if is_reload_requested() {
            return Ok(CUJU_HOST_RELOAD);
        }
        self.prepared_poll.clear();

        match &mut self.backend {
            HostBackend::HeadlessSoftware(runner) => {
                poll_headless(runner, self.maximum_frames, &mut self.prepared_poll)
            }
            #[cfg(any(target_os = "linux", target_os = "android"))]
            HostBackend::HeadlessVulkan(runner) => {
                poll_headless(runner, self.maximum_frames, &mut self.prepared_poll)
            }
            #[cfg(target_os = "linux")]
            HostBackend::Wayland(runner) => {
                poll_native(runner, &mut self.prepared_poll, |platform, timeout| {
                    platform.poll_once(timeout)
                })
            }
            #[cfg(target_os = "windows")]
            HostBackend::Windows(runner) => {
                poll_native(runner, &mut self.prepared_poll, |platform, timeout| {
                    platform.poll_once(timeout)
                })
            }
            #[cfg(target_os = "macos")]
            HostBackend::MacOs(runner) => {
                poll_native(runner, &mut self.prepared_poll, |platform, timeout| {
                    platform.poll_once(timeout)
                })
            }
            #[cfg(target_os = "android")]
            HostBackend::Android(runner) => {
                poll_native(runner, &mut self.prepared_poll, |platform, timeout| {
                    platform.poll_once(timeout)
                })
            }
            #[cfg(target_os = "ios")]
            HostBackend::Ios(runner) => {
                poll_native(runner, &mut self.prepared_poll, |platform, timeout| {
                    platform.poll_once(timeout)
                })
            }
        }
    }

    pub(super) fn poll_read(&mut self, output: &mut [u8]) -> Result<u64, String> {
        let length = self.prepared_poll.len();
        if output.len() < length {
            return Err(String::from("output buffer too small for poll payload"));
        }
        output[..length].copy_from_slice(&self.prepared_poll);
        Ok(length as u64)
    }

    pub(super) fn present(&mut self, frame_bytes: &[u8]) -> Result<(), String> {
        let result = match &mut self.backend {
            HostBackend::HeadlessSoftware(runner) => runner.present(frame_bytes),
            #[cfg(any(target_os = "linux", target_os = "android"))]
            HostBackend::HeadlessVulkan(runner) => runner.present(frame_bytes),
            #[cfg(target_os = "linux")]
            HostBackend::Wayland(runner) => runner.present(frame_bytes),
            #[cfg(target_os = "windows")]
            HostBackend::Windows(runner) => runner.present(frame_bytes),
            #[cfg(target_os = "macos")]
            HostBackend::MacOs(runner) => runner.present(frame_bytes),
            #[cfg(target_os = "android")]
            HostBackend::Android(runner) => runner.present(frame_bytes),
            #[cfg(target_os = "ios")]
            HostBackend::Ios(runner) => runner.present(frame_bytes),
        };
        result?;
        if !self.first_frame_presented {
            self.first_frame_presented = true;
            if let Some(ref path) = self.state_file {
                let _ = fs::remove_file(prev_state_file_path(path));
            }
        }
        Ok(())
    }

    pub(super) fn close(&mut self) {
        let screenshot = self.screenshot_path.as_deref();
        match &mut self.backend {
            HostBackend::HeadlessSoftware(runner) => {
                runner.dump_screenshot_if_requested(screenshot);
                if self.is_headless {
                    let (frames, surface_size, title) = runner.headless_summary();
                    println!(
                        "cuju-host headless ok: frames={frames}, size={}x{}, title={title:?}",
                        surface_size.width, surface_size.height
                    );
                }
                runner.shutdown();
            }
            #[cfg(any(target_os = "linux", target_os = "android"))]
            HostBackend::HeadlessVulkan(runner) => {
                runner.dump_screenshot_if_requested(screenshot);
                if self.is_headless {
                    let (frames, surface_size, title) = runner.headless_summary();
                    println!(
                        "cuju-host headless ok: frames={frames}, size={}x{}, title={title:?}",
                        surface_size.width, surface_size.height
                    );
                }
                runner.shutdown();
            }
            #[cfg(target_os = "linux")]
            HostBackend::Wayland(runner) => {
                runner.shutdown();
            }
            #[cfg(target_os = "windows")]
            HostBackend::Windows(runner) => {
                runner.shutdown();
            }
            #[cfg(target_os = "macos")]
            HostBackend::MacOs(runner) => {
                runner.shutdown();
            }
            #[cfg(target_os = "android")]
            HostBackend::Android(runner) => {
                runner.shutdown();
            }
            #[cfg(target_os = "ios")]
            HostBackend::Ios(runner) => {
                runner.shutdown();
            }
        }
    }
}

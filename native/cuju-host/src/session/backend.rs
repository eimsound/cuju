//! Headless and five-platform native backend construction and per-backend poll loops.

use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(target_os = "android")]
use cuju_android::AndroidPlatform;
#[cfg(target_os = "ios")]
use cuju_ios::{IosMetalRenderer, IosPlatform};
#[cfg(target_os = "macos")]
use cuju_macos::{MacPlatform, MetalRenderer};
use cuju_platform::{
    EffectCmd, Platform, PlatformError, PlatformWaker, Renderer, SurfaceSize, SystemAppearance,
    TitleBarStyle, WindowConfig,
};
#[cfg(target_os = "android")]
use cuju_runner::android_renderer_factory;
#[cfg(target_os = "ios")]
use cuju_runner::ios_renderer_factory;
#[cfg(target_os = "macos")]
use cuju_runner::macos_renderer_factory;
#[cfg(target_os = "linux")]
use cuju_runner::wayland_renderer_factory;
#[cfg(target_os = "windows")]
use cuju_runner::windows_renderer_factory;
use cuju_runner::{
    HostAsyncInbox, HostWindow, RendererFactory, RewakeOnDrainWaker, ServicesBridge,
    connect_desktop_services, physical_surface_size,
};
use cuju_testing::HeadlessPlatform;
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_vulkan::VulkanRenderer;
#[cfg(target_os = "linux")]
use cuju_wayland::WaylandPlatform;
#[cfg(target_os = "windows")]
use cuju_windows::{D3D11Renderer, WindowsPlatform};

use crate::CUJU_HOST_RELOAD;
use crate::env_overrides::ResolvedEnvConfig;
use crate::reload::is_reload_requested;
use crate::runner::BackendRunner;

/// Native poll slice timeout in milliseconds (guarantees prompt hot-reload / shutdown wakeup <= 50ms).
#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "ios"
))]
const NATIVE_POLL_TIMEOUT_MILLISECONDS: i32 = 50;

/// Virtual time between two headless frames.
const HEADLESS_FRAME_MILLISECONDS: u64 = 16;

/// `error_code` of an effect that a headless run has nothing to answer with.
const HEADLESS_UNAVAILABLE: u32 = 501;

pub(super) fn build_headless_backend<R: Renderer + 'static>(
    environment_config: &ResolvedEnvConfig,
    minimum_size: Option<SurfaceSize>,
    renderer: R,
) -> Result<BackendRunner<HeadlessPlatform, R>, String> {
    let dark = environment_config.dark_mode.unwrap_or(false);
    let mut platform = HeadlessPlatform::new();
    platform.set_default_scale(environment_config.scale);
    let initial_appearance = SystemAppearance {
        dark,
        ..SystemAppearance::default()
    };
    if dark {
        platform.inject_appearance_change(initial_appearance);
    }

    let waker: Arc<dyn PlatformWaker> = Arc::new(RewakeOnDrainWaker::new(platform.waker()));
    let services = ServicesBridge::new_headless(Some(Arc::clone(&waker)));
    let size = physical_surface_size(
        environment_config.width,
        environment_config.height,
        environment_config.scale,
    );
    let window_config = WindowConfig {
        title: environment_config.title.clone(),
        app_id: environment_config.app_id.clone(),
        size,
        minimum_size,
        title_bar: environment_config.title_bar,
        decorated: environment_config.title_bar == TitleBarStyle::System,
        ..WindowConfig::default()
    };

    BackendRunner::build(
        platform,
        waker,
        &window_config,
        Some(renderer),
        None,
        services,
        environment_config,
        initial_appearance,
        true,
        None,
    )
}

#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "ios"
))]
fn build_native_backend<P, R>(
    platform: P,
    renderer_factory: RendererFactory<R>,
    environment_config: &ResolvedEnvConfig,
    minimum_size: Option<SurfaceSize>,
) -> Result<BackendRunner<P, R>, String>
where
    P: Platform,
    P::Window: HostWindow + 'static,
    R: Renderer + 'static,
{
    let waker: Arc<dyn PlatformWaker> = Arc::new(RewakeOnDrainWaker::new(platform.waker()));

    let inbox_holder: Arc<Mutex<Option<HostAsyncInbox>>> = Arc::new(Mutex::new(None));
    let services = connect_desktop_services(
        &environment_config.app_id,
        &environment_config.title,
        environment_config.dark_mode,
        environment_config.storage_directory.as_deref(),
        Arc::clone(&waker),
        Arc::clone(&inbox_holder),
    );
    let appearance = services.watched_appearance().unwrap_or_default();

    let window_config = WindowConfig {
        title: environment_config.title.clone(),
        app_id: environment_config.app_id.clone(),
        size: SurfaceSize {
            width: environment_config.width,
            height: environment_config.height,
        },
        minimum_size,
        title_bar: environment_config.title_bar,
        decorated: environment_config.title_bar == TitleBarStyle::System,
        ..WindowConfig::default()
    };

    let runner = BackendRunner::build(
        platform,
        waker,
        &window_config,
        None,
        Some(renderer_factory),
        services,
        environment_config,
        appearance,
        false,
        Some(&inbox_holder),
    )?;
    runner.inner.borrow_mut().engine.request_frame_if_alive();
    Ok(runner)
}

#[cfg(target_os = "linux")]
pub(super) fn build_wayland_backend(
    environment_config: &ResolvedEnvConfig,
    minimum_size: Option<SurfaceSize>,
) -> Result<BackendRunner<WaylandPlatform, VulkanRenderer>, String> {
    let platform = WaylandPlatform::connect().map_err(|error| error.to_string())?;
    build_native_backend(
        platform,
        wayland_renderer_factory(),
        environment_config,
        minimum_size,
    )
}

#[cfg(target_os = "windows")]
pub(super) fn build_windows_backend(
    environment_config: &ResolvedEnvConfig,
    minimum_size: Option<SurfaceSize>,
) -> Result<BackendRunner<WindowsPlatform, D3D11Renderer>, String> {
    let platform = WindowsPlatform::new().map_err(|error| error.to_string())?;
    build_native_backend(
        platform,
        windows_renderer_factory(),
        environment_config,
        minimum_size,
    )
}

#[cfg(target_os = "macos")]
pub(super) fn build_macos_backend(
    environment_config: &ResolvedEnvConfig,
    minimum_size: Option<SurfaceSize>,
) -> Result<BackendRunner<MacPlatform, MetalRenderer>, String> {
    let platform = MacPlatform::new().map_err(|error| error.to_string())?;
    build_native_backend(
        platform,
        macos_renderer_factory(),
        environment_config,
        minimum_size,
    )
}

/// Builds the Android NDK + Vulkan backend.
///
/// Lifetime safety: `HostEngine` drops the active `VulkanRenderer` synchronously upon receiving
/// `WindowEvent::RendererReset` (before `AndroidWindow::on_surface_destroyed` releases
/// `ANativeWindow*`), and `BackendRunner` / `HostEngine` drop order guarantees `renderer` drops
/// strictly before `AndroidWindow` and `AndroidPlatform`.
#[cfg(target_os = "android")]
pub(super) fn build_android_backend(
    environment_config: &ResolvedEnvConfig,
    minimum_size: Option<SurfaceSize>,
) -> Result<BackendRunner<AndroidPlatform, VulkanRenderer>, String> {
    let platform = AndroidPlatform::new().map_err(|error| error.to_string())?;
    build_native_backend(
        platform,
        android_renderer_factory(),
        environment_config,
        minimum_size,
    )
}

#[cfg(target_os = "ios")]
pub(super) fn build_ios_backend(
    environment_config: &ResolvedEnvConfig,
    minimum_size: Option<SurfaceSize>,
) -> Result<BackendRunner<IosPlatform, IosMetalRenderer>, String> {
    let platform = IosPlatform::new().map_err(|error| error.to_string())?;
    build_native_backend(
        platform,
        ios_renderer_factory(),
        environment_config,
        minimum_size,
    )
}

/// Fires the timers of one headless frame, and fails the HTTP, file and notification tasks that
/// would otherwise stay pending for the rest of the run.
fn advance_headless_effects(services: &mut ServicesBridge) {
    let Some(effects) = services.mock_effects_mut() else {
        return;
    };
    for command in effects.take_submitted() {
        if matches!(
            command,
            EffectCmd::HttpRequest { .. }
                | EffectCmd::ReadFile { .. }
                | EffectCmd::WriteFile { .. }
                | EffectCmd::Notification { .. }
        ) {
            effects.complete_error(
                command.task_id(),
                HEADLESS_UNAVAILABLE,
                "not available in a headless run",
            );
        }
    }
    effects.advance_time_ms(HEADLESS_FRAME_MILLISECONDS);
}

pub(super) fn poll_headless<R: Renderer + 'static>(
    runner: &mut BackendRunner<HeadlessPlatform, R>,
    maximum_frames: u64,
    output: &mut Vec<u8>,
) -> Result<u64, String> {
    runner.platform.drain_posted();
    runner.drain_async_and_deferred()?;
    if is_reload_requested() {
        return Ok(CUJU_HOST_RELOAD);
    }
    let (quit, presented) = {
        let core = runner.inner.borrow();
        (core.engine.quit_requested(), core.engine.frames_rendered())
    };
    if quit || presented >= maximum_frames {
        runner.inner.borrow_mut().engine.set_quit_requested(true);
        return Ok(0);
    }

    runner.inner.borrow_mut().engine.request_frame_if_alive();
    if presented == 0 {
        let _ = runner.platform.pump_frame();
    } else {
        let _ = runner
            .platform
            .advance_and_pump(Duration::from_millis(HEADLESS_FRAME_MILLISECONDS));
        advance_headless_effects(runner.inner.borrow_mut().engine.services_mut());
    }
    runner.platform.drain_posted();
    runner.drain_async_and_deferred()?;

    if is_reload_requested() {
        return Ok(CUJU_HOST_RELOAD);
    }

    let timestamp = {
        let mut core = runner.inner.borrow_mut();
        if core.engine.quit_requested() {
            return Ok(0);
        }
        core.frame_ready_timestamp
            .take()
            .unwrap_or(presented * HEADLESS_FRAME_MILLISECONDS)
    };
    runner
        .inner
        .borrow_mut()
        .build_poll_payload(timestamp, output);
    Ok(output.len() as u64)
}

#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "ios"
))]
pub(super) fn poll_native<P, R, PollFn>(
    runner: &mut BackendRunner<P, R>,
    output: &mut Vec<u8>,
    mut poll_once: PollFn,
) -> Result<u64, String>
where
    P: Platform,
    P::Window: HostWindow + 'static,
    R: Renderer + 'static,
    PollFn: FnMut(&mut P, i32) -> Result<bool, PlatformError>,
{
    loop {
        if is_reload_requested() {
            return Ok(CUJU_HOST_RELOAD);
        }
        runner.drain_async_and_deferred()?;
        {
            let mut core = runner.inner.borrow_mut();
            if core.engine.quit_requested() {
                return Ok(0);
            }
            if let Some(timestamp) = core.frame_ready_timestamp.take() {
                core.build_poll_payload(timestamp, output);
                return Ok(output.len() as u64);
            }
        }

        let should_continue = poll_once(&mut runner.platform, NATIVE_POLL_TIMEOUT_MILLISECONDS)
            .map_err(|error| error.to_string())?;
        if is_reload_requested() {
            return Ok(CUJU_HOST_RELOAD);
        }
        runner.drain_async_and_deferred()?;
        {
            let mut core = runner.inner.borrow_mut();
            if !should_continue || core.engine.quit_requested() {
                core.engine.set_quit_requested(true);
                return Ok(0);
            }
            if let Some(timestamp) = core.frame_ready_timestamp.take() {
                core.build_poll_payload(timestamp, output);
                return Ok(output.len() as u64);
            }
        }
    }
}

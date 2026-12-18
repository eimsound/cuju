//! Headless and five-platform native entry points, app initialisation, and runner loops.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cuju_abi::CleverApp;
#[cfg(target_os = "android")]
use cuju_android::AndroidPlatform;
#[cfg(target_os = "ios")]
use cuju_ios::IosPlatform;
#[cfg(target_os = "macos")]
use cuju_macos::MacPlatform;
use cuju_platform::{
    FrameHeader, Platform, PlatformError, PlatformWaker, RenderMode, Renderer, SurfaceSize,
    SystemAppearance, TitleBarStyle, WindowConfig,
};
use cuju_testing::imaging::{write_png, write_ppm};
use cuju_testing::{HeadlessPlatform, PaintSinkRecorder, SoftwareRenderer};
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_vulkan::VulkanRenderer;
#[cfg(target_os = "linux")]
use cuju_wayland::WaylandPlatform;
#[cfg(target_os = "windows")]
use cuju_windows::WindowsPlatform;

use crate::cli::{RunnerConfig, RunnerMode};
#[cfg(target_os = "android")]
use crate::host::android_renderer_factory;
use crate::host::app_host::AppHost;
use crate::host::engine::{HostAsyncInbox, HostAsyncMessage};
use crate::host::error::RunnerError;
#[cfg(target_os = "ios")]
use crate::host::ios_renderer_factory;
#[cfg(target_os = "macos")]
use crate::host::macos_renderer_factory;
use crate::host::waker::{AutoQuitGuard, RewakeOnDrainWaker};
#[cfg(target_os = "linux")]
use crate::host::wayland_renderer_factory;
use crate::host::window::HostWindow;
#[cfg(target_os = "windows")]
use crate::host::windows_renderer_factory;
use crate::host::{
    AppHostOptions, RendererFactory, connect_desktop_services, min_window_size,
    physical_surface_size, with_forced_dark,
};
use crate::hot_reload::{HotReloader, HotReloaderConfig};
use crate::services_bridge::ServicesBridge;

const DEFAULT_TITLE: &str = "Cuju";

/// Summary returned by [`run_headless`].
#[derive(Clone, Debug)]
pub struct HeadlessRunResult {
    pub frames_rendered: u64,
    pub last_header: Option<FrameHeader>,
    pub last_title: String,
    pub size: SurfaceSize,
    pub pixels_rgba_premultiplied: Option<Vec<u8>>,
    pub paint_sink: PaintSinkRecorder,
    pub trap_recoveries: u64,
    pub quit_requested: bool,
}

/// Runs the application headlessly using `HeadlessPlatform` + either `SoftwareRenderer` or
/// `VulkanRenderer::new_headless()` (on Linux and Android).
pub fn run_headless(config: &RunnerConfig) -> Result<HeadlessRunResult, RunnerError> {
    let dark = config.dark_mode.unwrap_or(false);
    let physical_size = physical_surface_size(config.width, config.height, config.scale);

    let (_reloader_guard, app) = init_clever_app(
        config,
        physical_size.width,
        physical_size.height,
        config.scale,
        dark,
    )?;

    match config.mode {
        RunnerMode::HeadlessVulkan => {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            {
                let renderer = VulkanRenderer::new_headless()?;
                run_headless_with_renderer(config, app, renderer, dark)
            }
            #[cfg(not(any(target_os = "linux", target_os = "android")))]
            {
                let _ = app;
                Err(RunnerError::Platform(PlatformError::Unsupported(
                    String::from(
                        "headless Vulkan renderer is only available on Linux and Android targets",
                    ),
                )))
            }
        }
        RunnerMode::HeadlessSoftware | RunnerMode::Wayland => {
            let renderer = SoftwareRenderer::default();
            run_headless_with_renderer(config, app, renderer, dark)
        }
    }
}

fn run_headless_with_renderer<R: Renderer + 'static>(
    config: &RunnerConfig,
    app: CleverApp,
    renderer: R,
    dark: bool,
) -> Result<HeadlessRunResult, RunnerError> {
    let mut platform = HeadlessPlatform::new();
    platform.set_default_scale(config.scale);
    if dark {
        platform.inject_appearance_change(SystemAppearance {
            dark: true,
            ..SystemAppearance::default()
        });
    }

    let waker: Arc<dyn PlatformWaker> = Arc::new(RewakeOnDrainWaker::new(platform.waker()));
    let services = ServicesBridge::new_headless(Some(waker));
    let size = physical_surface_size(config.width, config.height, config.scale);
    let window_configuration = window_config(config, "org.cuju.App", size);
    let options = app_host_options(config, true, window_configuration.title.clone());

    let mut host = AppHost::new(
        platform,
        &window_configuration,
        app,
        renderer,
        services,
        options,
    )?;

    drive_headless_frames(&mut host, config)?;

    let pixel_snapshot = host.last_pixels();
    write_dumps(config, pixel_snapshot.as_ref())?;

    let result = HeadlessRunResult {
        frames_rendered: host.frames_rendered(),
        last_header: host.last_header(),
        last_title: host.last_title(),
        size: pixel_snapshot
            .as_ref()
            .map_or_else(|| host.surface_size(), |(snapshot_size, _)| *snapshot_size),
        pixels_rgba_premultiplied: pixel_snapshot.map(|(_, pixels)| pixels),
        paint_sink: host.paint_sink_snapshot(),
        trap_recoveries: host.trap_recoveries(),
        quit_requested: host.should_quit(),
    };

    host.shutdown();
    Ok(result)
}

/// Steps `config.frames` frames, plus one GPU-scene step when a PaintSink run also wants an image.
fn drive_headless_frames<R: Renderer + 'static>(
    host: &mut AppHost<HeadlessPlatform, R>,
    config: &RunnerConfig,
) -> Result<(), RunnerError> {
    let frames = config.frames.max(1);
    for frame_index in 0..frames {
        if host.should_quit() {
            break;
        }
        host.request_frame();
        if frame_index == 0 {
            host.pump_headless_frame()?;
        } else {
            host.advance_and_pump_headless(Duration::from_millis(16))?;
        }
    }

    let wants_image = config.dump_ppm.is_some() || config.dump_png.is_some();
    if config.test_paint_sink && wants_image && !host.should_quit() {
        let now_milliseconds = host.platform().now_ms();
        host.step_direct(now_milliseconds, RenderMode::GpuScene)?;
    }
    Ok(())
}

fn write_dumps(
    config: &RunnerConfig,
    pixel_snapshot: Option<&(SurfaceSize, Vec<u8>)>,
) -> Result<(), RunnerError> {
    if let Some(ref ppm_path) = config.dump_ppm {
        let (size, pixels) = pixel_snapshot.ok_or_else(|| {
            RunnerError::Message(String::from(
                "no rendered framebuffer available for --dump-ppm",
            ))
        })?;
        write_ppm(ppm_path, size.width, size.height, pixels)?;
    }
    if let Some(ref png_path) = config.dump_png {
        let (size, pixels) = pixel_snapshot.ok_or_else(|| {
            RunnerError::Message(String::from(
                "no rendered framebuffer available for --dump-png",
            ))
        })?;
        write_png(png_path, size.width, size.height, pixels)?;
    }
    Ok(())
}

/// Runs the interactive native shell for the current target operating system
/// (Wayland+Vulkan on Linux, Win32+D3D11 on Windows, AppKit+Metal on macOS,
/// NDK+Vulkan on Android, UIKit+Metal on iOS).
pub fn run_native(config: &RunnerConfig) -> Result<(), RunnerError> {
    #[cfg(target_os = "linux")]
    {
        run_wayland(config)
    }
    #[cfg(target_os = "windows")]
    {
        run_windows(config)
    }
    #[cfg(target_os = "macos")]
    {
        run_macos(config)
    }
    #[cfg(target_os = "android")]
    {
        run_android(config)
    }
    #[cfg(target_os = "ios")]
    {
        run_ios(config)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "windows",
        target_os = "macos",
        target_os = "android",
        target_os = "ios"
    )))]
    {
        let _ = config;
        Err(RunnerError::Platform(PlatformError::Unsupported(
            String::from("no interactive native shell available on this target"),
        )))
    }
}

/// Runs the interactive native Wayland + Vulkan host loop on Linux.
#[cfg(target_os = "linux")]
pub fn run_wayland(config: &RunnerConfig) -> Result<(), RunnerError> {
    let platform = WaylandPlatform::connect()?;
    run_native_loop(config, platform, wayland_renderer_factory(), |platform| {
        platform.poll_once(-1)
    })
}

/// Runs the interactive native Win32 + Direct3D 11 host loop on Windows.
#[cfg(target_os = "windows")]
pub fn run_windows(config: &RunnerConfig) -> Result<(), RunnerError> {
    let platform = WindowsPlatform::new()?;
    run_native_loop(config, platform, windows_renderer_factory(), |platform| {
        platform.poll_once(-1)
    })
}

/// Runs the interactive native AppKit + Metal host loop on macOS.
#[cfg(target_os = "macos")]
pub fn run_macos(config: &RunnerConfig) -> Result<(), RunnerError> {
    let platform = MacPlatform::new()?;
    run_native_loop(config, platform, macos_renderer_factory(), |platform| {
        platform.poll_once(-1)
    })
}

/// Runs the interactive native Android + Vulkan host loop on Android.
#[cfg(target_os = "android")]
pub fn run_android(config: &RunnerConfig) -> Result<(), RunnerError> {
    let platform = AndroidPlatform::new()?;
    run_native_loop(config, platform, android_renderer_factory(), |platform| {
        platform.poll_once(-1)
    })
}

/// Runs the interactive native UIKit + Metal host loop on iOS.
#[cfg(target_os = "ios")]
pub fn run_ios(config: &RunnerConfig) -> Result<(), RunnerError> {
    let platform = IosPlatform::new()?;
    run_native_loop(config, platform, ios_renderer_factory(), |platform| {
        platform.poll_once(-1)
    })
}

#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "ios"
))]
fn run_native_loop<P, R, PollFn>(
    config: &RunnerConfig,
    platform: P,
    renderer_factory: RendererFactory<R>,
    mut poll_once: PollFn,
) -> Result<(), RunnerError>
where
    P: Platform,
    P::Window: HostWindow + 'static,
    R: Renderer + 'static,
    PollFn: FnMut(&mut P) -> Result<bool, PlatformError>,
{
    let waker: Arc<dyn PlatformWaker> = Arc::new(RewakeOnDrainWaker::new(platform.waker()));

    let inbox_holder: Arc<Mutex<Option<HostAsyncInbox>>> = Arc::new(Mutex::new(None));
    let size = SurfaceSize {
        width: config.width,
        height: config.height,
    };
    let window_configuration = window_config(config, "org.cuju.Gallery", size);
    let services = connect_desktop_services(
        &window_configuration.app_id,
        &window_configuration.title,
        config.dark_mode,
        config.storage_directory.as_deref(),
        Arc::clone(&waker),
        Arc::clone(&inbox_holder),
    );
    let appearance = startup_appearance(config.dark_mode, services.watched_appearance());

    let physical_size = physical_surface_size(config.width, config.height, config.scale);
    let (mut reloader_option, app) = init_clever_app(
        config,
        physical_size.width,
        physical_size.height,
        config.scale,
        appearance.dark,
    )?;

    let options = app_host_options(config, false, window_configuration.title.clone());

    let mut host = AppHost::new_lazy_renderer(
        platform,
        &window_configuration,
        app,
        renderer_factory,
        services,
        options,
    )?;

    let inbox = host.async_inbox();
    if let Ok(mut guard) = inbox_holder.lock() {
        *guard = Some(Arc::clone(&inbox));
    }
    if let Ok(mut queue) = inbox.lock() {
        queue.push_back(HostAsyncMessage::AppearanceChanged(appearance));
    }

    if let Some(ref mut reloader) = reloader_option {
        start_hot_reload_watch(reloader, &waker, &inbox)?;
    }

    let _auto_quit = if let Some(milliseconds) = config.auto_quit_milliseconds {
        Some(AutoQuitGuard::spawn(
            "cuju-auto-quit",
            milliseconds,
            Arc::clone(&inbox),
            Arc::clone(&waker),
        )?)
    } else {
        None
    };

    // Schedule initial frame presentation.
    host.request_frame();

    let loop_result = pump_until_quit(&mut host, &mut poll_once);

    if let Some(ref mut reloader) = reloader_option {
        reloader.stop();
    }
    host.shutdown();
    loop_result
}

/// What the window starts with: `watched` is `None` when no desktop answered, and the configured
/// dark mode wins over the desktop's.
pub(crate) fn startup_appearance(
    dark_override: Option<bool>,
    watched: Option<SystemAppearance>,
) -> SystemAppearance {
    with_forced_dark(watched.unwrap_or_default(), dark_override)
}

#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "ios"
))]
fn start_hot_reload_watch(
    reloader: &mut HotReloader,
    waker: &Arc<dyn PlatformWaker>,
    inbox: &HostAsyncInbox,
) -> Result<(), RunnerError> {
    let hot_reload_inbox = Arc::clone(inbox);
    reloader.start_watching(Arc::clone(waker), move |event| {
        if let Ok(mut queue) = hot_reload_inbox.lock() {
            queue.push_back(HostAsyncMessage::HotReload(event));
        }
    })?;
    eprintln!(
        "cuju-runner: hot-reload watching {:?} (entry: {})",
        reloader.watch_dirs(),
        reloader.entry_clvr().display()
    );
    Ok(())
}

/// Alternates draining async work and polling the platform until quit or the first error.
#[cfg(any(
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_os = "android",
    target_os = "ios"
))]
fn pump_until_quit<P, R, PollFn>(
    host: &mut AppHost<P, R>,
    poll_once: &mut PollFn,
) -> Result<(), RunnerError>
where
    P: Platform,
    P::Window: HostWindow + 'static,
    R: Renderer + 'static,
    PollFn: FnMut(&mut P) -> Result<bool, PlatformError>,
{
    let mut loop_result: Result<(), RunnerError> = Ok(());
    while !host.should_quit() {
        if let Err(error) = host.drain_async_and_deferred() {
            loop_result = Err(error);
            break;
        }
        if host.should_quit() {
            break;
        }

        match poll_once(host.platform_mut()) {
            Ok(should_continue) => {
                if let Err(error) = host.drain_async_and_deferred() {
                    loop_result = Err(error);
                    break;
                }
                if !should_continue || host.should_quit() {
                    break;
                }
            }
            Err(error) => {
                loop_result = Err(RunnerError::Platform(error));
                break;
            }
        }
    }
    loop_result
}

fn window_config(config: &RunnerConfig, default_app_id: &str, size: SurfaceSize) -> WindowConfig {
    WindowConfig {
        title: config
            .title
            .clone()
            .unwrap_or_else(|| String::from(DEFAULT_TITLE)),
        app_id: config
            .app_id
            .clone()
            .unwrap_or_else(|| String::from(default_app_id)),
        size,
        minimum_size: min_window_size(config.min_width, config.min_height),
        title_bar: config.title_bar,
        decorated: config.title_bar == TitleBarStyle::System,
        ..WindowConfig::default()
    }
}

fn app_host_options(
    config: &RunnerConfig,
    offscreen_render: bool,
    title: String,
) -> AppHostOptions {
    AppHostOptions {
        base_render_mode: if config.test_paint_sink {
            RenderMode::PaintSink
        } else {
            RenderMode::GpuScene
        },
        disable_memo: config.disable_memo,
        disable_patch: config.disable_patch,
        strict_render_mode_flags: config.strict_render_mode_flags,
        offscreen_render,
        performance_hud: config.performance_hud,
        initial_title: title,
    }
}

fn init_clever_app(
    config: &RunnerConfig,
    width_pixels: u32,
    height_pixels: u32,
    scale: f32,
    dark: bool,
) -> Result<(Option<HotReloader>, CleverApp), RunnerError> {
    if config.hot_reload {
        let entry = config.resolved_entry_path();
        let watch_directories = config.resolved_watch_dirs(&entry);
        let reloader = HotReloader::new(HotReloaderConfig::new(entry, watch_directories))?;
        let (_initial_generation, shared_library_path) = reloader.compile_next_generation()?;
        let app = CleverApp::new_dynamic(
            &shared_library_path,
            width_pixels,
            height_pixels,
            scale,
            dark,
        )?;
        Ok((Some(reloader), app))
    } else {
        let app = new_static_app(width_pixels, height_pixels, scale, dark)?;
        Ok((None, app))
    }
}

#[cfg(feature = "static-app")]
fn new_static_app(
    width_pixels: u32,
    height_pixels: u32,
    scale: f32,
    dark: bool,
) -> Result<CleverApp, RunnerError> {
    CleverApp::new_static(width_pixels, height_pixels, scale, dark).map_err(RunnerError::from)
}

#[cfg(not(feature = "static-app"))]
fn new_static_app(
    _width_pixels: u32,
    _height_pixels: u32,
    _scale: f32,
    _dark: bool,
) -> Result<CleverApp, RunnerError> {
    Err(RunnerError::StaticAppNotLinked)
}

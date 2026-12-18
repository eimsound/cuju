//! Native five-platform (Wayland+Vulkan, Win32+D3D11, AppKit+Metal, Android+Vulkan,
//! UIKit+Metal) and headless host runner library for Cuju CleverLang UI apps.
//!
//! Zero `winit`, zero `wgpu`, zero X11/XCB, and zero runtime `naga`.

pub(crate) mod clever_ffi;
pub mod cli;
pub mod host;
pub mod hot_reload;
pub mod overlay;
pub mod services_bridge;

#[cfg(test)]
mod tests;

pub use cli::{
    CliAction, CliError, DEFAULT_HEADLESS_FRAMES, DEFAULT_HEIGHT, DEFAULT_HOT_RELOAD_ENTRY,
    DEFAULT_SCALE, DEFAULT_WIDTH, RunnerConfig, RunnerMode, help_text, parse_cli_args,
    parse_cli_args_with_env, version_text,
};
pub use host::{
    AppHost, AppHostOptions, AutoQuitGuard, CSD_RESIZE_CORNER_PX, CSD_RESIZE_EDGE_PX,
    DeferredPlatformOp, EventDispatchTarget, HeadlessRunResult, HostAsyncInbox, HostAsyncMessage,
    HostEngine, HostEngineConfig, HostEventBridge, HostWindow, MAX_SURFACE_LOST_RETRIES,
    PlatformCmdState, PopupCloseBridge, RENDER_FLAG_DISABLE_MEMO, RENDER_FLAG_DISABLE_PATCH,
    RENDER_FLAG_FORCE_FULL_REBUILD, RENDER_MODE_MASK, RendererFactory, RewakeOnDrainWaker,
    RunnerError, SceneFingerprint, SceneStepOutput, ShutdownResources, apply_desktop_fonts_to,
    classify_csd_frame_hit, connect_desktop_services, decode_popup_request, ensure_renderer_for,
    execute_deferred_platform_ops, execute_platform_cmds_shared, hit_test_csd_frame,
    min_window_size, physical_surface_size, push_coalesced_input_event, release_image_from,
    run_headless, run_native, scene_bytes_damage_count, upload_decoded_image_to, with_forced_dark,
};
#[cfg(target_os = "android")]
pub use host::{android_renderer_factory, run_android};
#[cfg(target_os = "ios")]
pub use host::{ios_renderer_factory, run_ios};
#[cfg(target_os = "macos")]
pub use host::{macos_renderer_factory, run_macos};
#[cfg(target_os = "linux")]
pub use host::{run_wayland, wayland_renderer_factory};
#[cfg(target_os = "windows")]
pub use host::{run_windows, windows_renderer_factory};
pub use hot_reload::{HotReloadEvent, HotReloader, HotReloaderConfig};
pub use overlay::{
    ActiveErrorOverlay, ErrorOverlayKind, ErrorOverlayState, KEY_CODE_F12, KEY_CODE_P,
    PerfHudState, compose_error_overlay, compose_perf_hud,
};
pub use services_bridge::{ImageDecodeRequest, ServicesBridge};

/// Parses CLI arguments (excluding `argv[0]`) and executes the requested runner mode.
pub fn run_cli<I, S>(arguments: I) -> Result<(), RunnerError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    match parse_cli_args(arguments)? {
        CliAction::Help(text) => {
            print!("{text}");
            Ok(())
        }
        CliAction::Version(text) => {
            println!("{text}");
            Ok(())
        }
        CliAction::Run(config) => run_with_config(&config),
    }
}

/// Executes `cuju-runner` using an already-parsed [`RunnerConfig`].
pub fn run_with_config(config: &RunnerConfig) -> Result<(), RunnerError> {
    if config.mode.is_headless() {
        let result = run_headless(config)?;
        if config.test_paint_sink {
            let paint_sink = &result.paint_sink;
            println!(
                "cuju-runner paint-sink ok: frames={}, ops={}, begin_nodes={}, retain_nodes={}, drop_nodes={}, live_nodes={}",
                paint_sink.frame_count(),
                paint_sink.all_ops().len(),
                paint_sink.total_begin_node_count(),
                paint_sink.total_retain_node_count(),
                paint_sink.total_drop_node_count(),
                paint_sink.live_node_ids().len(),
            );
            print!("{}", paint_sink.describe());
        } else {
            println!(
                "cuju-runner headless ok: mode={:?}, frames={}, size={}x{}, title={:?}, traps={}",
                config.mode,
                result.frames_rendered,
                result.size.width,
                result.size.height,
                result.last_title,
                result.trap_recoveries,
            );
        }
        Ok(())
    } else {
        run_native(config)
    }
}

//! `CUJU_*` environment overrides layered over the application config.

use std::env;
use std::path::PathBuf;

use cuju_platform::{HostAppConfig, TitleBarStyle};
use cuju_runner::RunnerMode;

#[derive(Clone, Debug)]
pub(super) struct ResolvedEnvConfig {
    pub(super) mode: RunnerMode,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) minimum_width: Option<u32>,
    pub(super) minimum_height: Option<u32>,
    pub(super) scale: f32,
    pub(super) title: String,
    pub(super) app_id: String,
    /// Forced dark (`true`) or light (`false`); `None` follows the desktop.
    pub(super) dark_mode: Option<bool>,
    pub(super) title_bar: TitleBarStyle,
    pub(super) maximum_frames: u64,
    pub(super) screenshot_path: Option<PathBuf>,
    pub(super) state_file: Option<PathBuf>,
    pub(super) storage_directory: Option<PathBuf>,
    pub(super) performance_hud: bool,
    pub(super) disable_memoization: bool,
    pub(super) disable_patch: bool,
    pub(super) test_paint_sink: bool,
    pub(super) auto_quit_milliseconds: Option<u64>,
}

fn parse_env_bool(key: &str) -> Option<bool> {
    let raw = env::var(key).ok()?;
    let trimmed = raw.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub(super) fn resolve_env_config(app_config: &HostAppConfig) -> ResolvedEnvConfig {
    let mode = match env::var("CUJU_HEADLESS")
        .ok()
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("vulkan") | Some("vk") => RunnerMode::HeadlessVulkan,
        Some("1") | Some("true") | Some("software") | Some("sw") | Some("yes") => {
            RunnerMode::HeadlessSoftware
        }
        _ => RunnerMode::Wayland,
    };

    let width = env::var("CUJU_WIDTH")
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|&width_value| width_value > 0)
        .unwrap_or(app_config.width.max(1));
    let height = env::var("CUJU_HEIGHT")
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|&height_value| height_value > 0)
        .unwrap_or(app_config.height.max(1));
    let scale = env::var("CUJU_SCALE")
        .ok()
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|scale_value| scale_value.is_finite() && *scale_value > 0.0)
        .unwrap_or(1.0);
    let title = env::var("CUJU_TITLE")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| app_config.title.clone());
    let app_id = env::var("CUJU_APP_ID")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| app_config.app_id.clone());
    let dark_mode = parse_env_bool("CUJU_DARK_MODE").or(app_config.dark_mode);
    let maximum_frames = env::var("CUJU_FRAMES")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|&frame_count| frame_count > 0)
        .unwrap_or(1);
    let screenshot_path = env::var("CUJU_SCREENSHOT")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from);
    let state_file = env::var("CUJU_STATE_FILE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from);
    let storage_directory = env::var("CUJU_STORAGE_DIR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from);
    let performance_hud = parse_env_bool("CUJU_PERF_HUD").unwrap_or(false);
    let disable_memoization = parse_env_bool("CUJU_DISABLE_MEMO").unwrap_or(false);
    let disable_patch = parse_env_bool("CUJU_DISABLE_PATCH").unwrap_or(false);
    let test_paint_sink = parse_env_bool("CUJU_TEST_PAINT_SINK").unwrap_or(false);
    let auto_quit_milliseconds = env::var("CUJU_AUTO_QUIT_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|&milliseconds| milliseconds > 0);

    let minimum_width = if app_config.minimum_width > 0 {
        Some(app_config.minimum_width.min(width))
    } else {
        None
    };
    let minimum_height = if app_config.minimum_height > 0 {
        Some(app_config.minimum_height.min(height))
    } else {
        None
    };

    ResolvedEnvConfig {
        mode,
        width,
        height,
        minimum_width,
        minimum_height,
        scale,
        title,
        app_id,
        dark_mode,
        title_bar: app_config.title_bar,
        maximum_frames,
        screenshot_path,
        state_file,
        storage_directory,
        performance_hud,
        disable_memoization,
        disable_patch,
        test_paint_sink,
        auto_quit_milliseconds,
    }
}

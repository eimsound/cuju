//! Command-line argument and environment variable parsing for `cuju-runner`,
//! backed by CleverLang (`native/cuju-runner/clever/src/cli.clvr`).

use std::env;
use std::fmt;
use std::path::{Path, PathBuf};

use cuju_platform::TitleBarStyle;

use crate::clever_ffi;

/// Default Clever entry module used when `--hot-reload` is enabled without `--entry`.
pub const DEFAULT_HOT_RELOAD_ENTRY: &str = "examples/gallery/src/main.clvr";

/// Default window width in logical pixels.
pub const DEFAULT_WIDTH: u32 = 800;

/// Default window height in logical pixels.
pub const DEFAULT_HEIGHT: u32 = 600;

/// Default display scale factor.
pub const DEFAULT_SCALE: f32 = 1.0;

/// Default frame count in headless execution mode.
pub const DEFAULT_HEADLESS_FRAMES: u32 = 1;

const CLI_OUT_ERR: u8 = 0;
const CLI_OUT_HELP: u8 = 1;
const CLI_OUT_VERSION: u8 = 2;
const CLI_OUT_RUN: u8 = 3;

const CLI_FLAG_TEST_PAINT_SINK: u8 = 1;
const CLI_FLAG_HOT_RELOAD: u8 = 2;
const CLI_FLAG_ENTRY_EXPLICIT: u8 = 4;
const CLI_FLAG_DISABLE_MEMO: u8 = 8;
const CLI_FLAG_DISABLE_PATCH: u8 = 16;
const CLI_FLAG_PERF_HUD: u8 = 32;
const CLI_FLAG_HAS_AUTO_QUIT_MS: u8 = 64;

/// Execution backend selected by CLI arguments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunnerMode {
    /// Interactive Wayland window + native Vulkan swapchain.
    #[default]
    Wayland,
    /// Offscreen headless platform + CPU `SoftwareRenderer`.
    HeadlessSoftware,
    /// Offscreen headless platform + `VulkanRenderer::new_headless()`.
    HeadlessVulkan,
}

impl RunnerMode {
    /// Returns `true` when running without an interactive Wayland window.
    pub const fn is_headless(self) -> bool {
        matches!(self, Self::HeadlessSoftware | Self::HeadlessVulkan)
    }
}

/// Resolved runtime configuration for `cuju-runner`.
#[derive(Clone, Debug, PartialEq)]
pub struct RunnerConfig {
    pub mode: RunnerMode,
    pub width: u32,
    pub height: u32,
    pub min_width: Option<u32>,
    pub min_height: Option<u32>,
    pub title: Option<String>,
    pub app_id: Option<String>,
    /// Optional writable base directory for persistent application key-value storage
    /// (`<storage_directory>/<app_id>/kv.bin`).
    ///
    /// On Android, where no standard process environment variable exposes writable app storage,
    /// hosts must set this to `Context.getFilesDir()` so [`crate::ServicesBridge`] opens
    /// persistent `FileKvStorage` instead of falling back to ephemeral `MemoryKvStorage`.
    pub storage_directory: Option<PathBuf>,
    pub title_bar: TitleBarStyle,
    pub scale: f32,
    /// Forced by `--dark` or `--light`; `None` follows the desktop.
    pub dark_mode: Option<bool>,
    pub frames: u32,
    pub dump_ppm: Option<PathBuf>,
    pub dump_png: Option<PathBuf>,
    pub test_paint_sink: bool,
    pub hot_reload: bool,
    pub entry_clever_path: PathBuf,
    pub entry_explicit: bool,
    pub watch_directories: Vec<PathBuf>,
    pub disable_memo: bool,
    pub disable_patch: bool,
    pub performance_hud: bool,
    pub auto_quit_milliseconds: Option<u64>,
    /// When `false` (default), if a legacy Clever stub traps on high `renderMode` flags
    /// (`0x100`/`0x200`/`0x400`), the host falls back once to base `renderMode & 3` until the
    /// next `.so` reload. When `true`, high flags are always delivered verbatim.
    pub strict_render_mode_flags: bool,
}

impl Default for RunnerConfig {
    fn default() -> Self {
        Self {
            mode: RunnerMode::Wayland,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            min_width: None,
            min_height: None,
            title: None,
            app_id: None,
            storage_directory: None,
            title_bar: TitleBarStyle::System,
            scale: DEFAULT_SCALE,
            dark_mode: None,
            frames: DEFAULT_HEADLESS_FRAMES,
            dump_ppm: None,
            dump_png: None,
            test_paint_sink: false,
            hot_reload: false,
            entry_clever_path: PathBuf::from(DEFAULT_HOT_RELOAD_ENTRY),
            entry_explicit: false,
            watch_directories: Vec::new(),
            disable_memo: false,
            disable_patch: false,
            performance_hud: false,
            auto_quit_milliseconds: None,
            strict_render_mode_flags: false,
        }
    }
}

impl RunnerConfig {
    /// Resolves the hot-reload entry `.clvr` path, falling back to the workspace root when
    /// invoked from `native/` with the default relative entry path.
    pub fn resolved_entry_path(&self) -> PathBuf {
        if self.entry_explicit || self.entry_clever_path.exists() {
            return self.entry_clever_path.clone();
        }
        if let Some(repository_root) = detect_repo_root() {
            let candidate = repository_root.join(&self.entry_clever_path);
            if candidate.exists() {
                return candidate;
            }
        }
        self.entry_clever_path.clone()
    }

    /// Resolves the watch directories for `--hot-reload` (`--watch-dir` overrides defaults;
    /// otherwise watches root `src/` and the entry package's `src/` or parent directory).
    pub fn resolved_watch_dirs(&self, resolved_entry: &Path) -> Vec<PathBuf> {
        if !self.watch_directories.is_empty() {
            return self.watch_directories.clone();
        }
        let mut directories = Vec::new();
        let default_source = PathBuf::from("src");
        if default_source.is_dir() && Path::new("clever.toml").is_file() {
            directories.push(default_source);
        } else if let Some(repository_root) = detect_repo_root() {
            let candidate = repository_root.join("src");
            if candidate.is_dir() {
                directories.push(candidate);
            }
        }
        if let Some(parent) = resolved_entry.parent()
            && !parent.as_os_str().is_empty()
        {
            let watch_target = if parent.file_name().and_then(|name| name.to_str()) == Some("src")
                && let Some(package_root) = parent.parent()
                && !package_root.as_os_str().is_empty()
                && package_root.join("clever.toml").is_file()
                && !package_root.join("native").is_dir()
            {
                package_root.to_path_buf()
            } else {
                parent.to_path_buf()
            };
            if !directories
                .iter()
                .any(|directory| directory == &watch_target)
            {
                directories.push(watch_target);
            }
        }
        directories
    }
}

fn detect_repo_root() -> Option<PathBuf> {
    let manifest_directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_directory.parent()?.parent()?;
    if root.join("examples").is_dir() {
        Some(root.to_path_buf())
    } else {
        None
    }
}

/// Top-level action produced by CLI argument parsing.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum CliAction {
    Run(RunnerConfig),
    Help(String),
    Version(String),
}

/// Error returned on malformed CLI flags, missing option values, or invalid environment variables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliError {
    pub message: String,
}

impl CliError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for CliError {}

/// Returns the formatted CLI help text.
pub fn help_text() -> String {
    clever_ffi::cli_help_text(env!("CARGO_PKG_VERSION"))
}

/// Returns the formatted CLI version line.
pub fn version_text() -> String {
    clever_ffi::cli_version_text(env!("CARGO_PKG_VERSION"))
}

/// Parses CLI arguments using the current process environment (`CUJU_DISABLE_MEMO`,
/// `CUJU_DISABLE_PATCH`, `CUJU_PERF_HUD`, `CUJU_AUTO_QUIT_MS`).
///
/// `arguments` should omit `argv[0]` (the executable name).
pub fn parse_cli_args<I, S>(arguments: I) -> Result<CliAction, CliError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    parse_cli_args_with_env(arguments, |key| env::var(key).ok())
}

/// Parses CLI arguments with an injected environment lookup closure (for deterministic tests).
pub fn parse_cli_args_with_env<I, S, F>(
    arguments: I,
    environment_lookup: F,
) -> Result<CliAction, CliError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
    F: Fn(&str) -> Option<String>,
{
    let owned_arguments: Vec<String> = arguments
        .into_iter()
        .map(|item| item.as_ref().to_owned())
        .collect();
    let version = env!("CARGO_PKG_VERSION");

    let mut wire = Vec::new();
    push_len_str(&mut wire, version);
    let argument_count = u32::try_from(owned_arguments.len())
        .map_err(|_| CliError::new("too many CLI arguments"))?;
    wire.extend_from_slice(&argument_count.to_le_bytes());
    for argument in &owned_arguments {
        push_len_str(&mut wire, argument);
    }

    for environment_key in [
        "CUJU_DISABLE_MEMO",
        "CUJU_DISABLE_PATCH",
        "CUJU_PERF_HUD",
        "CUJU_AUTO_QUIT_MS",
    ] {
        if let Some(value) = environment_lookup(environment_key) {
            wire.push(1);
            push_len_str(&mut wire, &value);
        } else {
            wire.push(0);
        }
    }

    let response = clever_ffi::cli_parse_wire(&wire);
    decode_cli_wire(&response)
}

fn push_len_str(output: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    let length = u32::try_from(bytes.len()).expect("CLI string length fits u32");
    output.extend_from_slice(&length.to_le_bytes());
    output.extend_from_slice(bytes);
}

struct WireReader<'a> {
    buffer: &'a [u8],
    position: usize,
}

impl<'a> WireReader<'a> {
    fn new(buffer: &'a [u8]) -> Self {
        Self {
            buffer,
            position: 0,
        }
    }

    fn remaining(&self) -> usize {
        self.buffer.len().saturating_sub(self.position)
    }

    fn read_u8(&mut self) -> Result<u8, CliError> {
        let &byte = self
            .buffer
            .get(self.position)
            .ok_or_else(|| CliError::new("truncated CLI response wire"))?;
        self.position += 1;
        Ok(byte)
    }

    fn read_u32(&mut self) -> Result<u32, CliError> {
        let end = self
            .position
            .checked_add(4)
            .ok_or_else(|| CliError::new("truncated CLI response wire"))?;
        let bytes = self
            .buffer
            .get(self.position..end)
            .ok_or_else(|| CliError::new("truncated CLI response wire"))?;
        self.position = end;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn read_u64(&mut self) -> Result<u64, CliError> {
        let end = self
            .position
            .checked_add(8)
            .ok_or_else(|| CliError::new("truncated CLI response wire"))?;
        let bytes = self
            .buffer
            .get(self.position..end)
            .ok_or_else(|| CliError::new("truncated CLI response wire"))?;
        self.position = end;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn read_string(&mut self) -> Result<String, CliError> {
        let length = self.read_u32()? as usize;
        let end = self
            .position
            .checked_add(length)
            .ok_or_else(|| CliError::new("truncated CLI response string"))?;
        let slice = self
            .buffer
            .get(self.position..end)
            .ok_or_else(|| CliError::new("truncated CLI response string"))?;
        self.position = end;
        String::from_utf8(slice.to_vec())
            .map_err(|_| CliError::new("invalid UTF-8 in CLI response"))
    }

    fn read_opt_string(&mut self) -> Result<Option<String>, CliError> {
        if self.read_u8()? == 0 {
            Ok(None)
        } else {
            Ok(Some(self.read_string()?))
        }
    }
}

fn decode_cli_wire(raw: &[u8]) -> Result<CliAction, CliError> {
    let mut reader = WireReader::new(raw);
    match reader.read_u8()? {
        CLI_OUT_ERR => Err(CliError::new(reader.read_string()?)),
        CLI_OUT_HELP => Ok(CliAction::Help(reader.read_string()?)),
        CLI_OUT_VERSION => Ok(CliAction::Version(reader.read_string()?)),
        CLI_OUT_RUN => {
            let mode = match reader.read_u8()? {
                1 => RunnerMode::HeadlessSoftware,
                2 => RunnerMode::HeadlessVulkan,
                _ => RunnerMode::Wayland,
            };
            let title_bar = match reader.read_u8()? {
                1 => TitleBarStyle::Custom,
                _ => TitleBarStyle::System,
            };
            let dark_mode = match reader.read_u8()? {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            };
            let flags = reader.read_u8()?;
            let width = reader.read_u32()?;
            let height = reader.read_u32()?;
            let scale = f32::from_bits(reader.read_u32()?);
            let frames = reader.read_u32()?;
            let auto_quit_raw = reader.read_u64()?;
            let auto_quit_milliseconds = if (flags & CLI_FLAG_HAS_AUTO_QUIT_MS) != 0 {
                Some(auto_quit_raw)
            } else {
                None
            };

            let title = reader.read_opt_string()?;
            let app_id = reader.read_opt_string()?;
            let dump_ppm = reader.read_opt_string()?.map(PathBuf::from);
            let dump_png = reader.read_opt_string()?.map(PathBuf::from);
            let entry_clever_path = PathBuf::from(reader.read_string()?);

            let watch_count = reader.read_u32()? as usize;
            let mut watch_directories = Vec::with_capacity(watch_count.min(reader.remaining() / 4));
            for _ in 0..watch_count {
                watch_directories.push(PathBuf::from(reader.read_string()?));
            }

            Ok(CliAction::Run(RunnerConfig {
                mode,
                width,
                height,
                min_width: None,
                min_height: None,
                title,
                app_id,
                storage_directory: None,
                title_bar,
                scale,
                dark_mode,
                frames,
                dump_ppm,
                dump_png,
                test_paint_sink: (flags & CLI_FLAG_TEST_PAINT_SINK) != 0,
                hot_reload: (flags & CLI_FLAG_HOT_RELOAD) != 0,
                entry_clever_path,
                entry_explicit: (flags & CLI_FLAG_ENTRY_EXPLICIT) != 0,
                watch_directories,
                disable_memo: (flags & CLI_FLAG_DISABLE_MEMO) != 0,
                disable_patch: (flags & CLI_FLAG_DISABLE_PATCH) != 0,
                performance_hud: (flags & CLI_FLAG_PERF_HUD) != 0,
                auto_quit_milliseconds,
                strict_render_mode_flags: false,
            }))
        }
        other => Err(CliError::new(format!("unexpected CLI wire tag {other}"))),
    }
}

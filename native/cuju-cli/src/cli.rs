//! Zero-dependency command-line argument parser for the unified `cuju` CLI.
//!
//! Pure argument parsing and help/version formatting are implemented in CleverLang
//! (`native/cuju-cli/clever/src/cli.clvr`) and invoked via [`crate::clever_ffi`].

use std::fmt;
use std::path::PathBuf;

use crate::clever_ffi;
use crate::error::CliError;

/// Default local HTTP port for `cuju dev --target web`.
pub const DEFAULT_WEB_DEV_PORT: u16 = 8080;

/// Canonical Rust target triples (single source of truth shared by `cuju build` and `cuju doctor`).
pub const RUST_TARGET_LINUX_X86_64: &str = "x86_64-unknown-linux-gnu";
pub const RUST_TARGET_WINDOWS_MSVC: &str = "x86_64-pc-windows-msvc";
pub const RUST_TARGET_MACOS_ARM64: &str = "aarch64-apple-darwin";
pub const RUST_TARGET_MACOS_X86_64: &str = "x86_64-apple-darwin";
pub const RUST_TARGET_ANDROID_ARM64: &str = "aarch64-linux-android";
pub const RUST_TARGET_ANDROID_X86_64: &str = "x86_64-linux-android";
pub const RUST_TARGET_IOS_ARM64: &str = "aarch64-apple-ios";
pub const RUST_TARGET_IOS_SIM_ARM64: &str = "aarch64-apple-ios-sim";
pub const RUST_TARGET_WASM32: &str = "wasm32-unknown-unknown";

/// Target platform for `cuju build` and `cuju dev`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BuildTarget {
    #[default]
    Native,
    Linux,
    Windows,
    Macos,
    Android,
    Ios,
    Web,
}

impl BuildTarget {
    /// All canonical CLI target variants in display order.
    pub const ALL: [Self; 7] = [
        Self::Native,
        Self::Linux,
        Self::Windows,
        Self::Macos,
        Self::Android,
        Self::Ios,
        Self::Web,
    ];

    /// Returns the canonical lowercase CLI target name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Linux => "linux",
            Self::Windows => "windows",
            Self::Macos => "macos",
            Self::Android => "android",
            Self::Ios => "ios",
            Self::Web => "web",
        }
    }

    /// Maps this target to the corresponding `cuju_host_abi` OS identifier when applicable.
    ///
    /// Returns `None` for `BuildTarget::Web` (Wasm/DOM runtime does not use `cuju-host`).
    pub const fn host_os_name(self) -> Option<&'static str> {
        match self {
            Self::Native => Some(std::env::consts::OS),
            Self::Linux => Some("linux"),
            Self::Windows => Some("windows"),
            Self::Macos => Some("macos"),
            Self::Android => Some("android"),
            Self::Ios => Some("ios"),
            Self::Web => None,
        }
    }

    /// Returns the canonical Rust target triple(s) associated with this build target.
    pub const fn rust_target_triples(self) -> &'static [&'static str] {
        match self {
            Self::Native => {
                if cfg!(target_os = "windows") {
                    &[RUST_TARGET_WINDOWS_MSVC]
                } else if cfg!(target_os = "macos") {
                    if cfg!(target_arch = "x86_64") {
                        &[RUST_TARGET_MACOS_X86_64]
                    } else {
                        &[RUST_TARGET_MACOS_ARM64]
                    }
                } else {
                    &[RUST_TARGET_LINUX_X86_64]
                }
            }
            Self::Linux => &[RUST_TARGET_LINUX_X86_64],
            Self::Windows => &[RUST_TARGET_WINDOWS_MSVC],
            Self::Macos => &[RUST_TARGET_MACOS_ARM64],
            Self::Android => &[RUST_TARGET_ANDROID_ARM64, RUST_TARGET_ANDROID_X86_64],
            Self::Ios => &[RUST_TARGET_IOS_ARM64, RUST_TARGET_IOS_SIM_ARM64],
            Self::Web => &[RUST_TARGET_WASM32],
        }
    }

    /// Returns the primary (default) Rust target triple for this build target.
    pub const fn primary_rust_target_triple(self) -> &'static str {
        self.rust_target_triples()[0]
    }

    /// Returns `true` when this target matches the current build host operating system.
    pub const fn matches_current_host_os(self) -> bool {
        match self {
            Self::Native => true,
            Self::Linux => cfg!(target_os = "linux"),
            Self::Windows => cfg!(target_os = "windows"),
            Self::Macos => cfg!(target_os = "macos"),
            Self::Android | Self::Ios | Self::Web => false,
        }
    }
}

impl fmt::Display for BuildTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Top-level parsed CLI command or meta-action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliCommand {
    Help(String),
    Version(String),
    New(NewArgs),
    Dev(DevArgs),
    Test(TestArgs),
    Build(BuildArgs),
    Doctor(DoctorArgs),
    /// Internal pre-build codegen refresh (`cuju dev --refresh-codegen [dir]` / `cuju codegen [dir]`).
    RefreshCodegen {
        project_directory: PathBuf,
    },
}

/// Arguments for `cuju new <name> [--dir <path>] [--cuju-path <path>] [--app-id <id>]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewArgs {
    pub name: String,
    pub directory: Option<PathBuf>,
    pub cuju_path: Option<PathBuf>,
    pub app_id: Option<String>,
}

/// Whether a native interactive `cuju dev` run uses `clever-hot-reload`. `--headless` never does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HotReloadMode {
    /// No `--hot-reload` flag: hot reload when `clever-hot-reload` is found; otherwise say why and
    /// run the app directly. A `CUJU_HOT_RELOAD_BIN` naming a missing file is still an error.
    #[default]
    Auto,
    /// `--hot-reload` or `--hot-reload=true`: hot reload, or fail when `clever-hot-reload` is missing.
    Required,
    /// `--hot-reload=false`: run the app directly; `clever-hot-reload` is never looked up.
    Disabled,
}

/// Arguments for `cuju dev [project_dir] [--target native|linux|windows|macos|android|ios|web] [--port <u16>] [--hot-reload[=true|false]] [--headless] [--width W] [--height H] [--frames N] [--perf-hud] [--disable-memo] [--disable-patch]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevArgs {
    pub project_directory: PathBuf,
    pub target: BuildTarget,
    pub port: u16,
    pub hot_reload: HotReloadMode,
    pub headless: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frames: u32,
    pub performance_hud: bool,
    pub disable_memo: bool,
    pub disable_patch: bool,
}

impl Default for DevArgs {
    fn default() -> Self {
        Self {
            project_directory: PathBuf::from("."),
            target: BuildTarget::Native,
            port: DEFAULT_WEB_DEV_PORT,
            hot_reload: HotReloadMode::Auto,
            headless: false,
            width: None,
            height: None,
            frames: 1,
            performance_hud: false,
            disable_memo: false,
            disable_patch: false,
        }
    }
}

/// Arguments for `cuju test [project_dir] [--parity] [--prove] [--headless]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestArgs {
    pub project_directory: PathBuf,
    pub parity: bool,
    pub prove: bool,
    pub headless: bool,
}

impl Default for TestArgs {
    fn default() -> Self {
        Self {
            project_directory: PathBuf::from("."),
            parity: false,
            prove: false,
            headless: true,
        }
    }
}

/// Arguments for `cuju build [project_dir] [--target native|linux|windows|macos|android|ios|web] [--release] [--out-dir <dir>]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildArgs {
    pub project_directory: PathBuf,
    pub target: BuildTarget,
    pub release: bool,
    pub output_directory: Option<PathBuf>,
}

impl Default for BuildArgs {
    fn default() -> Self {
        Self {
            project_directory: PathBuf::from("."),
            target: BuildTarget::Native,
            release: false,
            output_directory: None,
        }
    }
}

/// Arguments for `cuju doctor [project_dir]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoctorArgs {
    pub project_directory: PathBuf,
}

impl Default for DoctorArgs {
    fn default() -> Self {
        Self {
            project_directory: PathBuf::from("."),
        }
    }
}

/// Returns formatted top-level CLI help text.
pub fn help_text() -> String {
    clever_ffi::help_text(env!("CARGO_PKG_VERSION"))
}

/// Returns subcommand-specific help text.
pub fn subcommand_help(command: &str) -> String {
    clever_ffi::subcommand_help(command, env!("CARGO_PKG_VERSION"))
}

/// Returns formatted version string.
pub fn version_text() -> String {
    clever_ffi::version_text(env!("CARGO_PKG_VERSION"))
}

/// Parses `cuju` CLI arguments (excluding `argv[0]`).
pub fn parse_args<I, S>(arguments: I) -> Result<CliCommand, CliError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let owned: Vec<String> = arguments
        .into_iter()
        .map(|argument| argument.as_ref().to_owned())
        .collect();
    clever_ffi::parse_args(&owned, env!("CARGO_PKG_VERSION"))
}

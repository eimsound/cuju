//! Thread-safe thin Rust FFI bridge to the CleverLang `cuju.cli.clever` package.
//!
//! All calls are serialized behind a crate-local [`Mutex`] because Clever's `--trap=return`
//! runtime tracks per-unit trap and heap state globally. Any non-zero trap status immediately
//! calls `ffi::clv_reset()` while the lock is held. Returned `ClvBlock` handles are wrapped in
//! an RAII guard that always calls `ffi::clv_drop` before the mutex is released.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::ptr;
use std::slice;
use std::sync::Mutex;

use cuju_platform::TitleBarStyle;

use crate::cli::{
    BuildArgs, BuildTarget, CliCommand, DevArgs, DoctorArgs, HotReloadMode, NewArgs, TestArgs,
};
use crate::codegen::ScannedAsset;
use crate::error::CliError;
use crate::manifest::{
    AppConfig, AppThemePreference, AssetsConfig, CleverManifest, CujuManifest, I18nConfig,
    PermissionsConfig, ResolvedAppConfig,
};
use crate::web_build::{EmittedWebAsset, HttpPathError, WasmCDirectives};

#[allow(clippy::all, dead_code)]
mod ffi {
    include!(concat!(env!("OUT_DIR"), "/cuju_cli_clever.rs"));
}

static CLEVER_CLI_LOCK: Mutex<()> = Mutex::new(());

/// Upper bound on pre-allocated `Vec::with_capacity` when decoding wire arrays.
const MAX_DECODE_PREALLOC: usize = 4_096;

/// RAII guard ensuring a host-owned Clever `Bytes` block is always released via `clv_drop`
/// while `CLEVER_CLI_LOCK` is held, even on early return or panic.
struct ClvBytesGuard(*mut ffi::ClvBlock);

impl ClvBytesGuard {
    fn as_slice(&self) -> &[u8] {
        if self.0.is_null() {
            return &[];
        }
        let length = unsafe { ffi::clv_bytes_len(self.0) } as usize;
        if length == 0 {
            return &[];
        }
        let data = unsafe { ffi::clv_bytes_data(self.0) };
        if data.is_null() {
            return &[];
        }
        unsafe { slice::from_raw_parts(data, length) }
    }
}

impl Drop for ClvBytesGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ffi::clv_drop(self.0) };
            self.0 = ptr::null_mut();
        }
    }
}

fn call_bytes(operation: impl FnOnce(&mut *mut ffi::ClvBlock) -> u32) -> Result<Vec<u8>, u32> {
    let _lock = CLEVER_CLI_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut output: *mut ffi::ClvBlock = ptr::null_mut();
    let status = operation(&mut output);
    if status != 0 {
        unsafe { ffi::clv_reset() };
        return Err(status);
    }
    // Declared after `_lock` so `guard` drops (calling `clv_drop`) before `_lock` unlocks.
    let guard = ClvBytesGuard(output);
    Ok(guard.as_slice().to_vec())
}

fn call_u8(operation: impl FnOnce(&mut u8) -> u32) -> Result<u8, u32> {
    let _lock = CLEVER_CLI_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut output: u8 = 0;
    let status = operation(&mut output);
    if status != 0 {
        unsafe { ffi::clv_reset() };
        return Err(status);
    }
    Ok(output)
}

fn call_u64(operation: impl FnOnce(&mut u64) -> u32) -> Result<u64, u32> {
    let _lock = CLEVER_CLI_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut output: u64 = 0;
    let status = operation(&mut output);
    if status != 0 {
        unsafe { ffi::clv_reset() };
        return Err(status);
    }
    Ok(output)
}

/// The `DARK_MODE_*` tag of `clever/src/manifest.clvr`.
fn dark_mode_tag(dark_mode: Option<bool>) -> u8 {
    AppThemePreference::from_dark_mode(dark_mode).wire_tag()
}

// --- Checked little-endian wire writer ---

struct WireWriter {
    buffer: Vec<u8>,
}

impl WireWriter {
    fn new() -> Self {
        Self { buffer: Vec::new() }
    }

    fn push_u8(&mut self, value: u8) {
        self.buffer.push(value);
    }

    fn push_bool(&mut self, value: bool) {
        self.buffer.push(u8::from(value));
    }

    fn push_u32(&mut self, value: u32) {
        self.buffer.extend_from_slice(&value.to_le_bytes());
    }

    fn push_u64(&mut self, value: u64) {
        self.buffer.extend_from_slice(&value.to_le_bytes());
    }

    fn push_lp_bytes(&mut self, bytes: &[u8]) {
        let length = u32::try_from(bytes.len()).expect("wire payload length exceeds u32::MAX");
        self.push_u32(length);
        self.buffer.extend_from_slice(bytes);
    }

    fn push_lp_str(&mut self, text: &str) {
        self.push_lp_bytes(text.as_bytes());
    }

    fn push_opt_lp_str(&mut self, text: Option<&str>) {
        match text {
            Some(value) => {
                self.push_u8(1);
                self.push_lp_str(value);
            }
            None => self.push_u8(0),
        }
    }

    fn as_slice(&self) -> &[u8] {
        &self.buffer
    }
}

// --- Checked/bounded binary wire reader ---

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

    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self
            .position
            .checked_add(count)
            .ok_or_else(|| String::from("Clever wire reply offset overflow"))?;
        let slice = self
            .buffer
            .get(self.position..end)
            .ok_or_else(|| String::from("truncated Clever wire reply"))?;
        self.position = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn read_bool(&mut self) -> Result<bool, String> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(format!("invalid Clever wire bool tag {other}")),
        }
    }

    fn read_u16(&mut self) -> Result<u16, String> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, String> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn read_u64(&mut self) -> Result<u64, String> {
        let bytes = self.take(8)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn read_lp_bytes(&mut self) -> Result<Vec<u8>, String> {
        let length = self.read_u32()? as usize;
        Ok(self.take(length)?.to_vec())
    }

    fn read_lp_string(&mut self) -> Result<String, String> {
        let length = self.read_u32()? as usize;
        let bytes = self.take(length)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|error| format!("invalid UTF-8 in Clever wire reply: {error}"))
    }

    fn read_opt_lp_string(&mut self) -> Result<Option<String>, String> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.read_lp_string()?)),
            other => Err(format!("invalid Clever wire Option tag {other}")),
        }
    }
}

fn decode_utf8_bytes(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}

fn decode_validation_wire(wire: &[u8]) -> Result<(), String> {
    let mut reader = WireReader::new(wire);
    match reader.read_u8()? {
        0 => Ok(()),
        1 => Err(reader.read_lp_string()?),
        2 => {
            let prefix = reader.read_lp_string()?;
            let raw = reader.read_lp_string()?;
            Err(format!("{prefix}{raw:?}"))
        }
        other => Err(format!("invalid Clever validation status tag {other}")),
    }
}

fn decode_manifest_err(status: u8, reader: &mut WireReader<'_>, path: &Path) -> CliError {
    if status != 1 && status != 2 {
        return CliError::manifest(
            path,
            None,
            format!("invalid Clever manifest status tag {status}"),
        );
    }
    let has_line = match reader.read_u8() {
        Ok(value) => value != 0,
        Err(message) => return CliError::manifest(path, None, message),
    };
    let line_value = match reader.read_u32() {
        Ok(value) => value as usize,
        Err(message) => return CliError::manifest(path, None, message),
    };
    let message = match reader.read_lp_string() {
        Ok(text) => text,
        Err(message) => return CliError::manifest(path, None, message),
    };
    let final_message = if status == 2 {
        let raw = match reader.read_lp_string() {
            Ok(text) => text,
            Err(message) => return CliError::manifest(path, None, message),
        };
        format!("{message}{raw:?}")
    } else {
        message
    };
    let line = if has_line { Some(line_value) } else { None };
    CliError::manifest(path, line, final_message)
}

// --- Validation & default name derivation ---

pub(crate) fn default_app_id_for_name(name: &str) -> String {
    let bytes = name.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_default_app_id_for_name(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_default_app_id_for_name trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn sanitize_clever_package_name(name: &str) -> String {
    let bytes = name.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_sanitize_clever_package_name(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_sanitize_clever_package_name trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn validate_app_id(app_id: &str) -> Result<(), String> {
    let bytes = app_id.as_bytes();
    let wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_validate_app_id(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .map_err(|status| format!("Clever validate_app_id trapped with status {status}"))?;
    decode_validation_wire(&wire)
}

pub(crate) fn validate_safe_relative_path(field: &str, raw: &str) -> Result<(), String> {
    let field_bytes = field.as_bytes();
    let raw_bytes = raw.as_bytes();
    let wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_validate_safe_relative_path(
            field_bytes.as_ptr(),
            field_bytes.len() as u64,
            raw_bytes.as_ptr(),
            raw_bytes.len() as u64,
            output_slot,
        )
    })
    .map_err(|status| format!("Clever validate_safe_relative_path trapped with status {status}"))?;
    decode_validation_wire(&wire)
}

pub(crate) fn validate_clever_package_name(package_name: &str) -> Result<(), String> {
    let bytes = package_name.as_bytes();
    let wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_validate_clever_package_name(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .map_err(|status| {
        format!("Clever validate_clever_package_name trapped with status {status}")
    })?;
    decode_validation_wire(&wire)
}

pub(crate) fn validate_locale_tag(tag: &str) -> Result<(), String> {
    let bytes = tag.as_bytes();
    let wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_validate_locale_tag(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .map_err(|status| format!("Clever validate_locale_tag trapped with status {status}"))?;
    decode_validation_wire(&wire)
}

// --- Manifest parsing ---

pub(crate) fn parse_cuju_manifest(source: &str, path: &Path) -> Result<CujuManifest, CliError> {
    let bytes = source.as_bytes();
    let wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_parse_cuju_manifest(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .map_err(|status| {
        CliError::manifest(
            path,
            None,
            format!("Clever cuju.toml parser trapped with status {status}"),
        )
    })?;

    let mut reader = WireReader::new(&wire);
    let status = reader
        .read_u8()
        .map_err(|message| CliError::manifest(path, None, message))?;
    if status != 0 {
        return Err(decode_manifest_err(status, &mut reader, path));
    }

    let mut decode = || -> Result<CujuManifest, String> {
        let name = reader.read_lp_string()?;
        let app_id = reader.read_lp_string()?;
        let version = reader.read_lp_string()?;
        let title = reader.read_lp_string()?;
        let entry = reader.read_lp_string()?;
        let icon = reader.read_opt_lp_string()?;
        let width = reader.read_u32()?;
        let height = reader.read_u32()?;
        let min_width = reader.read_u32()?;
        let min_height = reader.read_u32()?;
        let dark_mode = match reader.read_u8()? {
            0 => None,
            1 => Some(false),
            2 => Some(true),
            other => return Err(format!("invalid Clever dark_mode tag {other}")),
        };
        let title_bar = match reader.read_u8()? {
            0 => TitleBarStyle::System,
            1 => TitleBarStyle::Custom,
            other => return Err(format!("invalid Clever title_bar tag {other}")),
        };

        let assets_directory = reader.read_lp_string()?;
        let assets_embed = reader.read_bool()?;

        let i18n_enabled = reader.read_bool()?;
        let i18n_locales_directory = reader.read_lp_string()?;
        let i18n_output_directory = reader.read_lp_string()?;
        let i18n_default_locale = reader.read_lp_string()?;
        let i18n_generator = reader.read_opt_lp_string()?;

        let permission_network = reader.read_bool()?;
        let permission_filesystem = reader.read_bool()?;
        let permission_open_url = reader.read_bool()?;

        Ok(CujuManifest {
            app: AppConfig {
                name,
                app_id,
                version,
                title,
                entry,
                icon,
                width,
                height,
                min_width,
                min_height,
                dark_mode,
                title_bar,
            },
            assets: AssetsConfig {
                directory: assets_directory,
                embed: assets_embed,
            },
            i18n: I18nConfig {
                enabled: i18n_enabled,
                locales_directory: i18n_locales_directory,
                output_directory: i18n_output_directory,
                default_locale: i18n_default_locale,
                generator: i18n_generator,
            },
            permissions: PermissionsConfig {
                network: permission_network,
                filesystem: permission_filesystem,
                open_url: permission_open_url,
            },
        })
    };

    decode().map_err(|message| CliError::manifest(path, None, message))
}

pub(crate) fn parse_clever_manifest(source: &str, path: &Path) -> Result<CleverManifest, CliError> {
    let bytes = source.as_bytes();
    let wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_parse_clever_manifest(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .map_err(|status| {
        CliError::manifest(
            path,
            None,
            format!("Clever clever.toml parser trapped with status {status}"),
        )
    })?;

    let mut reader = WireReader::new(&wire);
    let status = reader
        .read_u8()
        .map_err(|message| CliError::manifest(path, None, message))?;
    if status != 0 {
        return Err(decode_manifest_err(status, &mut reader, path));
    }

    let mut decode = || -> Result<CleverManifest, String> {
        let package_name = reader.read_lp_string()?;
        let path_dependencies_count = reader.read_u32()? as usize;
        let mut path_dependencies = BTreeMap::new();
        for _ in 0..path_dependencies_count {
            let dependency_name = reader.read_lp_string()?;
            let dependency_path = reader.read_lp_string()?;
            path_dependencies.insert(dependency_name, PathBuf::from(dependency_path));
        }

        let all_dependencies_count = reader.read_u32()? as usize;
        let mut all_dependencies =
            Vec::with_capacity(all_dependencies_count.min(MAX_DECODE_PREALLOC));
        for _ in 0..all_dependencies_count {
            all_dependencies.push(reader.read_lp_string()?);
        }

        Ok(CleverManifest {
            package_name,
            path_dependencies,
            all_dependencies,
        })
    };

    decode().map_err(|message| CliError::manifest(path, None, message))
}

// --- CLI help, version & argument parsing ---

pub(crate) fn help_text(version: &str) -> String {
    let version_bytes = version.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_help_text(
            version_bytes.as_ptr(),
            version_bytes.len() as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| panic!("cuju_cli_help_text trapped with status {status}"));
    decode_utf8_bytes(output)
}

pub(crate) fn subcommand_help(command: &str, version: &str) -> String {
    let command_bytes = command.as_bytes();
    let version_bytes = version.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_subcommand_help(
            command_bytes.as_ptr(),
            command_bytes.len() as u64,
            version_bytes.as_ptr(),
            version_bytes.len() as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| panic!("cuju_cli_subcommand_help trapped with status {status}"));
    decode_utf8_bytes(output)
}

pub(crate) fn version_text(version: &str) -> String {
    let version_bytes = version.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_version_text(
            version_bytes.as_ptr(),
            version_bytes.len() as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| panic!("cuju_cli_version_text trapped with status {status}"));
    decode_utf8_bytes(output)
}

pub(crate) fn parse_args(arguments: &[String], version: &str) -> Result<CliCommand, CliError> {
    let argument_count = u32::try_from(arguments.len())
        .map_err(|_| CliError::usage("CLI argument count exceeds u32::MAX"))?;
    let total_payload: usize = arguments
        .iter()
        .try_fold(4usize, |accumulator, argument| {
            accumulator.checked_add(4)?.checked_add(argument.len())
        })
        .ok_or_else(|| CliError::usage("CLI arguments size overflow"))?;
    let mut input_wire = Vec::with_capacity(total_payload.min(65_536));
    input_wire.extend_from_slice(&argument_count.to_le_bytes());
    for argument in arguments {
        let length = u32::try_from(argument.len())
            .map_err(|_| CliError::usage("CLI argument length exceeds u32::MAX"))?;
        input_wire.extend_from_slice(&length.to_le_bytes());
        input_wire.extend_from_slice(argument.as_bytes());
    }

    let version_bytes = version.as_bytes();
    let output_wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_parse_args(
            input_wire.as_ptr(),
            input_wire.len() as u64,
            version_bytes.as_ptr(),
            version_bytes.len() as u64,
            output_slot,
        )
    })
    .map_err(|status| CliError::usage(format!("Clever CLI parser trapped with status {status}")))?;

    let mut reader = WireReader::new(&output_wire);
    let status = reader.read_u8().map_err(CliError::usage)?;
    if status != 0 {
        let message = reader.read_lp_string().map_err(CliError::usage)?;
        return Err(CliError::usage(message));
    }

    // `HOT_RELOAD_*` tags in `clever/src/cli.clvr`.
    let decode_hot_reload = |tag: u8| -> Result<HotReloadMode, String> {
        match tag {
            0 => Ok(HotReloadMode::Disabled),
            1 => Ok(HotReloadMode::Required),
            2 => Ok(HotReloadMode::Auto),
            other => Err(format!("invalid Clever HotReloadMode tag {other}")),
        }
    };

    let decode_target = |tag: u8| -> Result<BuildTarget, String> {
        match tag {
            0 => Ok(BuildTarget::Native),
            1 => Ok(BuildTarget::Web),
            2 => Ok(BuildTarget::Linux),
            3 => Ok(BuildTarget::Windows),
            4 => Ok(BuildTarget::Macos),
            5 => Ok(BuildTarget::Android),
            6 => Ok(BuildTarget::Ios),
            other => Err(format!("invalid Clever BuildTarget tag {other}")),
        }
    };

    let mut decode = || -> Result<CliCommand, String> {
        match reader.read_u8()? {
            0 => Ok(CliCommand::Help(reader.read_lp_string()?)),
            1 => Ok(CliCommand::Version(reader.read_lp_string()?)),
            2 => {
                let name = reader.read_lp_string()?;
                let directory = reader.read_opt_lp_string()?.map(PathBuf::from);
                let cuju_path = reader.read_opt_lp_string()?.map(PathBuf::from);
                let app_id = reader.read_opt_lp_string()?;
                Ok(CliCommand::New(NewArgs {
                    name,
                    directory,
                    cuju_path,
                    app_id,
                }))
            }
            3 => {
                let project_directory = PathBuf::from(reader.read_lp_string()?);
                let target = decode_target(reader.read_u8()?)?;
                let port = reader.read_u16()?;
                let hot_reload = decode_hot_reload(reader.read_u8()?)?;
                let headless = reader.read_bool()?;
                let has_width = reader.read_bool()?;
                let width_raw = reader.read_u32()?;
                let has_height = reader.read_bool()?;
                let height_raw = reader.read_u32()?;
                let frames = reader.read_u32()?;
                let performance_hud = reader.read_bool()?;
                let disable_memo = reader.read_bool()?;
                let disable_patch = reader.read_bool()?;
                Ok(CliCommand::Dev(DevArgs {
                    project_directory,
                    target,
                    port,
                    hot_reload,
                    headless,
                    width: has_width.then_some(width_raw),
                    height: has_height.then_some(height_raw),
                    frames,
                    performance_hud,
                    disable_memo,
                    disable_patch,
                }))
            }
            4 => {
                let project_directory = PathBuf::from(reader.read_lp_string()?);
                let parity = reader.read_bool()?;
                let prove = reader.read_bool()?;
                let headless = reader.read_bool()?;
                Ok(CliCommand::Test(TestArgs {
                    project_directory,
                    parity,
                    prove,
                    headless,
                }))
            }
            5 => {
                let project_directory = PathBuf::from(reader.read_lp_string()?);
                let target = decode_target(reader.read_u8()?)?;
                let release = reader.read_bool()?;
                let output_directory = reader.read_opt_lp_string()?.map(PathBuf::from);
                Ok(CliCommand::Build(BuildArgs {
                    project_directory,
                    target,
                    release,
                    output_directory,
                }))
            }
            6 => {
                let project_directory = PathBuf::from(reader.read_lp_string()?);
                Ok(CliCommand::Doctor(DoctorArgs { project_directory }))
            }
            7 => {
                let project_directory = PathBuf::from(reader.read_lp_string()?);
                Ok(CliCommand::RefreshCodegen { project_directory })
            }
            other => Err(format!("invalid Clever CliCommand tag {other}")),
        }
    };

    decode().map_err(CliError::usage)
}

// --- Codegen escaping ---

pub(crate) fn escape_toml_str(text: &str) -> String {
    let bytes = text.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_escape_toml_str(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_escape_toml_str trapped with status {status}"));
    decode_utf8_bytes(output)
}

#[cfg(test)]
pub(crate) fn escape_web_json_str(text: &str) -> String {
    let bytes = text.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_escape_web_json_str(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_escape_web_json_str trapped with status {status}"));
    decode_utf8_bytes(output)
}

#[cfg(test)]
pub(crate) fn escape_css_str(text: &str) -> String {
    let bytes = text.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_escape_css_str(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_escape_css_str trapped with status {status}"));
    decode_utf8_bytes(output)
}

// --- Codegen source detection & module derivation ---

pub(crate) fn project_has_clever_main(source: &str) -> bool {
    let bytes = source.as_bytes();
    let result = call_u8(|output_slot| unsafe {
        ffi::cuju_cli_project_has_clever_main(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_project_has_clever_main trapped with status {status}")
    });
    result != 0
}

pub(crate) fn derive_app_import_module(
    app_package: &str,
    entry_relative_path: &str,
) -> Result<String, CliError> {
    let package_bytes = app_package.as_bytes();
    let entry_bytes = entry_relative_path.as_bytes();
    let wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_derive_app_import_module(
            package_bytes.as_ptr(),
            package_bytes.len() as u64,
            entry_bytes.as_ptr(),
            entry_bytes.len() as u64,
            output_slot,
        )
    })
    .map_err(|status| {
        CliError::codegen(format!(
            "Clever derive_app_import_module trapped with status {status}"
        ))
    })?;
    let mut reader = WireReader::new(&wire);
    match reader.read_u8().map_err(CliError::codegen)? {
        0 => reader.read_lp_string().map_err(CliError::codegen),
        1 => Err(CliError::codegen(
            reader.read_lp_string().map_err(CliError::codegen)?,
        )),
        other => Err(CliError::codegen(format!(
            "invalid Clever derive_app_import_module status tag {other}"
        ))),
    }
}

// --- Codegen starter templates ---

pub(crate) fn render_starter_main_clvr(
    package_name: &str,
    app_title: &str,
    dark_mode: Option<bool>,
) -> String {
    let package_bytes = package_name.as_bytes();
    let title_bytes = app_title.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_starter_main_clvr(
            package_bytes.as_ptr(),
            package_bytes.len() as u64,
            title_bytes.as_ptr(),
            title_bytes.len() as u64,
            dark_mode_tag(dark_mode),
            output_slot,
        )
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_render_starter_main_clvr trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn render_starter_main_clvr_with_app_id(
    package_name: &str,
    app_title: &str,
    app_id: &str,
    dark_mode: Option<bool>,
) -> String {
    let package_bytes = package_name.as_bytes();
    let title_bytes = app_title.as_bytes();
    let app_id_bytes = app_id.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_starter_main_clvr_with_app_id(
            package_bytes.as_ptr(),
            package_bytes.len() as u64,
            title_bytes.as_ptr(),
            title_bytes.len() as u64,
            app_id_bytes.as_ptr(),
            app_id_bytes.len() as u64,
            dark_mode_tag(dark_mode),
            output_slot,
        )
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_render_starter_main_clvr_with_app_id trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn render_starter_cuju_toml(name: &str, app_id: &str) -> String {
    let name_bytes = name.as_bytes();
    let app_id_bytes = app_id.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_starter_cuju_toml(
            name_bytes.as_ptr(),
            name_bytes.len() as u64,
            app_id_bytes.as_ptr(),
            app_id_bytes.len() as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_render_starter_cuju_toml trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn render_starter_clever_toml(package_name: &str, cuju_path: &str) -> String {
    let package_bytes = package_name.as_bytes();
    let cuju_path_bytes = cuju_path.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_starter_clever_toml(
            package_bytes.as_ptr(),
            package_bytes.len() as u64,
            cuju_path_bytes.as_ptr(),
            cuju_path_bytes.len() as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_render_starter_clever_toml trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

// --- Codegen desktop packaging ---

pub(crate) fn normalize_apple_bundle_version(raw_version: &str) -> String {
    let bytes = raw_version.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_normalize_apple_bundle_version(
            bytes.as_ptr(),
            bytes.len() as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_normalize_apple_bundle_version trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn generate_desktop_entry(
    manifest: &CujuManifest,
    executable_path: &str,
    icon_value: Option<&str>,
) -> String {
    let mut writer = WireWriter::new();
    writer.push_lp_str(&manifest.app.title);
    writer.push_lp_str(&manifest.app.app_id);
    writer.push_lp_str(&manifest.app.version);
    writer.push_lp_str(executable_path);
    writer.push_opt_lp_str(icon_value);
    writer.push_opt_lp_str(manifest.app.icon.as_deref());
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_generate_desktop_entry(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_generate_desktop_entry trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn generate_macos_info_plist(manifest: &CujuManifest, executable_name: &str) -> String {
    let mut writer = WireWriter::new();
    writer.push_lp_str(&manifest.app.name);
    writer.push_lp_str(&manifest.app.title);
    writer.push_lp_str(&manifest.app.app_id);
    writer.push_lp_str(&manifest.app.version);
    writer.push_lp_str(executable_name);
    writer.push_opt_lp_str(manifest.app.icon.as_deref());
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_generate_macos_info_plist(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_generate_macos_info_plist trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn generate_windows_manifest(manifest: &CujuManifest) -> String {
    let mut writer = WireWriter::new();
    writer.push_lp_str(&manifest.app.app_id);
    writer.push_lp_str(&manifest.app.title);
    writer.push_lp_str(&manifest.app.version);
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_generate_windows_manifest(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_generate_windows_manifest trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

// --- Codegen ABI shim & entry shim ---

pub(crate) fn render_abi_shim_clvr(app_package: &str, app_title: &str) -> String {
    let package_bytes = app_package.as_bytes();
    let title_bytes = app_title.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_abi_shim_clvr(
            package_bytes.as_ptr(),
            package_bytes.len() as u64,
            title_bytes.as_ptr(),
            title_bytes.len() as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| panic!("cuju_cli_render_abi_shim_clvr trapped with status {status}"));
    decode_utf8_bytes(output)
}

pub(crate) fn render_abi_shim_clvr_with_config(
    app_package: &str,
    config: &ResolvedAppConfig,
) -> String {
    let package_bytes = app_package.as_bytes();
    let title_bytes = config.title.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_abi_shim_clvr_with_config(
            package_bytes.as_ptr(),
            package_bytes.len() as u64,
            title_bytes.as_ptr(),
            title_bytes.len() as u64,
            config.width,
            config.height,
            output_slot,
        )
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_render_abi_shim_clvr_with_config trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn render_abi_shim_state_clvr(app_package: &str) -> String {
    let package_bytes = app_package.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_abi_shim_state_clvr(
            package_bytes.as_ptr(),
            package_bytes.len() as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_render_abi_shim_state_clvr trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn render_app_config_clvr(package_name: &str, config: &ResolvedAppConfig) -> String {
    let mut writer = WireWriter::new();
    writer.push_lp_str(package_name);
    writer.push_lp_str(&config.name);
    writer.push_lp_str(&config.app_id);
    writer.push_lp_str(&config.version);
    writer.push_lp_str(&config.title);
    writer.push_u32(config.width);
    writer.push_u32(config.height);
    writer.push_u32(config.min_width);
    writer.push_u32(config.min_height);
    writer.push_u8(config.theme.wire_tag());
    writer.push_u8(config.title_bar_wire_tag());
    writer.push_lp_str(&config.locale);
    writer.push_lp_str(&config.direction);
    writer.push_bool(config.allow_network);
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_app_config_clvr(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_render_app_config_clvr trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn render_entry_shim_clvr_from_config(
    app_import_module: &str,
    config: &ResolvedAppConfig,
) -> String {
    let mut writer = WireWriter::new();
    writer.push_lp_str(app_import_module);
    writer.push_lp_str(&config.title);
    writer.push_lp_str(&config.app_id);
    writer.push_u32(config.width);
    writer.push_u32(config.height);
    writer.push_u32(config.min_width);
    writer.push_u32(config.min_height);
    writer.push_u8(config.theme.wire_tag());
    writer.push_u8(config.title_bar_wire_tag());
    writer.push_lp_str(&config.locale);
    writer.push_lp_str(&config.direction);
    writer.push_bool(config.allow_network);
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_entry_shim_clvr(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_render_entry_shim_clvr trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn render_entry_shim_clvr(app_import_module: &str, manifest: &CujuManifest) -> String {
    render_entry_shim_clvr_from_config(app_import_module, &manifest.resolved_app_config())
}

pub(crate) fn render_shim_clever_toml(
    shim_package_name: &str,
    cuju_dependency_path: &str,
    app_package_name: &str,
    project_canonical_path: &str,
) -> String {
    let mut writer = WireWriter::new();
    writer.push_lp_str(shim_package_name);
    writer.push_lp_str(cuju_dependency_path);
    writer.push_lp_str(app_package_name);
    writer.push_lp_str(project_canonical_path);
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_shim_clever_toml(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_render_shim_clever_toml trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

// --- Codegen assets ---

pub(crate) fn asset_const_name(logical_path: &str) -> String {
    let bytes = logical_path.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_asset_const_name(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_asset_const_name trapped with status {status}"));
    decode_utf8_bytes(output)
}

fn push_scanned_assets_wire(writer: &mut WireWriter, assets: &[ScannedAsset]) {
    let count = u32::try_from(assets.len()).expect("asset count exceeds u32::MAX");
    writer.push_u32(count);
    for asset in assets {
        writer.push_lp_str(&asset.logical_path);
        writer.push_lp_str(&asset.constant_name);
        writer.push_u32(asset.asset_id);
        writer.push_u32(asset.kind as u32);
        writer.push_u64(asset.content_hash);
        writer.push_u64(asset.byte_length as u64);
    }
}

pub(crate) fn generate_assets_clever_source(package_name: &str, assets: &[ScannedAsset]) -> String {
    let mut writer = WireWriter::new();
    writer.push_lp_str(package_name);
    push_scanned_assets_wire(&mut writer, assets);
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_generate_assets_clever_source(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_generate_assets_clever_source trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn generate_assets_manifest_json(assets: &[ScannedAsset]) -> String {
    let mut writer = WireWriter::new();
    push_scanned_assets_wire(&mut writer, assets);
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_generate_assets_manifest_json(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_generate_assets_manifest_json trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn encode_asset_bundle_header(asset_count: usize) -> Result<Vec<u8>, CliError> {
    let wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_encode_asset_bundle_header(asset_count as u64, output_slot)
    })
    .map_err(|status| {
        CliError::codegen(format!(
            "Clever encode_asset_bundle_header trapped with status {status}"
        ))
    })?;
    let mut reader = WireReader::new(&wire);
    match reader.read_u8().map_err(CliError::codegen)? {
        0 => Ok(reader.take(12).map_err(CliError::codegen)?.to_vec()),
        1 => Err(CliError::codegen(
            reader.read_lp_string().map_err(CliError::codegen)?,
        )),
        other => Err(CliError::codegen(format!(
            "invalid Clever asset bundle header tag {other}"
        ))),
    }
}

pub(crate) fn encode_asset_bundle_entry_prefix(
    asset: &ScannedAsset,
    data_length: usize,
) -> Result<Vec<u8>, CliError> {
    let path_bytes = asset.logical_path.as_bytes();
    let wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_encode_asset_bundle_entry_prefix(
            asset.asset_id,
            asset.kind as u32,
            asset.content_hash,
            path_bytes.as_ptr(),
            path_bytes.len() as u64,
            data_length as u64,
            output_slot,
        )
    })
    .map_err(|status| {
        CliError::codegen(format!(
            "Clever encode_asset_bundle_entry_prefix trapped with status {status}"
        ))
    })?;
    let mut reader = WireReader::new(&wire);
    match reader.read_u8().map_err(CliError::codegen)? {
        0 => reader.read_lp_bytes().map_err(CliError::codegen),
        1 => Err(CliError::codegen(
            reader.read_lp_string().map_err(CliError::codegen)?,
        )),
        other => Err(CliError::codegen(format!(
            "invalid Clever asset bundle entry tag {other}"
        ))),
    }
}

// --- Web build page & hashing ---

pub(crate) fn short_hash(bytes: &[u8]) -> String {
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_short_hash(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_short_hash trapped with status {status}"));
    decode_utf8_bytes(output)
}

pub(crate) fn is_rtl_locale(locale: &str) -> bool {
    let bytes = locale.as_bytes();
    let result = call_u8(|output_slot| unsafe {
        ffi::cuju_cli_is_rtl_locale(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_is_rtl_locale trapped with status {status}"));
    result != 0
}

pub(crate) fn render_bootstrap_js_from_config(
    wasm_filename: &str,
    runtime_hash: &str,
    config: &ResolvedAppConfig,
    dev_mode: bool,
) -> String {
    let mut writer = WireWriter::new();
    writer.push_lp_str(wasm_filename);
    writer.push_lp_str(runtime_hash);
    writer.push_lp_str(&config.app_id);
    writer.push_u32(config.width);
    writer.push_u32(config.height);
    writer.push_u32(config.min_width);
    writer.push_u32(config.min_height);
    writer.push_u8(config.theme.wire_tag());
    writer.push_lp_str(&config.locale);
    writer.push_lp_str(&config.direction);
    writer.push_bool(config.allow_network);
    writer.push_bool(dev_mode);
    writer.push_lp_str(&config.title);
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_bootstrap_js(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_render_bootstrap_js trapped with status {status}"));
    decode_utf8_bytes(output)
}

#[cfg(test)]
pub(crate) fn render_bootstrap_js(
    wasm_filename: &str,
    runtime_hash: &str,
    manifest: &CujuManifest,
    locale: &str,
    direction: &str,
    dev_mode: bool,
) -> String {
    let config = manifest
        .resolved_app_config()
        .with_locale_direction(locale, direction);
    render_bootstrap_js_from_config(wasm_filename, runtime_hash, &config, dev_mode)
}

pub(crate) fn render_index_html_from_config(
    config: &ResolvedAppConfig,
    bootstrap_filename: &str,
    fonts_css_filename: Option<&str>,
    icon_href: Option<&(String, &'static str)>,
) -> String {
    let mut writer = WireWriter::new();
    writer.push_lp_str(&config.title);
    writer.push_u8(config.theme.wire_tag());
    writer.push_lp_str(&config.locale);
    writer.push_lp_str(&config.direction);
    writer.push_lp_str(bootstrap_filename);
    writer.push_opt_lp_str(fonts_css_filename);
    match icon_href {
        Some((href, mime)) => {
            writer.push_u8(1);
            writer.push_lp_str(href);
            writer.push_lp_str(mime);
        }
        None => writer.push_u8(0),
    }
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_index_html(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_render_index_html trapped with status {status}"));
    decode_utf8_bytes(output)
}

#[cfg(test)]
pub(crate) fn render_index_html(
    manifest: &CujuManifest,
    locale: &str,
    direction: &str,
    bootstrap_filename: &str,
    fonts_css_filename: Option<&str>,
    icon_href: Option<&(String, &'static str)>,
) -> String {
    let config = manifest
        .resolved_app_config()
        .with_locale_direction(locale, direction);
    render_index_html_from_config(&config, bootstrap_filename, fonts_css_filename, icon_href)
}

// --- Web build entry & C directive detection ---

pub(crate) fn is_direct_abi_source(source: &str) -> bool {
    let bytes = source.as_bytes();
    let result = call_u8(|output_slot| unsafe {
        ffi::cuju_cli_is_direct_abi_source(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_is_direct_abi_source trapped with status {status}"));
    result != 0
}

pub(crate) fn scan_wasm_c_directives(source: &str) -> WasmCDirectives {
    let bytes = source.as_bytes();
    let wire = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_scan_wasm_c_directives(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_scan_wasm_c_directives trapped with status {status}")
    });
    let mut reader = WireReader::new(&wire);
    let use_simd128 = reader
        .read_bool()
        .expect("invalid use_simd128 in Clever WasmCDirectives reply");
    let stack_size = reader
        .read_u64()
        .expect("invalid stack_size in Clever WasmCDirectives reply");
    WasmCDirectives {
        use_simd128,
        stack_size,
    }
}

// --- Web build assets ---

pub(crate) fn encode_url_path_segments(relative_path: &str) -> String {
    let bytes = relative_path.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_encode_url_path_segments(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_encode_url_path_segments trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn hashed_asset_rel_path(logical_path: &str, short_hash: &str) -> String {
    let logical_path_bytes = logical_path.as_bytes();
    let hash_bytes = short_hash.as_bytes();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_hashed_asset_rel_path(
            logical_path_bytes.as_ptr(),
            logical_path_bytes.len() as u64,
            hash_bytes.as_ptr(),
            hash_bytes.len() as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| panic!("cuju_cli_hashed_asset_rel_path trapped with status {status}"));
    decode_utf8_bytes(output)
}

pub(crate) fn render_web_assets_manifest_json(assets: &[EmittedWebAsset]) -> String {
    let mut writer = WireWriter::new();
    let count = u32::try_from(assets.len()).expect("web asset count exceeds u32::MAX");
    writer.push_u32(count);
    for asset in assets {
        writer.push_lp_str(&asset.constant_name);
        writer.push_lp_str(&asset.logical_path);
        writer.push_u32(asset.asset_id);
        writer.push_u32(asset.kind as u32);
        writer.push_lp_str(asset.mime);
        writer.push_lp_str(&asset.url);
        writer.push_u64(asset.content_hash);
        writer.push_u64(asset.byte_length as u64);
    }
    let wire = writer.as_slice();
    let output = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_web_assets_manifest_json(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_render_web_assets_manifest_json trapped with status {status}")
    });
    decode_utf8_bytes(output)
}

pub(crate) fn render_fonts_css(assets: &[EmittedWebAsset]) -> Option<String> {
    let mut writer = WireWriter::new();
    let count = u32::try_from(assets.len()).expect("web asset count exceeds u32::MAX");
    writer.push_u32(count);
    for asset in assets {
        writer.push_lp_str(&asset.logical_path);
        writer.push_lp_str(&asset.url);
    }
    let wire = writer.as_slice();
    let reply = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_render_fonts_css(wire.as_ptr(), wire.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_render_fonts_css trapped with status {status}"));
    let mut reader = WireReader::new(&reply);
    match reader.read_u8().expect("invalid render_fonts_css wire tag") {
        0 => None,
        1 => Some(
            reader
                .read_lp_string()
                .expect("invalid render_fonts_css UTF-8 payload"),
        ),
        other => panic!("invalid render_fonts_css status tag {other}"),
    }
}

// --- Web build HTTP dev server ---

pub(crate) fn mime_type_for_path(path: &Path) -> &'static str {
    let Some(path_text) = path.to_str() else {
        return "application/octet-stream";
    };
    let bytes = path_text.as_bytes();
    let tag = call_u8(|output_slot| unsafe {
        ffi::cuju_cli_mime_type_tag(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_mime_type_tag trapped with status {status}"));
    match tag {
        1 => "text/html; charset=utf-8",
        2 => "text/javascript; charset=utf-8",
        3 => "application/wasm",
        4 => "text/css; charset=utf-8",
        5 => "application/json; charset=utf-8",
        6 => "image/png",
        7 => "image/jpeg",
        8 => "image/gif",
        9 => "image/webp",
        10 => "image/svg+xml",
        11 => "image/x-icon",
        12 => "font/woff2",
        13 => "font/woff",
        14 => "font/ttf",
        15 => "font/otf",
        16 => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub(crate) fn find_http_header_end(buffer: &[u8]) -> Option<usize> {
    let end = call_u64(|output_slot| unsafe {
        ffi::cuju_cli_find_http_header_end(buffer.as_ptr(), buffer.len() as u64, output_slot)
    })
    .unwrap_or_else(|status| panic!("cuju_cli_find_http_header_end trapped with status {status}"));
    if end == 0 { None } else { Some(end as usize) }
}

pub(crate) fn request_line_exceeds_limit(buffer: &[u8], max_length: usize) -> bool {
    let result = call_u8(|output_slot| unsafe {
        ffi::cuju_cli_request_line_exceeds_limit(
            buffer.as_ptr(),
            buffer.len() as u64,
            max_length as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_request_line_exceeds_limit trapped with status {status}")
    });
    result != 0
}

pub(crate) fn parse_http_request_line(header_bytes: &[u8]) -> Option<(&str, &str)> {
    let reply = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_parse_http_request_line(
            header_bytes.as_ptr(),
            header_bytes.len() as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|status| {
        panic!("cuju_cli_parse_http_request_line trapped with status {status}")
    });
    let mut reader = WireReader::new(&reply);
    if reader.read_u8().ok()? != 1 {
        return None;
    }
    let method_start = reader.read_u32().ok()? as usize;
    let method_end = reader.read_u32().ok()? as usize;
    let target_start = reader.read_u32().ok()? as usize;
    let target_end = reader.read_u32().ok()? as usize;
    let method = std::str::from_utf8(header_bytes.get(method_start..method_end)?).ok()?;
    let target = std::str::from_utf8(header_bytes.get(target_start..target_end)?).ok()?;
    Some((method, target))
}

pub(crate) struct SanitizedHttpPath {
    pub(crate) is_index: bool,
    pub(crate) has_extension: bool,
    pub(crate) relative_path: String,
}

pub(crate) fn sanitize_http_request_path(
    raw_target: &str,
) -> Result<SanitizedHttpPath, HttpPathError> {
    let bytes = raw_target.as_bytes();
    let reply = call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_sanitize_http_request_path(bytes.as_ptr(), bytes.len() as u64, output_slot)
    })
    .map_err(|_| HttpPathError::BadRequest)?;
    let mut reader = WireReader::new(&reply);
    match reader.read_u8().map_err(|_| HttpPathError::BadRequest)? {
        0 => {
            let is_index = reader.read_bool().map_err(|_| HttpPathError::BadRequest)?;
            let has_extension = reader.read_bool().map_err(|_| HttpPathError::BadRequest)?;
            let relative_path = reader
                .read_lp_string()
                .map_err(|_| HttpPathError::BadRequest)?;
            Ok(SanitizedHttpPath {
                is_index,
                has_extension,
                relative_path,
            })
        }
        1 => Err(HttpPathError::BadRequest),
        2 => Err(HttpPathError::Forbidden),
        _ => Err(HttpPathError::BadRequest),
    }
}

pub(crate) fn format_http_response_header(
    status: u16,
    reason: &str,
    content_type: &str,
    content_length: usize,
) -> Vec<u8> {
    let reason_bytes = reason.as_bytes();
    let content_type_bytes = content_type.as_bytes();
    call_bytes(|output_slot| unsafe {
        ffi::cuju_cli_format_http_response_header(
            status,
            reason_bytes.as_ptr(),
            reason_bytes.len() as u64,
            content_type_bytes.as_ptr(),
            content_type_bytes.len() as u64,
            content_length as u64,
            output_slot,
        )
    })
    .unwrap_or_else(|trap_status| {
        panic!("cuju_cli_format_http_response_header trapped with status {trap_status}")
    })
}

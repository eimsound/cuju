//! Launching a compiled app: the runtime environment it gets and the headless summary it prints.

use std::path::Path;
use std::process::Command;

use crate::cli::DevArgs;
use crate::manifest::CujuManifest;

/// The command running a compiled dev executable in the foreground. `host_library` is the
/// dynamic host library a bridge executable loads, `None` for a single binary.
pub(crate) fn build_direct_dev_command(
    project_directory: &Path,
    manifest: &CujuManifest,
    output_binary: &Path,
    used_entry_shim: bool,
    host_library: Option<&Path>,
    arguments: &DevArgs,
) -> Command {
    let mut run_command = Command::new(output_binary);
    run_command.current_dir(project_directory);
    apply_host_runtime_env(
        &mut run_command,
        host_library,
        None,
        manifest,
        used_entry_shim,
        arguments,
    );
    run_command
}

/// Sets the app's runtime environment. [`cuju_host_abi::CUJU_HOST_LIB_ENV`] is set only for a
/// bridge executable (`host_library` is `Some`); a single binary never loads a host library.
pub(crate) fn apply_host_runtime_env(
    command: &mut Command,
    host_library: Option<&Path>,
    state_file: Option<&Path>,
    manifest: &CujuManifest,
    used_entry_shim: bool,
    arguments: &DevArgs,
) {
    if let Some(host_library_path) = host_library {
        command.env(cuju_host_abi::CUJU_HOST_LIB_ENV, host_library_path);
    }
    if used_entry_shim {
        let app_config = manifest.resolved_app_config();
        let width = arguments.width.unwrap_or(app_config.width);
        let height = arguments.height.unwrap_or(app_config.height);
        command
            .env("CUJU_WIDTH", width.to_string())
            .env("CUJU_HEIGHT", height.to_string())
            .env("CUJU_TITLE", &app_config.title)
            .env("CUJU_APP_ID", &app_config.app_id);
        if let Some(dark_mode_environment) = app_config.theme.env_dark_mode() {
            command.env("CUJU_DARK_MODE", dark_mode_environment);
        }
    } else {
        if let Some(width) = arguments.width {
            command.env("CUJU_WIDTH", width.to_string());
        }
        if let Some(height) = arguments.height {
            command.env("CUJU_HEIGHT", height.to_string());
        }
    }
    if let Some(state_path) = state_file {
        command.env("CUJU_STATE_FILE", state_path);
    }
    if arguments.performance_hud {
        command.env("CUJU_PERF_HUD", "1");
    }
    if arguments.disable_memo {
        command.env("CUJU_DISABLE_MEMO", "1");
    }
    if arguments.disable_patch {
        command.env("CUJU_DISABLE_PATCH", "1");
    }
}

pub(crate) fn parse_host_headless_summary(stdout: &str) -> Option<(u64, String)> {
    for line in stdout.lines().rev() {
        let Some(rest) = line.strip_prefix("cuju-host headless ok: ") else {
            continue;
        };
        let frames = rest
            .strip_prefix("frames=")?
            .split(',')
            .next()?
            .trim()
            .parse::<u64>()
            .ok()?;
        let title_raw = rest.split("title=").nth(1)?.trim();
        let title = unescape_rust_debug_str(title_raw).unwrap_or_else(|| title_raw.to_owned());
        return Some((frames, title));
    }
    None
}

fn unescape_rust_debug_str(raw: &str) -> Option<String> {
    let inner = raw.strip_prefix('"')?.strip_suffix('"')?;
    let mut output = String::with_capacity(inner.len());
    let mut characters = inner.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            output.push(character);
            continue;
        }
        match characters.next()? {
            '\\' => output.push('\\'),
            '"' => output.push('"'),
            '\'' => output.push('\''),
            'n' => output.push('\n'),
            'r' => output.push('\r'),
            't' => output.push('\t'),
            '0' => output.push('\0'),
            'u' => {
                if characters.next()? != '{' {
                    return None;
                }
                let mut hex = String::new();
                for hex_character in characters.by_ref() {
                    if hex_character == '}' {
                        break;
                    }
                    hex.push(hex_character);
                }
                let code = u32::from_str_radix(&hex, 16).ok()?;
                output.push(char::from_u32(code)?);
            }
            other => output.push(other),
        }
    }
    Some(output)
}

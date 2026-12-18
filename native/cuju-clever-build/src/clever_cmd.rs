//! Toolchain-aware `clever` command invocation matching `cuju-abi`'s launcher semantics.
//!
//! The `clever` launcher resolves `clever-toolchain` upwards from its working directory, not from
//! the input `.clvr` path. Every invocation therefore runs in the entry file's directory while
//! absolutizing path-valued environment variables so relative paths keep their original meaning.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, io, path};

/// Environment variables that affect `clever` binary resolution or toolchain selection and should
/// trigger a Cargo rebuild when changed.
pub const CLEVER_ENV_VARS: [&str; 5] = [
    "CUJU_CLEVER_BIN",
    "CLEVER_TOOLCHAIN_VERSION",
    "CLEVER_TOOLCHAIN",
    "CLEVER_STD",
    "CLEVER_CACHE",
];

/// Directory-valued environment variables read by `clever` relative to its working directory.
const DIR_VARS: [&str; 3] = ["CLEVER_TOOLCHAIN", "CLEVER_STD", "CLEVER_CACHE"];

/// Returns the `clever` executable name or path from `CUJU_CLEVER_BIN`, defaulting to `"clever"`.
pub fn clever_binary() -> String {
    env::var("CUJU_CLEVER_BIN")
        .ok()
        .filter(|raw| !raw.trim().is_empty())
        .unwrap_or_else(|| "clever".to_string())
}

/// Resolves `clever_binary_path` before changing directories: a bare program name stays looked up
/// on `PATH`, while a path containing `/` is absolutized against the current directory.
pub fn clever_program(clever_binary_path: &str) -> io::Result<PathBuf> {
    if clever_binary_path.contains('/') {
        path::absolute(clever_binary_path)
    } else {
        Ok(PathBuf::from(clever_binary_path))
    }
}

/// Passes directory-valued `clever` environment variables as absolute paths so they retain their
/// meaning after `Command::current_dir`.
pub fn absolutize_clever_env(command: &mut Command) -> io::Result<()> {
    for key in DIR_VARS {
        if let Some(directory) = env::var_os(key).filter(|directory| !directory.is_empty()) {
            command.env(key, path::absolute(directory)?);
        }
    }
    Ok(())
}

/// Prepares a `clever` command running in `directory` (when `directory` exists), so the nearest
/// `clever-toolchain` upwards from `directory` applies.
pub fn clever_command_in(clever_binary_path: &str, directory: &Path) -> io::Result<Command> {
    let mut command = Command::new(clever_program(clever_binary_path)?);
    absolutize_clever_env(&mut command)?;
    // A missing directory is left for `clever` to report as a missing input file.
    if directory.is_dir() {
        command.current_dir(directory);
    }
    Ok(command)
}

/// Prepares a `clever` command for `entry_clever_file`, returning
/// `(command, absolute_entry_path)`.
///
/// The command runs in `entry_clever_file`'s parent directory so the entry package's
/// `clever-toolchain` pin applies regardless of Cargo's working directory. All path arguments added
/// to the returned command must be absolute or relative to `entry_clever_file`'s parent directory.
pub fn clever_command(
    clever_binary_path: &str,
    entry_clever_file: &Path,
) -> io::Result<(Command, PathBuf)> {
    let entry = path::absolute(entry_clever_file)?;
    let directory = entry.parent().unwrap_or(Path::new(""));
    Ok((clever_command_in(clever_binary_path, directory)?, entry))
}

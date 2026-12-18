//! Starts `clever` in a package directory. Shared with `build.rs` and `cuju-cli`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, io, path};

/// Directories the compiler reads from the environment as given, relative ones included.
/// Its other path variables (`CLEVER_BUILD_CACHE`, `CLEVER_TARGETS`, `CLEVER_CROSS_LLVM`,
/// `CLEVER_PROVE_CACHE`, `CLEVER_CC`, ...) only matter to commands that compile C, link or prove,
/// and are passed through unchanged: a relative one there still names a path under the package.
const DIR_VARS: [&str; 3] = ["CLEVER_TOOLCHAIN", "CLEVER_STD", "CLEVER_CACHE"];

/// `clever_binary_path` as `Command::new` should get it before a `chdir`: a bare name is still
/// looked up on `PATH`, a relative path is made absolute against the current directory.
#[doc(hidden)]
pub fn clever_program(clever_binary_path: &str) -> io::Result<PathBuf> {
    if clever_binary_path.contains('/') {
        path::absolute(clever_binary_path)
    } else {
        Ok(PathBuf::from(clever_binary_path))
    }
}

/// Passes the compiler's directory variables to `command` as absolute paths, so that relative ones
/// keep their meaning when `command` runs in another directory.
#[doc(hidden)]
pub fn absolutize_clever_env(command: &mut Command) -> io::Result<()> {
    for key in DIR_VARS {
        if let Some(directory) = env::var_os(key).filter(|directory| !directory.is_empty()) {
            command.env(key, path::absolute(directory)?);
        }
    }
    Ok(())
}

/// A `clever_binary_path` command that runs in `directory` (when it exists), so the toolchain
/// pinned for `directory` applies wherever the caller was started. Path arguments added later must
/// be absolute or relative to `directory`.
#[doc(hidden)]
pub fn clever_command_in(clever_binary_path: &str, directory: &Path) -> io::Result<Command> {
    let mut command = Command::new(clever_program(clever_binary_path)?);
    absolutize_clever_env(&mut command)?;
    // A missing directory is left for `clever` to report as a missing input file.
    if directory.is_dir() {
        command.current_dir(directory);
    }
    Ok(command)
}

/// A `clever_binary_path` command for `entry_clever_file`, and the absolute path to pass as its
/// input.
///
/// The `clever` launcher picks a version from the first `clever-toolchain` found upwards from
/// its working directory, not from the input file. The command therefore runs in the entry's
/// directory, so the package's own pin applies wherever the caller was started. Every other
/// path argument must be absolute; relative paths in the environment keep their meaning.
#[doc(hidden)]
pub fn clever_command(
    clever_binary_path: &str,
    entry_clever_file: &Path,
) -> io::Result<(Command, PathBuf)> {
    let entry = path::absolute(entry_clever_file)?;
    let directory = entry.parent().unwrap_or(Path::new(""));
    Ok((clever_command_in(clever_binary_path, directory)?, entry))
}

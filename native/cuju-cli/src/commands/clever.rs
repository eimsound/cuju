//! Invoking the `clever` compiler: binary lookup, Linux system shared library resolution, ordered
//! `--link` inputs, and native executable compilation.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::CliError;

use super::process::run_checked_command;

/// `CUJU_CLEVER_BIN` or `clever`. A path containing `/` is made absolute against the current
/// directory: commands run in the project directory, where a relative path would name another
/// file.
pub(super) fn clever_binary() -> String {
    let binary = env::var("CUJU_CLEVER_BIN").unwrap_or_else(|_| String::from("clever"));
    cuju_abi::clever_program(&binary).map_or(binary, |path| path.to_string_lossy().into_owned())
}

/// `clever_binary` started in `project_directory`, so the project's pinned toolchain applies;
/// relative compiler directories from the caller's environment are passed on as absolute paths.
pub(super) fn clever_command_in_project(
    clever_binary: &str,
    project_directory: &Path,
) -> Result<Command, CliError> {
    cuju_abi::clever_command_in(clever_binary, project_directory)
        .map_err(|error| CliError::io("failed to resolve the paths for `clever`", error))
}

/// A Linux system shared library a native Cuju executable links against by its `soname`.
///
/// Every `clever c --exe --link <path>` argument is hashed with `IO.FS.readBinFile`, so each one
/// must name a real file: system libraries are resolved to absolute paths (never `-l<name>`
/// flags), and GNU `ld` still records only their `soname` in `DT_NEEDED`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LinuxSystemLibrary {
    /// Runtime `soname` and the file name searched for, e.g. `libwayland-client.so.0`.
    pub soname: &'static str,
    /// Environment variable naming an explicit path to the library.
    pub override_env: &'static str,
    /// `pkg-config` module whose `libdir` variable holds the library, if it ships a `.pc` file.
    pub pkg_config_module: Option<&'static str>,
}

/// System `libm`, linked BEFORE any Rust `staticlib` archive so the weak `compiler_builtins`
/// math symbols inside the archive never shadow `libm`. Single-binary links list it AFTER the
/// static host archive as well: toolchains defaulting to `--as-needed` (e.g. Debian GCC) drop a
/// shared library no earlier object needs, so only the trailing entry resolves the archive's
/// `libm` references.
pub(crate) const LINUX_MATH_LIBRARY: LinuxSystemLibrary = LinuxSystemLibrary {
    soname: "libm.so.6",
    override_env: "CUJU_LIBM",
    pkg_config_module: None,
};

/// Shared libraries the `cuju-host` staticlib needs on Linux (its `native-static-libs` beyond
/// glibc), linked AFTER the static host archive so GNU `ld` resolves every undefined symbol in it.
pub(crate) const LINUX_HOST_SYSTEM_LIBRARIES: [LinuxSystemLibrary; 3] = [
    LinuxSystemLibrary {
        soname: "libwayland-client.so.0",
        override_env: "CUJU_LIBWAYLAND_CLIENT",
        pkg_config_module: Some("wayland-client"),
    },
    LinuxSystemLibrary {
        soname: "libwayland-cursor.so.0",
        override_env: "CUJU_LIBWAYLAND_CURSOR",
        pkg_config_module: Some("wayland-cursor"),
    },
    LinuxSystemLibrary {
        soname: "libxkbcommon.so.0",
        override_env: "CUJU_LIBXKBCOMMON",
        pkg_config_module: Some("xkbcommon"),
    },
];

/// Standard Linux library directories searched after `pkg-config`, before `ldconfig -p`.
pub(crate) const LINUX_STANDARD_LIBRARY_DIRECTORIES: [&str; 8] = [
    "/usr/lib/x86_64-linux-gnu",
    "/usr/lib/aarch64-linux-gnu",
    "/usr/lib64",
    "/usr/lib",
    "/lib/x86_64-linux-gnu",
    "/lib/aarch64-linux-gnu",
    "/lib64",
    "/lib",
];

/// Where [`locate_linux_system_library`] looks; the process implementation reads the real
/// environment, tests substitute fixed answers.
pub(crate) trait LinuxSystemLibraryEnvironment {
    /// The value of the environment variable `name`, if set.
    fn variable(&self, name: &str) -> Option<String>;
    /// `pkg-config --variable=libdir <module>`, if `pkg-config` knows the module.
    fn pkg_config_library_directory(&self, module: &str) -> Option<PathBuf>;
    /// Directories searched after `pkg-config`.
    fn standard_library_directories(&self) -> Vec<PathBuf>;
    /// The output of `ldconfig -p`, if `ldconfig` can run.
    fn ldconfig_listing(&self) -> Option<String>;
}

/// [`LinuxSystemLibraryEnvironment`] backed by this process's environment, `pkg-config`, the
/// filesystem, and `ldconfig`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ProcessLinuxSystemLibraryEnvironment;

impl LinuxSystemLibraryEnvironment for ProcessLinuxSystemLibraryEnvironment {
    fn variable(&self, name: &str) -> Option<String> {
        env::var(name).ok()
    }

    fn pkg_config_library_directory(&self, module: &str) -> Option<PathBuf> {
        let output = Command::new("pkg-config")
            .arg("--variable=libdir")
            .arg(module)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let directory = String::from_utf8(output.stdout).ok()?;
        let trimmed = directory.trim();
        (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
    }

    fn standard_library_directories(&self) -> Vec<PathBuf> {
        LINUX_STANDARD_LIBRARY_DIRECTORIES
            .iter()
            .map(PathBuf::from)
            .collect()
    }

    fn ldconfig_listing(&self) -> Option<String> {
        ["ldconfig", "/sbin/ldconfig", "/usr/sbin/ldconfig"]
            .iter()
            .find_map(|program| {
                let output = Command::new(program).arg("-p").output().ok()?;
                output
                    .status
                    .success()
                    .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
            })
    }
}

/// Resolves `library` to an existing file: its override environment variable (an error when it
/// names a missing file), then `pkg-config` `libdir`, then the standard library directories, then
/// `ldconfig -p`.
pub(crate) fn locate_linux_system_library(
    library: &LinuxSystemLibrary,
    environment: &dyn LinuxSystemLibraryEnvironment,
) -> Result<PathBuf, CliError> {
    if let Some(explicit) = environment.variable(library.override_env) {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let path = PathBuf::from(trimmed);
            if path.is_file() {
                return Ok(path);
            }
            return Err(CliError::validation(format!(
                "{} `{}` does not exist",
                library.override_env,
                path.display()
            )));
        }
    }
    let pkg_config_directory = library
        .pkg_config_module
        .and_then(|module| environment.pkg_config_library_directory(module));
    let directory_candidate = pkg_config_directory
        .into_iter()
        .chain(environment.standard_library_directories())
        .map(|directory| directory.join(library.soname))
        .find(|candidate| candidate.is_file());
    if let Some(found) = directory_candidate {
        return Ok(found);
    }
    if let Some(found) = environment
        .ldconfig_listing()
        .and_then(|listing| find_in_ldconfig_listing(&listing, library.soname))
    {
        return Ok(found);
    }
    let pkg_config_hint = library
        .pkg_config_module
        .map(|module| format!(", `pkg-config --variable=libdir {module}`"))
        .unwrap_or_default();
    Err(CliError::validation(format!(
        "could not locate `{}` (searched {}{pkg_config_hint}, the standard library directories, and `ldconfig -p`); install its development package or set {} to its path",
        library.soname, library.override_env, library.override_env
    )))
}

/// First existing path `ldconfig -p` lists for `soname`, preferring this machine's architecture.
fn find_in_ldconfig_listing(listing: &str, soname: &str) -> Option<PathBuf> {
    let architecture_tag = match std::env::consts::ARCH {
        "x86_64" => Some("x86-64"),
        "aarch64" => Some("AArch64"),
        _ => None,
    };
    let entries: Vec<(&str, PathBuf)> = listing
        .lines()
        .filter_map(|line| {
            let (description, path) = line.trim().split_once(" => ")?;
            let name = description.split_whitespace().next()?;
            (name == soname).then(|| (description, PathBuf::from(path.trim())))
        })
        .filter(|(_, path)| path.is_file())
        .collect();
    let matches_architecture =
        |description: &str| architecture_tag.is_some_and(|tag| description.contains(tag));
    entries
        .iter()
        .find(|(description, _)| matches_architecture(description))
        .or_else(|| entries.first())
        .map(|(_, path)| path.clone())
}

/// Ordered `--link` inputs for `clever c --exe --split-units --caps=host`; every entry is an
/// existing file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NativeLinkInputs {
    /// Linked before the archive: system `libm`, so `compiler_builtins` never shadows it.
    pub leading_system_libraries: Vec<PathBuf>,
    /// `libcuju_host.a` (single binary) or `libcuju_host_bridge.a` (bridge / hot reload).
    pub primary_archive: PathBuf,
    /// Linked after the archive: the shared libraries the archive's undefined symbols need, so
    /// GNU `ld` (also under `--as-needed`) resolves them and records their `DT_NEEDED` sonames.
    pub trailing_system_libraries: Vec<PathBuf>,
}

impl NativeLinkInputs {
    /// `libm` (when present) followed by the `no_std` bridge archive, which needs nothing else.
    pub(crate) fn dynamic_bridge(
        bridge_archive: PathBuf,
        environment: &dyn LinuxSystemLibraryEnvironment,
    ) -> Self {
        Self {
            leading_system_libraries: locate_linux_system_library(&LINUX_MATH_LIBRARY, environment)
                .ok()
                .into_iter()
                .collect(),
            primary_archive: bridge_archive,
            trailing_system_libraries: Vec::new(),
        }
    }

    /// `libm.so.6`, then the static host archive, then every [`LINUX_HOST_SYSTEM_LIBRARIES`]
    /// entry followed by `libm.so.6` again (see [`LINUX_MATH_LIBRARY`]); all of them must resolve.
    pub(crate) fn linux_single_binary(
        static_archive: PathBuf,
        environment: &dyn LinuxSystemLibraryEnvironment,
    ) -> Result<Self, CliError> {
        let math_library = locate_linux_system_library(&LINUX_MATH_LIBRARY, environment)?;
        let mut trailing_system_libraries = LINUX_HOST_SYSTEM_LIBRARIES
            .iter()
            .map(|library| locate_linux_system_library(library, environment))
            .collect::<Result<Vec<_>, _>>()?;
        trailing_system_libraries.push(math_library.clone());
        Ok(Self {
            leading_system_libraries: vec![math_library],
            primary_archive: static_archive,
            trailing_system_libraries,
        })
    }

    /// Every `--link` path in link order.
    pub(crate) fn ordered_paths(&self) -> impl Iterator<Item = &Path> {
        self.leading_system_libraries
            .iter()
            .map(PathBuf::as_path)
            .chain(std::iter::once(self.primary_archive.as_path()))
            .chain(self.trailing_system_libraries.iter().map(PathBuf::as_path))
    }
}

pub(super) fn compile_clever_native_executable(
    project_directory: &Path,
    entry_file: &Path,
    link_inputs: &NativeLinkInputs,
    output_binary: &Path,
    release: bool,
) -> Result<(), CliError> {
    if let Some(parent) = output_binary.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            CliError::io(
                format!("failed to create output directory {}", parent.display()),
                error,
            )
        })?;
    }
    let clever_binary = clever_binary();
    let mut command = clever_command_in_project(&clever_binary, project_directory)?;
    command
        .arg("c")
        .arg(entry_file)
        .arg("--exe")
        .arg("--split-units")
        .arg("--caps=host");
    for link_path in link_inputs.ordered_paths() {
        command.arg("--link").arg(link_path);
    }
    if release {
        command.arg("--release");
    } else {
        command.arg("--dev").arg("--no-opt");
    }
    command.arg("-o").arg(output_binary);
    let label = if release {
        "clever c --exe --split-units --caps=host --release"
    } else {
        "clever c --exe --split-units --caps=host --dev --no-opt"
    };
    let _ = run_checked_command(command, label)?;
    Ok(())
}

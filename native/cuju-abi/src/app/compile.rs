//! Compiles a `.clvr` entry point into a target-appropriate dynamic library (`.so` on
//! Linux/Android, `.dylib` on macOS/iOS, `.dll` on Windows), reusing the content-addressed cache.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, path};

use super::backend::{OPTIONAL_DYNAMIC_ABI_SYMBOLS, REQUIRED_DYNAMIC_ABI_SYMBOLS};
use super::clever_cmd::clever_command;
use super::error::AbiError;
use super::so_cache::{
    compute_so_cache_key, ensure_private_directory, prune_so_cache_dir, resolve_so_cache_dir,
    validate_cached_library_file, validate_private_directory,
};

static CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

const ELF_SHARED_FLAGS: &[&str] = &["-shared", "-fPIC", "-Wl,-Bsymbolic"];
const DARWIN_SHARED_FLAGS: &[&str] = &["-dynamiclib"];
const WINDOWS_SHARED_FLAGS: &[&str] = &["-shared"];
const UNIX_LINK_LIBRARIES: &[&str] = &["-lm"];
const WINDOWS_LINK_LIBRARIES: &[&str] = &[];

const LINUX_CONFIG: DynamicLibraryTargetConfig = DynamicLibraryTargetConfig {
    target_operating_system: "linux",
    filename_prefix: "lib",
    file_extension: "so",
    shared_linker_flags: ELF_SHARED_FLAGS,
    extra_link_libraries: UNIX_LINK_LIBRARIES,
};
const ANDROID_CONFIG: DynamicLibraryTargetConfig = DynamicLibraryTargetConfig {
    target_operating_system: "android",
    filename_prefix: "lib",
    file_extension: "so",
    shared_linker_flags: ELF_SHARED_FLAGS,
    extra_link_libraries: UNIX_LINK_LIBRARIES,
};
const MACOS_CONFIG: DynamicLibraryTargetConfig = DynamicLibraryTargetConfig {
    target_operating_system: "macos",
    filename_prefix: "lib",
    file_extension: "dylib",
    shared_linker_flags: DARWIN_SHARED_FLAGS,
    extra_link_libraries: UNIX_LINK_LIBRARIES,
};
const IOS_CONFIG: DynamicLibraryTargetConfig = DynamicLibraryTargetConfig {
    target_operating_system: "ios",
    filename_prefix: "lib",
    file_extension: "dylib",
    shared_linker_flags: DARWIN_SHARED_FLAGS,
    extra_link_libraries: UNIX_LINK_LIBRARIES,
};
const WINDOWS_CONFIG: DynamicLibraryTargetConfig = DynamicLibraryTargetConfig {
    target_operating_system: "windows",
    filename_prefix: "",
    file_extension: "dll",
    shared_linker_flags: WINDOWS_SHARED_FLAGS,
    extra_link_libraries: WINDOWS_LINK_LIBRARIES,
};

/// Target-specific dynamic library naming and C compiler/linker flag configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DynamicLibraryTargetConfig {
    pub target_operating_system: &'static str,
    pub filename_prefix: &'static str,
    pub file_extension: &'static str,
    pub shared_linker_flags: &'static [&'static str],
    pub extra_link_libraries: &'static [&'static str],
}

impl DynamicLibraryTargetConfig {
    /// Returns the dynamic library compilation configuration for `target_operating_system`
    /// (`"linux"`, `"android"`, `"macos"`, `"ios"`, or `"windows"`), or `None` if unsupported.
    pub fn for_operating_system(target_operating_system: &str) -> Option<Self> {
        match target_operating_system {
            "linux" => Some(LINUX_CONFIG),
            "android" => Some(ANDROID_CONFIG),
            "macos" => Some(MACOS_CONFIG),
            "ios" => Some(IOS_CONFIG),
            "windows" => Some(WINDOWS_CONFIG),
            _ => None,
        }
    }

    /// Returns the dynamic library compilation configuration for the current compilation target.
    pub const fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            WINDOWS_CONFIG
        }
        #[cfg(target_os = "macos")]
        {
            MACOS_CONFIG
        }
        #[cfg(target_os = "ios")]
        {
            IOS_CONFIG
        }
        #[cfg(target_os = "android")]
        {
            ANDROID_CONFIG
        }
        #[cfg(not(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "ios",
            target_os = "android"
        )))]
        {
            LINUX_CONFIG
        }
    }

    /// Formats a platform-appropriate dynamic library filename for `library_stem`
    /// (for example `"cuju_app"` -> `"libcuju_app.so"`, `"libcuju_app.dylib"`, or `"cuju_app.dll"`).
    pub fn format_library_filename(&self, library_stem: &str) -> String {
        format!(
            "{}{library_stem}.{}",
            self.filename_prefix, self.file_extension
        )
    }

    /// Returns the ordered list of C ABI symbols that must be exported from a Windows DLL for
    /// `c_source`: every required symbol from [`REQUIRED_DYNAMIC_ABI_SYMBOLS`], plus each symbol
    /// from [`OPTIONAL_DYNAMIC_ABI_SYMBOLS`] that is defined as an external function in `c_source`.
    pub fn exported_symbols_for_c_source(c_source: Option<&str>) -> Vec<&'static str> {
        let mut symbols = Vec::with_capacity(
            REQUIRED_DYNAMIC_ABI_SYMBOLS.len() + OPTIONAL_DYNAMIC_ABI_SYMBOLS.len(),
        );
        for symbol in REQUIRED_DYNAMIC_ABI_SYMBOLS {
            symbols.push(
                symbol
                    .to_str()
                    .expect("REQUIRED_DYNAMIC_ABI_SYMBOLS entries must be valid UTF-8"),
            );
        }
        if let Some(source_text) = c_source {
            for symbol in OPTIONAL_DYNAMIC_ABI_SYMBOLS {
                let symbol_name = symbol
                    .to_str()
                    .expect("OPTIONAL_DYNAMIC_ABI_SYMBOLS entries must be valid UTF-8");
                if c_source_defines_exported_symbol(source_text, symbol_name) {
                    symbols.push(symbol_name);
                }
            }
        }
        symbols
    }

    /// Builds the ordered C compiler argument list for linking `c_source_path` into
    /// `output_shared_library` for this target platform.
    ///
    /// On Windows, hot-reload emits explicit MSVC-compatible `-Wl,/EXPORT:<symbol>` flags
    /// (targeting MSVC `clang` + `lld-link`/`link.exe`) for every required Cuju app ABI symbol
    /// because Clever's C backend emits plain external definitions without
    /// `__declspec(dllexport)`. Use [`Self::build_compiler_arguments_for_c_source`] to also
    /// conditionally export optional symbols defined in the generated C source.
    pub fn build_compiler_arguments(
        &self,
        optimization_flag: &str,
        c_source_path: &Path,
        output_shared_library: &Path,
    ) -> Vec<OsString> {
        self.build_compiler_arguments_for_c_source(
            optimization_flag,
            c_source_path,
            output_shared_library,
            None,
        )
    }

    /// Builds the ordered C compiler argument list for linking `c_source_path` into
    /// `output_shared_library`, conditionally exporting any optional ABI symbols defined in
    /// `c_source` when targeting Windows via MSVC-compatible `-Wl,/EXPORT:<symbol>` flags
    /// (targeting MSVC `clang` + `lld-link`/`link.exe`).
    pub fn build_compiler_arguments_for_c_source(
        &self,
        optimization_flag: &str,
        c_source_path: &Path,
        output_shared_library: &Path,
        c_source: Option<&str>,
    ) -> Vec<OsString> {
        let windows_exports = if self.target_operating_system == "windows" {
            Self::exported_symbols_for_c_source(c_source)
        } else {
            Vec::new()
        };
        let mut arguments = Vec::with_capacity(
            5 + self.shared_linker_flags.len()
                + self.extra_link_libraries.len()
                + windows_exports.len(),
        );
        arguments.push(OsString::from("-std=c11"));
        arguments.push(OsString::from(optimization_flag));
        for &flag in self.shared_linker_flags {
            arguments.push(OsString::from(flag));
        }
        arguments.push(c_source_path.as_os_str().to_os_string());
        for &library_flag in self.extra_link_libraries {
            arguments.push(OsString::from(library_flag));
        }
        for symbol_name in windows_exports {
            arguments.push(OsString::from(format!("-Wl,/EXPORT:{symbol_name}")));
        }
        arguments.push(OsString::from("-o"));
        arguments.push(output_shared_library.as_os_str().to_os_string());
        arguments
    }
}

/// Returns `true` when `c_source` contains a top-level, non-`static` C function definition for
/// `symbol_name` (ignoring comments, string/char literals, preprocessor directives, forward
/// declarations, and references inside function bodies).
pub(crate) fn c_source_defines_exported_symbol(c_source: &str, symbol_name: &str) -> bool {
    let bytes = c_source.as_bytes();
    let mut index = 0usize;
    let mut brace_depth = 0usize;
    let mut statement_has_type_prefix = false;
    let mut statement_is_static = false;

    while index < bytes.len() {
        index = skip_c_whitespace_and_comments(bytes, index);
        if index >= bytes.len() {
            break;
        }

        match bytes[index] {
            b'#' => {
                index = skip_c_preprocessor_directive(bytes, index);
            }
            b'"' | b'\'' => {
                index = skip_c_quoted_literal(bytes, index);
            }
            b'{' => {
                brace_depth += 1;
                statement_has_type_prefix = false;
                statement_is_static = false;
                index += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                statement_has_type_prefix = false;
                statement_is_static = false;
                index += 1;
            }
            b';' => {
                if brace_depth == 0 {
                    statement_has_type_prefix = false;
                    statement_is_static = false;
                }
                index += 1;
            }
            b'=' => {
                if brace_depth == 0 {
                    statement_has_type_prefix = false;
                }
                index += 1;
            }
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = index;
                index += 1;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                if brace_depth == 0 {
                    let identifier = &c_source[start..index];
                    if identifier == "static" {
                        statement_is_static = true;
                    } else if identifier == symbol_name
                        && statement_has_type_prefix
                        && !statement_is_static
                    {
                        let after_name = skip_c_whitespace_and_comments(bytes, index);
                        if bytes.get(after_name) == Some(&b'(')
                            && let Some(after_params) =
                                skip_c_parenthesized_group(bytes, after_name)
                        {
                            let after_signature =
                                skip_c_whitespace_and_comments(bytes, after_params);
                            if bytes.get(after_signature) == Some(&b'{') {
                                return true;
                            }
                        }
                    }
                    statement_has_type_prefix = true;
                }
            }
            _ => {
                index += 1;
            }
        }
    }

    false
}

fn skip_c_whitespace_and_comments(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() {
        if bytes[index].is_ascii_whitespace() {
            index += 1;
        } else if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
            index += 2;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
        } else if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                index += 1;
            }
            index = (index + 2).min(bytes.len());
        } else {
            break;
        }
    }
    index
}

fn skip_c_quoted_literal(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut index = start + 1;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index = (index + 2).min(bytes.len());
        } else if bytes[index] == quote {
            return index + 1;
        } else {
            index += 1;
        }
    }
    bytes.len()
}

fn skip_c_preprocessor_directive(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            if bytes.get(index + 1) == Some(&b'\n') {
                index += 2;
                continue;
            }
            if bytes.get(index + 1) == Some(&b'\r') && bytes.get(index + 2) == Some(&b'\n') {
                index += 3;
                continue;
            }
        }
        if bytes[index] == b'\n' {
            return index + 1;
        }
        index += 1;
    }
    bytes.len()
}

fn skip_c_parenthesized_group(bytes: &[u8], open_parenthesis: usize) -> Option<usize> {
    if bytes.get(open_parenthesis) != Some(&b'(') {
        return None;
    }
    let mut index = open_parenthesis + 1;
    let mut depth = 1usize;
    while index < bytes.len() {
        index = skip_c_whitespace_and_comments(bytes, index);
        if index >= bytes.len() {
            return None;
        }
        match bytes[index] {
            b'"' | b'\'' => {
                index = skip_c_quoted_literal(bytes, index);
            }
            b'(' => {
                depth += 1;
                index += 1;
            }
            b')' => {
                depth -= 1;
                index += 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {
                index += 1;
            }
        }
    }
    None
}

/// Returns the dynamic library file extension (without leading dot) for the current target.
pub const fn dynamic_library_extension() -> &'static str {
    DynamicLibraryTargetConfig::current().file_extension
}

/// Formats a dynamic library filename for `library_stem` on the current target.
pub fn dynamic_library_filename(library_stem: &str) -> String {
    DynamicLibraryTargetConfig::current().format_library_filename(library_stem)
}

fn env_flag_enabled(name: &str) -> bool {
    matches!(
        env::var(name).ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

/// Compiles a standalone or package Clever entry file into a hot-reloadable dynamic library
/// (`.so` on Linux/Android, `.dylib` on macOS/iOS, `.dll` on Windows).
///
/// Defaults to fast dev-mode compilation (`clever c --no-opt --trap=return` + `clang -O0`) with
/// a content-addressed cache under `.cuju/cache/so/` keyed by all transitive `.clvr` and
/// `clever.toml` inputs plus toolchain version, target platform, linker flags, and exported ABI
/// symbol lists. On Windows, hot-reload emits MSVC-compatible `-Wl,/EXPORT:<symbol>` flags
/// (targeting MSVC `clang` + `lld-link`/`link.exe`). Set `CUJU_CLEVER_OPT=1` to enable Clever Flow
/// optimizations or `CUJU_NO_CACHE=1` to bypass the persistent cache.
pub fn compile_dynamic_library(
    entry_clever_file: &Path,
    output_shared_library: &Path,
) -> Result<(), AbiError> {
    if let Some(parent) = output_shared_library.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| {
            AbiError::CompileFailed(format!("create_dir_all {}: {error}", parent.display()))
        })?;
    }

    let target_config = DynamicLibraryTargetConfig::current();
    let clever_binary = env::var("CUJU_CLEVER_BIN").unwrap_or_else(|_| String::from("clever"));
    let clever_optimize = env_flag_enabled("CUJU_CLEVER_OPT");
    let c_compiler_binary = env::var("CUJU_CC").unwrap_or_else(|_| String::from("clang"));
    let c_compiler_optimization_flag =
        env::var("CUJU_CC_OPT").unwrap_or_else(|_| String::from("-O0"));
    let use_cache = !env_flag_enabled("CUJU_NO_CACHE");

    let cache_target = if use_cache {
        compute_so_cache_key(
            entry_clever_file,
            &clever_binary,
            clever_optimize,
            &c_compiler_binary,
            &c_compiler_optimization_flag,
        )
        .map(|key| {
            let directory = resolve_so_cache_dir(entry_clever_file);
            let path = directory.join(format!("app_{key}.{}", target_config.file_extension));
            (directory, path)
        })
    } else {
        None
    };

    if let Some((ref cache_directory, ref cached_shared_library)) = cache_target
        && validate_private_directory(cache_directory).is_ok()
        && validate_cached_library_file(cached_shared_library)
        && fs::copy(cached_shared_library, output_shared_library).is_ok()
    {
        return Ok(());
    }

    let mut c_source_os_string = output_shared_library.as_os_str().to_os_string();
    c_source_os_string.push(".tmp.c");
    let c_source_path = PathBuf::from(c_source_os_string);

    emit_c_source(
        &clever_binary,
        clever_optimize,
        entry_clever_file,
        &c_source_path,
    )?;
    link_shared_object(
        target_config,
        &c_compiler_binary,
        &c_compiler_optimization_flag,
        &c_source_path,
        output_shared_library,
    )?;

    if let Some((cache_directory, cached_shared_library)) = cache_target {
        store_in_so_cache(
            &cache_directory,
            &cached_shared_library,
            output_shared_library,
            target_config.file_extension,
        );
    }

    Ok(())
}

/// Runs `clever c`, removing the partial C file when it reports failure.
pub(crate) fn emit_c_source(
    clever_binary: &str,
    clever_optimize: bool,
    entry_clever_file: &Path,
    c_source_path: &Path,
) -> Result<(), AbiError> {
    let invoke_error =
        |error| AbiError::CompileFailed(format!("failed to invoke `{clever_binary}`: {error}"));
    let (mut clever_command_process, entry) =
        clever_command(clever_binary, entry_clever_file).map_err(invoke_error)?;
    clever_command_process
        .arg("c")
        .arg(entry)
        .arg("--trap=return");
    if !clever_optimize {
        clever_command_process.arg("--no-opt");
    }
    let clever_output = clever_command_process
        .arg("-o")
        .arg(path::absolute(c_source_path).map_err(invoke_error)?)
        .output()
        .map_err(invoke_error)?;

    if !clever_output.status.success() {
        let _ = fs::remove_file(c_source_path);
        return Err(AbiError::CompileFailed(format!(
            "`{clever_binary} c {} --trap=return` failed ({}): {}",
            entry_clever_file.display(),
            clever_output.status,
            String::from_utf8_lossy(&clever_output.stderr).trim()
        )));
    }
    Ok(())
}

/// Links the generated C file into `output_shared_library` and removes the C file on every path.
fn link_shared_object(
    target_config: DynamicLibraryTargetConfig,
    c_compiler_binary: &str,
    c_compiler_optimization_flag: &str,
    c_source_path: &Path,
    output_shared_library: &Path,
) -> Result<(), AbiError> {
    let generated_c_source = if target_config.target_operating_system == "windows" {
        fs::read_to_string(c_source_path).ok()
    } else {
        None
    };
    let compiler_arguments = target_config.build_compiler_arguments_for_c_source(
        c_compiler_optimization_flag,
        c_source_path,
        output_shared_library,
        generated_c_source.as_deref(),
    );
    let compiler_output = Command::new(c_compiler_binary)
        .args(&compiler_arguments)
        .output()
        .map_err(|error| {
            let _ = fs::remove_file(c_source_path);
            AbiError::CompileFailed(format!("failed to invoke `{c_compiler_binary}`: {error}"))
        })?;

    let _ = fs::remove_file(c_source_path);

    if !compiler_output.status.success() {
        return Err(AbiError::CompileFailed(format!(
            "`{c_compiler_binary}` failed ({}): {}",
            compiler_output.status,
            String::from_utf8_lossy(&compiler_output.stderr).trim()
        )));
    }
    Ok(())
}

/// Publishes `output_shared_library` to the cache via a temp file and atomic rename; failures are ignored.
fn store_in_so_cache(
    cache_directory: &Path,
    cached_shared_library: &Path,
    output_shared_library: &Path,
    file_extension: &str,
) {
    if ensure_private_directory(cache_directory).is_ok() {
        let sequence = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let temporary_cache_path = cache_directory.join(format!(
            ".tmp_{}_{sequence}.{file_extension}",
            std::process::id()
        ));
        if fs::copy(output_shared_library, &temporary_cache_path).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(
                    &temporary_cache_path,
                    fs::Permissions::from_mode(0o600),
                );
            }
            if validate_private_directory(cache_directory).is_err()
                || fs::rename(&temporary_cache_path, cached_shared_library).is_err()
            {
                let _ = fs::remove_file(&temporary_cache_path);
            } else {
                prune_so_cache_dir(cache_directory, file_extension);
            }
        } else {
            let _ = fs::remove_file(&temporary_cache_path);
        }
    }
}

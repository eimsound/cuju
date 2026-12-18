//! Build-time helper for compiling CleverLang (`.clvr`) modules into C11 static libraries and
//! generating matching Rust FFI bindings in `OUT_DIR`.
//!
//! Designed for `[build-dependencies]` across Cuju's native workspace crates. When
//! [`CleverBuildConfig::symbol_prefix`] is `Some(prefix)`, the 6 external Clever runtime/ABI
//! symbols (`clv_trap_status`, `clv_reset`, `clv_bytes_new`, `clv_bytes_data`, `clv_bytes_len`,
//! `clv_drop`) are prefixed in both the compiled C object and the generated Rust `extern "C"`
//! bindings so multiple Clever-compiled crates can link into one binary alongside `cuju-abi`
//! without symbol collisions.

pub mod clever_cmd;
pub mod symbols;
pub mod watch;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::{env, fs, path};

pub use clever_cmd::{
    CLEVER_ENV_VARS, absolutize_clever_env, clever_binary, clever_command, clever_command_in,
    clever_program,
};
pub use symbols::{
    RUNTIME_SYMBOLS, rewrite_rust_bindings_with_prefix, symbol_prefix_defines,
    validate_symbol_prefix,
};
pub use watch::{
    collect_dir_watches, collect_watches, detect_entry_package_root, emit_cargo_watches,
};

/// Build configuration for compiling a single CleverLang entry module into a C11 static library
/// and Rust FFI bindings file inside Cargo's `OUT_DIR`.
#[derive(Debug, Clone)]
pub struct CleverBuildConfig {
    /// Path to the entry `.clvr` file.
    pub entry: PathBuf,
    /// Name of the static library passed to `cc::Build::compile` (e.g. `"cuju_vulkan_clever"`).
    pub library_name: String,
    /// Output Rust bindings file name inside `OUT_DIR` (e.g. `"cuju_vulkan_clever.rs"`).
    pub rust_file_name: String,
    /// Optional C/Rust identifier prefix (e.g. `"cuju_vulkan_clv"`) applied to Clever's 6
    /// runtime/ABI external symbols to avoid linker collisions across crates.
    pub symbol_prefix: Option<String>,
    /// Extra directories (or files) to watch recursively for `.clvr`, `clever.toml`, and
    /// `clever-toolchain` changes.
    pub extra_watch_directories: Vec<PathBuf>,
}

impl CleverBuildConfig {
    /// Creates a new configuration with no symbol prefix and no extra watch directories.
    pub fn new(
        entry: impl Into<PathBuf>,
        library_name: impl Into<String>,
        rust_file_name: impl Into<String>,
    ) -> Self {
        Self {
            entry: entry.into(),
            library_name: library_name.into(),
            rust_file_name: rust_file_name.into(),
            symbol_prefix: None,
            extra_watch_directories: Vec::new(),
        }
    }

    /// Sets [`Self::symbol_prefix`].
    pub fn with_symbol_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.symbol_prefix = Some(prefix.into());
        self
    }
}

/// Generated artifact paths produced by [`build`].
#[derive(Debug, Clone)]
pub struct CleverBuildOutput {
    /// Path to the generated C11 source file in `OUT_DIR`.
    pub c_source_path: PathBuf,
    /// Path to the generated (and optionally prefixed) Rust bindings file in `OUT_DIR`.
    pub rust_bindings_path: PathBuf,
}

/// One `clever <subcommand> <entry> --trap=return [extra arguments] -o <output>` invocation.
struct CleverInvocation<'a> {
    subcommand: &'static str,
    extra_arguments: &'static [&'static str],
    output_path: &'a Path,
}

/// The `clever c` invocation of [`generate_sources`]. `--cache` turns on the compiler's own
/// content-addressed cache, so a hit writes byte-identical C. Its source level is keyed by the
/// compiler binary's hash, the compile options, the entry path as given and the full combined
/// source, and skips the front end; its program level is keyed by the checked program and skips
/// only lowering, optimisation and C emission. It lives in `$CLEVER_CACHE/units` when
/// `CLEVER_CACHE` is set, else `$XDG_CACHE_HOME/clever/units` or `~/.cache/clever/units`.
const CLEVER_C_EXTRA_ARGUMENTS: &[&str] = &["--cache"];

impl CleverInvocation<'_> {
    fn display_command(
        &self,
        clever_binary_path: &str,
        entry_argument: &Path,
        working_directory: Option<&Path>,
    ) -> String {
        let mut text = format!(
            "`{clever_binary_path} {} {} --trap=return",
            self.subcommand,
            entry_argument.display()
        );
        for argument in self.extra_arguments {
            text.push(' ');
            text.push_str(argument);
        }
        text.push('`');
        if let Some(directory) = working_directory {
            text.push_str(&format!(" in `{}`", directory.display()));
        }
        text
    }

    /// Prepares the command and the label naming it in error messages.
    ///
    /// The command runs in the entry's directory (see [`clever_command`]) and names the entry by
    /// its file name there: the source level of `clever c --cache` is keyed by the entry path as
    /// given, so an absolute path would give every checkout (worktree, copied tree) its own
    /// entry, leaving it only the slower program-level hit.
    fn command(
        &self,
        clever_binary_path: &str,
        entry_clever_file: &Path,
    ) -> Result<(std::process::Command, String), String> {
        let (mut command, absolute_entry_path) =
            clever_command(clever_binary_path, entry_clever_file)
                .map_err(|error| format!("failed to prepare `{clever_binary_path}`: {error}"))?;
        let entry_argument = entry_argument_in_working_directory(&command, &absolute_entry_path);
        command
            .arg(self.subcommand)
            .arg(&entry_argument)
            .arg("--trap=return")
            .args(self.extra_arguments)
            .arg("-o")
            .arg(self.output_path);
        let label = self.display_command(
            clever_binary_path,
            &entry_argument,
            command.get_current_dir(),
        );
        Ok((command, label))
    }

    /// Runs the invocation to completion, capturing its output so that two concurrent
    /// invocations never interleave and nothing reaches the build script's stdout (which Cargo
    /// parses for `cargo:` directives). The captured output is returned for the caller to show.
    fn run(&self, clever_binary_path: &str, entry_clever_file: &Path) -> InvocationResult {
        let (mut command, label) = match self.command(clever_binary_path, entry_clever_file) {
            Ok(prepared) => prepared,
            Err(error) => {
                return InvocationResult {
                    captured_output: Vec::new(),
                    outcome: Err(error),
                };
            }
        };
        match command.output() {
            Ok(output) => {
                let mut captured_output = output.stdout;
                captured_output.extend_from_slice(&output.stderr);
                let outcome = if output.status.success() {
                    Ok(())
                } else {
                    Err(format!("{label} exited with {}", output.status))
                };
                InvocationResult {
                    captured_output,
                    outcome,
                }
            }
            Err(error) => InvocationResult {
                captured_output: Vec::new(),
                outcome: Err(format!("failed to invoke {label}: {error}")),
            },
        }
    }
}

/// The entry's file name when `command` runs in the entry's directory, else its absolute path
/// (a missing directory, left for `clever` to report as a missing input file).
fn entry_argument_in_working_directory(
    command: &std::process::Command,
    absolute_entry_path: &Path,
) -> PathBuf {
    match (
        command.get_current_dir(),
        absolute_entry_path.parent(),
        absolute_entry_path.file_name(),
    ) {
        (Some(working_directory), Some(entry_directory), Some(file_name))
            if working_directory == entry_directory =>
        {
            PathBuf::from(file_name)
        }
        _ => absolute_entry_path.to_path_buf(),
    }
}

struct InvocationResult {
    captured_output: Vec<u8>,
    outcome: Result<(), String>,
}

/// Runs `clever c --trap=return --cache` and `clever rust --trap=return` concurrently (they are
/// independent processes over the same entry), then rewrites the generated Rust bindings with
/// `#[link_name = "..."]` when `symbol_prefix` is `Some`.
///
/// Both invocations always run to completion; their captured output is forwarded to stderr in
/// a fixed order (`c`, then `rust`), and when either fails the error names every failed
/// invocation.
pub fn generate_sources(
    clever_binary_path: &str,
    entry_clever_file: &Path,
    c_output_path: &Path,
    rust_output_path: &Path,
    symbol_prefix: Option<&str>,
) -> Result<(), String> {
    if let Some(prefix) = symbol_prefix {
        validate_symbol_prefix(prefix)?;
    }

    let absolute_c_output_path = path::absolute(c_output_path).map_err(|error| {
        format!(
            "failed to resolve C output path `{}`: {error}",
            c_output_path.display()
        )
    })?;
    let absolute_rust_output_path = path::absolute(rust_output_path).map_err(|error| {
        format!(
            "failed to resolve Rust output path `{}`: {error}",
            rust_output_path.display()
        )
    })?;

    let c_invocation = CleverInvocation {
        subcommand: "c",
        extra_arguments: CLEVER_C_EXTRA_ARGUMENTS,
        output_path: &absolute_c_output_path,
    };
    let rust_invocation = CleverInvocation {
        subcommand: "rust",
        extra_arguments: &[],
        output_path: &absolute_rust_output_path,
    };
    let (c_result, rust_result) = std::thread::scope(|scope| {
        let c_thread = scope.spawn(|| c_invocation.run(clever_binary_path, entry_clever_file));
        let rust_result = rust_invocation.run(clever_binary_path, entry_clever_file);
        let c_result = c_thread.join().unwrap_or_else(|_| InvocationResult {
            captured_output: Vec::new(),
            outcome: Err(format!(
                "the thread running `{clever_binary_path} c` panicked"
            )),
        });
        (c_result, rust_result)
    });

    let mut failures = Vec::new();
    for result in [c_result, rust_result] {
        // Best effort: a closed stderr must not hide the invocation's own outcome.
        let _ = io::stderr().write_all(&result.captured_output);
        if let Err(error) = result.outcome {
            failures.push(error);
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("\n"));
    }

    if let Some(prefix) = symbol_prefix {
        let raw = fs::read_to_string(&absolute_rust_output_path).map_err(|error| {
            format!(
                "failed to read generated Rust bindings `{}`: {error}",
                absolute_rust_output_path.display()
            )
        })?;
        let rewritten = rewrite_rust_bindings_with_prefix(&raw, prefix)?;
        fs::write(&absolute_rust_output_path, rewritten).map_err(|error| {
            format!(
                "failed to write prefixed Rust bindings `{}`: {error}",
                absolute_rust_output_path.display()
            )
        })?;
    }

    Ok(())
}

/// Configures a `cc::Build` matching Cuju's standard Clever C11 compilation flags
/// (`-std=c11`, `-O2`, `-Wno-unknown-pragmas`) and optional runtime symbol prefix `-D` defines.
pub fn configure_cc_build(
    c_source_path: &Path,
    symbol_prefix: Option<&str>,
) -> Result<cc::Build, String> {
    let mut compiler_build = cc::Build::new();
    compiler_build
        .file(c_source_path)
        .flag("-std=c11")
        .flag("-O2")
        .flag_if_supported("-Wno-unknown-pragmas");

    if let Some(prefix) = symbol_prefix {
        for (original_symbol, renamed_symbol) in symbol_prefix_defines(prefix)? {
            compiler_build.define(original_symbol, renamed_symbol.as_str());
        }
    }

    Ok(compiler_build)
}

/// Executes the complete Cargo `build.rs` workflow for a CleverLang module:
///
/// 1. Validates `config` (including `symbol_prefix` when present).
/// 2. Emits `cargo:rerun-if-env-changed` and `cargo:rerun-if-changed` directives.
/// 3. Invokes `clever c --trap=return --cache` and `clever rust --trap=return` concurrently into
///    `OUT_DIR` (see [`generate_sources`]), rewriting the Rust bindings with
///    `#[link_name = "..."]` if `symbol_prefix` is set.
/// 4. Compiles the generated C11 source into a static library via `cc::Build`.
pub fn build(config: &CleverBuildConfig) -> CleverBuildOutput {
    assert!(
        !config.library_name.trim().is_empty(),
        "CleverBuildConfig::library_name must not be empty"
    );
    assert!(
        !config.rust_file_name.trim().is_empty(),
        "CleverBuildConfig::rust_file_name must not be empty"
    );
    if let Some(prefix) = config.symbol_prefix.as_deref() {
        validate_symbol_prefix(prefix)
            .unwrap_or_else(|error| panic!("invalid CleverBuildConfig::symbol_prefix: {error}"));
    }

    emit_cargo_watches(&config.entry, &config.extra_watch_directories);

    let output_directory = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));
    let c_source_path = output_directory.join(format!("{}.c", config.library_name));
    let rust_bindings_path = output_directory.join(&config.rust_file_name);
    let clever_binary_path = clever_binary();

    generate_sources(
        &clever_binary_path,
        &config.entry,
        &c_source_path,
        &rust_bindings_path,
        config.symbol_prefix.as_deref(),
    )
    .unwrap_or_else(|error| panic!("{error}"));

    configure_cc_build(&c_source_path, config.symbol_prefix.as_deref())
        .unwrap_or_else(|error| panic!("{error}"))
        .compile(&config.library_name);

    CleverBuildOutput {
        c_source_path,
        rust_bindings_path,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            static NEXT_ID: AtomicU64 = AtomicU64::new(0);
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let directory = env::temp_dir().join(format!(
                "cuju_clever_build_{label}_{}_{id}",
                std::process::id()
            ));
            fs::create_dir_all(&directory).expect("create temp test dir");
            Self(directory)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn rustc_host_triple() -> String {
        let output = Command::new("rustc")
            .arg("-vV")
            .output()
            .expect("invoke `rustc -vV`");
        assert!(output.status.success(), "`rustc -vV` failed");
        let stdout = String::from_utf8(output.stdout).expect("utf-8 rustc output");
        stdout
            .lines()
            .find_map(|line| line.strip_prefix("host: ").map(str::trim))
            .expect("find `host:` in `rustc -vV`")
            .to_string()
    }

    fn defined_global_symbols(object_path: &Path) -> BTreeSet<String> {
        let output = Command::new("nm")
            .args(["--defined-only", "-g"])
            .arg(object_path)
            .output()
            .expect("invoke `nm`");
        assert!(
            output.status.success(),
            "`nm` failed on {}: {}",
            object_path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).expect("utf-8 nm output");
        stdout
            .lines()
            .filter_map(|line| line.split_whitespace().last())
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn validate_symbol_prefix_accepts_valid_identifiers() {
        for valid in [
            "a",
            "_",
            "_private",
            "cuju_vulkan_clv",
            "Cuju_ABI_2",
            "mod123_clv",
        ] {
            assert!(
                validate_symbol_prefix(valid).is_ok(),
                "expected `{valid}` to be accepted"
            );
        }
    }

    #[test]
    fn validate_symbol_prefix_rejects_invalid_identifiers() {
        for invalid in [
            "",
            "1abc",
            "cuju-vulkan",
            "cuju vulkan",
            "cuju::vulkan",
            "cuju.vulkan",
            "clv$",
            "αβγ",
        ] {
            assert!(
                validate_symbol_prefix(invalid).is_err(),
                "expected `{invalid}` to be rejected"
            );
        }
    }

    #[test]
    fn rewrite_rust_bindings_prefixes_all_six_runtime_symbols_and_keeps_user_exports() {
        let input = r#"// Generated by `clever rust --trap=return` (SPEC-v3 §4.8). Do not edit.

/// A heap block (SPEC-v3 §2.4); hosts only hold handles.
#[allow(dead_code)]
#[repr(C)]
pub struct ClvBlock { _private: [u8; 0] }

#[allow(non_snake_case, improper_ctypes)]
unsafe extern "C" {
    /// export `id_bytes`; host obligations:
    ///   the result is the host's: release it with clv_drop
    ///   returns the status (0 ok, else the trap's code); after a nonzero status, call clv_reset() before the next call
    pub fn id_bytes(b: *mut ClvBlock, clv_out: *mut *mut ClvBlock) -> u32;
    pub fn clv_reset_custom(x: u32) -> u32;

    /// heap values (SPEC-v3 §2.4): a Bytes is a handle to a block
    pub fn clv_bytes_new(len: u64) -> *mut ClvBlock;
    pub fn clv_bytes_data(b: *mut ClvBlock) -> *mut u8;
    pub fn clv_bytes_len(b: *mut ClvBlock) -> u64;
    pub fn clv_drop(b: *mut ClvBlock);

    /// --trap=return (SPEC-v3 §2.4)
    pub fn clv_trap_status() -> u32;
    pub fn clv_reset();

}
"#;

        let rewritten =
            rewrite_rust_bindings_with_prefix(input, "cuju_vulkan_clv").expect("rewrite succeeds");

        let expected = r#"// Generated by `clever rust --trap=return` (SPEC-v3 §4.8). Do not edit.

/// A heap block (SPEC-v3 §2.4); hosts only hold handles.
#[allow(dead_code)]
#[repr(C)]
pub struct ClvBlock { _private: [u8; 0] }

#[allow(non_snake_case, improper_ctypes)]
unsafe extern "C" {
    /// export `id_bytes`; host obligations:
    ///   the result is the host's: release it with clv_drop
    ///   returns the status (0 ok, else the trap's code); after a nonzero status, call clv_reset() before the next call
    pub fn id_bytes(b: *mut ClvBlock, clv_out: *mut *mut ClvBlock) -> u32;
    pub fn clv_reset_custom(x: u32) -> u32;

    /// heap values (SPEC-v3 §2.4): a Bytes is a handle to a block
    #[link_name = "cuju_vulkan_clv_bytes_new"]
    pub fn clv_bytes_new(len: u64) -> *mut ClvBlock;
    #[link_name = "cuju_vulkan_clv_bytes_data"]
    pub fn clv_bytes_data(b: *mut ClvBlock) -> *mut u8;
    #[link_name = "cuju_vulkan_clv_bytes_len"]
    pub fn clv_bytes_len(b: *mut ClvBlock) -> u64;
    #[link_name = "cuju_vulkan_clv_drop"]
    pub fn clv_drop(b: *mut ClvBlock);

    /// --trap=return (SPEC-v3 §2.4)
    #[link_name = "cuju_vulkan_clv_trap_status"]
    pub fn clv_trap_status() -> u32;
    #[link_name = "cuju_vulkan_clv_reset"]
    pub fn clv_reset();

}
"#;

        assert_eq!(rewritten, expected);
    }

    #[test]
    fn rewrite_rust_bindings_handles_scalar_only_module_without_heap_abi() {
        let input = r#"#[allow(non_snake_case, improper_ctypes)]
unsafe extern "C" {
    pub fn add_one(x: i32, clv_out: *mut i32) -> u32;

    /// --trap=return (SPEC-v3 §2.4)
    pub fn clv_trap_status() -> u32;
    pub fn clv_reset();
}

pub fn clv_reset() {}
"#;

        let rewritten = rewrite_rust_bindings_with_prefix(input, "cuju_platform_clv")
            .expect("rewrite succeeds");

        assert!(rewritten.contains(
            "    #[link_name = \"cuju_platform_clv_trap_status\"]\n    pub fn clv_trap_status() -> u32;\n"
        ));
        assert!(
            rewritten.contains(
                "    #[link_name = \"cuju_platform_clv_reset\"]\n    pub fn clv_reset();\n"
            )
        );
        assert!(!rewritten.contains("cuju_platform_clv_bytes_new"));
        // Function outside `extern "C"` must remain untouched.
        assert!(rewritten.ends_with("}\n\npub fn clv_reset() {}\n"));
    }

    /// Copies the repository's `clever-toolchain` pin into `directory`, so `clever` runs there
    /// with the same toolchain as the build scripts.
    fn pin_repository_toolchain(directory: &Path) {
        let repository_toolchain =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clever-toolchain");
        if repository_toolchain.is_file() {
            fs::copy(&repository_toolchain, directory.join("clever-toolchain"))
                .expect("copy repo clever-toolchain");
        }
    }

    #[test]
    fn clever_c_cache_lives_in_clever_cache_and_hits_are_byte_identical() {
        let temporary_directory = TempDirGuard::new("c_cache");
        pin_repository_toolchain(&temporary_directory.0);
        let entry = temporary_directory.0.join("main.clvr");
        fs::write(
            &entry,
            "export fun cache_probe_add(x: I32): I32 = x + 7\nexport fun cache_probe_id(b: Bytes): Bytes = b\n",
        )
        .expect("write main.clvr");
        let cache_directory = temporary_directory.0.join("clever-cache");
        let clever_binary_path = clever_binary();

        let run_c = |extra_arguments: &'static [&'static str], output_name: &str| {
            let output_path = temporary_directory.0.join(output_name);
            let invocation = CleverInvocation {
                subcommand: "c",
                extra_arguments,
                output_path: &output_path,
            };
            let (mut command, _) = invocation
                .command(&clever_binary_path, &entry)
                .expect("prepare clever c");
            let output = command
                .env("CLEVER_CACHE", &cache_directory)
                .env("CLEVER_CACHE_VERBOSE", "1")
                .output()
                .expect("run clever c");
            assert!(
                output.status.success(),
                "clever c failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let notes = String::from_utf8_lossy(&output.stderr).into_owned();
            (fs::read(&output_path).expect("read generated C"), notes)
        };

        let (uncached, uncached_notes) = run_c(&["--no-cache"], "uncached.c");
        assert!(
            !uncached_notes.contains("clever cache:"),
            "{uncached_notes}"
        );
        let (first, first_notes) = run_c(CLEVER_C_EXTRA_ARGUMENTS, "first.c");
        assert!(first_notes.contains("clever cache: miss"), "{first_notes}");
        assert!(
            cache_directory.join("units").is_dir(),
            "the cache must live under $CLEVER_CACHE/units"
        );
        let (second, second_notes) = run_c(CLEVER_C_EXTRA_ARGUMENTS, "second.c");
        assert!(second_notes.contains("clever cache: hit"), "{second_notes}");

        assert_eq!(first, uncached, "a cache miss must write the uncached C");
        assert_eq!(second, uncached, "a cache hit must write the uncached C");
    }

    #[test]
    fn clever_c_cache_source_level_is_shared_between_checkouts() {
        let temporary_directory = TempDirGuard::new("c_cache_checkouts");
        let cache_directory = temporary_directory.0.join("clever-cache");
        let clever_binary_path = clever_binary();
        let source = "export fun shared_probe(x: I32): I32 = x * 3\n";
        let mut notes = Vec::new();
        for checkout in ["first-checkout", "second/checkout"] {
            let directory = temporary_directory.0.join(checkout);
            fs::create_dir_all(&directory).expect("create checkout directory");
            pin_repository_toolchain(&directory);
            let entry = directory.join("main.clvr");
            fs::write(&entry, source).expect("write main.clvr");
            let output_path = directory.join("main.c");
            let invocation = CleverInvocation {
                subcommand: "c",
                extra_arguments: CLEVER_C_EXTRA_ARGUMENTS,
                output_path: &output_path,
            };
            let (mut command, label) = invocation
                .command(&clever_binary_path, &entry)
                .expect("prepare clever c");
            assert!(
                label.contains(&directory.display().to_string()),
                "the label must name the working directory: {label}"
            );
            let output = command
                .env("CLEVER_CACHE", &cache_directory)
                .env("CLEVER_CACHE_VERBOSE", "1")
                .output()
                .expect("run clever c");
            assert!(
                output.status.success(),
                "clever c failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            notes.push(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        assert!(notes[0].contains("clever cache: miss"), "{}", notes[0]);
        assert!(
            notes[1].contains("clever cache: hit (source)"),
            "a second checkout of the same source must hit the source level: {}",
            notes[1]
        );
    }

    #[test]
    fn generate_sources_reports_every_failed_invocation() {
        let temporary_directory = TempDirGuard::new("both_fail");
        pin_repository_toolchain(&temporary_directory.0);
        let entry = temporary_directory.0.join("main.clvr");
        fs::write(&entry, "export fun broken(x: I32): I32 = x +\n").expect("write main.clvr");

        let error = generate_sources(
            &clever_binary(),
            &entry,
            &temporary_directory.0.join("broken.c"),
            &temporary_directory.0.join("broken.rs"),
            None,
        )
        .expect_err("a broken entry must fail");
        assert!(
            error.contains(" c "),
            "missing the `clever c` failure: {error}"
        );
        assert!(
            error.contains(" rust "),
            "missing the `clever rust` failure: {error}"
        );
    }

    #[test]
    fn rewrite_rust_bindings_rejects_invalid_prefix() {
        assert!(rewrite_rust_bindings_with_prefix("unsafe extern \"C\" {}", "bad-prefix").is_err());
    }

    #[test]
    fn end_to_end_two_prefixed_clever_units_link_without_symbol_collisions() {
        let temporary_directory = TempDirGuard::new("e2e_dual_units");

        pin_repository_toolchain(&temporary_directory.0);

        let directory_a = temporary_directory.0.join("unit_a");
        let directory_b = temporary_directory.0.join("unit_b");
        fs::create_dir_all(&directory_a).expect("create unit_a dir");
        fs::create_dir_all(&directory_b).expect("create unit_b dir");

        let entry_a = directory_a.join("main.clvr");
        let entry_b = directory_b.join("main.clvr");
        fs::write(
            &entry_a,
            "export fun unit_a_add(x: I32): I32 = x + 1\nexport fun unit_a_id_bytes(b: Bytes): Bytes = b\n",
        )
        .expect("write unit_a main.clvr");
        fs::write(
            &entry_b,
            "export fun unit_b_mul(x: I32): I32 = x * 3\nexport fun unit_b_id_bytes(b: Bytes): Bytes = b\n",
        )
        .expect("write unit_b main.clvr");

        let output_a_c = temporary_directory.0.join("unit_a.c");
        let output_a_rust = temporary_directory.0.join("unit_a.rs");
        let output_b_c = temporary_directory.0.join("unit_b.c");
        let output_b_rust = temporary_directory.0.join("unit_b.rs");

        let clever_binary_path = clever_binary();
        generate_sources(
            &clever_binary_path,
            &entry_a,
            &output_a_c,
            &output_a_rust,
            Some("unit_a_clv"),
        )
        .expect("generate unit_a sources");
        generate_sources(
            &clever_binary_path,
            &entry_b,
            &output_b_c,
            &output_b_rust,
            Some("unit_b_clv"),
        )
        .expect("generate unit_b sources");

        // Verify Rust bindings were rewritten for all 6 runtime/ABI symbols.
        let rust_a = fs::read_to_string(&output_a_rust).expect("read unit_a.rs");
        let rust_b = fs::read_to_string(&output_b_rust).expect("read unit_b.rs");
        for (_, suffix) in RUNTIME_SYMBOLS {
            assert!(
                rust_a.contains(&format!("#[link_name = \"unit_a_clv_{suffix}\"]")),
                "unit_a.rs missing link_name for {suffix}:\n{rust_a}"
            );
            assert!(
                rust_b.contains(&format!("#[link_name = \"unit_b_clv_{suffix}\"]")),
                "unit_b.rs missing link_name for {suffix}:\n{rust_b}"
            );
        }
        assert!(rust_a.contains("pub fn unit_a_add("));
        assert!(rust_b.contains("pub fn unit_b_mul("));

        // Compile both C units through `configure_cc_build`.
        let host = rustc_host_triple();
        let object_directory_a = temporary_directory.0.join("obj_a");
        let object_directory_b = temporary_directory.0.join("obj_b");
        fs::create_dir_all(&object_directory_a).expect("create obj_a dir");
        fs::create_dir_all(&object_directory_b).expect("create obj_b dir");

        let mut compiler_a =
            configure_cc_build(&output_a_c, Some("unit_a_clv")).expect("cc build a");
        compiler_a
            .target(&host)
            .host(&host)
            .opt_level(2)
            .out_dir(&object_directory_a)
            .cargo_metadata(false);
        let objects_a = compiler_a.compile_intermediates();
        assert_eq!(objects_a.len(), 1);

        let mut compiler_b =
            configure_cc_build(&output_b_c, Some("unit_b_clv")).expect("cc build b");
        compiler_b
            .target(&host)
            .host(&host)
            .opt_level(2)
            .out_dir(&object_directory_b)
            .cargo_metadata(false);
        let objects_b = compiler_b.compile_intermediates();
        assert_eq!(objects_b.len(), 1);

        // Verify global symbol tables have ZERO collisions and ZERO unprefixed `clv_*` symbols.
        let symbols_a = defined_global_symbols(&objects_a[0]);
        let symbols_b = defined_global_symbols(&objects_b[0]);

        let expected_a: BTreeSet<String> = [
            "unit_a_add",
            "unit_a_id_bytes",
            "unit_a_clv_trap_status",
            "unit_a_clv_reset",
            "unit_a_clv_bytes_new",
            "unit_a_clv_bytes_data",
            "unit_a_clv_bytes_len",
            "unit_a_clv_drop",
        ]
        .into_iter()
        .map(ToString::to_string)
        .collect();
        let expected_b: BTreeSet<String> = [
            "unit_b_mul",
            "unit_b_id_bytes",
            "unit_b_clv_trap_status",
            "unit_b_clv_reset",
            "unit_b_clv_bytes_new",
            "unit_b_clv_bytes_data",
            "unit_b_clv_bytes_len",
            "unit_b_clv_drop",
        ]
        .into_iter()
        .map(ToString::to_string)
        .collect();

        assert_eq!(
            symbols_a, expected_a,
            "unexpected global symbols in unit_a.o"
        );
        assert_eq!(
            symbols_b, expected_b,
            "unexpected global symbols in unit_b.o"
        );
        let overlap: Vec<&String> = symbols_a.intersection(&symbols_b).collect();
        assert!(overlap.is_empty(), "symbol collision detected: {overlap:?}");

        // Link both object files together into a single native executable and run it.
        let harness_c_path = temporary_directory.0.join("harness.c");
        fs::write(
            &harness_c_path,
            r#"#include <stdint.h>
#include <stdio.h>

typedef struct clv_block clv_block;

extern uint32_t unit_a_add(int32_t x, int32_t *out);
extern uint32_t unit_a_id_bytes(clv_block *b, clv_block **out);
extern clv_block *unit_a_clv_bytes_new(uint64_t len);
extern uint8_t *unit_a_clv_bytes_data(clv_block *b);
extern uint64_t unit_a_clv_bytes_len(clv_block *b);
extern void unit_a_clv_drop(clv_block *b);
extern uint32_t unit_a_clv_trap_status(void);
extern void unit_a_clv_reset(void);

extern uint32_t unit_b_mul(int32_t x, int32_t *out);
extern uint32_t unit_b_id_bytes(clv_block *b, clv_block **out);
extern clv_block *unit_b_clv_bytes_new(uint64_t len);
extern uint8_t *unit_b_clv_bytes_data(clv_block *b);
extern uint64_t unit_b_clv_bytes_len(clv_block *b);
extern void unit_b_clv_drop(clv_block *b);
extern uint32_t unit_b_clv_trap_status(void);
extern void unit_b_clv_reset(void);

int main(void) {
    int32_t a_res = 0;
    int32_t b_res = 0;
    if (unit_a_add(41, &a_res) != 0 || a_res != 42) return 1;
    if (unit_b_mul(7, &b_res) != 0 || b_res != 21) return 2;

    clv_block *ba = unit_a_clv_bytes_new(3);
    unit_a_clv_bytes_data(ba)[0] = 0xAA;
    clv_block *ba_out = NULL;
    if (unit_a_id_bytes(ba, &ba_out) != 0) return 3;
    if (unit_a_clv_bytes_len(ba_out) != 3 || unit_a_clv_bytes_data(ba_out)[0] != 0xAA) return 4;
    unit_a_clv_drop(ba_out);
    if (unit_a_clv_trap_status() != 0) return 5;
    unit_a_clv_reset();

    clv_block *bb = unit_b_clv_bytes_new(2);
    unit_b_clv_bytes_data(bb)[1] = 0x55;
    clv_block *bb_out = NULL;
    if (unit_b_id_bytes(bb, &bb_out) != 0) return 6;
    if (unit_b_clv_bytes_len(bb_out) != 2 || unit_b_clv_bytes_data(bb_out)[1] != 0x55) return 7;
    unit_b_clv_drop(bb_out);
    if (unit_b_clv_trap_status() != 0) return 8;
    unit_b_clv_reset();

    return 0;
}
"#,
        )
        .expect("write C link harness");

        let executable_path = temporary_directory.0.join("dual_link_test");
        let compiler = compiler_a.get_compiler();
        let link_output = compiler
            .to_command()
            .arg("-std=c11")
            .arg(&harness_c_path)
            .arg(&objects_a[0])
            .arg(&objects_b[0])
            .arg("-o")
            .arg(&executable_path)
            .output()
            .expect("link dual Clever objects");
        assert!(
            link_output.status.success(),
            "linking failed:\n{}",
            String::from_utf8_lossy(&link_output.stderr)
        );

        let run_status = Command::new(&executable_path)
            .status()
            .expect("run linked dual Clever executable");
        assert!(
            run_status.success(),
            "linked executable exited with {run_status}"
        );
    }
}

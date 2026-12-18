//! Clever -> C -> Wasm32 compile and link, generated-C comment directives, and temp file handling.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs, io, path};

use cuju_abi::clever_command;

use super::toolchain::{find_wasm_clang, find_wasm_ld};
use crate::error::CliError;

/// Default minimum Wasm linear stack size in bytes (256 KiB).
pub const DEFAULT_WASM_STACK_SIZE: u64 = 262_144;

/// Maximum permitted Wasm linear stack size in bytes (64 MiB).
pub const MAX_WASM_STACK_SIZE: u64 = 64 * 1024 * 1024;

static WEB_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Directives parsed from `clever wasm-c` generated C source comments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WasmCDirectives {
    pub use_simd128: bool,
    pub stack_size: u64,
}

/// Scans `clever wasm-c` generated C output for top-level SIMD128 and stack-size comment
/// directives, ignoring function bodies, string literals, and nested comments.
pub fn scan_wasm_c_directives(source: &str) -> WasmCDirectives {
    crate::clever_ffi::scan_wasm_c_directives(source)
}

/// Compiles a Clever entry file (`.clvr`) into deterministic Wasm32 bytes via:
/// 1. `clever wasm-c <entry.clvr> --caps=host --trap=return -o <tmp.c>`
/// 2. `clang --target=wasm32 ... -c -x c <tmp.c> -o <tmp.o>`
/// 3. `wasm-ld --no-entry --stack-first -z stack-size=<N> --initial-heap=65536 --export=__heap_base --export=__data_end <tmp.o> -o <tmp.wasm>`
pub fn compile_clever_to_wasm(entry_file: &Path, release: bool) -> Result<Vec<u8>, CliError> {
    compile_clever_to_wasm_in(entry_file, release, &env::temp_dir())
}

/// [`compile_clever_to_wasm`] with the intermediate files under `temporary_root`.
pub(super) fn compile_clever_to_wasm_in(
    entry_file: &Path,
    release: bool,
    temporary_root: &Path,
) -> Result<Vec<u8>, CliError> {
    let clever_binary = env::var("CUJU_CLEVER_BIN").unwrap_or_else(|_| String::from("clever"));
    let clang_binary = find_wasm_clang().ok_or_else(|| {
        CliError::validation(
            "could not find `clang` for `--target web` (install clang or set `CLEVER_CC`)",
        )
    })?;
    let wasm_linker_binary = find_wasm_ld().ok_or_else(|| {
        CliError::validation(
            "could not find `wasm-ld` for `--target web` (install `lld` or set `CLEVER_WASM_LD`)",
        )
    })?;

    // `wasm-ld` records the output file name as the module name, so only the directory may be
    // unique: the names inside it are the same in every build.
    let temporary_directory = WebTempDir::create_in(temporary_root, "wasm_mod")
        .map_err(|error| CliError::io("failed to create temporary web build directory", error))?;
    let temporary_source_file = temporary_directory.file("app.c");
    let temporary_object = temporary_directory.file("app.o");
    let temporary_wasm = temporary_directory.file("app.wasm");

    // Step 1: `clever wasm-c`
    emit_wasm_c(&clever_binary, entry_file, release, &temporary_source_file)?;

    // Step 2: Inspect directives in generated C source
    let generated_source = fs::read_to_string(&temporary_source_file).map_err(|error| {
        CliError::io(
            format!(
                "failed to read generated {}",
                temporary_source_file.display()
            ),
            error,
        )
    })?;
    let directives = scan_wasm_c_directives(&generated_source);

    // Step 3: `clang --target=wasm32`
    let optimization_flag = if release { "-O3" } else { "-O1" };
    let mut clang_command = Command::new(&clang_binary);
    clang_command.args([
        "--target=wasm32",
        "-mcpu=mvp",
        "-mmultivalue",
        "-Xclang",
        "-target-abi",
        "-Xclang",
        "experimental-mv",
        "-std=c11",
        "-ffreestanding",
        "-nostdlib",
        optimization_flag,
    ]);
    if directives.use_simd128 {
        clang_command.arg("-msimd128");
    }
    clang_command
        .arg("-c")
        .arg("-x")
        .arg("c")
        .arg(&temporary_source_file)
        .arg("-o")
        .arg(&temporary_object);
    run_web_command(clang_command, &format!("{clang_binary} --target=wasm32"))?;

    // Step 4: `wasm-ld`
    let mut linker_command = Command::new(&wasm_linker_binary);
    linker_command
        .arg("--no-entry")
        .arg("--stack-first")
        .arg("-z")
        .arg(format!("stack-size={}", directives.stack_size))
        .arg("--initial-heap=65536")
        .arg("--export=__heap_base")
        .arg("--export=__data_end")
        .arg(&temporary_object)
        .arg("-o")
        .arg(&temporary_wasm);
    run_web_command(
        linker_command,
        &format!("{wasm_linker_binary} (wasm32 link)"),
    )?;

    let wasm_bytes = fs::read(&temporary_wasm).map_err(|error| {
        CliError::io(
            format!("failed to read {}", temporary_wasm.display()),
            error,
        )
    })?;
    if wasm_bytes.len() < 8 || &wasm_bytes[0..4] != b"\0asm" {
        return Err(CliError::codegen(
            "linked Wasm output is missing the `\\0asm` magic header",
        ));
    }

    Ok(wasm_bytes)
}

/// Runs `clever wasm-c` with the toolchain `entry_file`'s own package pins, whatever directory
/// `cuju` was started in. Debug builds skip Flow optimization for fast dev iteration.
pub(super) fn emit_wasm_c(
    clever_binary: &str,
    entry_file: &Path,
    release: bool,
    output_source: &Path,
) -> Result<(), CliError> {
    let label = "clever wasm-c --caps=host --trap=return";
    let resolve_error =
        |error| CliError::io(format!("failed to resolve paths for `{label}`"), error);
    let (mut command, entry) = clever_command(clever_binary, entry_file).map_err(resolve_error)?;
    command
        .arg("wasm-c")
        .arg(entry)
        .arg("--caps=host")
        .arg("--trap=return");
    if !release {
        command.arg("--no-opt");
    }
    command
        .arg("-o")
        .arg(path::absolute(output_source).map_err(resolve_error)?);
    run_web_command(command, label)?;
    Ok(())
}

fn run_web_command(mut command: Command, label: &str) -> Result<String, CliError> {
    let output = command.output().map_err(|error| {
        CliError::process(label, None, format!("failed to spawn `{label}`: {error}"))
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if stderr.trim().is_empty() {
            stdout.into_owned()
        } else {
            stderr.into_owned()
        };
        return Err(CliError::process(label, output.status.code(), detail));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A temporary directory owned by one compile and removed with everything in it on drop.
pub(super) struct WebTempDir(PathBuf);

impl WebTempDir {
    /// Creates a directory that did not exist before, so concurrent builds never share one.
    pub(super) fn create_in(root: &Path, label: &str) -> io::Result<Self> {
        loop {
            let nanoseconds = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let sequence = WEB_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let directory = root.join(format!(
                "cuju_web_{label}_{}_{sequence}_{nanoseconds}",
                std::process::id()
            ));
            match fs::create_dir(&directory) {
                Ok(()) => return Ok(Self(directory)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    pub(super) fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for WebTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

//! Minimal `#![no_std]` dynamic-loading staticlib bridge for Clever-entry Cuju applications
//! across Linux, Windows, macOS, Android, and iOS.
//!
//! Exports the 8 `cuju_host_*` C ABI symbols expected by `cuju/src/app/host.clvr` and lazily
//! resolves them from the target's dynamic host library (`libcuju_host.so`, `libcuju_host.dylib`,
//! or `cuju_host.dll`) using one-time initialization (`pthread_once` on Unix,
//! `InitOnceExecuteOnce` on Windows) with executable-relative bundle discovery:
//!   1. `CUJU_HOST_LIB` environment override
//!   2. Platform executable-relative candidates (`../Frameworks/` on macOS, `Frameworks/` on iOS,
//!      executable sibling on all 5 platforms)
//!   3. Default OS dynamic library search path (`dlopen` / `LoadLibraryA`)

#![cfg_attr(not(test), no_std)]

mod loader;
mod sys;

use cuju_host_abi::CUJU_HOST_ERR;

use loader::bridge_table;

/// Lazily loads the dynamic Cuju host library and forwards `cuju_host_open`.
/// Returns `0` if the host library or symbol cannot be loaded.
///
/// # Safety
/// Same preconditions as `cuju_host::cuju_host_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuju_host_open(config_pointer: *const u8, config_length: u64) -> u64 {
    match bridge_table().open {
        Some(function) => unsafe { function(config_pointer, config_length) },
        None => 0,
    }
}

/// Lazily loads the dynamic Cuju host library and forwards `cuju_host_load_state_len`.
#[unsafe(no_mangle)]
pub extern "C" fn cuju_host_load_state_len(handle: u64) -> u64 {
    match bridge_table().load_state_len {
        Some(function) => unsafe { function(handle) },
        None => CUJU_HOST_ERR,
    }
}

/// Lazily loads the dynamic Cuju host library and forwards `cuju_host_load_state`.
///
/// # Safety
/// Same preconditions as `cuju_host::cuju_host_load_state`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuju_host_load_state(
    handle: u64,
    output_pointer: *mut u8,
    output_length: u64,
) -> u64 {
    match bridge_table().load_state {
        Some(function) => unsafe { function(handle, output_pointer, output_length) },
        None => CUJU_HOST_ERR,
    }
}

/// Lazily loads the dynamic Cuju host library and forwards `cuju_host_save_state`.
///
/// # Safety
/// Same preconditions as `cuju_host::cuju_host_save_state`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuju_host_save_state(
    handle: u64,
    data_pointer: *const u8,
    data_length: u64,
) -> u64 {
    match bridge_table().save_state {
        Some(function) => unsafe { function(handle, data_pointer, data_length) },
        None => CUJU_HOST_ERR,
    }
}

/// Lazily loads the dynamic Cuju host library and forwards `cuju_host_poll_len`.
#[unsafe(no_mangle)]
pub extern "C" fn cuju_host_poll_len(handle: u64) -> u64 {
    match bridge_table().poll_len {
        Some(function) => unsafe { function(handle) },
        None => CUJU_HOST_ERR,
    }
}

/// Lazily loads the dynamic Cuju host library and forwards `cuju_host_poll_read`.
///
/// # Safety
/// Same preconditions as `cuju_host::cuju_host_poll_read`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuju_host_poll_read(
    handle: u64,
    output_pointer: *mut u8,
    output_length: u64,
) -> u64 {
    match bridge_table().poll_read {
        Some(function) => unsafe { function(handle, output_pointer, output_length) },
        None => CUJU_HOST_ERR,
    }
}

/// Lazily loads the dynamic Cuju host library and forwards `cuju_host_present`.
///
/// # Safety
/// Same preconditions as `cuju_host::cuju_host_present`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cuju_host_present(
    handle: u64,
    frame_pointer: *const u8,
    frame_length: u64,
) -> u64 {
    match bridge_table().present {
        Some(function) => unsafe { function(handle, frame_pointer, frame_length) },
        None => CUJU_HOST_ERR,
    }
}

/// Lazily loads the dynamic Cuju host library and forwards `cuju_host_close`.
#[unsafe(no_mangle)]
pub extern "C" fn cuju_host_close(handle: u64) -> u64 {
    match bridge_table().close {
        Some(function) => unsafe { function(handle) },
        None => CUJU_HOST_ERR,
    }
}

/// Satisfies `DW.ref.rust_eh_personality` references retained in precompiled `core`
/// (especially in debug builds) when linking the static bridge archive into non-Rust C
/// executables without a Rust runtime. Never invoked because all profiles use `panic = "abort"`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn rust_eh_personality() {}

#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    sys::terminate_process()
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::path::{Path, PathBuf};
    #[cfg(unix)]
    use std::process::Command;
    #[cfg(unix)]
    use std::time::{SystemTime, UNIX_EPOCH};

    #[cfg(unix)]
    use cuju_host_abi::CUJU_HOST_LIB_NAME;

    #[cfg(unix)]
    use super::CUJU_HOST_ERR;
    use crate::loader::{
        build_ios_frameworks_path, build_macos_frameworks_path, build_sibling_path,
        build_windows_sibling_path, format_u32_decimal,
    };
    use crate::sys::c_string_length;

    #[cfg(unix)]
    struct TemporaryDirectoryGuard(PathBuf);

    #[cfg(unix)]
    impl Drop for TemporaryDirectoryGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    fn make_temporary_directory(prefix: &str) -> TemporaryDirectoryGuard {
        let nanoseconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock after UNIX_EPOCH")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "cuju_host_bridge_{prefix}_{}_{}",
            std::process::id(),
            nanoseconds
        ));
        std::fs::create_dir_all(&path).expect("create temporary test directory");
        TemporaryDirectoryGuard(path)
    }

    #[test]
    fn build_sibling_path_joins_directory_and_library_name() {
        let mut buffer = [0xAAu8; 64];
        let length = build_sibling_path(b"/opt/app/bin/demo", b"libcuju_host.so", &mut buffer)
            .expect("sibling path must fit");
        assert_eq!(&buffer[..length], b"/opt/app/bin/libcuju_host.so");
        assert_eq!(buffer[length], 0);
    }

    #[test]
    fn build_sibling_path_handles_root_slash_and_rejects_missing_slash_or_overflow() {
        let mut buffer = [0u8; 32];
        let root_length = build_sibling_path(b"/demo", b"libcuju_host.so", &mut buffer)
            .expect("root sibling path must fit");
        assert_eq!(&buffer[..root_length], b"/libcuju_host.so");
        assert_eq!(buffer[root_length], 0);

        assert!(
            build_sibling_path(b"relative_without_slash", b"libcuju_host.so", &mut buffer)
                .is_none()
        );

        let mut tiny_buffer = [0u8; 16];
        // "/libcuju_host.so\0" requires 17 bytes -> must be rejected cleanly
        assert!(build_sibling_path(b"/demo", b"libcuju_host.so", &mut tiny_buffer).is_none());
    }

    #[test]
    fn build_windows_sibling_path_handles_backslashes_mixed_slashes_and_overflow() {
        let mut buffer = [0xAAu8; 96];
        let backslash_length = build_windows_sibling_path(
            br"C:\Program Files\Cuju\demo.exe",
            b"cuju_host.dll",
            &mut buffer,
        )
        .expect("windows sibling path must fit");
        assert_eq!(
            &buffer[..backslash_length],
            br"C:\Program Files\Cuju\cuju_host.dll"
        );
        assert_eq!(buffer[backslash_length], 0);

        let mixed_length =
            build_windows_sibling_path(b"C:\\Apps/bin/demo.exe", b"cuju_host.dll", &mut buffer)
                .expect("mixed separator sibling path must fit");
        assert_eq!(&buffer[..mixed_length], b"C:\\Apps/bin/cuju_host.dll");
        assert_eq!(buffer[mixed_length], 0);

        assert!(build_windows_sibling_path(b"demo.exe", b"cuju_host.dll", &mut buffer).is_none());

        let mut tiny_buffer = [0u8; 16];
        assert!(
            build_windows_sibling_path(br"C:\demo.exe", b"cuju_host.dll", &mut tiny_buffer)
                .is_none()
        );
    }

    #[test]
    fn build_macos_and_ios_frameworks_paths_match_apple_bundle_layouts() {
        let mut macos_buffer = [0xAAu8; 128];
        let macos_length = build_macos_frameworks_path(
            b"/Applications/Demo.app/Contents/MacOS/demo",
            b"libcuju_host.dylib",
            &mut macos_buffer,
        )
        .expect("macOS Frameworks path must fit");
        assert_eq!(
            &macos_buffer[..macos_length],
            b"/Applications/Demo.app/Contents/MacOS/../Frameworks/libcuju_host.dylib"
        );
        assert_eq!(macos_buffer[macos_length], 0);

        let mut ios_buffer = [0xAAu8; 128];
        let ios_length = build_ios_frameworks_path(
            b"/private/var/containers/Bundle/Application/Demo.app/demo",
            b"libcuju_host.dylib",
            &mut ios_buffer,
        )
        .expect("iOS Frameworks path must fit");
        assert_eq!(
            &ios_buffer[..ios_length],
            b"/private/var/containers/Bundle/Application/Demo.app/Frameworks/libcuju_host.dylib"
        );
        assert_eq!(ios_buffer[ios_length], 0);

        let mut tiny_buffer = [0u8; 24];
        assert!(
            build_macos_frameworks_path(b"/App/demo", b"libcuju_host.dylib", &mut tiny_buffer)
                .is_none()
        );
        assert!(
            build_ios_frameworks_path(b"/App/demo", b"libcuju_host.dylib", &mut tiny_buffer)
                .is_none()
        );
    }

    #[test]
    fn format_u32_decimal_formats_zero_small_and_max_values() {
        let mut buffer = [0u8; 10];
        assert_eq!(format_u32_decimal(0, &mut buffer), b"0");
        assert_eq!(format_u32_decimal(126, &mut buffer), b"126");
        assert_eq!(format_u32_decimal(u32::MAX, &mut buffer), b"4294967295");
    }

    #[test]
    fn c_string_length_counts_bytes_before_nul() {
        let empty = c"";
        let sample = c"dlopen failed";
        assert_eq!(unsafe { c_string_length(empty.as_ptr()) }, 0);
        assert_eq!(unsafe { c_string_length(sample.as_ptr()) }, 13);
    }

    #[test]
    #[cfg(unix)]
    fn debug_and_release_archives_link_into_c_executable_without_rust_runtime() {
        assert_eq!(CUJU_HOST_ERR, u64::MAX);

        let temporary_directory = make_temporary_directory("c_link");
        let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let cargo_target_directory = temporary_directory.0.join("target");
        let source_path = temporary_directory.0.join("bridge_smoke.c");

        let c_source = r#"
#include <stddef.h>
#include <stdint.h>

extern uint64_t cuju_host_open(const uint8_t *config_pointer, uint64_t config_length);
extern uint64_t cuju_host_load_state_len(uint64_t handle);
extern uint64_t cuju_host_load_state(uint64_t handle, uint8_t *output_pointer, uint64_t output_length);
extern uint64_t cuju_host_save_state(uint64_t handle, const uint8_t *data_pointer, uint64_t data_length);
extern uint64_t cuju_host_poll_len(uint64_t handle);
extern uint64_t cuju_host_poll_read(uint64_t handle, uint8_t *output_pointer, uint64_t output_length);
extern uint64_t cuju_host_present(uint64_t handle, const uint8_t *frame_pointer, uint64_t frame_length);
extern uint64_t cuju_host_close(uint64_t handle);

int main(void) {
    uint8_t buffer[8] = {0};
    if (cuju_host_open(NULL, 0) != 0) return 1;
    if (cuju_host_load_state_len(1) != UINT64_MAX) return 2;
    if (cuju_host_load_state(1, buffer, sizeof(buffer)) != UINT64_MAX) return 3;
    if (cuju_host_save_state(1, buffer, sizeof(buffer)) != UINT64_MAX) return 4;
    if (cuju_host_poll_len(1) != UINT64_MAX) return 5;
    if (cuju_host_poll_read(1, buffer, sizeof(buffer)) != UINT64_MAX) return 6;
    if (cuju_host_present(1, buffer, sizeof(buffer)) != UINT64_MAX) return 7;
    if (cuju_host_close(1) != UINT64_MAX) return 8;
    return 0;
}
"#;
        std::fs::write(&source_path, c_source).expect("write C bridge smoke source");

        let cargo_binary = std::env::var("CARGO").unwrap_or_else(|_| String::from("cargo"));
        let c_compiler = std::env::var("CC").unwrap_or_else(|_| String::from("cc"));

        for (profile_name, is_release) in [("debug", false), ("release", true)] {
            let mut build_command = Command::new(&cargo_binary);
            build_command
                .arg("build")
                .arg("--manifest-path")
                .arg(&manifest_path)
                .arg("--target-dir")
                .arg(&cargo_target_directory);
            if is_release {
                build_command.arg("--release");
            }
            let build_output = build_command
                .output()
                .expect("invoke cargo build for cuju-host-bridge");
            assert!(
                build_output.status.success(),
                "cargo build ({profile_name}) failed:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&build_output.stdout),
                String::from_utf8_lossy(&build_output.stderr),
            );

            let archive_path = cargo_target_directory
                .join(profile_name)
                .join(cuju_host_abi::CUJU_HOST_BRIDGE_LIB_NAME);
            assert!(
                archive_path.is_file(),
                "expected archive at {}",
                archive_path.display()
            );

            let executable_path = temporary_directory
                .0
                .join(format!("bridge_smoke_{profile_name}"));
            let mut link_command = Command::new(&c_compiler);
            link_command
                .arg(&source_path)
                .arg(&archive_path)
                .arg("-ldl")
                .arg("-lpthread")
                .arg("-o")
                .arg(&executable_path);
            let link_output = link_command
                .output()
                .expect("invoke C compiler to link libcuju_host_bridge.a");
            assert!(
                link_output.status.success(),
                "linking {profile_name} {} into C executable failed:\nstdout:\n{}\nstderr:\n{}",
                archive_path.display(),
                String::from_utf8_lossy(&link_output.stdout),
                String::from_utf8_lossy(&link_output.stderr),
            );

            let run_output = Command::new(&executable_path)
                .current_dir(&temporary_directory.0)
                .env_remove(cuju_host_abi::CUJU_HOST_LIB_ENV)
                .env_remove("LD_LIBRARY_PATH")
                .output()
                .expect("run linked C bridge smoke executable");
            assert!(
                run_output.status.success(),
                "{profile_name} C bridge smoke binary exited with {:?}:\nstdout:\n{}\nstderr:\n{}",
                run_output.status.code(),
                String::from_utf8_lossy(&run_output.stdout),
                String::from_utf8_lossy(&run_output.stderr),
            );
            let stderr_text = String::from_utf8_lossy(&run_output.stderr);
            assert!(
                stderr_text.contains("cuju-host bridge: failed to load ")
                    && stderr_text.contains(CUJU_HOST_LIB_NAME),
                "expected missing-library diagnostic on stderr for {profile_name}, got: {stderr_text:?}"
            );
        }
    }
}

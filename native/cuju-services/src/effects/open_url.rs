//! Safe `openUrl`: URL scheme validation and cross-platform launcher dispatch.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::process::{Command, Stdio};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::sync::{Arc, Mutex};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::thread;

pub use cuju_platform::validate_open_url;

/// Platform dispatch plan chosen for a validated external URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UrlLaunchStrategy<'a> {
    /// Spawns a desktop launcher executable directly (no shell interpolation).
    Command {
        program: &'static str,
        argument: &'a str,
    },
    /// Invokes Win32 `ShellExecuteW` directly via `shell32` (no `cmd.exe` shell interpolation).
    Win32ShellExecute { url: &'a str },
    /// Mobile or embedded platform where URL opening must be delegated to the native host shell.
    PlatformDelegated {
        platform: &'static str,
        reason: &'static str,
    },
}

/// Validates `url` and determines the OS-specific launch strategy for `target_os`.
pub fn plan_url_launch<'a>(target_os: &str, url: &'a str) -> Result<UrlLaunchStrategy<'a>, String> {
    let valid = validate_open_url(url)?;
    Ok(match target_os {
        "linux" => UrlLaunchStrategy::Command {
            program: "xdg-open",
            argument: valid,
        },
        "macos" => UrlLaunchStrategy::Command {
            program: "open",
            argument: valid,
        },
        "windows" => UrlLaunchStrategy::Win32ShellExecute { url: valid },
        "android" => UrlLaunchStrategy::PlatformDelegated {
            platform: "android",
            reason: "openUrl on Android must be delegated to the Android platform shell (Intent.ACTION_VIEW)",
        },
        "ios" => UrlLaunchStrategy::PlatformDelegated {
            platform: "ios",
            reason: "openUrl on iOS must be delegated to the iOS platform shell (UIApplication.open)",
        },
        _ => UrlLaunchStrategy::PlatformDelegated {
            platform: "unknown",
            reason: "openUrl is unsupported on this target platform",
        },
    })
}

/// Encodes `text` as a NUL-terminated UTF-16 buffer suitable for Win32 `*W` APIs.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn encode_wide_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Pluggable OS external URL launcher (allows safe unit testing without spawning a browser).
pub trait UrlLauncher: Send + Sync {
    /// Opens an already-validated external URL.
    fn open_url(&self, url: &str) -> Result<(), String>;
}

/// Cross-platform external URL launcher that validates `http://`, `https://`, and `mailto:`
/// before dispatching to the active OS mechanism:
/// - Linux: `xdg-open`
/// - macOS: `open`
/// - Windows: Win32 `ShellExecuteW` (`shell32`, avoiding `cmd.exe` shell injection)
/// - Android / iOS: returns a clear platform-delegation error
#[derive(Clone, Copy, Debug, Default)]
pub struct PlatformUrlLauncher;

impl UrlLauncher for PlatformUrlLauncher {
    fn open_url(&self, url: &str) -> Result<(), String> {
        match plan_url_launch(std::env::consts::OS, url)? {
            UrlLaunchStrategy::Command { program, argument } => {
                spawn_detached_command(program, argument)
            }
            UrlLaunchStrategy::Win32ShellExecute { url } => open_url_win32(url),
            UrlLaunchStrategy::PlatformDelegated { reason, .. } => Err(String::from(reason)),
        }
    }
}

/// Linux `xdg-open` URL launcher that strictly validates `http://`, `https://`, and `mailto:`.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, Default)]
pub struct XdgOpenUrlLauncher;

#[cfg(target_os = "linux")]
impl UrlLauncher for XdgOpenUrlLauncher {
    fn open_url(&self, url: &str) -> Result<(), String> {
        PlatformUrlLauncher.open_url(url)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn spawn_detached_command(program: &str, argument: &str) -> Result<(), String> {
    let child = Command::new(program)
        .arg(argument)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("failed to launch {program}: {error}"))?;
    let child_slot = Arc::new(Mutex::new(Some(child)));
    let child_background = Arc::clone(&child_slot);
    // Reap the child process in a detached waiter thread so no zombie lingers.
    if let Err(error) = thread::Builder::new()
        .name(format!("cuju-{program}-reap"))
        .spawn(move || {
            let child = child_background
                .lock()
                .ok()
                .and_then(|mut guard| guard.take());
            if let Some(mut process) = child {
                let _ = process.wait();
            }
        })
    {
        eprintln!("cuju-services: failed to spawn {program} reaper thread: {error}");
        if let Some(mut process) = child_slot.lock().ok().and_then(|mut guard| guard.take()) {
            let _ = process.wait();
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn spawn_detached_command(program: &str, _argument: &str) -> Result<(), String> {
    Err(format!(
        "command URL launcher `{program}` is unsupported on {}",
        std::env::consts::OS
    ))
}

#[cfg(target_os = "windows")]
fn open_url_win32(valid_url: &str) -> Result<(), String> {
    use std::ffi::c_void;
    use std::ptr;

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
    const S_OK: i32 = 0;
    const S_FALSE: i32 = 1;
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
    const SW_SHOWNORMAL: i32 = 1;

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, concurrency_model: u32) -> i32;
        fn CoUninitialize();
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            window_handle: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show_command: i32,
        ) -> isize;
    }

    struct ComInitializationGuard {
        should_uninitialize: bool,
    }

    impl Drop for ComInitializationGuard {
        fn drop(&mut self) {
            if self.should_uninitialize {
                // Safety: balanced with a `S_OK` / `S_FALSE` `CoInitializeEx` on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    // Per MSDN guidance, worker threads calling `ShellExecuteW` should initialize COM in STA mode
    // and balance `CoUninitialize` whenever `S_OK` or `S_FALSE` is returned.
    let hresult = unsafe {
        CoInitializeEx(
            ptr::null_mut(),
            COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
        )
    };
    if hresult < 0 && hresult != RPC_E_CHANGED_MODE {
        return Err(format!(
            "CoInitializeEx failed before ShellExecuteW (HRESULT 0x{:08X})",
            hresult as u32
        ));
    }
    let _com_guard = ComInitializationGuard {
        should_uninitialize: hresult == S_OK || hresult == S_FALSE,
    };

    let operation = encode_wide_nul("open");
    let wide_url = encode_wide_nul(valid_url);
    // Safety: both buffers are valid NUL-terminated UTF-16 slices alive for the duration of the call.
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            operation.as_ptr(),
            wide_url.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result <= 32 {
        return Err(format!(
            "ShellExecuteW failed to open URL (Win32 code {result})"
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn open_url_win32(_valid_url: &str) -> Result<(), String> {
    Err(String::from(
        "Win32 ShellExecuteW is only available on Windows",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_open_url_enforces_allowed_schemes_and_hygiene() {
        assert_eq!(
            validate_open_url("https://example.com/path?query=1&b=2#frag"),
            Ok("https://example.com/path?query=1&b=2#frag")
        );
        assert_eq!(
            validate_open_url("HTTP://EXAMPLE.ORG"),
            Ok("HTTP://EXAMPLE.ORG")
        );
        assert_eq!(
            validate_open_url("mailto:user@example.com"),
            Ok("mailto:user@example.com")
        );

        for rejected in [
            "",
            "http://",
            "https://",
            "mailto:",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<script>",
            "https://example.com/bad space",
            "https://example.com/\nnewline",
            "https://example.com/\0nul",
            &format!("https://example.com/{}", "a".repeat(8200)),
        ] {
            assert!(
                validate_open_url(rejected).is_err(),
                "expected URL to be rejected: {rejected:?}"
            );
        }
    }

    #[test]
    fn plan_url_launch_dispatches_cleanly_for_all_platforms() {
        let url = "https://example.com/?a=1&b=2";

        assert_eq!(
            plan_url_launch("linux", url),
            Ok(UrlLaunchStrategy::Command {
                program: "xdg-open",
                argument: url,
            })
        );
        assert_eq!(
            plan_url_launch("macos", url),
            Ok(UrlLaunchStrategy::Command {
                program: "open",
                argument: url,
            })
        );
        assert_eq!(
            plan_url_launch("windows", url),
            Ok(UrlLaunchStrategy::Win32ShellExecute { url })
        );
        assert!(matches!(
            plan_url_launch("android", url),
            Ok(UrlLaunchStrategy::PlatformDelegated {
                platform: "android",
                ..
            })
        ));
        assert!(matches!(
            plan_url_launch("ios", url),
            Ok(UrlLaunchStrategy::PlatformDelegated {
                platform: "ios",
                ..
            })
        ));
        assert!(plan_url_launch("windows", "javascript:alert(1)").is_err());
    }

    #[test]
    fn encode_wide_nul_appends_utf16_terminator() {
        let encoded = encode_wide_nul("open");
        assert_eq!(
            encoded,
            vec!['o' as u16, 'p' as u16, 'e' as u16, 'n' as u16, 0]
        );
    }

    #[test]
    fn platform_url_launcher_rejects_disallowed_scheme_without_spawning() {
        let launcher = PlatformUrlLauncher;
        assert!(launcher.open_url("file:///etc/passwd").is_err());
        assert!(launcher.open_url("javascript:void(0)").is_err());
    }
}

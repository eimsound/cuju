//! Cross-platform toolchain probes and pure readiness evaluation for `cuju doctor`
//! across Linux, Windows, macOS, Android, iOS, and Web.

use std::collections::BTreeSet;
use std::env;
use std::ffi::OsStr;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::{
    BuildTarget, RUST_TARGET_ANDROID_ARM64, RUST_TARGET_ANDROID_X86_64, RUST_TARGET_IOS_ARM64,
    RUST_TARGET_IOS_SIM_ARM64, RUST_TARGET_LINUX_X86_64, RUST_TARGET_MACOS_ARM64,
    RUST_TARGET_WASM32, RUST_TARGET_WINDOWS_MSVC,
};
use crate::i18n_tool::find_executable_in_path;

use super::doctor::DoctorCheck;

/// All Rust target triples tracked by `cuju doctor` for cross-platform readiness
/// (derived from the single-source-of-truth constants in [`crate::cli`]).
pub const ALL_KNOWN_RUST_TARGETS: [&str; 8] = [
    RUST_TARGET_LINUX_X86_64,
    RUST_TARGET_WINDOWS_MSVC,
    RUST_TARGET_MACOS_ARM64,
    RUST_TARGET_ANDROID_ARM64,
    RUST_TARGET_ANDROID_X86_64,
    RUST_TARGET_IOS_ARM64,
    RUST_TARGET_IOS_SIM_ARM64,
    RUST_TARGET_WASM32,
];

/// Host operating system classification for cross-platform readiness evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostOperatingSystem {
    Linux,
    Windows,
    Macos,
    Other,
}

impl HostOperatingSystem {
    /// Detects the operating system on which `cuju` is running.
    pub const fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Other
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Windows => "windows",
            Self::Macos => "macos",
            Self::Other => "other",
        }
    }
}

/// Per-platform readiness tier reported by `cuju doctor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetReadiness {
    /// Host can natively compile, link, and package for this target.
    Ready,
    /// Host can type-check/cross-check and generate ready-to-build platform scaffolds/packages,
    /// while native linking or code signing requires the target OS SDK.
    CrossCheckOnly,
    /// Required Rust targets or host toolchains are not installed yet.
    Missing,
}

impl TargetReadiness {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::CrossCheckOnly => "cross-check-only",
            Self::Missing => "missing",
        }
    }
}

/// Pure, testable snapshot of installed Rust targets, SDK paths, and cross-compilation tools.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossPlatformEnvironmentSnapshot {
    pub host_os: HostOperatingSystem,
    pub rustup_available: bool,
    pub installed_rust_targets: BTreeSet<String>,
    pub has_clang: bool,
    pub has_lld: bool,
    pub has_wasm_clang: bool,
    pub has_wasm_ld: bool,
    pub has_wasm_opt: bool,
    pub has_web_runtime: bool,
    pub has_cargo_ndk: bool,
    pub android_sdk_directory: Option<PathBuf>,
    pub android_ndk_directory: Option<PathBuf>,
    pub has_xcrun: bool,
    pub has_msvc_compiler: bool,
    pub has_fxc: bool,
    pub has_linux_vulkan: bool,
    pub has_wayland_scanner: bool,
}

/// Per-platform readiness summary item produced by [`evaluate_cross_platform_readiness`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformReadinessReport {
    pub target: BuildTarget,
    pub status: TargetReadiness,
    pub installed_targets: Vec<String>,
    pub missing_targets: Vec<String>,
    pub detail: String,
    pub setup_hint: Option<String>,
}

/// Parses stdout from `rustup target list --installed` into a sorted set of target triples.
pub fn parse_rustup_installed_targets(stdout: &str) -> BTreeSet<String> {
    stdout
        .lines()
        .filter_map(|line| {
            let token = line.split_whitespace().next()?;
            if token.is_empty() {
                None
            } else {
                Some(token.to_owned())
            }
        })
        .collect()
}

/// Evaluates readiness across all 6 target platforms (Linux, Windows, macOS, Android, iOS, Web)
/// from a pure [`CrossPlatformEnvironmentSnapshot`].
pub fn evaluate_cross_platform_readiness(
    snapshot: &CrossPlatformEnvironmentSnapshot,
) -> Vec<PlatformReadinessReport> {
    vec![
        evaluate_linux_readiness(snapshot),
        evaluate_windows_readiness(snapshot),
        evaluate_macos_readiness(snapshot),
        evaluate_android_readiness(snapshot),
        evaluate_ios_readiness(snapshot),
        evaluate_web_readiness(snapshot),
    ]
}

/// Builds individual cross-platform diagnostic [`DoctorCheck`] items from `snapshot`.
///
/// Missing non-host OS SDKs (such as Xcode on Linux or MSVC on macOS) are reported cleanly as
/// informational (`passed: true`) so `cuju doctor` never fails solely due to non-host SDKs.
pub fn build_cross_platform_checks(
    snapshot: &CrossPlatformEnvironmentSnapshot,
) -> Vec<DoctorCheck> {
    let mut checks = Vec::new();

    let known_installed: Vec<&str> = ALL_KNOWN_RUST_TARGETS
        .iter()
        .copied()
        .filter(|target| snapshot.installed_rust_targets.contains(*target))
        .collect();
    if snapshot.rustup_available {
        let listed = if known_installed.is_empty() {
            String::from("none of the known Cuju targets")
        } else {
            known_installed.join(", ")
        };
        checks.push(DoctorCheck {
            name: String::from("rustup-targets"),
            optional: false,
            passed: true,
            detail: format!(
                "{}/{} known targets installed ({listed})",
                known_installed.len(),
                ALL_KNOWN_RUST_TARGETS.len()
            ),
        });
    } else {
        checks.push(DoctorCheck {
            name: String::from("rustup-targets"),
            optional: false,
            passed: true,
            detail: String::from(
                "`rustup` not found on PATH (optional for host-only builds; required to inspect/add cross targets)",
            ),
        });
    }

    checks.push(DoctorCheck {
        name: String::from("lld"),
        optional: false,
        passed: true,
        detail: if snapshot.has_lld {
            String::from("found (LLD linker available)")
        } else {
            String::from("optional — not found on PATH (install `lld` for faster linking and Wasm)")
        },
    });

    checks.push(DoctorCheck {
        name: String::from("wasm-opt"),
        optional: false,
        passed: true,
        detail: if snapshot.has_wasm_opt {
            String::from("found (Binaryen Wasm size/speed optimizer available)")
        } else {
            String::from(
                "optional — not found on PATH (install `binaryen` to shrink release `--target web` Wasm)",
            )
        },
    });

    checks.push(DoctorCheck {
        name: String::from("cargo-ndk"),
        optional: false,
        passed: true,
        detail: if snapshot.has_cargo_ndk {
            String::from("found (Android NDK Cargo bridge available)")
        } else {
            String::from(
                "optional — not found (`cargo install cargo-ndk` for native Android `.so` builds)",
            )
        },
    });

    checks.push(DoctorCheck {
        name: String::from("android-sdk"),
        optional: false,
        passed: true,
        detail: match (&snapshot.android_sdk_directory, &snapshot.android_ndk_directory) {
            (Some(android_sdk_directory), Some(android_ndk_directory)) => {
                format!(
                    "SDK={} NDK={}",
                    android_sdk_directory.display(),
                    android_ndk_directory.display()
                )
            }
            (Some(android_sdk_directory), None) => format!(
                "SDK={} (NDK unset; set ANDROID_NDK_HOME or install NDK via sdkmanager)",
                android_sdk_directory.display()
            ),
            (None, Some(android_ndk_directory)) => format!(
                "NDK={} (ANDROID_HOME / ANDROID_SDK_ROOT unset)",
                android_ndk_directory.display()
            ),
            (None, None) => String::from(
                "optional — ANDROID_HOME/ANDROID_SDK_ROOT and ANDROID_NDK_HOME unset (needed for Android builds)",
            ),
        },
    });

    let xcode_detail = if snapshot.host_os == HostOperatingSystem::Macos {
        if snapshot.has_xcrun {
            String::from("found (`xcrun` available for macOS/iOS native builds)")
        } else {
            String::from("missing (`xcode-select --install` or install Xcode on macOS)")
        }
    } else if snapshot.has_xcrun {
        String::from("found (`xcrun` present)")
    } else {
        format!(
            "not required on {} host (macOS + Xcode required for native macOS/iOS signing & linking)",
            snapshot.host_os.as_str()
        )
    };
    checks.push(DoctorCheck {
        name: String::from("xcode"),
        optional: false,
        passed: snapshot.host_os != HostOperatingSystem::Macos || snapshot.has_xcrun,
        detail: xcode_detail,
    });

    let msvc_detail = if snapshot.host_os == HostOperatingSystem::Windows {
        match (snapshot.has_msvc_compiler, snapshot.has_fxc) {
            (true, true) => {
                String::from("found (MSVC compiler and `fxc` shader compiler available)")
            }
            (true, false) => String::from(
                "MSVC compiler found (`fxc` missing; install Windows SDK for D3D11 HLSL compilation)",
            ),
            (false, _) => String::from(
                "missing (install Visual Studio Build Tools with Desktop C++ and Windows SDK)",
            ),
        }
    } else if snapshot.has_msvc_compiler {
        String::from("MSVC environment detected")
    } else {
        format!(
            "not required on {} host (Windows + MSVC/fxc required for native Windows builds)",
            snapshot.host_os.as_str()
        )
    };
    checks.push(DoctorCheck {
        name: String::from("msvc"),
        optional: false,
        passed: snapshot.host_os != HostOperatingSystem::Windows || snapshot.has_msvc_compiler,
        detail: msvc_detail,
    });

    checks
}

/// Formats the cross-platform readiness summary section for [`super::doctor::DoctorReport`].
pub fn format_platform_readiness_section(platforms: &[PlatformReadinessReport]) -> String {
    if platforms.is_empty() {
        return String::new();
    }
    let mut output = String::from("Cross-platform targets:\n");
    for platform in platforms {
        let status_label = format!("[{}]", platform.status.as_str());
        let _ = write!(
            output,
            "  {status_label:<18} {:<9} {}",
            platform.target.as_str(),
            platform.detail
        );
        if let Some(hint) = &platform.setup_hint {
            let _ = write!(output, " (hint: {hint})");
        }
        output.push('\n');
    }
    output
}

/// Probes the live host environment to construct a [`CrossPlatformEnvironmentSnapshot`].
pub(super) fn probe_cross_platform_environment(
    path_environment: Option<&OsStr>,
    has_wasm_clang: bool,
    has_wasm_ld: bool,
    has_web_runtime: bool,
    has_linux_vulkan: bool,
    has_wayland_scanner: bool,
) -> CrossPlatformEnvironmentSnapshot {
    let (rustup_available, installed_rust_targets) = probe_rustup_installed_targets();
    let has_clang = find_executable_in_path("clang", path_environment).is_some()
        || env::var_os("CUJU_CC").is_some();
    let has_lld = find_executable_in_path("lld", path_environment).is_some()
        || find_executable_in_path("ld.lld", path_environment).is_some()
        || has_wasm_ld;
    let has_wasm_opt = find_executable_in_path("wasm-opt", path_environment).is_some();
    let has_cargo_ndk = find_executable_in_path("cargo-ndk", path_environment).is_some();
    let android_sdk_directory = detect_android_sdk_directory();
    let android_ndk_directory = detect_android_ndk_directory(android_sdk_directory.as_deref());
    let has_xcrun = find_executable_in_path("xcrun", path_environment).is_some();
    let has_msvc_compiler = find_executable_in_path("cl", path_environment).is_some()
        || find_executable_in_path("cl.exe", path_environment).is_some()
        || non_empty_directory_env("VCToolsInstallDir").is_some()
        || non_empty_directory_env("VCINSTALLDIR").is_some();
    let has_fxc = find_executable_in_path("fxc", path_environment).is_some()
        || find_executable_in_path("fxc.exe", path_environment).is_some();

    CrossPlatformEnvironmentSnapshot {
        host_os: HostOperatingSystem::current(),
        rustup_available,
        installed_rust_targets,
        has_clang,
        has_lld,
        has_wasm_clang,
        has_wasm_ld,
        has_wasm_opt,
        has_web_runtime,
        has_cargo_ndk,
        android_sdk_directory,
        android_ndk_directory,
        has_xcrun,
        has_msvc_compiler,
        has_fxc,
        has_linux_vulkan,
        has_wayland_scanner,
    }
}

fn probe_rustup_installed_targets() -> (bool, BTreeSet<String>) {
    match Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
    {
        Ok(output) if output.status.success() => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            (true, parse_rustup_installed_targets(&stdout))
        }
        _ => (false, BTreeSet::new()),
    }
}

fn non_empty_directory_env(variable_name: &str) -> Option<PathBuf> {
    let raw_output = env::var_os(variable_name)?;
    if raw_output.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw_output);
    path.is_dir().then_some(path)
}

fn detect_android_sdk_directory() -> Option<PathBuf> {
    non_empty_directory_env("ANDROID_HOME").or_else(|| non_empty_directory_env("ANDROID_SDK_ROOT"))
}

fn detect_android_ndk_directory(android_sdk_directory: Option<&Path>) -> Option<PathBuf> {
    if let Some(explicit) = non_empty_directory_env("ANDROID_NDK_HOME")
        .or_else(|| non_empty_directory_env("ANDROID_NDK_ROOT"))
    {
        return Some(explicit);
    }
    let resolved_sdk_directory = android_sdk_directory?;
    let android_ndk_root = resolved_sdk_directory.join("ndk");
    let entries = fs::read_dir(&android_ndk_root).ok()?;
    let candidate_directories: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|item| item.path()))
        .filter(|path| path.is_dir())
        .collect();
    select_latest_ndk_version_directory(&candidate_directories)
}

/// Selects the highest Android NDK version directory by sorting dot-separated numeric version
/// segments (`Vec<u32>`) numerically rather than lexicographically (so `27.0.12077973` sorts after
/// `9.0.0`).
pub(crate) fn select_latest_ndk_version_directory(directories: &[PathBuf]) -> Option<PathBuf> {
    directories
        .iter()
        .max_by(|left, right| ndk_version_sort_key(left).cmp(&ndk_version_sort_key(right)))
        .cloned()
}

fn ndk_version_sort_key(directory: &Path) -> (bool, Vec<u32>, String) {
    let directory_name = directory
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    let version_core = directory_name.split(['-', '+']).next().unwrap_or_default();
    let segments: Vec<u32> = version_core
        .split('.')
        .map(|segment| segment.parse::<u32>())
        .collect::<Result<Vec<u32>, _>>()
        .unwrap_or_default();
    let is_numeric = !segments.is_empty();
    (is_numeric, segments, directory_name)
}

fn partition_targets(
    snapshot: &CrossPlatformEnvironmentSnapshot,
    required: &[&str],
) -> (Vec<String>, Vec<String>) {
    let mut installed = Vec::new();
    let mut missing = Vec::new();
    for target in required {
        if snapshot.installed_rust_targets.contains(*target) {
            installed.push((*target).to_owned());
        } else {
            missing.push((*target).to_owned());
        }
    }
    (installed, missing)
}

fn evaluate_linux_readiness(
    snapshot: &CrossPlatformEnvironmentSnapshot,
) -> PlatformReadinessReport {
    let linux_target_triple = BuildTarget::Linux.primary_rust_target_triple();
    let (installed, missing) =
        partition_targets(snapshot, BuildTarget::Linux.rust_target_triples());
    if snapshot.host_os == HostOperatingSystem::Linux {
        if snapshot.has_clang && snapshot.has_linux_vulkan {
            let wayland_note = if snapshot.has_wayland_scanner {
                "wayland-scanner ok"
            } else {
                "wayland-scanner missing (headless ok)"
            };
            return PlatformReadinessReport {
                target: BuildTarget::Linux,
                status: TargetReadiness::Ready,
                installed_targets: installed,
                missing_targets: missing,
                detail: format!("host Linux toolchain + Vulkan ready ({wayland_note})"),
                setup_hint: None,
            };
        }
        return PlatformReadinessReport {
            target: BuildTarget::Linux,
            status: TargetReadiness::Missing,
            installed_targets: installed,
            missing_targets: missing,
            detail: String::from("missing Linux native prerequisites (clang/cc or libvulkan.so.1)"),
            setup_hint: Some(String::from(
                "install clang, libvulkan1, and wayland-scanner",
            )),
        };
    }

    if !installed.is_empty() {
        PlatformReadinessReport {
            target: BuildTarget::Linux,
            status: TargetReadiness::CrossCheckOnly,
            installed_targets: installed,
            missing_targets: missing,
            detail: format!(
                "{linux_target_triple} installed (cross-check & scaffold ready; native binary requires Linux)"
            ),
            setup_hint: None,
        }
    } else {
        PlatformReadinessReport {
            target: BuildTarget::Linux,
            status: TargetReadiness::Missing,
            installed_targets: installed,
            missing_targets: missing,
            detail: format!("{linux_target_triple} not installed"),
            setup_hint: Some(format!("rustup target add {linux_target_triple}")),
        }
    }
}

fn evaluate_windows_readiness(
    snapshot: &CrossPlatformEnvironmentSnapshot,
) -> PlatformReadinessReport {
    let windows_target_triple = BuildTarget::Windows.primary_rust_target_triple();
    let (installed, missing) =
        partition_targets(snapshot, BuildTarget::Windows.rust_target_triples());
    if snapshot.host_os == HostOperatingSystem::Windows {
        if !installed.is_empty() && snapshot.has_msvc_compiler {
            let fxc_note = if snapshot.has_fxc {
                "MSVC + fxc ready"
            } else {
                "MSVC ready (`fxc` not on PATH)"
            };
            return PlatformReadinessReport {
                target: BuildTarget::Windows,
                status: TargetReadiness::Ready,
                installed_targets: installed,
                missing_targets: missing,
                detail: format!("{windows_target_triple} ({fxc_note})"),
                setup_hint: (!snapshot.has_fxc)
                    .then(|| String::from("install Windows SDK for fxc.exe")),
            };
        }
        return PlatformReadinessReport {
            target: BuildTarget::Windows,
            status: TargetReadiness::Missing,
            installed_targets: installed,
            missing_targets: missing,
            detail: String::from("Windows MSVC toolchain incomplete"),
            setup_hint: Some(format!(
                "install Visual Studio C++ Build Tools and run `rustup target add {windows_target_triple}`"
            )),
        };
    }

    if !installed.is_empty() {
        PlatformReadinessReport {
            target: BuildTarget::Windows,
            status: TargetReadiness::CrossCheckOnly,
            installed_targets: installed,
            missing_targets: missing,
            detail: format!(
                "{windows_target_triple} installed (`cuju build --target windows` stages manifest & script; native exe requires Windows + MSVC)"
            ),
            setup_hint: None,
        }
    } else {
        PlatformReadinessReport {
            target: BuildTarget::Windows,
            status: TargetReadiness::Missing,
            installed_targets: installed,
            missing_targets: missing,
            detail: format!("{windows_target_triple} not installed (manifest staging still works)"),
            setup_hint: Some(format!("rustup target add {windows_target_triple}")),
        }
    }
}

fn evaluate_macos_readiness(
    snapshot: &CrossPlatformEnvironmentSnapshot,
) -> PlatformReadinessReport {
    let macos_target_triple = BuildTarget::Macos.primary_rust_target_triple();
    let (installed, missing) =
        partition_targets(snapshot, BuildTarget::Macos.rust_target_triples());
    if snapshot.host_os == HostOperatingSystem::Macos {
        if !installed.is_empty() && snapshot.has_xcrun {
            return PlatformReadinessReport {
                target: BuildTarget::Macos,
                status: TargetReadiness::Ready,
                installed_targets: installed,
                missing_targets: missing,
                detail: format!("{macos_target_triple} + Xcode/xcrun ready"),
                setup_hint: None,
            };
        }
        return PlatformReadinessReport {
            target: BuildTarget::Macos,
            status: TargetReadiness::Missing,
            installed_targets: installed,
            missing_targets: missing,
            detail: String::from("macOS toolchain incomplete"),
            setup_hint: Some(format!(
                "run `xcode-select --install` and `rustup target add {macos_target_triple}`"
            )),
        };
    }

    if !installed.is_empty() {
        PlatformReadinessReport {
            target: BuildTarget::Macos,
            status: TargetReadiness::CrossCheckOnly,
            installed_targets: installed,
            missing_targets: missing,
            detail: format!(
                "{macos_target_triple} installed (`cuju build --target macos` stages .app bundle; linking/signing requires macOS + Xcode)"
            ),
            setup_hint: None,
        }
    } else {
        PlatformReadinessReport {
            target: BuildTarget::Macos,
            status: TargetReadiness::Missing,
            installed_targets: installed,
            missing_targets: missing,
            detail: format!(
                "{macos_target_triple} not installed (.app scaffold staging still works)"
            ),
            setup_hint: Some(format!("rustup target add {macos_target_triple}")),
        }
    }
}

fn evaluate_android_readiness(
    snapshot: &CrossPlatformEnvironmentSnapshot,
) -> PlatformReadinessReport {
    let android_triples = BuildTarget::Android.rust_target_triples();
    let (installed, missing) = partition_targets(snapshot, android_triples);
    let has_all_targets = missing.is_empty();
    let has_android_ndk = snapshot.android_ndk_directory.is_some();

    if has_all_targets && snapshot.has_cargo_ndk && has_android_ndk {
        let android_sdk_note = if snapshot.android_sdk_directory.is_some() {
            "SDK + NDK + cargo-ndk ready"
        } else {
            "NDK + cargo-ndk ready (set ANDROID_HOME for Gradle APK assembly)"
        };
        return PlatformReadinessReport {
            target: BuildTarget::Android,
            status: TargetReadiness::Ready,
            installed_targets: installed,
            missing_targets: missing,
            detail: format!("arm64-v8a + x86_64 targets installed ({android_sdk_note})"),
            setup_hint: snapshot
                .android_sdk_directory
                .is_none()
                .then(|| String::from("set ANDROID_HOME to Android SDK directory")),
        };
    }

    if !installed.is_empty() {
        let mut hints = Vec::new();
        if !missing.is_empty() {
            hints.push(format!("rustup target add {}", missing.join(" ")));
        }
        if !snapshot.has_cargo_ndk {
            hints.push(String::from("cargo install cargo-ndk"));
        }
        if !has_android_ndk {
            hints.push(String::from("set ANDROID_NDK_HOME"));
        }
        if snapshot.android_sdk_directory.is_none() {
            hints.push(String::from("set ANDROID_HOME"));
        }
        PlatformReadinessReport {
            target: BuildTarget::Android,
            status: TargetReadiness::CrossCheckOnly,
            installed_targets: installed.clone(),
            missing_targets: missing,
            detail: format!(
                "{} installed (`cuju build --target android` stages Gradle/JNI scaffold)",
                installed.join(", ")
            ),
            setup_hint: Some(hints.join("; ")),
        }
    } else {
        PlatformReadinessReport {
            target: BuildTarget::Android,
            status: TargetReadiness::Missing,
            installed_targets: installed,
            missing_targets: missing,
            detail: String::from(
                "Android Rust targets not installed (Gradle/JNI scaffold staging still works)",
            ),
            setup_hint: Some(format!(
                "rustup target add {}; cargo install cargo-ndk; set ANDROID_HOME & ANDROID_NDK_HOME",
                android_triples.join(" ")
            )),
        }
    }
}

fn evaluate_ios_readiness(snapshot: &CrossPlatformEnvironmentSnapshot) -> PlatformReadinessReport {
    let ios_triples = BuildTarget::Ios.rust_target_triples();
    let (installed, missing) = partition_targets(snapshot, ios_triples);
    let has_all_targets = missing.is_empty();

    if snapshot.host_os == HostOperatingSystem::Macos {
        if has_all_targets && snapshot.has_xcrun {
            return PlatformReadinessReport {
                target: BuildTarget::Ios,
                status: TargetReadiness::Ready,
                installed_targets: installed,
                missing_targets: missing,
                detail: String::from("device + simulator targets and Xcode/xcrun ready"),
                setup_hint: None,
            };
        }
        if !installed.is_empty() {
            let mut hints = Vec::new();
            if !missing.is_empty() {
                hints.push(format!("rustup target add {}", missing.join(" ")));
            }
            if !snapshot.has_xcrun {
                hints.push(String::from("install Xcode Command Line Tools"));
            }
            return PlatformReadinessReport {
                target: BuildTarget::Ios,
                status: TargetReadiness::CrossCheckOnly,
                installed_targets: installed.clone(),
                missing_targets: missing,
                detail: format!("partial iOS setup ({} installed)", installed.join(", ")),
                setup_hint: Some(hints.join("; ")),
            };
        }
        return PlatformReadinessReport {
            target: BuildTarget::Ios,
            status: TargetReadiness::Missing,
            installed_targets: installed,
            missing_targets: missing,
            detail: String::from("iOS targets / Xcode not configured"),
            setup_hint: Some(format!(
                "rustup target add {} and install Xcode",
                ios_triples.join(" ")
            )),
        };
    }

    if !installed.is_empty() {
        PlatformReadinessReport {
            target: BuildTarget::Ios,
            status: TargetReadiness::CrossCheckOnly,
            installed_targets: installed.clone(),
            missing_targets: missing.clone(),
            detail: format!(
                "{} installed (`cuju build --target ios` stages Xcode/UIKit scaffold; linking/signing requires macOS + Xcode)",
                installed.join(", ")
            ),
            setup_hint: (!missing.is_empty())
                .then(|| format!("rustup target add {}", missing.join(" "))),
        }
    } else {
        PlatformReadinessReport {
            target: BuildTarget::Ios,
            status: TargetReadiness::Missing,
            installed_targets: installed,
            missing_targets: missing,
            detail: String::from(
                "iOS Rust targets not installed (Xcode/UIKit scaffold staging still works)",
            ),
            setup_hint: Some(format!("rustup target add {}", ios_triples.join(" "))),
        }
    }
}

fn evaluate_web_readiness(snapshot: &CrossPlatformEnvironmentSnapshot) -> PlatformReadinessReport {
    let wasm_target_triple = BuildTarget::Web.primary_rust_target_triple();
    let (installed, missing) = partition_targets(snapshot, BuildTarget::Web.rust_target_triples());
    if snapshot.has_wasm_clang && snapshot.has_wasm_ld && snapshot.has_web_runtime {
        let wasm_opt_note = if snapshot.has_wasm_opt {
            "wasm-opt available"
        } else {
            "wasm-opt optional"
        };
        let rust_target_note = if installed.is_empty() {
            format!("{wasm_target_triple} not installed (Clever Wasm C backend ready)")
        } else {
            format!("{wasm_target_triple} installed")
        };
        return PlatformReadinessReport {
            target: BuildTarget::Web,
            status: TargetReadiness::Ready,
            installed_targets: installed,
            missing_targets: missing,
            detail: format!(
                "clang --target=wasm32 + wasm-ld + web runtime ready ({wasm_opt_note}; {rust_target_note})"
            ),
            setup_hint: None,
        };
    }

    if !installed.is_empty() || snapshot.has_web_runtime {
        let mut hints = Vec::new();
        if !snapshot.has_wasm_clang {
            hints.push(String::from("install clang with wasm32 target"));
        }
        if !snapshot.has_wasm_ld {
            hints.push(String::from("install lld (wasm-ld)"));
        }
        if !snapshot.has_web_runtime {
            hints.push(String::from(
                "set CUJU_WEB_RUNTIME_DIR or check [deps].cuju",
            ));
        }
        if !snapshot.has_wasm_opt {
            hints.push(String::from("optional: install binaryen for wasm-opt"));
        }
        PlatformReadinessReport {
            target: BuildTarget::Web,
            status: TargetReadiness::CrossCheckOnly,
            installed_targets: installed,
            missing_targets: missing,
            detail: String::from("partial Web toolchain available"),
            setup_hint: Some(hints.join("; ")),
        }
    } else {
        PlatformReadinessReport {
            target: BuildTarget::Web,
            status: TargetReadiness::Missing,
            installed_targets: installed,
            missing_targets: missing,
            detail: String::from("Web Wasm toolchain and runtime not found"),
            setup_hint: Some(format!(
                "install clang, lld, and run `rustup target add {wasm_target_triple}`"
            )),
        }
    }
}

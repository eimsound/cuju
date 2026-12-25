//! Single-source-of-truth `#![no_std]` C ABI constants shared by `cuju-host`,
//! `cuju-host-bridge`, and `cuju-cli`: exported symbol names, sentinels, and the canonical
//! filenames / override environment variables of the three host artifacts (static
//! `libcuju_host.a` for single-binary builds, dynamic `libcuju_host.so` and static
//! `libcuju_host_bridge.a` for hot-reload / dynamic-loading builds).

#![cfg_attr(not(test), no_std)]

use core::ffi::CStr;

const fn cstr_to_str(value: &'static CStr) -> &'static str {
    match core::str::from_utf8(value.to_bytes()) {
        Ok(text) => text,
        Err(_) => panic!("cuju-host-abi CStr constant must be valid UTF-8"),
    }
}

const fn str_equals(left: &str, right: &str) -> bool {
    let left_bytes = left.as_bytes();
    let right_bytes = right.as_bytes();
    if left_bytes.len() != right_bytes.len() {
        return false;
    }
    let mut index = 0;
    while index < left_bytes.len() {
        if left_bytes[index] != right_bytes[index] {
            return false;
        }
        index += 1;
    }
    true
}

const HOST_LIBRARY_NAME_ELF_CSTR: &CStr = c"libcuju_host.so";
const HOST_LIBRARY_NAME_DARWIN_CSTR: &CStr = c"libcuju_host.dylib";
const HOST_LIBRARY_NAME_WINDOWS_CSTR: &CStr = c"cuju_host.dll";

const HOST_BRIDGE_LIBRARY_NAME_UNIX: &str = "libcuju_host_bridge.a";
const HOST_BRIDGE_LIBRARY_NAME_WINDOWS: &str = "cuju_host_bridge.lib";

const HOST_STATIC_LIBRARY_NAME_UNIX: &str = "libcuju_host.a";
const HOST_STATIC_LIBRARY_NAME_WINDOWS: &str = "cuju_host.lib";

/// Returns the canonical null-terminated dynamic host library filename for `target_os`
/// (`"linux"`, `"android"`, `"macos"`, `"ios"`, or `"windows"`), or `None` if unsupported.
pub const fn host_library_name_cstr_for_os(target_os: &str) -> Option<&'static CStr> {
    if str_equals(target_os, "linux") || str_equals(target_os, "android") {
        Some(HOST_LIBRARY_NAME_ELF_CSTR)
    } else if str_equals(target_os, "macos") || str_equals(target_os, "ios") {
        Some(HOST_LIBRARY_NAME_DARWIN_CSTR)
    } else if str_equals(target_os, "windows") {
        Some(HOST_LIBRARY_NAME_WINDOWS_CSTR)
    } else {
        None
    }
}

/// Returns the canonical dynamic host library filename for `target_os`
/// (`"linux"`/`"android"` -> `"libcuju_host.so"`, `"macos"`/`"ios"` -> `"libcuju_host.dylib"`,
/// `"windows"` -> `"cuju_host.dll"`), or `None` if unsupported.
pub const fn host_library_name_for_os(target_os: &str) -> Option<&'static str> {
    match host_library_name_cstr_for_os(target_os) {
        Some(name) => Some(cstr_to_str(name)),
        None => None,
    }
}

/// Returns the canonical static host-bridge archive filename for `target_os`
/// (`"linux"`/`"android"`/`"macos"`/`"ios"` -> `"libcuju_host_bridge.a"`,
/// `"windows"` -> `"cuju_host_bridge.lib"`), or `None` if unsupported.
pub const fn host_bridge_library_name_for_os(target_os: &str) -> Option<&'static str> {
    if str_equals(target_os, "linux")
        || str_equals(target_os, "android")
        || str_equals(target_os, "macos")
        || str_equals(target_os, "ios")
    {
        Some(HOST_BRIDGE_LIBRARY_NAME_UNIX)
    } else if str_equals(target_os, "windows") {
        Some(HOST_BRIDGE_LIBRARY_NAME_WINDOWS)
    } else {
        None
    }
}

/// Returns the canonical static host archive filename for `target_os`
/// (`"linux"`/`"android"`/`"macos"`/`"ios"` -> `"libcuju_host.a"`,
/// `"windows"` -> `"cuju_host.lib"`), or `None` if unsupported.
///
/// The static archive is the `staticlib` flavor of `cuju-host`, linked directly into
/// single-binary Clever native executables (no runtime `dlopen` of the dynamic host library).
pub const fn host_static_library_name_for_os(target_os: &str) -> Option<&'static str> {
    if str_equals(target_os, "linux")
        || str_equals(target_os, "android")
        || str_equals(target_os, "macos")
        || str_equals(target_os, "ios")
    {
        Some(HOST_STATIC_LIBRARY_NAME_UNIX)
    } else if str_equals(target_os, "windows") {
        Some(HOST_STATIC_LIBRARY_NAME_WINDOWS)
    } else {
        None
    }
}

/// Error sentinel returned by `cuju_host_*` FFI functions (matches `CUJU_HOST_ERR` in `src/app/host.clvr`).
pub const CUJU_HOST_ERR: u64 = u64::MAX;

/// Hot-reload sentinel returned by `cuju_host_poll_len` (matches `CUJU_HOST_RELOAD` in `src/app/host.clvr`).
pub const CUJU_HOST_RELOAD: u64 = u64::MAX - 1;

#[cfg(target_os = "windows")]
const CURRENT_TARGET_OS: &str = "windows";
#[cfg(target_os = "macos")]
const CURRENT_TARGET_OS: &str = "macos";
#[cfg(target_os = "ios")]
const CURRENT_TARGET_OS: &str = "ios";
#[cfg(target_os = "android")]
const CURRENT_TARGET_OS: &str = "android";
#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android"
)))]
const CURRENT_TARGET_OS: &str = "linux";

/// Null-terminated [`CUJU_HOST_LIB_NAME`] for runtime dynamic loading (`dlopen` / `LoadLibraryA`).
pub const CUJU_HOST_LIB_NAME_CSTR: &CStr = match host_library_name_cstr_for_os(CURRENT_TARGET_OS) {
    Some(name) => name,
    None => panic!("CURRENT_TARGET_OS must map to a dynamic host library filename"),
};

/// Dynamic host library filename loaded at runtime by `cuju-host-bridge`.
pub const CUJU_HOST_LIB_NAME: &str = cstr_to_str(CUJU_HOST_LIB_NAME_CSTR);

/// Null-terminated [`CUJU_HOST_LIB_ENV`] for runtime environment lookup (`getenv`).
pub const CUJU_HOST_LIB_ENV_CSTR: &CStr = c"CUJU_HOST_LIB";

/// Environment variable overriding the runtime path to the dynamic host library.
pub const CUJU_HOST_LIB_ENV: &str = cstr_to_str(CUJU_HOST_LIB_ENV_CSTR);

/// Static bridge archive filename linked into Clever native executables.
pub const CUJU_HOST_BRIDGE_LIB_NAME: &str = match host_bridge_library_name_for_os(CURRENT_TARGET_OS)
{
    Some(name) => name,
    None => panic!("CURRENT_TARGET_OS must map to a static host-bridge library filename"),
};

/// Environment variable overriding the link-time path to the static host-bridge archive.
pub const CUJU_HOST_BRIDGE_LIB_ENV: &str = "CUJU_HOST_BRIDGE_LIB";

/// Static host archive filename linked into single-binary Clever native executables.
pub const CUJU_HOST_STATIC_LIB_NAME: &str = match host_static_library_name_for_os(CURRENT_TARGET_OS)
{
    Some(name) => name,
    None => panic!("CURRENT_TARGET_OS must map to a static host library filename"),
};

/// Environment variable overriding the link-time path to the static host archive.
pub const CUJU_HOST_STATIC_LIB_ENV: &str = "CUJU_HOST_STATIC_LIB";

/// Exported C ABI symbol names resolved from the dynamic host library.
pub const SYM_CUJU_HOST_OPEN: &CStr = c"cuju_host_open";
pub const SYM_CUJU_HOST_LOAD_STATE_LEN: &CStr = c"cuju_host_load_state_len";
pub const SYM_CUJU_HOST_LOAD_STATE: &CStr = c"cuju_host_load_state";
pub const SYM_CUJU_HOST_SAVE_STATE: &CStr = c"cuju_host_save_state";
pub const SYM_CUJU_HOST_POLL_LEN: &CStr = c"cuju_host_poll_len";
pub const SYM_CUJU_HOST_POLL_READ: &CStr = c"cuju_host_poll_read";
pub const SYM_CUJU_HOST_PRESENT: &CStr = c"cuju_host_present";
pub const SYM_CUJU_HOST_CLOSE: &CStr = c"cuju_host_close";

/// Canonical C ABI function pointer signatures shared by `cuju-host` and `cuju-host-bridge`.
///
/// Both crates assert `const _: FnCujuHost* = cuju_host_*;` so any parameter or return-type
/// drift fails compilation immediately.
pub type FnCujuHostOpen = unsafe extern "C" fn(*const u8, u64) -> u64;
pub type FnCujuHostLoadStateLen = extern "C" fn(u64) -> u64;
pub type FnCujuHostLoadState = unsafe extern "C" fn(u64, *mut u8, u64) -> u64;
pub type FnCujuHostSaveState = unsafe extern "C" fn(u64, *const u8, u64) -> u64;
pub type FnCujuHostPollLen = extern "C" fn(u64) -> u64;
pub type FnCujuHostPollRead = unsafe extern "C" fn(u64, *mut u8, u64) -> u64;
pub type FnCujuHostPresent = unsafe extern "C" fn(u64, *const u8, u64) -> u64;
pub type FnCujuHostClose = extern "C" fn(u64) -> u64;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    const ALL_HOST_SYMBOLS: &[&CStr] = &[
        SYM_CUJU_HOST_OPEN,
        SYM_CUJU_HOST_LOAD_STATE_LEN,
        SYM_CUJU_HOST_LOAD_STATE,
        SYM_CUJU_HOST_SAVE_STATE,
        SYM_CUJU_HOST_POLL_LEN,
        SYM_CUJU_HOST_POLL_READ,
        SYM_CUJU_HOST_PRESENT,
        SYM_CUJU_HOST_CLOSE,
    ];

    fn cuju_repository_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("cuju-host-abi must live under <repo>/native/cuju-host-abi")
            .to_path_buf()
    }

    fn parse_clever_u64_const(source: &str, name: &str) -> u64 {
        let prefix = format!("const {name}: U64 = ");
        let line = source
            .lines()
            .find_map(|line| line.trim().strip_prefix(&prefix))
            .unwrap_or_else(|| panic!("missing `{prefix}...` in src/app/host.clvr"));
        let literal = line
            .strip_suffix("u64")
            .unwrap_or_else(|| panic!("expected `u64` suffix on `{name}`, got `{line}`"))
            .replace('_', "");
        literal
            .parse::<u64>()
            .unwrap_or_else(|error| panic!("invalid u64 literal `{literal}` for `{name}`: {error}"))
    }

    fn parse_clever_symbols(source: &str) -> BTreeSet<String> {
        source
            .lines()
            .filter_map(|line| {
                let rest = line.trim().strip_prefix("@symbol(\"")?;
                let end = rest.find('"')?;
                Some(rest[..end].to_owned())
            })
            .collect()
    }

    fn parse_rust_no_mangle_c_exports(source: &str) -> BTreeSet<String> {
        let mut exports = BTreeSet::new();
        let mut saw_no_mangle = false;
        for line in source.lines() {
            let trimmed = line.trim();
            if trimmed == "#[unsafe(no_mangle)]" || trimmed == "#[no_mangle]" {
                saw_no_mangle = true;
                continue;
            }
            if saw_no_mangle && !trimmed.is_empty() && !trimmed.starts_with('#') {
                if let Some(after_fn) = trimmed
                    .split_once("extern \"C\" fn ")
                    .map(|(_, suffix)| suffix)
                {
                    let name: String = after_fn
                        .chars()
                        .take_while(|character| {
                            character.is_ascii_alphanumeric() || *character == '_'
                        })
                        .collect();
                    if !name.is_empty() {
                        exports.insert(name);
                    }
                }
                saw_no_mangle = false;
            }
        }
        exports
    }

    #[test]
    fn derived_str_constants_match_cstr_sources() {
        assert_eq!(
            CUJU_HOST_LIB_NAME,
            CUJU_HOST_LIB_NAME_CSTR.to_str().unwrap()
        );
        assert_eq!(CUJU_HOST_LIB_ENV, CUJU_HOST_LIB_ENV_CSTR.to_str().unwrap());
    }

    #[test]
    fn cross_os_library_name_helpers_cover_all_targets_and_match_current_os() {
        const LINUX_HOST: Option<&str> = host_library_name_for_os("linux");
        const ANDROID_HOST: Option<&str> = host_library_name_for_os("android");
        const MACOS_HOST: Option<&str> = host_library_name_for_os("macos");
        const IOS_HOST: Option<&str> = host_library_name_for_os("ios");
        const WINDOWS_HOST: Option<&str> = host_library_name_for_os("windows");

        const LINUX_BRIDGE: Option<&str> = host_bridge_library_name_for_os("linux");
        const ANDROID_BRIDGE: Option<&str> = host_bridge_library_name_for_os("android");
        const MACOS_BRIDGE: Option<&str> = host_bridge_library_name_for_os("macos");
        const IOS_BRIDGE: Option<&str> = host_bridge_library_name_for_os("ios");
        const WINDOWS_BRIDGE: Option<&str> = host_bridge_library_name_for_os("windows");

        assert_eq!(LINUX_HOST, Some("libcuju_host.so"));
        assert_eq!(ANDROID_HOST, Some("libcuju_host.so"));
        assert_eq!(MACOS_HOST, Some("libcuju_host.dylib"));
        assert_eq!(IOS_HOST, Some("libcuju_host.dylib"));
        assert_eq!(WINDOWS_HOST, Some("cuju_host.dll"));
        assert_eq!(host_library_name_for_os("unknown"), None);

        assert_eq!(
            host_library_name_cstr_for_os("linux"),
            Some(c"libcuju_host.so")
        );
        assert_eq!(
            host_library_name_cstr_for_os("android"),
            Some(c"libcuju_host.so")
        );
        assert_eq!(
            host_library_name_cstr_for_os("macos"),
            Some(c"libcuju_host.dylib")
        );
        assert_eq!(
            host_library_name_cstr_for_os("ios"),
            Some(c"libcuju_host.dylib")
        );
        assert_eq!(
            host_library_name_cstr_for_os("windows"),
            Some(c"cuju_host.dll")
        );
        assert_eq!(host_library_name_cstr_for_os("unknown"), None);

        assert_eq!(LINUX_BRIDGE, Some("libcuju_host_bridge.a"));
        assert_eq!(ANDROID_BRIDGE, Some("libcuju_host_bridge.a"));
        assert_eq!(MACOS_BRIDGE, Some("libcuju_host_bridge.a"));
        assert_eq!(IOS_BRIDGE, Some("libcuju_host_bridge.a"));
        assert_eq!(WINDOWS_BRIDGE, Some("cuju_host_bridge.lib"));
        assert_eq!(host_bridge_library_name_for_os("unknown"), None);

        const LINUX_STATIC: Option<&str> = host_static_library_name_for_os("linux");
        const ANDROID_STATIC: Option<&str> = host_static_library_name_for_os("android");
        const MACOS_STATIC: Option<&str> = host_static_library_name_for_os("macos");
        const IOS_STATIC: Option<&str> = host_static_library_name_for_os("ios");
        const WINDOWS_STATIC: Option<&str> = host_static_library_name_for_os("windows");
        assert_eq!(LINUX_STATIC, Some("libcuju_host.a"));
        assert_eq!(ANDROID_STATIC, Some("libcuju_host.a"));
        assert_eq!(MACOS_STATIC, Some("libcuju_host.a"));
        assert_eq!(IOS_STATIC, Some("libcuju_host.a"));
        assert_eq!(WINDOWS_STATIC, Some("cuju_host.lib"));
        assert_eq!(host_static_library_name_for_os("unknown"), None);
        assert_eq!(host_static_library_name_for_os(""), None);

        assert_eq!(
            host_library_name_for_os(std::env::consts::OS),
            Some(CUJU_HOST_LIB_NAME)
        );
        assert_eq!(
            host_library_name_cstr_for_os(std::env::consts::OS),
            Some(CUJU_HOST_LIB_NAME_CSTR)
        );
        assert_eq!(
            host_bridge_library_name_for_os(std::env::consts::OS),
            Some(CUJU_HOST_BRIDGE_LIB_NAME)
        );
        assert_eq!(
            host_static_library_name_for_os(std::env::consts::OS),
            Some(CUJU_HOST_STATIC_LIB_NAME)
        );
    }

    #[test]
    fn static_host_library_constants_are_distinct_from_dynamic_and_bridge_artifacts() {
        assert_eq!(CUJU_HOST_STATIC_LIB_ENV, "CUJU_HOST_STATIC_LIB");
        assert_ne!(CUJU_HOST_STATIC_LIB_ENV, CUJU_HOST_LIB_ENV);
        assert_ne!(CUJU_HOST_STATIC_LIB_ENV, CUJU_HOST_BRIDGE_LIB_ENV);
        assert_ne!(CUJU_HOST_STATIC_LIB_NAME, CUJU_HOST_LIB_NAME);
        assert_ne!(CUJU_HOST_STATIC_LIB_NAME, CUJU_HOST_BRIDGE_LIB_NAME);
        for target_os in ["linux", "android", "macos", "ios", "windows"] {
            let static_name = host_static_library_name_for_os(target_os).unwrap();
            let dynamic_name = host_library_name_for_os(target_os).unwrap();
            let bridge_name = host_bridge_library_name_for_os(target_os).unwrap();
            assert_ne!(static_name, dynamic_name, "{target_os}");
            assert_ne!(static_name, bridge_name, "{target_os}");
            let static_stem = static_name.split('.').next().unwrap();
            let dynamic_stem = dynamic_name.split('.').next().unwrap();
            assert_eq!(
                static_stem, dynamic_stem,
                "static and dynamic host artifacts of `{target_os}` share the `cuju_host` crate stem"
            );
        }
    }

    #[test]
    fn sentinels_and_symbol_names_match_clever_host_and_cuju_host() {
        let repository_root = cuju_repository_root();
        let expected_symbols: BTreeSet<String> = ALL_HOST_SYMBOLS
            .iter()
            .map(|symbol| symbol.to_str().expect("UTF-8 symbol name").to_owned())
            .collect();
        assert_eq!(expected_symbols.len(), 8);

        let clever_host_source = std::fs::read_to_string(repository_root.join("src/app/host.clvr"))
            .expect("read src/app/host.clvr");
        assert_eq!(
            parse_clever_u64_const(&clever_host_source, "CUJU_HOST_ERR"),
            CUJU_HOST_ERR
        );
        assert_eq!(
            parse_clever_u64_const(&clever_host_source, "CUJU_HOST_RELOAD"),
            CUJU_HOST_RELOAD
        );
        assert_eq!(
            parse_clever_symbols(&clever_host_source),
            expected_symbols,
            "SYM_CUJU_HOST_* must match @symbol(...) declarations in src/app/host.clvr"
        );

        let cuju_host_ffi_source =
            std::fs::read_to_string(repository_root.join("native/cuju-host/src/ffi.rs"))
                .expect("read native/cuju-host/src/ffi.rs");
        assert_eq!(
            parse_rust_no_mangle_c_exports(&cuju_host_ffi_source),
            expected_symbols,
            "SYM_CUJU_HOST_* must match #[unsafe(no_mangle)] extern \"C\" exports in cuju-host"
        );

        let cuju_host_bridge_source =
            std::fs::read_to_string(repository_root.join("native/cuju-host-bridge/src/lib.rs"))
                .expect("read native/cuju-host-bridge/src/lib.rs");
        let bridge_host_exports: BTreeSet<String> =
            parse_rust_no_mangle_c_exports(&cuju_host_bridge_source)
                .into_iter()
                .filter(|name| name.starts_with("cuju_host_"))
                .collect();
        assert_eq!(
            bridge_host_exports, expected_symbols,
            "SYM_CUJU_HOST_* must match cuju_host_* exports in cuju-host-bridge"
        );
    }
}

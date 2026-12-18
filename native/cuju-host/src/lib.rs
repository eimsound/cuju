//! Thin native host library for Clever-entry Cuju applications across Linux, Windows, macOS,
//! Android, iOS, and Headless, built in two flavors from one crate:
//!
//! - **Static (default, single binary)**: `libcuju_host.a` (`cuju_host.lib` on Windows) is linked
//!   directly into the Clever native executable by `cuju build` / `cuju dev --headless`, so the
//!   shipped app is one self-contained file with no runtime `dlopen` of a host library.
//! - **Dynamic (hot reload / platform packages)**: `libcuju_host.so` / `libcuju_host.dylib` /
//!   `cuju_host.dll`, loaded at runtime by the `cuju-host-bridge` staticlib for interactive
//!   `cuju dev` hot reload and for platform packages that still bundle the dynamic host.
//!
//! All artifact filenames come from `cuju_host_abi` (`host_static_library_name_for_os`,
//! `host_library_name_for_os`, `host_bridge_library_name_for_os`).
//!
//! Exports the capability-safe C ABI (`cuju_host_open`, `cuju_host_load_state_len`,
//! `cuju_host_load_state`, `cuju_host_save_state`, `cuju_host_poll_len`,
//! `cuju_host_poll_read`, `cuju_host_present`, `cuju_host_close`) consumed by
//! `cuju/src/app/host.clvr`, either directly (static) or via `cuju-host-bridge` (dynamic).
//!
//! Zero `winit`, zero `wgpu`, zero X11/XCB, and zero runtime `naga`.

mod env_overrides;
mod ffi;
mod native;
mod reload;
mod runner;
mod session;

#[cfg(test)]
mod dependency_feature_guard;
#[cfg(test)]
mod tests;

pub use cuju_host_abi::{CUJU_HOST_ERR, CUJU_HOST_RELOAD};
pub use cuju_platform::{
    CUJU_HOST_CONFIG_MAGIC, CUJU_HOST_CONFIG_VERSION, HostAppConfig, decode_host_app_config,
    encode_host_app_config,
};
pub use ffi::{
    cuju_host_close, cuju_host_load_state, cuju_host_load_state_len, cuju_host_open,
    cuju_host_poll_len, cuju_host_poll_read, cuju_host_present, cuju_host_save_state,
};
pub use reload::{is_reload_requested, reset_reload_for_test, trigger_reload_for_test};

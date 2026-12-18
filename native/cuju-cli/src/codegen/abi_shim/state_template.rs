//! Template of `.cuju/abi_shim/src/state.clvr`: retained-state serialization (delegated to CleverLang).

/// Renders the state serialization module `.cuju/abi_shim/src/state.clvr` (zero trap sites under
/// `clever checks --input`, supporting both `SNAPSHOT` hot-reload and `FULL` inter-frame codecs).
pub fn render_abi_shim_state_clvr(app_package: &str) -> String {
    crate::clever_ffi::render_abi_shim_state_clvr(app_package)
}

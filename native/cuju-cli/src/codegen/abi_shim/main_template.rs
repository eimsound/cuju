//! Template of `.cuju/abi_shim/src/main.clvr`: the exported Cuju host ABI (delegated to CleverLang).

use crate::manifest::ResolvedAppConfig;

/// Renders the Clever source code for `.cuju/abi_shim/src/main.clvr` using default dimensions.
///
/// Thin ABI entrypoint delegating state serialization to `state.clvr`, `RENDER_FLAG_*` handling
/// to `uiStepFast`, and strict `ADR-005` 64-byte `FrameHeader` layout.
pub fn render_abi_shim_clvr(app_package: &str, app_title: &str) -> String {
    crate::clever_ffi::render_abi_shim_clvr(app_package, app_title)
}

/// Renders `.cuju/abi_shim/src/main.clvr` with title and default viewport dimensions derived
/// from [`ResolvedAppConfig`].
pub fn render_abi_shim_clvr_with_config(app_package: &str, config: &ResolvedAppConfig) -> String {
    crate::clever_ffi::render_abi_shim_clvr_with_config(app_package, config)
}

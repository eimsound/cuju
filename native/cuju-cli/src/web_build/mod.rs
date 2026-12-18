//! Deterministic Clever Wasm32 compilation, content-hashed static Web bundle assembly,
//! `cuju doctor` Web toolchain diagnostics, and zero-dependency HTTP/1.1 dev server
//! (`cuju build --target web` / `cuju dev --target web`).

mod assets;
mod bundle;
mod compile;
mod dev_server;
mod doctor;
mod entry_detect;
mod module_graph;
mod page;
#[cfg(test)]
mod tests;
mod toolchain;

pub use crate::locale::is_rtl_locale;
pub(crate) use assets::EmittedWebAsset;
#[cfg(test)]
pub(crate) use assets::{
    emit_hashed_web_assets, encode_url_path_segments, render_fonts_css,
    render_web_assets_manifest_json, resolve_web_favicon,
};
pub use bundle::{WebBuildSummary, build_web_bundle, short_hash};
pub use compile::{
    DEFAULT_WASM_STACK_SIZE, MAX_WASM_STACK_SIZE, WasmCDirectives, compile_clever_to_wasm,
    scan_wasm_c_directives,
};
pub(crate) use dev_server::HttpPathError;
#[cfg(test)]
pub(crate) use dev_server::{
    MAX_HTTP_HEADER_BYTES, MAX_HTTP_REQUEST_LINE_BYTES, handle_http_connection,
    resolve_static_request_path, serve_http_loop,
};
pub use dev_server::{WebDevSummary, mime_type_for_path, run_dev_web};
pub use doctor::probe_web_doctor_checks;
pub use entry_detect::is_direct_abi_source;
#[cfg(test)]
pub(crate) use module_graph::extract_relative_esm_specifiers;
pub use module_graph::{WEB_RUNTIME_ENTRY, discover_web_runtime_modules};
#[cfg(test)]
pub(crate) use page::{
    escape_css_str, escape_json_str, render_bootstrap_js, render_index_html_from_config,
};
pub use toolchain::{find_wasm_clang, find_wasm_ld, find_web_runtime_dir};

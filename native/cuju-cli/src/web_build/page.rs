//! Generated `bootstrap.js` and mobile-hardened `index.html` (viewport-fit=cover, PWA/iOS web-app
//! meta tags, `--cuju-safe-area-inset-*` CSS variables, `overscroll-behavior: none`, `100dvh`),
//! plus HTML/JSON/CSS escaping (delegated to CleverLang in `clever/src/web_page.clvr`).

#[cfg(test)]
use crate::manifest::CujuManifest;
use crate::manifest::ResolvedAppConfig;

pub(super) fn render_bootstrap_js_from_config(
    wasm_filename: &str,
    runtime_hash: &str,
    config: &ResolvedAppConfig,
    dev_mode: bool,
) -> String {
    crate::clever_ffi::render_bootstrap_js_from_config(
        wasm_filename,
        runtime_hash,
        config,
        dev_mode,
    )
}

pub(crate) fn render_index_html_from_config(
    config: &ResolvedAppConfig,
    bootstrap_filename: &str,
    fonts_css_filename: Option<&str>,
    icon_href: Option<&(String, &'static str)>,
) -> String {
    crate::clever_ffi::render_index_html_from_config(
        config,
        bootstrap_filename,
        fonts_css_filename,
        icon_href,
    )
}

#[cfg(test)]
pub(crate) fn render_bootstrap_js(
    wasm_filename: &str,
    runtime_hash: &str,
    manifest: &CujuManifest,
    locale: &str,
    direction: &str,
    dev_mode: bool,
) -> String {
    crate::clever_ffi::render_bootstrap_js(
        wasm_filename,
        runtime_hash,
        manifest,
        locale,
        direction,
        dev_mode,
    )
}

#[cfg(test)]
pub(crate) fn escape_json_str(text: &str) -> String {
    crate::clever_ffi::escape_web_json_str(text)
}

#[cfg(test)]
pub(crate) fn escape_css_str(text: &str) -> String {
    crate::clever_ffi::escape_css_str(text)
}

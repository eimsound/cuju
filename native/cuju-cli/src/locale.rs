//! Locale helpers shared by `manifest` and `web_build` (delegated to CleverLang).

/// Detects RTL locales aligned with `clever-i18n/runtime/src/locale.clvr`.
pub fn is_rtl_locale(locale: &str) -> bool {
    crate::clever_ffi::is_rtl_locale(locale)
}

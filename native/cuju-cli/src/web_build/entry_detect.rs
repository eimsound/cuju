//! Direct-ABI vs pure-Clever `App` detection of a web entry source (delegated to CleverLang).

/// Returns `true` when `source` directly exports the Cuju host ABI (`export fun cuju_init` and
/// `export fun cuju_step`), ignoring comments and string literals.
pub fn is_direct_abi_source(source: &str) -> bool {
    crate::clever_ffi::is_direct_abi_source(source)
}

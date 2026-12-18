//! Detection of a top-level `fun main` in Clever source (delegated to CleverLang).

/// Returns `true` when `source` defines a top-level Clever `fun main(` entry point
/// (ignoring line/block comments, string literals, triple-quoted strings, and char literals).
pub fn project_has_clever_main(source: &str) -> bool {
    crate::clever_ffi::project_has_clever_main(source)
}

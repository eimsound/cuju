//! Confined static request path resolution with SPA fallback, and MIME types.
//! Pure path decoding, traversal guard, and MIME classification are delegated to CleverLang;
//! thin Rust handles OS canonicalization and filesystem confinement.

use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HttpPathError {
    BadRequest,
    Forbidden,
    NotFound,
}

/// Resolves an HTTP request target inside `canonical_root` with strict traversal rejection and
/// SPA fallback to `index.html` for extensionless routes.
pub(crate) fn resolve_static_request_path(
    canonical_root: &Path,
    raw_target: &str,
) -> Result<PathBuf, HttpPathError> {
    let sanitized = crate::clever_ffi::sanitize_http_request_path(raw_target)?;
    if sanitized.is_index {
        return resolve_confined_file(canonical_root, Path::new("index.html"));
    }

    let relative_path = PathBuf::from(&sanitized.relative_path);
    if relative_path.as_os_str().is_empty() {
        return resolve_confined_file(canonical_root, Path::new("index.html"));
    }
    for component in relative_path.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(HttpPathError::Forbidden);
        }
    }

    match resolve_confined_file(canonical_root, &relative_path) {
        Ok(found) => Ok(found),
        Err(HttpPathError::NotFound) if !sanitized.has_extension => {
            // SPA History deep-link fallback for extensionless routes
            resolve_confined_file(canonical_root, Path::new("index.html"))
        }
        Err(error) => Err(error),
    }
}

fn resolve_confined_file(
    canonical_root: &Path,
    relative_path: &Path,
) -> Result<PathBuf, HttpPathError> {
    let candidate = canonical_root.join(relative_path);
    if !candidate.exists() {
        return Err(HttpPathError::NotFound);
    }
    let canonical = fs::canonicalize(&candidate).map_err(|_| HttpPathError::NotFound)?;
    if !canonical.starts_with(canonical_root) {
        return Err(HttpPathError::Forbidden);
    }
    if canonical.is_dir() {
        let nested_index = canonical.join("index.html");
        if nested_index.is_file() {
            let canonical_index =
                fs::canonicalize(&nested_index).map_err(|_| HttpPathError::NotFound)?;
            if canonical_index.starts_with(canonical_root) && canonical_index.is_file() {
                return Ok(canonical_index);
            }
            return Err(HttpPathError::Forbidden);
        }
        return Err(HttpPathError::NotFound);
    }
    if !canonical.is_file() {
        return Err(HttpPathError::Forbidden);
    }
    Ok(canonical)
}

/// Returns the appropriate HTTP `Content-Type` header for a static web asset path.
pub fn mime_type_for_path(path: &Path) -> &'static str {
    crate::clever_ffi::mime_type_for_path(path)
}

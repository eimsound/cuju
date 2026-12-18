//! Sandboxed file effect paths: traversal and symlink escape rejection.

use std::fs;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

pub(super) fn resolve_file_path(
    raw_path: &str,
    sandbox_root: Option<&Path>,
    for_write: bool,
) -> Result<PathBuf, String> {
    if raw_path.is_empty() || raw_path.contains('\0') {
        return Err(String::from("file path must be non-empty without NUL bytes"));
    }
    let Some(root) = sandbox_root else {
        return Ok(PathBuf::from(raw_path));
    };

    if raw_path.contains('\\') {
        return Err(format!(
            "backslash forbidden inside sandboxed file path: {raw_path:?}"
        ));
    }

    let requested_path = Path::new(raw_path);
    if requested_path.is_absolute() {
        return Err(format!(
            "absolute file path forbidden inside sandbox: {raw_path:?}"
        ));
    }

    let mut components: Vec<&OsStr> = Vec::new();
    for component in requested_path.components() {
        match component {
            Component::Normal(segment) => components.push(segment),
            _ => {
                return Err(format!(
                    "path traversal component forbidden inside sandbox: {raw_path:?}"
                ));
            }
        }
    }
    if components.is_empty() {
        return Err(format!(
            "empty relative file path inside sandbox: {raw_path:?}"
        ));
    }

    let canonical_root = fs::canonicalize(root)
        .map_err(|error| format!("sandbox root {} unavailable: {error}", root.display()))?;

    let mut current = canonical_root.clone();
    for (index, component) in components.iter().enumerate() {
        let is_last = index + 1 == components.len();
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    if is_last && for_write {
                        return Err(format!(
                            "write target must not be a symlink inside sandbox: {raw_path:?}"
                        ));
                    }
                    let canonical = fs::canonicalize(&current).map_err(|error| {
                        format!(
                            "dangling or unresolvable symlink forbidden inside sandbox ({raw_path:?}): {error}"
                        )
                    })?;
                    if !canonical.starts_with(&canonical_root) {
                        return Err(format!("path escapes sandbox via symlink: {raw_path:?}"));
                    }
                    current = canonical;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // This component does not exist (not even as a dangling symlink via lstat).
                // Append any remaining normal components cleanly inside `canonical_root`.
                for rest in &components[index + 1..] {
                    current.push(rest);
                }
                return Ok(current);
            }
            Err(error) => {
                return Err(format!(
                    "failed to inspect sandbox path {raw_path:?}: {error}"
                ));
            }
        }
    }

    Ok(current)
}

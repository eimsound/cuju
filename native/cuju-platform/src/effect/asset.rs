//! Asset source contract, metadata, and stable asset IDs shared with Clever core.

use std::fmt;
use std::path::{Component, Path};

/// Errors returned by [`AssetSource`] and asset caches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetError {
    /// Logical asset path was rejected (empty, absolute, or path traversal like `..`).
    InvalidPath(String),
    /// Asset does not exist in the underlying source.
    NotFound(String),
    /// Underlying I/O error while reading asset bytes.
    Io(String),
}

impl fmt::Display for AssetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath(message) => write!(formatter, "invalid asset path: {message}"),
            Self::NotFound(path) => write!(formatter, "asset not found: {path}"),
            Self::Io(message) => write!(formatter, "asset I/O error: {message}"),
        }
    }
}

impl std::error::Error for AssetError {}

/// Typed asset classification matching `ASSET_KIND_*` in `src/app/platform/assets.clvr`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AssetKind {
    Image = 1,
    Svg = 2,
    Font = 3,
    #[default]
    Raw = 4,
}

impl AssetKind {
    /// Infers [`AssetKind`] from a logical path's file extension.
    pub fn from_logical_path(path: &str) -> Self {
        match crate::clever_ffi::asset_kind_from_path(path) {
            1 => Self::Image,
            2 => Self::Svg,
            3 => Self::Font,
            _ => Self::Raw,
        }
    }
}

/// Metadata tracked for an asset entry in an asset cache or manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetMetadata {
    pub asset_id: u32,
    pub kind: AssetKind,
    pub logical_path: String,
    pub content_hash: u64,
    pub byte_length: usize,
}

/// Cache telemetry for byte-budgeted LRU asset caches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssetCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub cached_entries: usize,
    pub cached_bytes: usize,
    pub budget_bytes: usize,
}

/// OS-independent source of logical asset bytes (directory dev loader or embedded release pack).
pub trait AssetSource {
    /// Loads the raw bytes for `logical_path`.
    fn load_bytes(&self, logical_path: &str) -> Result<Vec<u8>, AssetError>;
}

impl<S: AssetSource + ?Sized> AssetSource for Box<S> {
    fn load_bytes(&self, logical_path: &str) -> Result<Vec<u8>, AssetError> {
        (**self).load_bytes(logical_path)
    }
}

/// Deterministic 64-bit FNV-1a hash helper (delegated to CleverLang).
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    crate::clever_ffi::fnv1a64(bytes)
}

/// Deterministic non-zero `u32` asset ID derived from a logical asset path,
/// matching `assetIdFromPath` in `src/app/platform/assets.clvr` bit-for-bit
/// (delegated to CleverLang).
pub fn asset_id_from_path(logical_path: &str) -> u32 {
    crate::clever_ffi::asset_id_from_path(logical_path)
}

/// Validates a logical asset path, rejecting empty paths, absolute paths, backslashes, NUL bytes,
/// drive prefixes, and `.` / `..` traversal segments.
pub fn validate_logical_asset_path(logical_path: &str) -> Result<&str, AssetError> {
    match crate::clever_ffi::validate_asset_path(logical_path.as_bytes()) {
        Ok(0) => {}
        Ok(1) => {
            return Err(AssetError::InvalidPath(String::from(
                "asset path must not be empty",
            )));
        }
        Ok(2) => {
            return Err(AssetError::InvalidPath(format!(
                "asset path contains forbidden characters: {logical_path:?}"
            )));
        }
        Ok(3) => {
            return Err(AssetError::InvalidPath(format!(
                "absolute asset path is forbidden: {logical_path:?}"
            )));
        }
        Ok(4) => {
            return Err(AssetError::InvalidPath(format!(
                "path traversal or empty segment in asset path: {logical_path:?}"
            )));
        }
        Ok(5) => {
            return Err(AssetError::InvalidPath(format!(
                "drive or scheme prefix forbidden in asset path: {logical_path:?}"
            )));
        }
        Ok(other) => {
            return Err(AssetError::InvalidPath(format!(
                "unexpected asset path validation code {other}: {logical_path:?}"
            )));
        }
        Err(code) => {
            return Err(AssetError::InvalidPath(format!(
                "clever asset path validator trapped (code {code}): {logical_path:?}"
            )));
        }
    }
    let path = Path::new(logical_path);
    for component in path.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(AssetError::InvalidPath(format!(
                "non-normal path component in asset path: {logical_path:?}"
            )));
        }
    }
    Ok(logical_path)
}

//! Logical asset loaders (`DirAssetSource`, `EmbeddedAssetSource`) and byte-budgeted LRU
//! [`AssetManager`].

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cuju_platform::{
    AssetCacheStats, AssetError, AssetKind, AssetMetadata, AssetSource, asset_id_from_path,
    fnv1a64,
};

pub use cuju_platform::validate_logical_asset_path;

/// Default byte budget for [`AssetManager`] LRU cache (32 MiB).
pub const DEFAULT_ASSET_CACHE_BUDGET_BYTES: usize = 32 * 1024 * 1024;

/// Development filesystem asset loader reading from a rooted `assets/` directory with strict
/// path-traversal and symlink-escape protection.
#[derive(Clone, Debug)]
pub struct DirAssetSource {
    root: PathBuf,
}

impl DirAssetSource {
    /// Creates a directory-backed asset source rooted at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Returns the configured assets root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl AssetSource for DirAssetSource {
    fn load_bytes(&self, logical_path: &str) -> Result<Vec<u8>, AssetError> {
        let clean = validate_logical_asset_path(logical_path)?;
        let candidate = self.root.join(clean);

        // Verify symlink containment when root exists on disk.
        let canonical_root = fs::canonicalize(&self.root).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                AssetError::NotFound(clean.to_owned())
            } else {
                AssetError::Io(format!(
                    "failed to resolve asset root {}: {error}",
                    self.root.display()
                ))
            }
        })?;

        let canonical_target = fs::canonicalize(&candidate).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                AssetError::NotFound(clean.to_owned())
            } else {
                AssetError::Io(format!(
                    "failed to resolve asset {}: {error}",
                    candidate.display()
                ))
            }
        })?;

        if !canonical_target.starts_with(&canonical_root) {
            return Err(AssetError::InvalidPath(format!(
                "asset path escapes assets root: {logical_path:?}"
            )));
        }

        fs::read(&canonical_target).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                AssetError::NotFound(clean.to_owned())
            } else {
                AssetError::Io(format!(
                    "failed to read asset {}: {error}",
                    canonical_target.display()
                ))
            }
        })
    }
}

/// Release/embedded asset source backed by static slices or an owned `BTreeMap` for single-binary
/// builds without filesystem dependencies.
#[derive(Clone, Debug, Default)]
pub struct EmbeddedAssetSource {
    entries: BTreeMap<String, Vec<u8>>,
}

impl EmbeddedAssetSource {
    /// Creates an empty embedded asset map.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an [`EmbeddedAssetSource`] from static `(logical_path, bytes)` pairs.
    pub fn from_static(items: &[(&'static str, &'static [u8])]) -> Result<Self, AssetError> {
        let mut source = Self::new();
        for &(path, bytes) in items {
            source.insert(path, bytes.to_vec())?;
        }
        Ok(source)
    }

    /// Inserts or replaces an embedded asset entry after validating `logical_path`.
    pub fn insert(
        &mut self,
        logical_path: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Result<(), AssetError> {
        let path = logical_path.into();
        validate_logical_asset_path(&path)?;
        self.entries.insert(path, bytes);
        Ok(())
    }

    /// Returns the number of embedded assets.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no embedded assets are registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl AssetSource for EmbeddedAssetSource {
    fn load_bytes(&self, logical_path: &str) -> Result<Vec<u8>, AssetError> {
        let clean = validate_logical_asset_path(logical_path)?;
        self.entries
            .get(clean)
            .cloned()
            .ok_or_else(|| AssetError::NotFound(clean.to_owned()))
    }
}

struct CachedAsset {
    bytes: Arc<[u8]>,
    metadata: AssetMetadata,
    last_used_sequence: u64,
}

/// Combines any [`AssetSource`] with a byte-budgeted LRU cache and hit/miss/eviction telemetry.
pub struct AssetManager<S: AssetSource = Box<dyn AssetSource + Send + Sync>> {
    source: S,
    budget_bytes: usize,
    cached_bytes: usize,
    access_sequence: u64,
    entries: HashMap<String, CachedAsset>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl<S: AssetSource> AssetManager<S> {
    /// Creates a new [`AssetManager`] with the given [`AssetSource`] and byte `budget_bytes`
    /// (`0` disables caching and passes through every load).
    pub fn new(source: S, budget_bytes: usize) -> Self {
        Self {
            source,
            budget_bytes,
            cached_bytes: 0,
            access_sequence: 0,
            entries: HashMap::new(),
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    /// Returns a reference to the underlying [`AssetSource`].
    pub fn source(&self) -> &S {
        &self.source
    }

    /// Loads `logical_path` from the LRU cache on hit, or from `source` on miss and caches it
    /// if its byte length fits within `budget_bytes`.
    pub fn get_or_load(&mut self, logical_path: &str) -> Result<Arc<[u8]>, AssetError> {
        let clean = validate_logical_asset_path(logical_path)?;
        if let Some(entry) = self.entries.get_mut(clean) {
            self.access_sequence = self.access_sequence.saturating_add(1);
            entry.last_used_sequence = self.access_sequence;
            self.hits = self.hits.saturating_add(1);
            return Ok(Arc::clone(&entry.bytes));
        }

        self.misses = self.misses.saturating_add(1);
        let raw = self.source.load_bytes(clean)?;
        let byte_length = raw.len();
        let shared: Arc<[u8]> = Arc::from(raw);

        if self.budget_bytes > 0 && byte_length <= self.budget_bytes {
            let target = self.budget_bytes - byte_length;
            self.evict_to_budget(target);

            self.access_sequence = self.access_sequence.saturating_add(1);
            let metadata = AssetMetadata {
                asset_id: asset_id_from_path(clean),
                kind: AssetKind::from_logical_path(clean),
                logical_path: clean.to_owned(),
                content_hash: fnv1a64(&shared),
                byte_length,
            };
            self.entries.insert(
                clean.to_owned(),
                CachedAsset {
                    bytes: Arc::clone(&shared),
                    metadata,
                    last_used_sequence: self.access_sequence,
                },
            );
            self.cached_bytes = self.cached_bytes.saturating_add(byte_length);
        }

        Ok(shared)
    }

    /// Returns metadata for a currently cached asset, if present.
    pub fn metadata(&self, logical_path: &str) -> Option<&AssetMetadata> {
        self.entries.get(logical_path).map(|entry| &entry.metadata)
    }

    /// Invalidates a single cached asset (e.g. on dev hot-reload file change).
    /// Returns `true` if the entry was cached.
    pub fn invalidate(&mut self, logical_path: &str) -> bool {
        if let Some(removed) = self.entries.remove(logical_path) {
            self.cached_bytes = self
                .cached_bytes
                .saturating_sub(removed.metadata.byte_length);
            true
        } else {
            false
        }
    }

    /// Evicts least-recently-used entries until `cached_bytes <= target_bytes` (or clears all
    /// cached entries, including 0-byte entries, when `target_bytes == 0`).
    /// Returns the number of entries evicted.
    pub fn evict_to_budget(&mut self, target_bytes: usize) -> usize {
        if target_bytes == 0 {
            let evicted_now = self.entries.len();
            self.entries.clear();
            self.cached_bytes = 0;
            self.evictions = self.evictions.saturating_add(evicted_now as u64);
            return evicted_now;
        }
        let mut evicted_now = 0usize;
        while self.cached_bytes > target_bytes && !self.entries.is_empty() {
            let Some(least_recently_used_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used_sequence)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&least_recently_used_key) {
                self.cached_bytes = self
                    .cached_bytes
                    .saturating_sub(removed.metadata.byte_length);
                self.evictions = self.evictions.saturating_add(1);
                evicted_now += 1;
            }
        }
        evicted_now
    }

    /// Updates the maximum cache byte budget and immediately evicts excess LRU entries.
    pub fn set_budget_bytes(&mut self, budget_bytes: usize) {
        self.budget_bytes = budget_bytes;
        self.evict_to_budget(budget_bytes);
    }

    /// Returns a snapshot of cache hit/miss/eviction counters and memory footprint.
    pub fn stats(&self) -> AssetCacheStats {
        AssetCacheStats {
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
            cached_entries: self.entries.len(),
            cached_bytes: self.cached_bytes,
            budget_bytes: self.budget_bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_assets_dir(label: &str) -> PathBuf {
        let nanoseconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let directory = env::temp_dir().join(format!(
            "cuju_assets_{label}_{}_{nanoseconds}",
            std::process::id()
        ));
        fs::create_dir_all(directory.join("icons")).expect("create assets dir");
        directory
    }

    #[test]
    fn dir_asset_source_loads_files_and_blocks_path_traversal() {
        let root = temp_assets_dir("traversal");
        let svg_bytes = b"<svg xmlns='http://www.w3.org/2000/svg'/>";
        fs::write(root.join("icons/logo.svg"), svg_bytes).expect("write asset");

        let source = DirAssetSource::new(&root);
        assert_eq!(source.load_bytes("icons/logo.svg").unwrap(), svg_bytes);

        // Missing file -> NotFound
        assert!(matches!(
            source.load_bytes("icons/missing.png"),
            Err(AssetError::NotFound(_))
        ));

        // Traversal & absolute paths -> InvalidPath
        for invalid_path in [
            "",
            "/etc/passwd",
            "../secret.txt",
            "icons/../../etc/passwd",
            "icons/./logo.svg",
            "icons//logo.svg",
            "icons\\logo.svg",
            "C:secret.txt",
        ] {
            assert!(
                matches!(
                    source.load_bytes(invalid_path),
                    Err(AssetError::InvalidPath(_))
                ),
                "expected InvalidPath for {invalid_path:?}"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn asset_manager_lru_eviction_invalidation_and_embedded_source() {
        let source = EmbeddedAssetSource::from_static(&[
            ("a.bin", b"1111"),     // 4 bytes
            ("b.png", b"222222"),   // 6 bytes
            ("c.svg", b"333333"),   // 6 bytes
            ("huge.raw", b"0123456789ABCDEF"), // 16 bytes > budget 10
        ])
        .expect("embedded source");

        let mut manager = AssetManager::new(source, 10);

        // Miss -> loads & caches a.bin (4/10)
        assert_eq!(manager.get_or_load("a.bin").unwrap().as_ref(), b"1111");
        assert_eq!(manager.metadata("a.bin").unwrap().kind, AssetKind::Raw);
        // Miss -> loads & caches b.png (10/10)
        assert_eq!(manager.get_or_load("b.png").unwrap().as_ref(), b"222222");
        assert_eq!(manager.metadata("b.png").unwrap().kind, AssetKind::Image);

        // Hit a.bin -> promotes a.bin so b.png becomes LRU
        assert_eq!(manager.get_or_load("a.bin").unwrap().as_ref(), b"1111");
        let first_statistics = manager.stats();
        assert_eq!(
            (
                first_statistics.hits,
                first_statistics.misses,
                first_statistics.evictions,
                first_statistics.cached_bytes,
            ),
            (1, 2, 0, 10)
        );

        // Miss c.svg (6 bytes) -> evicts LRU b.png (6 bytes), keeping a.bin (4) + c.svg (6) = 10
        assert_eq!(manager.get_or_load("c.svg").unwrap().as_ref(), b"333333");
        assert_eq!(manager.metadata("c.svg").unwrap().kind, AssetKind::Svg);
        assert!(manager.metadata("b.png").is_none());
        assert!(manager.metadata("a.bin").is_some());
        let second_statistics = manager.stats();
        assert_eq!(
            (
                second_statistics.hits,
                second_statistics.misses,
                second_statistics.evictions,
                second_statistics.cached_bytes,
            ),
            (1, 3, 1, 10)
        );

        // Asset larger than total budget loads cleanly without corrupting cache
        assert_eq!(
            manager.get_or_load("huge.raw").unwrap().as_ref(),
            b"0123456789ABCDEF"
        );
        assert!(manager.metadata("huge.raw").is_none());
        assert_eq!(manager.stats().cached_bytes, 10);

        // Explicit invalidate & evict_to_budget
        assert!(manager.invalidate("a.bin"));
        assert!(!manager.invalidate("a.bin"));
        assert_eq!(manager.stats().cached_bytes, 6);
        assert_eq!(manager.evict_to_budget(0), 1);
        assert_eq!(manager.stats().cached_entries, 0);
    }

    #[test]
    fn asset_manager_evict_to_budget_zero_clears_zero_byte_entries() {
        let source = EmbeddedAssetSource::from_static(&[("empty.raw", b""), ("small.raw", b"ab")])
            .expect("embedded source");
        let mut manager = AssetManager::new(source, 16);

        assert_eq!(manager.get_or_load("empty.raw").unwrap().as_ref(), b"");
        assert_eq!(manager.stats().cached_entries, 1);
        assert_eq!(manager.stats().cached_bytes, 0);

        // `evict_to_budget(0)` must evict even 0-byte entries cleanly.
        assert_eq!(manager.evict_to_budget(0), 1);
        assert_eq!(manager.stats().cached_entries, 0);
        assert_eq!(manager.stats().evictions, 1);

        // `set_budget_bytes(0)` must also evict both 0-byte and non-empty cached entries.
        assert_eq!(manager.get_or_load("empty.raw").unwrap().as_ref(), b"");
        assert_eq!(manager.get_or_load("small.raw").unwrap().as_ref(), b"ab");
        assert_eq!(manager.stats().cached_entries, 2);
        manager.set_budget_bytes(0);
        assert_eq!(manager.stats().cached_entries, 0);
        assert_eq!(manager.stats().cached_bytes, 0);
        assert_eq!(manager.stats().evictions, 3);
    }

    #[cfg(unix)]
    #[test]
    fn dir_asset_source_blocks_symlink_escapes() {
        use std::os::unix::fs::symlink;

        let root = temp_assets_dir("symlink_escape");
        let outside = temp_assets_dir("symlink_outside");
        let secret_file = outside.join("secret.txt");
        fs::write(&secret_file, b"top-secret").expect("write outside secret");

        // Direct file symlink pointing outside root
        symlink(&secret_file, root.join("icons/leak.txt")).expect("create file symlink");
        // Directory symlink pointing outside root
        symlink(&outside, root.join("escape_dir")).expect("create dir symlink");

        let source = DirAssetSource::new(&root);
        assert!(matches!(
            source.load_bytes("icons/leak.txt"),
            Err(AssetError::InvalidPath(_))
        ));
        assert!(matches!(
            source.load_bytes("escape_dir/secret.txt"),
            Err(AssetError::InvalidPath(_))
        ));

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}

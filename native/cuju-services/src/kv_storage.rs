//! Lightweight deterministic in-memory and atomic-file KV storage (`KvStorage`).

use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use cuju_platform::{KvStorage, StorageError};

use crate::clever_ffi;

/// Binary magic header for [`FileKvStorage`] (`"CJKV"`).
pub const KV_FILE_MAGIC: u32 = 0x564B_4A43;

/// Binary format version for [`FileKvStorage`].
pub const KV_FILE_VERSION: u32 = 1;

/// Maximum number of entries allowed when decoding a persisted KV file.
pub const KV_MAX_ENTRIES: u32 = 65_536;

/// Maximum allowed single key length in bytes.
pub const KV_MAX_KEY_BYTES: usize = 4096;

static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

fn validate_key(key: &str) -> Result<(), StorageError> {
    match clever_ffi::kv_validate_key(key.as_bytes()) {
        Ok(0) => Ok(()),
        Ok(1) => Err(StorageError::InvalidKey(String::from(
            "storage key must not be empty",
        ))),
        Ok(2) => Err(StorageError::InvalidKey(format!(
            "storage key length {} exceeds limit {}",
            key.len(),
            KV_MAX_KEY_BYTES
        ))),
        Ok(other) => Err(StorageError::Backend(format!(
            "unexpected Clever key validation code: {other}"
        ))),
        Err(code) => Err(StorageError::Backend(format!(
            "Clever key validator trapped (code {code})"
        ))),
    }
}

/// Deterministic in-memory [`KvStorage`] backed by a sorted `BTreeMap`.
///
/// Suitable for headless tests, ephemeral sessions, and mock effect executors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryKvStorage {
    entries: BTreeMap<String, Vec<u8>>,
}

impl MemoryKvStorage {
    /// Creates an empty in-memory KV store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of stored key-value entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no keys are stored.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Removes all entries from the store.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

impl KvStorage for MemoryKvStorage {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        validate_key(key)?;
        Ok(self.entries.get(key).cloned())
    }

    fn set(&mut self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        validate_key(key)?;
        self.entries.insert(key.to_owned(), value.to_vec());
        Ok(())
    }

    fn remove(&mut self, key: &str) -> Result<bool, StorageError> {
        validate_key(key)?;
        Ok(self.entries.remove(key).is_some())
    }

    fn keys(&self) -> Vec<String> {
        self.entries.keys().cloned().collect()
    }
}

/// Environment variables consulted when resolving platform application data directories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppDataDirectoryEnvironment {
    pub xdg_data_home: Option<String>,
    pub home: Option<String>,
    pub appdata: Option<String>,
    pub localappdata: Option<String>,
}

impl AppDataDirectoryEnvironment {
    /// Captures the relevant environment variables from the current process.
    pub fn current() -> Self {
        Self {
            xdg_data_home: env::var("XDG_DATA_HOME").ok(),
            home: env::var("HOME").ok(),
            appdata: env::var("APPDATA").ok(),
            localappdata: env::var("LOCALAPPDATA").ok(),
        }
    }
}

fn non_empty_value(candidate: Option<&str>) -> Option<&str> {
    candidate.filter(|value| !value.trim().is_empty())
}

/// Resolves the writable base application data directory for `target_os` from explicit
/// environment values.
///
/// Resolution order per platform:
/// - `"linux"`: `XDG_DATA_HOME`, else `$HOME/.local/share`.
/// - `"macos"` / `"ios"`: `$HOME/Library/Application Support`.
/// - `"windows"`: `%APPDATA%`, else `%LOCALAPPDATA%`.
/// - `"android"`: always returns `Err` because Android hosts must explicitly supply
///   `Context.getFilesDir()` via [`FileKvStorage::for_app_in`].
pub fn resolve_app_data_dir_for_os(
    target_os: &str,
    environment: &AppDataDirectoryEnvironment,
) -> Result<PathBuf, StorageError> {
    match target_os {
        "linux" => {
            if let Some(xdg) = non_empty_value(environment.xdg_data_home.as_deref()) {
                Ok(PathBuf::from(xdg))
            } else if let Some(home) = non_empty_value(environment.home.as_deref()) {
                Ok(PathBuf::from(home).join(".local").join("share"))
            } else {
                Err(StorageError::Backend(String::from(
                    "unable to resolve Linux application data directory: neither XDG_DATA_HOME nor HOME is set; supply an explicit directory via FileKvStorage::for_app_in",
                )))
            }
        }
        "macos" | "ios" => {
            if let Some(home) = non_empty_value(environment.home.as_deref()) {
                Ok(PathBuf::from(home)
                    .join("Library")
                    .join("Application Support"))
            } else {
                Err(StorageError::Backend(format!(
                    "unable to resolve {target_os} application data directory: HOME is not set; supply an explicit directory via FileKvStorage::for_app_in"
                )))
            }
        }
        "windows" => {
            if let Some(appdata) = non_empty_value(environment.appdata.as_deref()) {
                Ok(PathBuf::from(appdata))
            } else if let Some(localappdata) = non_empty_value(environment.localappdata.as_deref())
            {
                Ok(PathBuf::from(localappdata))
            } else {
                Err(StorageError::Backend(String::from(
                    "unable to resolve Windows application data directory: neither APPDATA nor LOCALAPPDATA is set; supply an explicit directory via FileKvStorage::for_app_in",
                )))
            }
        }
        "android" => Err(StorageError::Backend(String::from(
            "Android hosts must explicitly supply Context.getFilesDir() via FileKvStorage::for_app_in",
        ))),
        other => Err(StorageError::Backend(format!(
            "unsupported target OS {other:?} for implicit application data directory resolution; supply an explicit directory via FileKvStorage::for_app_in"
        ))),
    }
}

/// Resolves `<base_directory>/<application_id>/kv.bin` after validating `base_directory` and
/// `application_id`.
pub fn app_kv_storage_path_in_directory(
    base_directory: &Path,
    application_id: &str,
) -> Result<PathBuf, StorageError> {
    if base_directory.as_os_str().is_empty() {
        return Err(StorageError::Io(String::from(
            "application data base directory must not be empty",
        )));
    }
    let sanitized = validate_app_id(application_id)?;
    Ok(base_directory.join(sanitized).join("kv.bin"))
}

/// Resolves `<app_data_dir>/<application_id>/kv.bin` for `target_os` from explicit environment values.
pub fn app_kv_storage_path_for_os(
    target_os: &str,
    application_id: &str,
    environment: &AppDataDirectoryEnvironment,
) -> Result<PathBuf, StorageError> {
    let _ = validate_app_id(application_id)?;
    let base_directory = resolve_app_data_dir_for_os(target_os, environment)?;
    app_kv_storage_path_in_directory(&base_directory, application_id)
}

/// Resolves the current platform's application data KV storage path `<app_data_dir>/<application_id>/kv.bin`.
pub fn app_kv_storage_path(application_id: &str) -> Result<PathBuf, StorageError> {
    app_kv_storage_path_for_os(
        env::consts::OS,
        application_id,
        &AppDataDirectoryEnvironment::current(),
    )
}

/// Resolves the XDG data file path `${XDG_DATA_HOME:-$HOME/.local/share}/<application_id>/kv.bin`.
pub fn xdg_kv_storage_path(application_id: &str) -> Result<PathBuf, StorageError> {
    app_kv_storage_path_for_os(
        "linux",
        application_id,
        &AppDataDirectoryEnvironment::current(),
    )
}

fn validate_app_id(app_id: &str) -> Result<&str, StorageError> {
    let trimmed = app_id.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.contains("..")
    {
        return Err(StorageError::InvalidKey(format!(
            "invalid app_id for storage path: {app_id:?}"
        )));
    }
    Ok(trimmed)
}

/// Atomic-write binary file [`KvStorage`] persisted at an XDG data path or explicit test path.
///
/// Writes serialize to a sibling temporary file, flush & `sync_all`, and atomically `rename`
/// into place so crashes never leave a partially written store.
#[derive(Debug)]
pub struct FileKvStorage {
    path: PathBuf,
    entries: BTreeMap<String, Vec<u8>>,
}

impl FileKvStorage {
    /// Opens or creates a [`FileKvStorage`] at the platform application data path for
    /// `application_id`.
    ///
    /// On Android, where no standard process environment variable exposes the writable app
    /// storage directory, callers must use [`Self::for_app_in`] with `Context.getFilesDir()`.
    pub fn for_app(application_id: &str) -> Result<Self, StorageError> {
        let path = app_kv_storage_path(application_id)?;
        Self::open(path)
    }

    /// Opens or creates a [`FileKvStorage`] inside an explicitly supplied writable
    /// `base_directory` (`<base_directory>/<application_id>/kv.bin`).
    ///
    /// Intended for mobile hosts such as Android (`Context.getFilesDir()`) and iOS
    /// (`FileManager.urls(for: .applicationSupportDirectory, ...)`), as well as deterministic
    /// host tests.
    pub fn for_app_in(base_directory: &Path, application_id: &str) -> Result<Self, StorageError> {
        let path = app_kv_storage_path_in_directory(base_directory, application_id)?;
        Self::open(path)
    }

    /// Opens an existing KV file (validating magic, version, bounds, UTF-8, and checksum)
    /// or initializes an empty store if `path` does not yet exist.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let path = path.into();
        let entries = match fs::read(&path) {
            Ok(bytes) => decode_kv_file(&bytes)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => {
                return Err(StorageError::Io(format!(
                    "failed to read {}: {error}",
                    path.display()
                )));
            }
        };
        Ok(Self { path, entries })
    }

    /// Returns the backing file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the number of stored entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no keys are stored.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn persist_atomic(&self) -> Result<(), StorageError> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|error| {
                StorageError::Io(format!(
                    "failed to create directory {}: {error}",
                    parent.display()
                ))
            })?;
        }

        let encoded = encode_kv_file(&self.entries)?;
        let sequence = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        let file_name = self
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("kv.bin");
        let temporary_path = self.path.with_file_name(format!(
            ".{file_name}.tmp.{}.{sequence}",
            std::process::id()
        ));

        let write_result = (|| -> std::io::Result<()> {
            let mut file = File::create(&temporary_path)?;
            file.write_all(&encoded)?;
            file.flush()?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(error) = write_result {
            let _ = fs::remove_file(&temporary_path);
            return Err(StorageError::Io(format!(
                "failed to write temp KV file {}: {error}",
                temporary_path.display()
            )));
        }

        if let Err(error) = fs::rename(&temporary_path, &self.path) {
            let _ = fs::remove_file(&temporary_path);
            return Err(StorageError::Io(format!(
                "failed to rename {} -> {}: {error}",
                temporary_path.display(),
                self.path.display()
            )));
        }
        Ok(())
    }
}

impl KvStorage for FileKvStorage {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        validate_key(key)?;
        Ok(self.entries.get(key).cloned())
    }

    fn set(&mut self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        validate_key(key)?;
        let previous = self.entries.insert(key.to_owned(), value.to_vec());
        if let Err(error) = self.persist_atomic() {
            // Roll back in-memory map on persistence failure so memory stays consistent with disk.
            if let Some(old) = previous {
                self.entries.insert(key.to_owned(), old);
            } else {
                self.entries.remove(key);
            }
            return Err(error);
        }
        Ok(())
    }

    fn remove(&mut self, key: &str) -> Result<bool, StorageError> {
        validate_key(key)?;
        let Some(previous) = self.entries.remove(key) else {
            return Ok(false);
        };
        if let Err(error) = self.persist_atomic() {
            self.entries.insert(key.to_owned(), previous);
            return Err(error);
        }
        Ok(true)
    }

    fn keys(&self) -> Vec<String> {
        self.entries.keys().cloned().collect()
    }
}

fn read_le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn read_le_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset.checked_add(8)?)?;
    Some(u64::from_le_bytes(slice.try_into().ok()?))
}

fn read_wire_msg(bytes: &[u8], offset: usize) -> String {
    let Some(message_length) = read_le_u32(bytes, offset).map(|value| value as usize) else {
        return String::from("malformed Clever KV response");
    };
    let Some(start) = offset.checked_add(4) else {
        return String::from("malformed Clever KV response");
    };
    let end = start.saturating_add(message_length).min(bytes.len());
    match bytes.get(start..end) {
        Some(slice) => String::from_utf8_lossy(slice).into_owned(),
        None => String::from("malformed Clever KV response"),
    }
}

fn encode_kv_file(entries: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, StorageError> {
    let header_response = clever_ffi::kv_encode_header(entries.len() as u64).map_err(|code| {
        StorageError::Backend(format!("Clever KV header encoder trapped (code {code})"))
    })?;
    let header = match header_response.first().copied() {
        Some(0) => header_response.get(1..13).ok_or_else(|| {
            StorageError::Backend(String::from("malformed Clever KV header response"))
        })?,
        Some(1) => return Err(StorageError::Backend(read_wire_msg(&header_response, 1))),
        _ => {
            return Err(StorageError::Backend(String::from(
                "malformed Clever KV header response",
            )));
        }
    };

    let mut total_size = header.len();
    for (key, value) in entries {
        total_size = total_size
            .checked_add(4)
            .and_then(|size| size.checked_add(key.len()))
            .and_then(|size| size.checked_add(4))
            .and_then(|size| size.checked_add(value.len()))
            .ok_or_else(|| StorageError::Backend(String::from("KV file size overflow")))?;
    }
    total_size = total_size
        .checked_add(8)
        .ok_or_else(|| StorageError::Backend(String::from("KV file size overflow")))?;

    let mut output = Vec::with_capacity(total_size);
    output.extend_from_slice(header);

    for (key, value) in entries {
        let metadata_response = clever_ffi::kv_encode_entry_meta(
            key.as_bytes(),
            value.len() as u64,
        )
        .map_err(|code| {
            StorageError::Backend(format!("Clever KV entry validator trapped (code {code})"))
        })?;
        match metadata_response.first().copied() {
            Some(0) => {
                let key_length_bytes = metadata_response.get(1..5).ok_or_else(|| {
                    StorageError::Backend(String::from("malformed Clever KV entry meta response"))
                })?;
                let value_length_bytes = metadata_response.get(5..9).ok_or_else(|| {
                    StorageError::Backend(String::from("malformed Clever KV entry meta response"))
                })?;
                output.extend_from_slice(key_length_bytes);
                output.extend_from_slice(key.as_bytes());
                output.extend_from_slice(value_length_bytes);
                output.extend_from_slice(value);
            }
            Some(1) => {
                return Err(StorageError::Backend(read_wire_msg(&metadata_response, 1)));
            }
            Some(2) => {
                return Err(StorageError::InvalidKey(read_wire_msg(
                    &metadata_response,
                    1,
                )));
            }
            _ => {
                return Err(StorageError::Backend(String::from(
                    "malformed Clever KV entry meta response",
                )));
            }
        }
    }

    let initial_state = clever_ffi::fnv1a64_init().map_err(|code| {
        StorageError::Backend(format!("Clever FNV-1a init trapped (code {code})"))
    })?;
    let checksum = clever_ffi::fnv1a64_update(initial_state, &output).map_err(|code| {
        StorageError::Backend(format!("Clever FNV-1a update trapped (code {code})"))
    })?;
    output.extend_from_slice(&checksum.to_le_bytes());
    Ok(output)
}

fn decode_kv_file(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, StorageError> {
    let response = clever_ffi::kv_decode(bytes).map_err(|code| {
        StorageError::Backend(format!("Clever KV decoder trapped (code {code})"))
    })?;

    match response.first().copied() {
        Some(0) => {
            let count = read_le_u32(&response, 1).ok_or_else(|| {
                StorageError::Corrupted(String::from("malformed Clever KV decode response"))
            })? as usize;
            let expected_length = count
                .checked_mul(32)
                .and_then(|span_bytes| 5usize.checked_add(span_bytes))
                .ok_or_else(|| {
                    StorageError::Corrupted(String::from("malformed Clever KV decode response"))
                })?;
            if response.len() != expected_length {
                return Err(StorageError::Corrupted(String::from(
                    "truncated Clever KV decode response",
                )));
            }

            let mut position = 5usize;
            let mut map = BTreeMap::new();
            for _ in 0..count {
                let key_offset = read_le_u64(&response, position)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| {
                        StorageError::Corrupted(String::from("invalid key span offset"))
                    })?;
                let key_length = read_le_u64(&response, position + 8)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| {
                        StorageError::Corrupted(String::from("invalid key span length"))
                    })?;
                let value_offset = read_le_u64(&response, position + 16)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| {
                        StorageError::Corrupted(String::from("invalid value span offset"))
                    })?;
                let value_length = read_le_u64(&response, position + 24)
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| {
                        StorageError::Corrupted(String::from("invalid value span length"))
                    })?;
                position += 32;

                let key_end = key_offset
                    .checked_add(key_length)
                    .ok_or_else(|| StorageError::Corrupted(String::from("key span overflow")))?;
                let key_bytes = bytes.get(key_offset..key_end).ok_or_else(|| {
                    StorageError::Corrupted(String::from("key span out of bounds"))
                })?;
                let key = std::str::from_utf8(key_bytes)
                    .map_err(|_| StorageError::Corrupted(String::from("invalid UTF-8 key")))?
                    .to_owned();

                let value_end = value_offset
                    .checked_add(value_length)
                    .ok_or_else(|| StorageError::Corrupted(String::from("value span overflow")))?;
                let value_bytes = bytes.get(value_offset..value_end).ok_or_else(|| {
                    StorageError::Corrupted(String::from("value span out of bounds"))
                })?;

                map.insert(key, value_bytes.to_vec());
            }
            Ok(map)
        }
        Some(1) => Err(StorageError::Corrupted(read_wire_msg(&response, 1))),
        _ => Err(StorageError::Corrupted(String::from(
            "malformed Clever KV decode response",
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn unique_temp_path(label: &str) -> PathBuf {
        let nanoseconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        env::temp_dir()
            .join(format!(
                "cuju_kv_{label}_{}_{nanoseconds}",
                std::process::id()
            ))
            .join("kv.bin")
    }

    #[test]
    fn memory_kv_storage_crud_and_key_validation() {
        let mut storage = MemoryKvStorage::new();
        assert!(storage.is_empty());
        assert_eq!(storage.get("theme").unwrap(), None);
        storage.set("theme", b"dark").unwrap();
        storage.set("locale", b"zh-CN").unwrap();
        assert_eq!(storage.len(), 2);
        assert_eq!(storage.get("theme").unwrap(), Some(b"dark".to_vec()));
        assert_eq!(
            storage.keys(),
            vec![String::from("locale"), String::from("theme")]
        );
        assert!(storage.remove("theme").unwrap());
        assert!(!storage.remove("theme").unwrap());
        assert_eq!(storage.get("theme").unwrap(), None);
        assert!(matches!(
            storage.set("", b"x"),
            Err(StorageError::InvalidKey(_))
        ));
    }

    #[test]
    fn file_kv_storage_atomic_persistence_and_corruption_detection() {
        let path = unique_temp_path("persist");
        let directory = path.parent().unwrap().to_path_buf();

        {
            let mut store = FileKvStorage::open(&path).expect("open fresh store");
            assert!(store.is_empty());
            store.set("user.name", b"Alice").expect("set user.name");
            store
                .set("prefs.bin", &[0, 1, 2, 255])
                .expect("set prefs.bin");
            assert!(!store.remove("nonexistent").expect("remove missing"));
        }

        // Reopen and verify exact persistence across process restarts
        {
            let mut reopened = FileKvStorage::open(&path).expect("reopen store");
            assert_eq!(reopened.len(), 2);
            assert_eq!(reopened.get("user.name").unwrap(), Some(b"Alice".to_vec()));
            assert_eq!(reopened.get("prefs.bin").unwrap(), Some(vec![0, 1, 2, 255]));
            assert!(reopened.remove("user.name").unwrap());
        }

        // Verify removal persisted
        {
            let reopened = FileKvStorage::open(&path).expect("reopen after remove");
            assert_eq!(reopened.keys(), vec![String::from("prefs.bin")]);
        }

        // Flip a byte to simulate disk corruption -> must fail cleanly without panicking
        let mut raw = fs::read(&path).expect("read kv file");
        raw[0] ^= 0xFF;
        fs::write(&path, &raw).expect("write corrupted kv");
        assert!(matches!(
            FileKvStorage::open(&path),
            Err(StorageError::Corrupted(_))
        ));

        // Truncated file -> Corrupted
        fs::write(&path, &raw[..4]).expect("write truncated kv");
        assert!(matches!(
            FileKvStorage::open(&path),
            Err(StorageError::Corrupted(_))
        ));

        // Invalid app_id traversal rejected
        assert!(matches!(
            xdg_kv_storage_path("../escape"),
            Err(StorageError::InvalidKey(_))
        ));

        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn kv_codec_roundtrips_payload_above_32_mib_without_clever_heap_oom() {
        const LARGE_LEN: usize = 33 * 1024 * 1024 + 19;
        let mut large_value = vec![0x5Au8; LARGE_LEN];
        large_value[0] = 0xDE;
        large_value[LARGE_LEN / 2] = 0xAD;
        large_value[LARGE_LEN - 1] = 0xEF;

        let mut entries = BTreeMap::new();
        entries.insert(String::from("blob.large"), large_value);
        entries.insert(String::from("tail.key"), b"after-33mib".to_vec());

        let mut encoded = encode_kv_file(&entries).expect("encode >33 MiB KV file");
        assert!(encoded.len() > LARGE_LEN);

        let decoded = decode_kv_file(&encoded).expect("decode >33 MiB KV file");
        assert_eq!(decoded.len(), 2);
        let got_blob = decoded.get("blob.large").expect("blob.large present");
        assert_eq!(got_blob.len(), LARGE_LEN);
        assert_eq!(got_blob[0], 0xDE);
        assert_eq!(got_blob[LARGE_LEN / 2], 0xAD);
        assert_eq!(got_blob[LARGE_LEN - 1], 0xEF);
        assert_eq!(
            decoded.get("tail.key").map(Vec::as_slice),
            Some(b"after-33mib".as_slice())
        );

        // Corruption inside the >33 MiB payload must still be caught by FNV-1a64 checksum.
        encoded[LARGE_LEN / 2] ^= 0x01;
        assert!(matches!(
            decode_kv_file(&encoded),
            Err(StorageError::Corrupted(_))
        ));
    }

    #[test]
    fn app_data_directory_resolution_covers_all_supported_platforms() {
        // Linux: XDG_DATA_HOME takes precedence over $HOME/.local/share.
        let linux_xdg = AppDataDirectoryEnvironment {
            xdg_data_home: Some(String::from("/var/data/xdg")),
            home: Some(String::from("/home/alice")),
            ..AppDataDirectoryEnvironment::default()
        };
        assert_eq!(
            app_kv_storage_path_for_os("linux", "org.cuju.Demo", &linux_xdg).unwrap(),
            PathBuf::from("/var/data/xdg/org.cuju.Demo/kv.bin")
        );

        let linux_home = AppDataDirectoryEnvironment {
            xdg_data_home: Some(String::from("   ")),
            home: Some(String::from("/home/alice")),
            ..AppDataDirectoryEnvironment::default()
        };
        assert_eq!(
            app_kv_storage_path_for_os("linux", "org.cuju.Demo", &linux_home).unwrap(),
            PathBuf::from("/home/alice/.local/share/org.cuju.Demo/kv.bin")
        );

        // macOS & iOS: $HOME/Library/Application Support (iOS $HOME root is read-only).
        let apple_macos_environment = AppDataDirectoryEnvironment {
            home: Some(String::from("/Users/alice")),
            ..AppDataDirectoryEnvironment::default()
        };
        assert_eq!(
            app_kv_storage_path_for_os("macos", "org.cuju.Demo", &apple_macos_environment).unwrap(),
            PathBuf::from("/Users/alice/Library/Application Support/org.cuju.Demo/kv.bin")
        );

        let apple_ios_environment = AppDataDirectoryEnvironment {
            home: Some(String::from("/var/mobile/Containers/Data/Application/UUID")),
            ..AppDataDirectoryEnvironment::default()
        };
        assert_eq!(
            app_kv_storage_path_for_os("ios", "org.cuju.Demo", &apple_ios_environment).unwrap(),
            PathBuf::from(
                "/var/mobile/Containers/Data/Application/UUID/Library/Application Support/org.cuju.Demo/kv.bin"
            )
        );

        // Windows: %APPDATA% takes precedence over %LOCALAPPDATA%.
        let windows_roaming = AppDataDirectoryEnvironment {
            appdata: Some(String::from("C:/Users/Alice/AppData/Roaming")),
            localappdata: Some(String::from("C:/Users/Alice/AppData/Local")),
            ..AppDataDirectoryEnvironment::default()
        };
        assert_eq!(
            app_kv_storage_path_for_os("windows", "org.cuju.Demo", &windows_roaming).unwrap(),
            PathBuf::from("C:/Users/Alice/AppData/Roaming/org.cuju.Demo/kv.bin")
        );

        let windows_local = AppDataDirectoryEnvironment {
            appdata: Some(String::new()),
            localappdata: Some(String::from("C:/Users/Alice/AppData/Local")),
            ..AppDataDirectoryEnvironment::default()
        };
        assert_eq!(
            app_kv_storage_path_for_os("windows", "org.cuju.Demo", &windows_local).unwrap(),
            PathBuf::from("C:/Users/Alice/AppData/Local/org.cuju.Demo/kv.bin")
        );

        // Android: must NEVER silently fall back to $HOME or temp_dir; returns explicit error.
        let android_with_home = AppDataDirectoryEnvironment {
            home: Some(String::from("/data/user/0/org.cuju.Demo")),
            ..AppDataDirectoryEnvironment::default()
        };
        let android_error = resolve_app_data_dir_for_os("android", &android_with_home)
            .expect_err("android must require explicit base directory");
        assert!(matches!(android_error, StorageError::Backend(_)));
        assert!(android_error.to_string().contains("for_app_in"));
        assert!(android_error.to_string().contains("Context.getFilesDir()"));
        assert!(matches!(
            app_kv_storage_path_for_os("android", "org.cuju.Demo", &android_with_home),
            Err(StorageError::Backend(_))
        ));

        // Missing environment variables must return an explicit error on every OS (no temp_dir fallback).
        let empty_environment = AppDataDirectoryEnvironment::default();
        for target_os in ["linux", "macos", "ios", "windows", "android", "unknown"] {
            assert!(
                matches!(
                    resolve_app_data_dir_for_os(target_os, &empty_environment),
                    Err(StorageError::Backend(_))
                ),
                "expected StorageError::Backend for empty env on {target_os}"
            );
            assert!(
                matches!(
                    app_kv_storage_path_for_os(target_os, "org.cuju.Demo", &empty_environment),
                    Err(StorageError::Backend(_))
                ),
                "expected StorageError::Backend for empty env app path on {target_os}"
            );
        }

        // Invalid app_id traversal rejected across platforms (even on Android / empty env).
        assert!(matches!(
            app_kv_storage_path_for_os("macos", "../escape", &apple_macos_environment),
            Err(StorageError::InvalidKey(_))
        ));
        assert!(matches!(
            app_kv_storage_path_for_os("android", "../escape", &empty_environment),
            Err(StorageError::InvalidKey(_))
        ));
    }

    #[test]
    fn explicit_base_directory_api_works_for_mobile_hosts() {
        let base_directory = unique_temp_path("for_app_in")
            .parent()
            .expect("temp parent")
            .to_path_buf();

        let expected_path =
            app_kv_storage_path_in_directory(&base_directory, "org.cuju.Mobile").unwrap();
        assert_eq!(
            expected_path,
            base_directory.join("org.cuju.Mobile").join("kv.bin")
        );

        {
            let mut store = FileKvStorage::for_app_in(&base_directory, "org.cuju.Mobile")
                .expect("open mobile store");
            assert_eq!(store.path(), expected_path.as_path());
            store.set("theme", b"dark").expect("persist theme");
        }
        {
            let reopened = FileKvStorage::for_app_in(&base_directory, "org.cuju.Mobile")
                .expect("reopen mobile store");
            assert_eq!(reopened.get("theme").unwrap(), Some(b"dark".to_vec()));
        }

        // Empty base directory and traversal application_id are rejected.
        assert!(matches!(
            app_kv_storage_path_in_directory(Path::new(""), "org.cuju.Mobile"),
            Err(StorageError::Io(_))
        ));
        assert!(matches!(
            FileKvStorage::for_app_in(&base_directory, "../escape"),
            Err(StorageError::InvalidKey(_))
        ));

        let _ = fs::remove_dir_all(&base_directory);
    }
}

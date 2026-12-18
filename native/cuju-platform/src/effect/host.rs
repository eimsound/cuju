//! Host extension contracts: key-value storage, effect execution, and child windows.

use std::fmt;

use super::command::EffectCmd;
use super::event::EffectEvent;

/// Errors returned by [`KvStorage`] implementations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    /// Invalid or unsupported key (e.g. empty or exceeding bounds).
    InvalidKey(String),
    /// Underlying filesystem or persistence I/O error.
    Io(String),
    /// Persisted storage file failed magic/version/checksum/bounds validation.
    Corrupted(String),
    /// Backend-specific error.
    Backend(String),
}

impl fmt::Display for StorageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidKey(message) => write!(formatter, "invalid storage key: {message}"),
            Self::Io(message) => write!(formatter, "storage I/O error: {message}"),
            Self::Corrupted(message) => write!(formatter, "corrupted storage file: {message}"),
            Self::Backend(message) => write!(formatter, "storage backend error: {message}"),
        }
    }
}

impl std::error::Error for StorageError {}

/// Lightweight OS-independent key-value byte storage contract.
pub trait KvStorage {
    /// Reads the value associated with `key`, returning `Ok(None)` when absent.
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError>;

    /// Stores `value` under `key`, replacing any prior value.
    fn set(&mut self, key: &str, value: &[u8]) -> Result<(), StorageError>;

    /// Removes `key`, returning `Ok(true)` if an entry existed.
    fn remove(&mut self, key: &str) -> Result<bool, StorageError>;

    /// Returns all keys currently stored.
    fn keys(&self) -> Vec<String>;
}

/// OS-independent executor for asynchronous [`EffectCmd`] tasks and [`EffectEvent`] delivery.
pub trait EffectExecutor {
    /// Submits an [`EffectCmd`] for asynchronous or immediate execution.
    fn submit(&mut self, command: EffectCmd);

    /// Requests cancellation of an in-flight task by `task_id`.
    /// Returns `true` if the task was active and marked cancelled.
    fn cancel(&mut self, task_id: u64) -> bool;

    /// Drains all completed [`EffectEvent`]s ready for delivery on the next UI frame.
    fn poll_events(&mut self) -> Vec<EffectEvent>;

    /// Returns the number of currently pending (in-flight, uncancelled) tasks.
    fn pending_count(&self) -> usize;
}

/// Descriptor for a secondary or modal child window opened via [`EffectCmd::OpenWindow`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildWindowSpec {
    pub window_id: u64,
    pub parent_window_id: u64,
    pub title: String,
    pub width_pixels: u32,
    pub height_pixels: u32,
    pub modal: bool,
}

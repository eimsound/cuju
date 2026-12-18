//! Deterministic headless `EffectExecutor` with scriptable completions.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use cuju_platform::{
    EffectCmd, EffectEvent, EffectExecutor, KvStorage, PlatformWaker, TASK_ID_INVALID,
};

use crate::effects::open_url::validate_open_url;
use crate::kv_storage::MemoryKvStorage;

/// 100% deterministic in-memory [`EffectExecutor`] for headless tests.
///
/// Records every submitted [`EffectCmd`], runs KV storage commands directly against an attached
/// [`KvStorage`], supports virtual time advancement (`advance_time_ms`) and scriptable async
/// completions (`complete_timer`, `complete_http`, `complete_file`, `inject_event`), and strictly
/// suppresses events for any cancelled `task_id`.
pub struct MockEffectExecutor {
    now_milliseconds: u64,
    submitted: Vec<EffectCmd>,
    pending_timers: BTreeMap<u64, u64>,
    pending_tasks: BTreeSet<u64>,
    pub(super) cancelled_tasks: BTreeSet<u64>,
    events: VecDeque<EffectEvent>,
    storage: Box<dyn KvStorage + Send>,
    waker: Option<Arc<dyn PlatformWaker>>,
    opened_urls: Vec<String>,
    window_commands: Vec<EffectCmd>,
}

impl Default for MockEffectExecutor {
    fn default() -> Self {
        Self::new()
    }
}

impl MockEffectExecutor {
    /// Creates a new deterministic mock executor backed by [`MemoryKvStorage`].
    pub fn new() -> Self {
        Self::with_storage(Box::new(MemoryKvStorage::new()), None)
    }

    /// Creates a mock executor with an explicit [`KvStorage`] and optional [`PlatformWaker`].
    pub fn with_storage(
        storage: Box<dyn KvStorage + Send>,
        waker: Option<Arc<dyn PlatformWaker>>,
    ) -> Self {
        Self {
            now_milliseconds: 0,
            submitted: Vec::new(),
            pending_timers: BTreeMap::new(),
            pending_tasks: BTreeSet::new(),
            cancelled_tasks: BTreeSet::new(),
            events: VecDeque::new(),
            storage,
            waker,
            opened_urls: Vec::new(),
            window_commands: Vec::new(),
        }
    }

    /// Returns the mock virtual clock timestamp in milliseconds.
    pub const fn now_ms(&self) -> u64 {
        self.now_milliseconds
    }

    /// Returns all submitted [`EffectCmd`]s in submission order.
    pub fn submitted(&self) -> &[EffectCmd] {
        &self.submitted
    }

    /// Drains and returns the recorded [`EffectCmd`] history.
    pub fn take_submitted(&mut self) -> Vec<EffectCmd> {
        std::mem::take(&mut self.submitted)
    }

    /// Returns all successfully validated `OpenUrl` targets received so far.
    pub fn opened_urls(&self) -> &[String] {
        &self.opened_urls
    }

    /// Returns all recorded `OpenWindow` / `CloseWindow` commands.
    pub fn window_cmds(&self) -> &[EffectCmd] {
        &self.window_commands
    }

    /// Exposes the attached [`KvStorage`] immutably.
    pub fn storage(&self) -> &dyn KvStorage {
        &*self.storage
    }

    /// Exposes the attached [`KvStorage`] mutably.
    pub fn storage_mut(&mut self) -> &mut dyn KvStorage {
        &mut *self.storage
    }

    /// Advances the virtual clock by `delta_milliseconds` and fires all due, uncancelled timers in
    /// deterministic `(fire_at_ms, task_id)` order. Returns the number of timers fired.
    pub fn advance_time_ms(&mut self, delta_milliseconds: u64) -> usize {
        self.now_milliseconds = self.now_milliseconds.saturating_add(delta_milliseconds);
        let mut due: Vec<(u64, u64)> = self
            .pending_timers
            .iter()
            .filter_map(|(&task_id, &fire_at)| {
                (fire_at <= self.now_milliseconds).then_some((fire_at, task_id))
            })
            .collect();
        due.sort_unstable();

        let mut fired = 0usize;
        for (_, task_id) in due {
            self.pending_timers.remove(&task_id);
            if self.cancelled_tasks.contains(&task_id) {
                self.pending_tasks.remove(&task_id);
                continue;
            }
            if self.pending_tasks.remove(&task_id) {
                self.push_event(EffectEvent::TimerFired { task_id });
                fired += 1;
            }
        }
        fired
    }

    /// Completes a pending HTTP task with `(status_code, body)` (ignored if cancelled).
    pub fn complete_http(&mut self, task_id: u64, status_code: u32, body: Vec<u8>) -> bool {
        if self.cancelled_tasks.contains(&task_id) || !self.pending_tasks.remove(&task_id) {
            return false;
        }
        self.push_event(EffectEvent::HttpResponse {
            task_id,
            status_code,
            body,
        });
        true
    }

    /// Completes a pending file-read task with `data` (ignored if cancelled).
    pub fn complete_file(&mut self, task_id: u64, data: Vec<u8>) -> bool {
        if self.cancelled_tasks.contains(&task_id) || !self.pending_tasks.remove(&task_id) {
            return false;
        }
        self.push_event(EffectEvent::FileData { task_id, data });
        true
    }

    /// Completes any pending task with [`EffectEvent::TaskError`] (ignored if cancelled).
    pub fn complete_error(
        &mut self,
        task_id: u64,
        error_code: u32,
        message: impl Into<String>,
    ) -> bool {
        self.pending_timers.remove(&task_id);
        if self.cancelled_tasks.contains(&task_id) || !self.pending_tasks.remove(&task_id) {
            return false;
        }
        self.push_event(EffectEvent::TaskError {
            task_id,
            error_code,
            message: message.into(),
        });
        true
    }

    /// Injects an arbitrary host event (such as `FilesDropped` or `UrlNavigated`) and wakes `waker`.
    pub fn inject_event(&mut self, event: EffectEvent) {
        self.push_event(event);
    }

    fn push_event(&mut self, event: EffectEvent) {
        self.events.push_back(event);
        if let Some(ref waker) = self.waker {
            let _ = waker.wake();
        }
    }
}

impl EffectExecutor for MockEffectExecutor {
    fn submit(&mut self, command: EffectCmd) {
        self.submitted.push(command.clone());
        match command {
            EffectCmd::Delay {
                task_id,
                delay_milliseconds,
            } => {
                if !self.cancelled_tasks.contains(&task_id) {
                    let fire_at = self.now_milliseconds.saturating_add(delay_milliseconds);
                    self.pending_timers.insert(task_id, fire_at);
                    self.pending_tasks.insert(task_id);
                }
            }
            EffectCmd::CancelTask { target_task_id, .. } => {
                let _ = self.cancel(target_task_id);
            }
            EffectCmd::StorageGet { task_id, key } => match self.storage.get(&key) {
                Ok(Some(value)) => self.push_event(EffectEvent::StorageValue {
                    task_id,
                    found: true,
                    key,
                    value,
                }),
                Ok(None) => self.push_event(EffectEvent::StorageValue {
                    task_id,
                    found: false,
                    key,
                    value: Vec::new(),
                }),
                Err(error) => self.push_event(EffectEvent::TaskError {
                    task_id,
                    error_code: 500,
                    message: error.to_string(),
                }),
            },
            EffectCmd::StorageSet {
                task_id,
                key,
                value,
            } => match self.storage.set(&key, &value) {
                Ok(()) => self.push_event(EffectEvent::TaskOk { task_id }),
                Err(error) => self.push_event(EffectEvent::TaskError {
                    task_id,
                    error_code: 500,
                    message: error.to_string(),
                }),
            },
            EffectCmd::StorageRemove { task_id, key } => match self.storage.remove(&key) {
                Ok(_) => self.push_event(EffectEvent::TaskOk { task_id }),
                Err(error) => self.push_event(EffectEvent::TaskError {
                    task_id,
                    error_code: 500,
                    message: error.to_string(),
                }),
            },
            EffectCmd::OpenUrl { task_id, url } => match validate_open_url(&url) {
                Ok(_) => {
                    self.opened_urls.push(url);
                    self.push_event(EffectEvent::TaskOk { task_id });
                }
                Err(error) => self.push_event(EffectEvent::TaskError {
                    task_id,
                    error_code: 400,
                    message: error,
                }),
            },
            window_command @ (EffectCmd::OpenWindow { .. } | EffectCmd::CloseWindow { .. }) => {
                let task_id = window_command.task_id();
                self.window_commands.push(window_command);
                self.push_event(EffectEvent::TaskOk { task_id });
            }
            EffectCmd::HttpRequest { task_id, .. }
            | EffectCmd::ReadFile { task_id, .. }
            | EffectCmd::WriteFile { task_id, .. }
            | EffectCmd::Notification { task_id, .. } => {
                if !self.cancelled_tasks.contains(&task_id) {
                    self.pending_tasks.insert(task_id);
                }
            }
        }
    }

    fn cancel(&mut self, task_id: u64) -> bool {
        if task_id == TASK_ID_INVALID {
            return false;
        }
        self.cancelled_tasks.insert(task_id);
        self.pending_timers.remove(&task_id);
        // Also strip any already-queued unpolled event for this task_id.
        self.events.retain(|event| event.task_id() != task_id);
        self.pending_tasks.remove(&task_id)
    }

    fn poll_events(&mut self) -> Vec<EffectEvent> {
        self.events.drain(..).collect()
    }

    fn pending_count(&self) -> usize {
        self.pending_tasks.len()
    }
}

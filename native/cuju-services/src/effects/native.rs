//! `std::thread`-backed `EffectExecutor`: configuration, shared task state, and command dispatch.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::thread::JoinHandle;
use std::time::Instant;

use cuju_platform::{
    EffectCmd, EffectEvent, EffectExecutor, KvStorage, NotificationChange, NotificationCmd,
    PlatformWaker, TASK_ID_INVALID,
};

use crate::effects::event_sink::EventSink;
use crate::effects::http::{HttpTransport, StdHttpTransport};
#[cfg(target_os = "linux")]
use crate::effects::notifications::{BusConnector, session_bus};
use crate::effects::notifications::{NotificationSender, NotificationService};
use crate::effects::open_url::{PlatformUrlLauncher, UrlLauncher};
use crate::effects::workers::{compute_timer_deadline, io_worker_loop, timer_loop};
use crate::kv_storage::MemoryKvStorage;

/// Configuration for [`NativeEffectExecutor`].
pub struct NativeEffectExecutorConfig {
    pub storage: Box<dyn KvStorage + Send>,
    pub http_transport: Arc<dyn HttpTransport>,
    pub url_launcher: Arc<dyn UrlLauncher>,
    pub sandbox_root: Option<PathBuf>,
    pub waker: Option<Arc<dyn PlatformWaker>>,
    pub io_worker_count: usize,
    pub notification_sender: NotificationSender,
}

impl Default for NativeEffectExecutorConfig {
    fn default() -> Self {
        Self {
            storage: Box::new(MemoryKvStorage::new()),
            http_transport: Arc::new(StdHttpTransport::default()),
            url_launcher: Arc::new(PlatformUrlLauncher),
            sandbox_root: None,
            waker: None,
            io_worker_count: 2,
            notification_sender: NotificationSender::default(),
        }
    }
}

/// Upper bound on retained cancelled task tombstones in [`SharedState`] to prevent unbounded
/// memory growth during long-running sessions.
pub(super) const MAX_RETAINED_CANCELLED: usize = 4096;

pub(super) struct SharedState {
    pub(super) shutdown: bool,
    pub(super) cancelled: HashSet<u64>,
    cancelled_order: VecDeque<u64>,
    pub(super) pending: HashSet<u64>,
    pub(super) timers: Vec<(Instant, u64)>,
    pub(super) io_queue: VecDeque<EffectCmd>,
    /// Each with the task that it belongs to.
    events: VecDeque<(u64, EffectEvent)>,
    activation_token: Option<String>,
}

impl SharedState {
    pub(super) fn new() -> Self {
        Self {
            shutdown: false,
            cancelled: HashSet::new(),
            cancelled_order: VecDeque::new(),
            pending: HashSet::new(),
            timers: Vec::new(),
            io_queue: VecDeque::new(),
            events: VecDeque::new(),
            activation_token: None,
        }
    }

    pub(super) fn mark_cancelled(&mut self, task_id: u64) {
        if self.cancelled.insert(task_id) {
            self.cancelled_order.push_back(task_id);
            self.prune_cancelled();
        }
    }

    pub(super) fn take_cancelled(&mut self, task_id: u64) -> bool {
        let removed = self.cancelled.remove(&task_id);
        if removed && self.cancelled_order.len() > MAX_RETAINED_CANCELLED.saturating_mul(2) {
            self.cancelled_order
                .retain(|id| self.cancelled.contains(id));
        }
        removed
    }

    fn prune_cancelled(&mut self) {
        while self.cancelled.len() > MAX_RETAINED_CANCELLED {
            let Some(oldest) = self.cancelled_order.pop_front() else {
                break;
            };
            if self.cancelled.contains(&oldest) {
                self.cancelled.remove(&oldest);
            }
        }
        if self.cancelled_order.len() > MAX_RETAINED_CANCELLED.saturating_mul(2) {
            self.cancelled_order
                .retain(|id| self.cancelled.contains(id));
        }
    }

    pub(super) fn push_event(&mut self, event: EffectEvent) {
        self.events.push_back((event.task_id(), event));
    }

    #[cfg(target_os = "linux")]
    pub(super) fn set_activation_token(&mut self, token: String) {
        self.activation_token = Some(token);
    }

    pub(super) fn finish_task(&mut self, task_id: u64, event: EffectEvent) -> bool {
        self.pending.remove(&task_id);
        if self.take_cancelled(task_id) {
            return false;
        }
        self.events.push_back((task_id, event));
        true
    }

    /// Drops what the app has not heard yet of a cancelled task. Returns the id of the notification
    /// that the task put on the screen, if it did.
    fn drop_events_of(&mut self, cancelled: u64) -> Option<u64> {
        let shown = self.events.iter().find_map(|(task_id, event)| match event {
            EffectEvent::Notification {
                task_id: notification_id,
                change: NotificationChange::Shown { .. },
            } if *task_id == cancelled => Some(*notification_id),
            _ => None,
        });
        self.events
            .retain(|(task_id, event)| *task_id != cancelled && Some(event.task_id()) != shown);
        shown
    }
}

/// Lightweight `std::thread`-backed [`EffectExecutor`] (zero `tokio`).
///
/// Runs a single `Condvar`-driven timer thread for cancellable `Delay` tasks and a bounded
/// worker thread pool for `ReadFile`, `WriteFile`, `HttpRequest`, and `OpenUrl`. KV storage
/// commands execute immediately in FIFO order against the attached [`KvStorage`]. Notifications get
/// a thread when the first one is shown.
/// Dropping [`NativeEffectExecutor`] signals shutdown and joins all worker threads promptly.
pub struct NativeEffectExecutor {
    pub(super) shared: Arc<(Mutex<SharedState>, Condvar, Condvar)>,
    sink: EventSink,
    storage: Box<dyn KvStorage + Send>,
    threads: Vec<JoinHandle<()>>,
    timer_thread_alive: bool,
    io_workers_alive: bool,
    notifications: Option<NotificationService>,
    #[cfg(target_os = "linux")]
    notification_sender: NotificationSender,
    #[cfg(target_os = "linux")]
    notification_bus: BusConnector,
}

impl NativeEffectExecutor {
    /// Creates a [`NativeEffectExecutor`] with default in-memory storage, [`StdHttpTransport`],
    /// and [`PlatformUrlLauncher`].
    pub fn new(waker: Option<Arc<dyn PlatformWaker>>) -> Self {
        Self::with_config(NativeEffectExecutorConfig {
            waker,
            ..NativeEffectExecutorConfig::default()
        })
    }

    /// Creates a [`NativeEffectExecutor`] with explicit storage, transport, URL launcher, and
    /// optional file-I/O sandbox root.
    pub fn with_config(config: NativeEffectExecutorConfig) -> Self {
        Self::build(
            config,
            #[cfg(target_os = "linux")]
            session_bus(),
        )
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn with_notification_bus(
        config: NativeEffectExecutorConfig,
        notification_bus: BusConnector,
    ) -> Self {
        Self::build(config, notification_bus)
    }

    fn build(
        config: NativeEffectExecutorConfig,
        #[cfg(target_os = "linux")] notification_bus: BusConnector,
    ) -> Self {
        let shared = Arc::new((
            Mutex::new(SharedState::new()),
            Condvar::new(),
            Condvar::new(),
        ));
        let mut threads = Vec::new();
        let mut timer_thread_alive = false;
        let mut io_workers_spawned = 0usize;

        // 1. Timer thread (Condvar::wait_timeout + instant cancel/shutdown wakeup)
        {
            let shared_background = Arc::clone(&shared);
            let waker_background = config.waker.clone();
            match thread::Builder::new()
                .name(String::from("cuju-effect-timer"))
                .spawn(move || timer_loop(shared_background, waker_background))
            {
                Ok(handle) => {
                    threads.push(handle);
                    timer_thread_alive = true;
                }
                Err(error) => {
                    eprintln!("cuju-services: failed to spawn effect timer thread: {error}");
                }
            }
        }

        // 2. Bounded I/O worker pool
        let workers = config.io_worker_count.clamp(1, 8);
        for index in 0..workers {
            let shared_background = Arc::clone(&shared);
            let waker_background = config.waker.clone();
            let http = Arc::clone(&config.http_transport);
            let launcher = Arc::clone(&config.url_launcher);
            let sandbox = config.sandbox_root.clone();
            match thread::Builder::new()
                .name(format!("cuju-effect-io-{index}"))
                .spawn(move || {
                    io_worker_loop(shared_background, waker_background, http, launcher, sandbox)
                }) {
                Ok(handle) => {
                    threads.push(handle);
                    io_workers_spawned += 1;
                }
                Err(error) => {
                    eprintln!("cuju-services: failed to spawn effect I/O worker {index}: {error}");
                }
            }
        }

        Self {
            sink: EventSink {
                shared: Arc::clone(&shared),
                waker: config.waker,
            },
            shared,
            storage: config.storage,
            threads,
            timer_thread_alive,
            io_workers_alive: io_workers_spawned > 0,
            notifications: None,
            #[cfg(target_os = "linux")]
            notification_sender: config.notification_sender,
            #[cfg(target_os = "linux")]
            notification_bus,
        }
    }

    /// Exposes the attached [`KvStorage`] immutably.
    pub fn storage(&self) -> &dyn KvStorage {
        &*self.storage
    }

    /// Exposes the attached [`KvStorage`] mutably.
    pub fn storage_mut(&mut self) -> &mut dyn KvStorage {
        &mut *self.storage
    }

    /// Injects an unsolicited host event (e.g. `FilesDropped` or `UrlNavigated`) and wakes `waker`.
    pub fn inject_event(&mut self, event: EffectEvent) {
        self.sink.push(event);
    }

    /// A token that lets the window come to the front, after a click on a notification.
    pub fn take_activation_token(&mut self) -> Option<String> {
        let mut state = self.shared.0.lock().ok()?;
        state.activation_token.take()
    }

    /// Explicitly signals all worker threads to exit and joins them.
    pub fn shutdown(&mut self) {
        let (lock, timer_condvar, io_condvar) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.shutdown = true;
            state.timers.clear();
            state.io_queue.clear();
        }
        timer_condvar.notify_all();
        io_condvar.notify_all();
        for handle in self.threads.drain(..) {
            if handle.thread().id() != thread::current().id() {
                let _ = handle.join();
            }
        }
        if let Some(mut notifications) = self.notifications.take() {
            notifications.stop();
        }
    }

    fn submit_delay(&mut self, task_id: u64, delay_milliseconds: u64) {
        if !self.timer_thread_alive {
            self.push_immediate_event(
                task_id,
                EffectEvent::TaskError {
                    task_id,
                    error_code: 500,
                    message: String::from("effect timer thread unavailable"),
                },
            );
            return;
        }
        let (lock, timer_condvar, _) = &*self.shared;
        let deadline = compute_timer_deadline(Instant::now(), delay_milliseconds);
        if let Ok(mut state) = lock.lock()
            && !state.shutdown
            && !state.take_cancelled(task_id)
        {
            state.pending.insert(task_id);
            state.timers.push((deadline, task_id));
            timer_condvar.notify_one();
        }
    }

    fn storage_get_event(&mut self, task_id: u64, key: String) -> EffectEvent {
        match self.storage.get(&key) {
            Ok(Some(value)) => EffectEvent::StorageValue {
                task_id,
                found: true,
                key,
                value,
            },
            Ok(None) => EffectEvent::StorageValue {
                task_id,
                found: false,
                key,
                value: Vec::new(),
            },
            Err(error) => EffectEvent::TaskError {
                task_id,
                error_code: 500,
                message: error.to_string(),
            },
        }
    }

    fn submit_notification(&mut self, task_id: u64, command: NotificationCmd) {
        if let Ok(mut state) = self.shared.0.lock() {
            if state.shutdown || state.take_cancelled(task_id) {
                return;
            }
            state.pending.insert(task_id);
        }
        if self.notifications.is_none() {
            #[cfg(target_os = "linux")]
            let spawned = NotificationService::spawn(
                self.notification_sender.clone(),
                Arc::clone(&self.notification_bus),
                self.sink.clone(),
            );
            #[cfg(not(target_os = "linux"))]
            let spawned = NotificationService::spawn(self.sink.clone());
            match spawned {
                Ok(service) => self.notifications = Some(service),
                Err(error) => {
                    self.sink
                        .fail(task_id, 500, format!("cannot start notifications: {error}"));
                    return;
                }
            }
        }
        if let Some(service) = &self.notifications {
            service.submit(task_id, command);
        }
    }

    /// Queues an HTTP, file, or open-URL command for the I/O worker threads.
    fn submit_io(&mut self, command: EffectCmd) {
        let task_id = command.task_id();
        if !self.io_workers_alive {
            self.push_immediate_event(
                task_id,
                EffectEvent::TaskError {
                    task_id,
                    error_code: 500,
                    message: String::from("effect I/O worker threads unavailable"),
                },
            );
            return;
        }
        let (lock, _, io_condvar) = &*self.shared;
        if let Ok(mut state) = lock.lock()
            && !state.shutdown
            && !state.take_cancelled(task_id)
        {
            state.pending.insert(task_id);
            state.io_queue.push_back(command);
            io_condvar.notify_one();
        }
    }
}

impl Drop for NativeEffectExecutor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl EffectExecutor for NativeEffectExecutor {
    fn submit(&mut self, command: EffectCmd) {
        match command {
            EffectCmd::CancelTask { target_task_id, .. } => {
                let _ = self.cancel(target_task_id);
            }
            EffectCmd::Delay {
                task_id,
                delay_milliseconds,
            } => self.submit_delay(task_id, delay_milliseconds),
            EffectCmd::StorageGet { task_id, key } => {
                let event = self.storage_get_event(task_id, key);
                self.push_immediate_event(task_id, event);
            }
            EffectCmd::StorageSet {
                task_id,
                key,
                value,
            } => {
                let event = match self.storage.set(&key, &value) {
                    Ok(()) => EffectEvent::TaskOk { task_id },
                    Err(error) => EffectEvent::TaskError {
                        task_id,
                        error_code: 500,
                        message: error.to_string(),
                    },
                };
                self.push_immediate_event(task_id, event);
            }
            EffectCmd::StorageRemove { task_id, key } => {
                let event = match self.storage.remove(&key) {
                    Ok(_) => EffectEvent::TaskOk { task_id },
                    Err(error) => EffectEvent::TaskError {
                        task_id,
                        error_code: 500,
                        message: error.to_string(),
                    },
                };
                self.push_immediate_event(task_id, event);
            }
            EffectCmd::OpenWindow { task_id, .. } | EffectCmd::CloseWindow { task_id, .. } => {
                self.push_immediate_event(task_id, EffectEvent::TaskOk { task_id });
            }
            io_command @ (EffectCmd::HttpRequest { .. }
            | EffectCmd::ReadFile { .. }
            | EffectCmd::WriteFile { .. }
            | EffectCmd::OpenUrl { .. }) => self.submit_io(io_command),
            EffectCmd::Notification { task_id, command } => {
                self.submit_notification(task_id, command)
            }
        }
    }

    fn cancel(&mut self, task_id: u64) -> bool {
        if task_id == TASK_ID_INVALID {
            return false;
        }
        let (lock, timer_condvar, io_condvar) = &*self.shared;
        let mut shown_unseen = None;
        let was_pending = if let Ok(mut state) = lock.lock() {
            let timers_before = state.timers.len();
            state
                .timers
                .retain(|&(_, queued_task_id)| queued_task_id != task_id);
            let removed_from_timers = state.timers.len() != timers_before;

            let queue_before = state.io_queue.len();
            state
                .io_queue
                .retain(|command| command.task_id() != task_id);
            let removed_from_queue = state.io_queue.len() != queue_before;

            shown_unseen = state.drop_events_of(task_id);
            let was_pending = state.pending.remove(&task_id);

            // Only retain a cancellation tombstone if the task was actively running on a worker
            // or has not been submitted yet (out-of-order cancel).
            if !(removed_from_timers || removed_from_queue) {
                state.mark_cancelled(task_id);
            }
            was_pending
        } else {
            false
        };
        timer_condvar.notify_all();
        io_condvar.notify_all();
        if let (Some(notification_id), Some(service)) = (shown_unseen, &self.notifications) {
            service.take_back(notification_id);
        }
        was_pending
    }

    fn poll_events(&mut self) -> Vec<EffectEvent> {
        let (lock, _, _) = &*self.shared;
        if let Ok(mut state) = lock.lock() {
            state.events.drain(..).map(|(_, event)| event).collect()
        } else {
            Vec::new()
        }
    }

    fn pending_count(&self) -> usize {
        let (lock, _, _) = &*self.shared;
        lock.lock().map_or(0, |state| state.pending.len())
    }
}

impl NativeEffectExecutor {
    fn push_immediate_event(&self, task_id: u64, event: EffectEvent) {
        self.sink.finish(task_id, event);
    }
}

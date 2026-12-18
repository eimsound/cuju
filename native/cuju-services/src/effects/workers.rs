//! Background threads of the native executor: timer scheduling and the I/O worker.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use cuju_platform::{EffectCmd, EffectEvent, PlatformWaker};

use crate::effects::file_sandbox::resolve_file_path;
use crate::effects::http::HttpTransport;
use crate::effects::native::SharedState;
use crate::effects::open_url::{validate_open_url, UrlLauncher};

/// Upper bound on a single `Delay` duration (100 years) to prevent `Instant` overflow panics
/// when untrusted code passes extreme values like `u64::MAX`.
const MAX_TIMER_DELAY: Duration = Duration::from_secs(100 * 365 * 24 * 60 * 60);

/// Maximum duration of a single `Condvar::wait_timeout` step in `timer_loop`.
const MAX_TIMER_WAIT_SLICE: Duration = Duration::from_secs(3600);

pub(super) fn compute_timer_deadline(now: Instant, delay_milliseconds: u64) -> Instant {
    let duration = Duration::from_millis(delay_milliseconds).min(MAX_TIMER_DELAY);
    if let Some(deadline) = now.checked_add(duration) {
        return deadline;
    }
    let mut seconds = duration.as_secs();
    while seconds > 0 {
        seconds /= 2;
        if let Some(deadline) = now.checked_add(Duration::from_secs(seconds)) {
            return deadline;
        }
    }
    now
}

pub(super) fn timer_loop(
    shared: Arc<(Mutex<SharedState>, Condvar, Condvar)>,
    waker: Option<Arc<dyn PlatformWaker>>,
) {
    let (lock, timer_condvar, _) = &*shared;
    let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    loop {
        if guard.shutdown {
            break;
        }
        if guard.timers.is_empty() {
            guard = timer_condvar
                .wait(guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            continue;
        }

        // Find earliest deadline.
        let mut earliest_index = 0usize;
        for i in 1..guard.timers.len() {
            if guard.timers[i].0 < guard.timers[earliest_index].0 {
                earliest_index = i;
            }
        }
        let (deadline, task_id) = guard.timers[earliest_index];
        let now = Instant::now();
        if deadline <= now {
            guard.timers.swap_remove(earliest_index);
            let emitted = guard.finish_task(task_id, EffectEvent::TimerFired { task_id });
            if emitted && let Some(ref platform_waker) = waker {
                drop(guard);
                let _ = platform_waker.wake();
                guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        } else {
            let wait_duration = deadline
                .saturating_duration_since(now)
                .min(MAX_TIMER_WAIT_SLICE);
            let (next_guard, _) = timer_condvar
                .wait_timeout(guard, wait_duration)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard = next_guard;
        }
    }
}

pub(super) fn io_worker_loop(
    shared: Arc<(Mutex<SharedState>, Condvar, Condvar)>,
    waker: Option<Arc<dyn PlatformWaker>>,
    http: Arc<dyn HttpTransport>,
    launcher: Arc<dyn UrlLauncher>,
    sandbox_root: Option<PathBuf>,
) {
    let (lock, _, io_condvar) = &*shared;
    loop {
        let command = {
            let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            while !guard.shutdown && guard.io_queue.is_empty() {
                guard = io_condvar
                    .wait(guard)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            if guard.shutdown {
                return;
            }
            let Some(next) = guard.io_queue.pop_front() else {
                continue;
            };
            if guard.take_cancelled(next.task_id()) {
                guard.pending.remove(&next.task_id());
                continue;
            }
            next
        };

        let task_id = command.task_id();
        let event = execute_io_cmd(command, &*http, &*launcher, sandbox_root.as_deref());

        let emitted = {
            let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.shutdown {
                return;
            }
            guard.finish_task(task_id, event)
        };
        if emitted && let Some(ref platform_waker) = waker {
            let _ = platform_waker.wake();
        }
    }
}

fn execute_io_cmd(
    command: EffectCmd,
    http: &dyn HttpTransport,
    launcher: &dyn UrlLauncher,
    sandbox_root: Option<&Path>,
) -> EffectEvent {
    match command {
        EffectCmd::ReadFile { task_id, path } => read_file_event(task_id, &path, sandbox_root),
        EffectCmd::WriteFile {
            task_id,
            path,
            data,
        } => write_file_event(task_id, &path, &data, sandbox_root),
        EffectCmd::OpenUrl { task_id, url } => match validate_open_url(&url) {
            Ok(valid) => match launcher.open_url(valid) {
                Ok(()) => EffectEvent::TaskOk { task_id },
                Err(error) => EffectEvent::TaskError {
                    task_id,
                    error_code: 500,
                    message: error,
                },
            },
            Err(error) => EffectEvent::TaskError {
                task_id,
                error_code: 400,
                message: error,
            },
        },
        EffectCmd::HttpRequest {
            task_id,
            method,
            url,
            headers,
            body,
        } => match http.execute(&method, &url, &headers, &body) {
            Ok((status_code, response_body)) => EffectEvent::HttpResponse {
                task_id,
                status_code,
                body: response_body,
            },
            Err((error_code, message)) => EffectEvent::TaskError {
                task_id,
                error_code,
                message,
            },
        },
        other => EffectEvent::TaskError {
            task_id: other.task_id(),
            error_code: 500,
            message: String::from("unexpected command routed to I/O worker"),
        },
    }
}

fn read_file_event(task_id: u64, path: &str, sandbox_root: Option<&Path>) -> EffectEvent {
    match resolve_file_path(path, sandbox_root, false) {
        Ok(resolved) => match fs::read(&resolved) {
            Ok(data) => EffectEvent::FileData { task_id, data },
            Err(error) => {
                let code = if error.kind() == std::io::ErrorKind::NotFound {
                    404
                } else {
                    500
                };
                EffectEvent::TaskError {
                    task_id,
                    error_code: code,
                    message: format!("ReadFile failed for {path}: {error}"),
                }
            }
        },
        Err(error) => EffectEvent::TaskError {
            task_id,
            error_code: 403,
            message: error,
        },
    }
}

fn write_file_event(
    task_id: u64,
    path: &str,
    data: &[u8],
    sandbox_root: Option<&Path>,
) -> EffectEvent {
    match resolve_file_path(path, sandbox_root, true) {
        Ok(resolved) => {
            if let Some(parent) = resolved.parent()
                && !parent.as_os_str().is_empty()
                && let Err(error) = fs::create_dir_all(parent)
            {
                return EffectEvent::TaskError {
                    task_id,
                    error_code: 500,
                    message: format!("WriteFile failed creating parent dir: {error}"),
                };
            }
            match fs::write(&resolved, data) {
                Ok(()) => EffectEvent::TaskOk { task_id },
                Err(error) => EffectEvent::TaskError {
                    task_id,
                    error_code: 500,
                    message: format!("WriteFile failed for {path}: {error}"),
                },
            }
        }
        Err(error) => EffectEvent::TaskError {
            task_id,
            error_code: 403,
            message: error,
        },
    }
}

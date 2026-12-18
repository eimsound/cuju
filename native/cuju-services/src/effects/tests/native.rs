//! Native executor: timers, cancellation, shared state, and end-to-end effects.

use std::{env, fs, thread};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cuju_platform::{EffectCmd, EffectEvent, EffectExecutor, TASK_ID_INVALID};

use crate::effects::http::StdHttpTransport;
use crate::effects::mock::MockEffectExecutor;
use crate::effects::native::{
    NativeEffectExecutor, NativeEffectExecutorConfig, SharedState, MAX_RETAINED_CANCELLED,
};
use crate::effects::tests::support::{poll_until, CountingWaker, RecordingLauncher};
use crate::kv_storage::MemoryKvStorage;

#[test]
fn native_effect_executor_real_timer_cancel_file_sandbox_http_openurl_and_prompt_drop() {
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let sandbox = env::temp_dir().join(format!(
        "cuju_eff_sandbox_{}_{nanoseconds}",
        std::process::id()
    ));
    fs::create_dir_all(&sandbox).expect("create sandbox");

    // Spin up a tiny 1-request loopback HTTP/1.1 test server using pure std::net::TcpListener.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let server_thread = thread::spawn(move || {
        if let Ok((mut connection, _)) = listener.accept() {
            let mut buffer = [0u8; 1024];
            let _ = connection.read(&mut buffer);
            let response =
                "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello-world";
            let _ = connection.write_all(response.as_bytes());
            let _ = connection.flush();
        }
    });

    let waker = Arc::new(CountingWaker(AtomicUsize::new(0)));
    let launcher = Arc::new(RecordingLauncher(Mutex::new(Vec::new())));
    let mut executor = NativeEffectExecutor::with_config(NativeEffectExecutorConfig {
        storage: Box::new(MemoryKvStorage::new()),
        http_transport: Arc::new(StdHttpTransport::default()),
        url_launcher: launcher.clone(),
        sandbox_root: Some(sandbox.clone()),
        waker: Some(waker.clone()),
        io_worker_count: 2,
        ..NativeEffectExecutorConfig::default()
    });

    // 1. Real timer + cancelled long timer (must never stall Drop!)
    executor.submit(EffectCmd::Delay {
        task_id: 1,
        delay_milliseconds: 20,
    });
    executor.submit(EffectCmd::Delay {
        task_id: 2,
        delay_milliseconds: 60_000,
    });
    assert!(executor.cancel(2));
    let timer_events = poll_until(&mut executor, 1, Duration::from_secs(2));
    assert_eq!(timer_events, vec![EffectEvent::TimerFired { task_id: 1 }]);

    // 2. Real WriteFile + ReadFile inside sandbox + traversal escape rejection
    executor.submit(EffectCmd::WriteFile {
        task_id: 3,
        path: String::from("sub/hello.txt"),
        data: b"cuju-native".to_vec(),
    });
    let write_events = poll_until(&mut executor, 1, Duration::from_secs(2));
    assert_eq!(write_events, vec![EffectEvent::TaskOk { task_id: 3 }]);

    executor.submit(EffectCmd::ReadFile {
        task_id: 4,
        path: String::from("sub/hello.txt"),
    });
    executor.submit(EffectCmd::ReadFile {
        task_id: 5,
        path: String::from("../escape.txt"),
    });
    let file_events = poll_until(&mut executor, 2, Duration::from_secs(2));
    assert!(file_events.contains(&EffectEvent::FileData {
        task_id: 4,
        data: b"cuju-native".to_vec(),
    }));
    assert!(file_events.iter().any(|event| matches!(
        event,
        EffectEvent::TaskError {
            task_id: 5,
            error_code: 403,
            ..
        }
    )));

    // 3. Real loopback HTTP/1.1 GET
    executor.submit(EffectCmd::HttpRequest {
        task_id: 6,
        method: String::from("GET"),
        url: format!("http://127.0.0.1:{port}/ping"),
        headers: String::from("X-Test: 1"),
        body: Vec::new(),
    });
    let http_events = poll_until(&mut executor, 1, Duration::from_secs(2));
    assert_eq!(
        http_events,
        vec![EffectEvent::HttpResponse {
            task_id: 6,
            status_code: 200,
            body: b"hello-world".to_vec(),
        }]
    );

    // 4. Safe OpenUrl via injectable launcher + unsafe scheme rejection
    executor.submit(EffectCmd::OpenUrl {
        task_id: 7,
        url: String::from("https://cuju.dev/docs"),
    });
    executor.submit(EffectCmd::OpenUrl {
        task_id: 8,
        url: String::from("file:///etc/passwd"),
    });
    let url_events = poll_until(&mut executor, 2, Duration::from_secs(2));
    assert!(url_events.contains(&EffectEvent::TaskOk { task_id: 7 }));
    assert!(url_events.iter().any(|event| matches!(
        event,
        EffectEvent::TaskError {
            task_id: 8,
            error_code: 400,
            ..
        }
    )));
    assert_eq!(
        launcher.0.lock().unwrap().as_slice(),
        &[String::from("https://cuju.dev/docs")]
    );

    // 5. Drop with an active 60-second timer must exit promptly (< 1s)!
    executor.submit(EffectCmd::Delay {
        task_id: 99,
        delay_milliseconds: 60_000,
    });
    let drop_start = Instant::now();
    drop(executor);
    assert!(
        drop_start.elapsed() < Duration::from_secs(1),
        "NativeEffectExecutor::drop() hung instead of shutting down promptly"
    );

    let _ = server_thread.join();
    let _ = fs::remove_dir_all(&sandbox);
    assert!(waker.0.load(Ordering::Relaxed) >= 5);
}

#[test]
fn native_effect_executor_handles_max_delay_without_instant_overflow_panic() {
    let mut executor = NativeEffectExecutor::new(None);
    executor.submit(EffectCmd::Delay {
        task_id: 42,
        delay_milliseconds: u64::MAX,
    });
    assert_eq!(executor.pending_count(), 1);
    assert!(executor.cancel(42));
    assert_eq!(executor.pending_count(), 0);
    assert!(executor.poll_events().is_empty());

    let drop_start = Instant::now();
    drop(executor);
    assert!(drop_start.elapsed() < Duration::from_secs(1));
}

#[test]
fn cancel_task_id_invalid_is_ignored_and_preserves_unsolicited_events() {
    // 1. MockEffectExecutor
    let mut mock = MockEffectExecutor::new();
    mock.inject_event(EffectEvent::files_dropped_from_paths(
        TASK_ID_INVALID,
        &["/tmp/a.png"],
    ));
    mock.inject_event(EffectEvent::UrlNavigated {
        task_id: TASK_ID_INVALID,
        url_path: String::from("/settings"),
    });

    assert!(!mock.cancel(TASK_ID_INVALID));
    mock.submit(EffectCmd::CancelTask {
        task_id: 10,
        target_task_id: TASK_ID_INVALID,
    });
    assert!(!mock.cancelled_tasks.contains(&TASK_ID_INVALID));

    let mock_events = mock.poll_events();
    assert_eq!(mock_events.len(), 2);
    assert!(matches!(mock_events[0], EffectEvent::FilesDropped { .. }));
    assert!(matches!(mock_events[1], EffectEvent::UrlNavigated { .. }));

    // 2. NativeEffectExecutor
    let mut native = NativeEffectExecutor::new(None);
    native.inject_event(EffectEvent::files_dropped_from_paths(
        TASK_ID_INVALID,
        &["/tmp/b.svg"],
    ));
    native.inject_event(EffectEvent::UrlNavigated {
        task_id: TASK_ID_INVALID,
        url_path: String::from("/home"),
    });

    assert!(!native.cancel(TASK_ID_INVALID));
    native.submit(EffectCmd::CancelTask {
        task_id: 20,
        target_task_id: TASK_ID_INVALID,
    });

    let native_events = native.poll_events();
    assert_eq!(native_events.len(), 2);
    assert!(matches!(native_events[0], EffectEvent::FilesDropped { .. }));
    assert!(matches!(native_events[1], EffectEvent::UrlNavigated { .. }));

    // Verify `cancelled` set was not poisoned with `0`
    {
        let (lock, _, _) = &*native.shared;
        let state = lock.lock().unwrap();
        assert!(!state.cancelled.contains(&TASK_ID_INVALID));
    }
}

#[test]
fn shared_state_cancelled_set_stays_bounded() {
    let mut state = SharedState::new();
    for task_id in 1..=(MAX_RETAINED_CANCELLED as u64 + 500) {
        state.mark_cancelled(task_id);
    }
    assert!(
        state.cancelled.len() <= MAX_RETAINED_CANCELLED,
        "cancelled set grew to {} > {}",
        state.cancelled.len(),
        MAX_RETAINED_CANCELLED
    );

    // Finishing a cancelled task immediately removes its tombstone
    state.mark_cancelled(999_999);
    assert!(state.cancelled.contains(&999_999));
    assert!(!state.finish_task(999_999, EffectEvent::TaskOk { task_id: 999_999 }));
    assert!(!state.cancelled.contains(&999_999));
}

//! Mock executor behaviour.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cuju_platform::{EffectCmd, EffectEvent, EffectExecutor};

use crate::effects::mock::MockEffectExecutor;
use crate::effects::tests::support::CountingWaker;
use crate::kv_storage::MemoryKvStorage;

#[test]
fn mock_effect_executor_timers_cancellation_storage_and_scriptable_completions() {
    let waker = Arc::new(CountingWaker(AtomicUsize::new(0)));
    let mut mock = MockEffectExecutor::with_storage(
        Box::new(MemoryKvStorage::new()),
        Some(waker.clone()),
    );

    // Schedule two timers and cancel the first one before time advances
    mock.submit(EffectCmd::Delay {
        task_id: 1,
        delay_milliseconds: 100,
    });
    mock.submit(EffectCmd::Delay {
        task_id: 2,
        delay_milliseconds: 250,
    });
    assert_eq!(mock.pending_count(), 2);
    mock.submit(EffectCmd::CancelTask {
        task_id: 3,
        target_task_id: 1,
    });
    assert_eq!(mock.pending_count(), 1);

    // Advance past task 1 (cancelled -> must NOT fire!)
    assert_eq!(mock.advance_time_ms(150), 0);
    assert!(mock.poll_events().is_empty());

    // Advance past task 2 -> fires deterministically
    assert_eq!(mock.advance_time_ms(100), 1);
    assert_eq!(mock.poll_events(), vec![EffectEvent::TimerFired { task_id: 2 }]);
    assert_eq!(mock.pending_count(), 0);

    // Storage commands execute directly against attached KvStorage
    mock.submit(EffectCmd::StorageSet {
        task_id: 4,
        key: String::from("theme"),
        value: b"dark".to_vec(),
    });
    mock.submit(EffectCmd::StorageGet {
        task_id: 5,
        key: String::from("theme"),
    });
    mock.submit(EffectCmd::StorageRemove {
        task_id: 6,
        key: String::from("theme"),
    });
    mock.submit(EffectCmd::StorageGet {
        task_id: 7,
        key: String::from("theme"),
    });
    assert_eq!(
        mock.poll_events(),
        vec![
            EffectEvent::TaskOk { task_id: 4 },
            EffectEvent::StorageValue {
                task_id: 5,
                found: true,
                key: String::from("theme"),
                value: b"dark".to_vec(),
            },
            EffectEvent::TaskOk { task_id: 6 },
            EffectEvent::StorageValue {
                task_id: 7,
                found: false,
                key: String::from("theme"),
                value: Vec::new(),
            },
        ]
    );

    // Scriptable HTTP + File + Cancelled late completion ignored
    mock.submit(EffectCmd::HttpRequest {
        task_id: 8,
        method: String::from("GET"),
        url: String::from("http://example.invalid/data"),
        headers: String::new(),
        body: Vec::new(),
    });
    mock.submit(EffectCmd::ReadFile {
        task_id: 9,
        path: String::from("notes.txt"),
    });
    assert!(mock.complete_http(8, 201, b"ok".to_vec()));
    assert!(mock.cancel(9));
    assert!(!mock.complete_file(9, b"should be dropped".to_vec()));

    mock.inject_event(EffectEvent::files_dropped_from_paths(0, &["/tmp/a.png"]));
    assert_eq!(
        mock.poll_events(),
        vec![
            EffectEvent::HttpResponse {
                task_id: 8,
                status_code: 201,
                body: b"ok".to_vec(),
            },
            EffectEvent::FilesDropped {
                task_id: 0,
                paths: String::from("/tmp/a.png"),
            },
        ]
    );

    // Safe OpenUrl validation
    mock.submit(EffectCmd::OpenUrl {
        task_id: 10,
        url: String::from("https://cleverlang.org"),
    });
    mock.submit(EffectCmd::OpenUrl {
        task_id: 11,
        url: String::from("javascript:alert(1)"),
    });
    let url_events = mock.poll_events();
    assert_eq!(url_events[0], EffectEvent::TaskOk { task_id: 10 });
    assert!(matches!(
        url_events[1],
        EffectEvent::TaskError {
            task_id: 11,
            error_code: 400,
            ..
        }
    ));
    assert_eq!(mock.opened_urls(), &[String::from("https://cleverlang.org")]);
    assert!(waker.0.load(Ordering::Relaxed) >= 5);
}

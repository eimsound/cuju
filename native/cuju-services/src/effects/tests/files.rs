//! File effect sandbox escapes.

#[cfg(unix)]
use std::time::{Duration, SystemTime, UNIX_EPOCH};
#[cfg(unix)]
use std::{env, fs};

#[cfg(unix)]
use cuju_platform::{EffectCmd, EffectEvent, EffectExecutor};

#[cfg(unix)]
use crate::effects::file_sandbox::resolve_file_path;
#[cfg(unix)]
use crate::effects::native::{NativeEffectExecutor, NativeEffectExecutorConfig};
#[cfg(unix)]
use crate::effects::tests::support::poll_until;

#[cfg(unix)]
#[test]
fn resolve_and_write_file_blocks_existing_and_dangling_symlink_escapes_and_backslashes() {
    use std::os::unix::fs::symlink;

    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let base = env::temp_dir().join(format!(
        "cuju_symlink_sec_{}_{nanoseconds}",
        std::process::id()
    ));
    let sandbox = base.join("sandbox");
    let outside = base.join("outside");
    fs::create_dir_all(sandbox.join("sub")).expect("create sandbox/sub");
    fs::create_dir_all(&outside).expect("create outside");

    // 1. Existing symlink pointing to an existing outside file
    let outside_existing = outside.join("victim.txt");
    fs::write(&outside_existing, b"original-secret").expect("write victim");
    symlink(&outside_existing, sandbox.join("sub/existing_link.txt")).expect("symlink existing");

    // 2. Dangling symlink pointing to a non-existent outside file
    let outside_dangling = outside.join("created_by_escape.txt");
    symlink(&outside_dangling, sandbox.join("sub/dangling_link.txt")).expect("symlink dangling");

    // 3. Symlink ancestor directory pointing outside sandbox
    symlink(&outside, sandbox.join("escape_dir")).expect("symlink ancestor dir");

    // 4. Dangling symlink ancestor directory
    symlink(outside.join("no_such_dir"), sandbox.join("dangling_dir"))
        .expect("symlink dangling dir");

    // Backslash rejection in sandboxed relative paths
    assert!(resolve_file_path("sub\\evil.txt", Some(&sandbox), true).is_err());
    assert!(resolve_file_path("sub\\evil.txt", Some(&sandbox), false).is_err());

    let mut executor = NativeEffectExecutor::with_config(NativeEffectExecutorConfig {
        sandbox_root: Some(sandbox.clone()),
        ..NativeEffectExecutorConfig::default()
    });

    // Attempt WriteFile through all 4 symlink escape vectors + backslash
    executor.submit(EffectCmd::WriteFile {
        task_id: 1,
        path: String::from("sub/existing_link.txt"),
        data: b"PWNED-EXISTING".to_vec(),
    });
    executor.submit(EffectCmd::WriteFile {
        task_id: 2,
        path: String::from("sub/dangling_link.txt"),
        data: b"PWNED-DANGLING".to_vec(),
    });
    executor.submit(EffectCmd::WriteFile {
        task_id: 3,
        path: String::from("escape_dir/new_outside.txt"),
        data: b"PWNED-DIR".to_vec(),
    });
    executor.submit(EffectCmd::WriteFile {
        task_id: 4,
        path: String::from("dangling_dir/new_outside.txt"),
        data: b"PWNED-DANGLING-DIR".to_vec(),
    });
    executor.submit(EffectCmd::WriteFile {
        task_id: 5,
        path: String::from("sub\\backslash.txt"),
        data: b"PWNED-BACKSLASH".to_vec(),
    });

    let events = poll_until(&mut executor, 5, Duration::from_secs(2));
    assert_eq!(events.len(), 5);
    for expected_task_id in 1..=5u64 {
        assert!(
            events.iter().any(|event| matches!(
                event,
                EffectEvent::TaskError {
                    task_id,
                    error_code: 403,
                    ..
                } if *task_id == expected_task_id
            )),
            "expected 403 TaskError for escape task {expected_task_id}, got {events:?}"
        );
    }

    // Confirm outside files were NOT modified or created!
    assert_eq!(
        fs::read(&outside_existing).expect("read victim"),
        b"original-secret"
    );
    assert!(
        !outside_dangling.exists(),
        "dangling symlink target must NOT be created outside sandbox"
    );
    assert!(
        !outside.join("new_outside.txt").exists(),
        "symlink ancestor target must NOT be created outside sandbox"
    );

    drop(executor);
    let _ = fs::remove_dir_all(&base);
}

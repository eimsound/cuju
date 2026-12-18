//! Shared fixtures: self-cleaning temp directories and fake executables.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) struct TempDirGuard(pub(super) PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn make_temp_dir(label: &str) -> TempDirGuard {
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let sequence = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "cuju_cli_test_{label}_{}_{sequence}_{nanoseconds}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).expect("create temp test dir");
    TempDirGuard(directory)
}

pub(super) fn write_fake_executable(path: &Path) {
    write_executable_script(path, "#!/bin/sh\nexit 0\n");
}

/// Writes `script` to `path` (creating parent directories) and marks it executable.
pub(super) fn write_executable_script(path: &Path, script: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fake bin parent");
    }
    fs::write(path, script).expect("write fake executable");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path).expect("stat fake bin").permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions).expect("chmod +x fake bin");
    }
}

//! Shared fixtures: temporary directories and env lookup.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) struct TempDirGuard(pub(super) PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn make_temp_dir(prefix: &str) -> TempDirGuard {
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "cuju_runner_{prefix}_{}_{nanoseconds}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).expect("create temp test dir");
    TempDirGuard(directory)
}

pub(super) fn env_lookup<'a>(
    map: &'a HashMap<&'a str, &'a str>,
) -> impl Fn(&str) -> Option<String> + 'a {
    move |key| map.get(key).map(|value| (*value).to_owned())
}

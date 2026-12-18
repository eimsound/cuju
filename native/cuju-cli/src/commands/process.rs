//! Running child processes and managing temporary files.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::CliError;

static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) fn run_checked_command(mut command: Command, label: &str) -> Result<String, CliError> {
    let output = command.output().map_err(|error| {
        CliError::process(label, None, format!("failed to spawn `{label}`: {error}"))
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if stderr.trim().is_empty() {
            stdout.into_owned()
        } else {
            stderr.into_owned()
        };
        return Err(CliError::process(label, output.status.code(), detail));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub(super) fn unique_temp_path(label: &str, extension: &str) -> PathBuf {
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let sequence = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    env::temp_dir().join(format!(
        "cuju_cli_{label}_{}_{sequence}_{nanoseconds}.{extension}",
        std::process::id()
    ))
}

pub(super) struct TempFileGuard(pub(super) PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

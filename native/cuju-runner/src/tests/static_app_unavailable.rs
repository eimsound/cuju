//! Without `static-app`, a run that needs the statically linked app fails with a typed error.

use crate::cli::{RunnerConfig, RunnerMode};
use crate::host::{RunnerError, run_headless};

#[test]
fn headless_run_without_hot_reload_reports_static_app_not_linked() {
    let config = RunnerConfig {
        mode: RunnerMode::HeadlessSoftware,
        hot_reload: false,
        frames: 1,
        ..RunnerConfig::default()
    };
    match run_headless(&config) {
        Err(RunnerError::StaticAppNotLinked) => {}
        Err(other) => panic!("expected StaticAppNotLinked, got {other}"),
        Ok(_) => panic!("expected StaticAppNotLinked, got a successful run"),
    }
}

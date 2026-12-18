use std::env;
use std::path::PathBuf;

use cuju_clever_build::CleverBuildConfig;

fn main() {
    let manifest_directory =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set"));
    let entry = manifest_directory.join("clever/src/lib.clvr");

    cuju_clever_build::build(
        &CleverBuildConfig::new(entry, "cuju_runner_clever", "cuju_runner_clever.rs")
            .with_symbol_prefix("cuju_runner_clv"),
    );
}

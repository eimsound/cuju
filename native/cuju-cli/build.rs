use std::env;
use std::path::PathBuf;

use cuju_clever_build::CleverBuildConfig;

fn main() {
    let manifest_directory =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set"));

    cuju_clever_build::build(&CleverBuildConfig {
        entry: manifest_directory.join("clever/src/lib.clvr"),
        library_name: "cuju_cli_clever".to_string(),
        rust_file_name: "cuju_cli_clever.rs".to_string(),
        symbol_prefix: Some("cuju_cli_clv".to_string()),
        extra_watch_directories: Vec::new(),
    });
}

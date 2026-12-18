//! Regression guard: `cuju-host`'s own dependency graph must never enable `cuju-abi/static-app`.
//!
//! That feature makes `cuju-abi`'s build script compile a whole example Clever app (the Gallery
//! by default) and links it into `libcuju_host.a` / `libcuju_host.so`, which no app linking the
//! host uses. `cuju-runner` turns it on by default for its own binary and tests, so a dependency
//! on `cuju-runner` without `default-features = false` (or any crate forwarding `static-app`)
//! would bring it back silently. `cargo tree` resolves features exactly as
//! `cargo build -p cuju-host` (and a path dependency on `cuju-host` from another workspace) does.
//!
//! The query is for the platform the test runs on (`cargo tree`'s default target, the host), so
//! it needs only the package sources a normal `cargo test` has already fetched and works offline;
//! `--target all` would need the sources of every platform's dependencies. `cuju-host` reaches
//! `cuju-abi` only through its unconditional dependencies (`cuju-runner`, `cuju-testing`), so the
//! host's answer holds on every platform.

use std::env;
use std::path::Path;
use std::process::Command;

/// Features `cargo tree` reports as enabled on `cuju-abi` for `cuju-host`'s normal and build
/// dependencies on the host platform.
fn cuju_abi_features_enabled_by_cuju_host() -> Vec<String> {
    let cargo_binary = env::var("CARGO").unwrap_or_else(|_| String::from("cargo"));
    let workspace_manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml");
    let output = Command::new(&cargo_binary)
        .arg("tree")
        .arg("--manifest-path")
        .arg(&workspace_manifest)
        .args(["--package", "cuju-host", "--invert", "cuju-abi"])
        .args(["--edges", "features,normal,build"])
        .args(["--prefix", "none", "--locked"])
        .output()
        .expect("invoke `cargo tree`");
    assert!(
        output.status.success(),
        "`cargo tree` failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf-8 `cargo tree` output");
    stdout
        .lines()
        .filter_map(|line| line.strip_prefix("cuju-abi feature \""))
        .filter_map(|rest| rest.split('"').next())
        .map(ToString::to_string)
        .collect()
}

#[test]
fn cuju_host_dependency_graph_never_enables_static_app() {
    let features = cuju_abi_features_enabled_by_cuju_host();
    // The query must see `cuju-abi` at all, or an empty answer would pass vacuously.
    assert!(
        features.iter().any(|feature| feature == "default"),
        "`cargo tree` did not report cuju-abi's features: {features:?}"
    );
    assert!(
        !features.iter().any(|feature| feature == "static-app"),
        "cuju-host enables cuju-abi/static-app, which compiles an example app into the host \
         library; depend on cuju-runner with `default-features = false`: {features:?}"
    );
}

//! The web build must use the `clever` version the project pins, not the caller's directory's.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use crate::web_build::compile::{WebTempDir, emit_wasm_c};

/// A stand-in for the `clever` launcher: writes the first pin found from its working directory
/// upwards to the file after `-o`.
const LAUNCHER: &str = r#"#!/bin/sh
d=$(pwd)
while [ ! -f "$d/clever-toolchain" ] && [ -n "$d" ]; do d=${d%/*}; done
[ -f "$2" ] || { echo "no input file $2" >&2; exit 1; }
while [ "$1" != -o ]; do shift; done
cat "$d/clever-toolchain" > "$2"
"#;

#[test]
fn wasm_compile_uses_the_toolchain_pinned_by_each_project() {
    let temporary =
        WebTempDir::create_in(&std::env::temp_dir(), "test_pin").expect("test directory");
    let launcher = temporary.file("launcher.sh");
    fs::write(&launcher, LAUNCHER).unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();

    for version in ["7.0.1", "7.0.2"] {
        let project = temporary.file(version);
        fs::create_dir_all(project.join("src")).unwrap();
        fs::write(project.join("clever-toolchain"), version).unwrap();
        let entry = project.join("src/main.clvr");
        fs::write(&entry, "export fun answer(): U32 = 42u32\n").unwrap();

        let output_source = project.join("app.c");
        emit_wasm_c(launcher.to_str().unwrap(), &entry, false, &output_source)
            .expect("launcher runs");
        assert_eq!(fs::read_to_string(&output_source).unwrap(), version);
    }
}

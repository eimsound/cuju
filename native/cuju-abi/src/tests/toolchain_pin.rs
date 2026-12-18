//! `clever` must run where the entry's own `clever-toolchain` applies, not in the caller's directory.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::support::{make_unique_temp_dir, write_abi_fixture_pkg};
use crate::app::compile::emit_c_source;
use crate::app::so_cache::clever_version_fingerprint;
use crate::clever_command;

/// A stand-in for the `clever` launcher: finds the pin from its working directory upwards, then
/// prints it (`--version`) or writes it to the file after `-o`.
const LAUNCHER: &str = r#"#!/bin/sh
d=$(pwd)
while [ ! -f "$d/clever-toolchain" ] && [ -n "$d" ]; do d=${d%/*}; done
read -r version < "$d/clever-toolchain"
[ "$1" = --version ] && { echo "$version"; exit 0; }
[ -f "$2" ] || { echo "no input file $2" >&2; exit 1; }
while [ "$1" != -o ]; do shift; done
echo "$version" > "$2"
"#;

fn write_launcher(directory: &Path) -> PathBuf {
    let binary_path = directory.join("launcher.sh");
    fs::write(&binary_path, LAUNCHER).expect("write launcher");
    fs::set_permissions(&binary_path, fs::Permissions::from_mode(0o755))
        .expect("make launcher executable");
    binary_path
}

fn write_pinned_pkg(directory: &Path, version: &str) -> PathBuf {
    let entry = write_abi_fixture_pkg(directory, "Pinned");
    fs::write(directory.join("clever-toolchain"), format!("{version}\n")).expect("write pin");
    entry
}

#[test]
fn dynamic_library_compile_and_cache_key_use_each_package_pin() {
    let temporary_directory = make_unique_temp_dir("toolchain_pin");
    let launcher = write_launcher(&temporary_directory.0);
    let binary = launcher.to_str().expect("utf-8 temp path");

    for version in ["7.0.1", "7.0.2"] {
        let entry = write_pinned_pkg(&temporary_directory.0.join(version), version);
        let c_source_path = temporary_directory.0.join(format!("{version}.c"));
        emit_c_source(binary, false, &entry, &c_source_path).expect("launcher accepts the entry");
        assert_eq!(fs::read_to_string(&c_source_path).unwrap().trim(), version);
        assert_eq!(clever_version_fingerprint(binary, &entry), version);
    }
}

#[test]
fn cache_fingerprint_follows_a_pin_edited_between_compiles() {
    let temporary_directory = make_unique_temp_dir("toolchain_repin");
    let launcher = write_launcher(&temporary_directory.0);
    let binary = launcher.to_str().expect("utf-8 temp path");
    let entry = write_pinned_pkg(&temporary_directory.0.join("app"), "7.0.1");
    assert_eq!(clever_version_fingerprint(binary, &entry), "7.0.1");
    fs::write(
        temporary_directory.0.join("app/clever-toolchain"),
        "7.0.2\n",
    )
    .unwrap();
    assert_eq!(clever_version_fingerprint(binary, &entry), "7.0.2");
}

#[test]
fn relative_binary_and_entry_paths_still_name_the_callers_files() {
    let current_directory = std::env::current_dir().expect("current directory");

    let (command, entry) = clever_command("./tools/clever", Path::new("src/lib.rs")).unwrap();
    assert_eq!(
        Path::new(command.get_program()),
        current_directory.join("tools/clever")
    );
    assert_eq!(entry, current_directory.join("src/lib.rs"));
    assert_eq!(
        command.get_current_dir(),
        Some(current_directory.join("src").as_path())
    );

    let (command, _) = clever_command("clever", Path::new("no_such_dir/main.clvr")).unwrap();
    assert_eq!(command.get_program(), "clever");
    assert_eq!(command.get_current_dir(), None);
}

/// The launcher prints the variable named by its first argument, as `clever` would see it.
const PRINT_VAR: &str = "#!/bin/sh\neval \"echo \\$$1\"\n";

/// Runs itself again as a child: changing this process's own environment would race other tests.
#[test]
fn relative_directories_in_the_environment_keep_their_meaning() {
    const VARS: [&str; 3] = ["CLEVER_TOOLCHAIN", "CLEVER_STD", "CLEVER_CACHE"];
    const CHILD: &str = "CUJU_TEST_LAUNCHER";
    let current_directory = std::env::current_dir().expect("current directory");

    if let Ok(binary) = std::env::var(CHILD) {
        for variable_name in VARS {
            let (mut command, _) = clever_command(&binary, Path::new("src/lib.rs")).unwrap();
            let seen = command
                .arg(variable_name)
                .output()
                .expect("launcher runs")
                .stdout;
            let expected = current_directory
                .join("rel")
                .join(variable_name)
                .display()
                .to_string();
            assert_eq!(
                String::from_utf8(seen).unwrap().trim(),
                expected,
                "{variable_name}"
            );
        }
        return;
    }

    let temporary_directory = make_unique_temp_dir("toolchain_env");
    let launcher = write_launcher(&temporary_directory.0);
    fs::write(&launcher, PRINT_VAR).unwrap();
    let mut child = Command::new(std::env::current_exe().expect("test binary"));
    child.args([
        "--exact",
        "tests::toolchain_pin::relative_directories_in_the_environment_keep_their_meaning",
    ]);
    child.env(CHILD, &launcher);
    for variable_name in VARS {
        child.env(variable_name, Path::new("rel").join(variable_name));
    }
    let output = child.output().expect("child test run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "the child ran no test"
    );
}

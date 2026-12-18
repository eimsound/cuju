//! The same input must give byte-identical output, whatever the temporary and project paths.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use crate::web_build::build_web_bundle;
use crate::web_build::compile::{WebTempDir, compile_clever_to_wasm_in};

/// A minimal Direct-ABI app: enough for a whole bundle, small enough to compile in seconds.
const DIRECT_ABI_APP: &str = r#"package tiny_web

export fun cuju_init(width: U32, height: U32): U32 = width +% height

export fun cuju_step(x: U32): U32 = x +% 1u32
"#;

fn temp_dir(label: &str) -> WebTempDir {
    WebTempDir::create_in(&std::env::temp_dir(), label).expect("create test directory")
}

fn write_project(directory: &Path) {
    fs::create_dir_all(directory.join("src")).unwrap();
    fs::create_dir_all(directory.join("assets/fonts")).unwrap();
    fs::write(directory.join("src/main.clvr"), DIRECT_ABI_APP).unwrap();
    fs::write(
        directory.join("clever.toml"),
        "[package]\nname = \"tiny_web\"\n",
    )
    .unwrap();
    fs::write(
        directory.join("cuju.toml"),
        "[app]\nname = \"tiny_web\"\napp_id = \"dev.cuju.tiny_web\"\nversion = \"0.1.0\"\n\
         title = \"Tiny\"\nentry = \"src/main.clvr\"\nwidth = 320\nheight = 240\n\n\
         [assets]\ndir = \"assets\"\n",
    )
    .unwrap();
    fs::write(directory.join("assets/fonts/inter.woff2"), b"wOF2FAKE").unwrap();
}

/// Relative path -> contents of every file below `root`.
fn read_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let relative_path = path.strip_prefix(root).unwrap().to_path_buf();
                files.insert(relative_path, fs::read(&path).unwrap());
            }
        }
    }
    files
}

fn assert_same_tree(first: &BTreeMap<PathBuf, Vec<u8>>, second: &BTreeMap<PathBuf, Vec<u8>>) {
    let names = |tree: &BTreeMap<PathBuf, Vec<u8>>| tree.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(first), names(second), "bundle file names differ");
    for (name, bytes) in first {
        assert!(
            bytes == &second[name],
            "{} differs between builds",
            name.display()
        );
    }
}

#[test]
fn web_bundle_is_byte_identical_across_builds_and_project_directories() {
    let temporary = temp_dir("test_bundle");
    let (first, second) = (
        temporary.file("first"),
        temporary.file("other_place/second"),
    );
    write_project(&first);
    write_project(&second);

    for release in [false, true] {
        let builds = [(&first, "a"), (&first, "b"), (&second, "a")].map(|(project, label)| {
            let output = project.join("dist").join(format!("{label}_{release}"));
            build_web_bundle(project, release, Some(&output)).expect("web build");
            read_tree(&output)
        });
        assert!(builds[0].keys().any(|path| {
            path.extension()
                .is_some_and(|extension| extension == "wasm")
        }));
        assert_same_tree(&builds[0], &builds[1]);
        assert_same_tree(&builds[0], &builds[2]);
    }
}

#[test]
fn concurrent_wasm_compiles_share_a_temp_root_without_mixing_outputs() {
    let temporary = temp_dir("test_concurrent");
    let sources: Vec<PathBuf> = (0..3)
        .map(|i| {
            let path = temporary.file(&format!("entry_{i}.clvr"));
            let text = format!("export fun answer(x: U32): U32 = x +% {}u32\n", 1000 + i);
            fs::write(&path, text).unwrap();
            path
        })
        .collect();
    let (serial_root, shared_root) = (
        temporary.file("serial"),
        temporary.file("a/longer/shared_root"),
    );
    fs::create_dir_all(&serial_root).unwrap();
    fs::create_dir_all(&shared_root).unwrap();

    let compile = |entry: &Path, root: &Path| {
        compile_clever_to_wasm_in(entry, false, root).expect("compile to wasm")
    };
    let serial: Vec<_> = sources
        .iter()
        .map(|source| compile(source, &serial_root))
        .collect();
    assert!(
        serial[0] != serial[1] && serial[1] != serial[2],
        "fixtures must differ"
    );

    let concurrent: Vec<_> = thread::scope(|scope| {
        let workers: Vec<_> = sources
            .iter()
            .map(|source| scope.spawn(|| compile(source, &shared_root)))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    });
    assert!(
        serial == concurrent,
        "a concurrent build produced another build's bytes"
    );

    for root in [&serial_root, &shared_root] {
        assert_eq!(
            fs::read_dir(root).unwrap().count(),
            0,
            "temporary files left behind"
        );
    }
}

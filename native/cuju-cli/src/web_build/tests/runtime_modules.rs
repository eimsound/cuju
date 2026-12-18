//! Automatic ESM import graph discovery tests for `<cuju>/web/src/`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::codegen::detect_cuju_repo_root;
use crate::web_build::compile::WebTempDir;
use crate::web_build::{
    WEB_RUNTIME_ENTRY, discover_web_runtime_modules, extract_relative_esm_specifiers,
};

fn temp_runtime_dir(label: &str) -> WebTempDir {
    WebTempDir::create_in(&std::env::temp_dir(), label).expect("create temp runtime dir")
}

fn write_module(root: &Path, relative_path: &str, content: &str) {
    let path = root.join(relative_path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn collect_all_js_files(root: &Path) -> BTreeSet<String> {
    let mut output = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|extension| extension.to_str()) == Some("js") {
                let relative_path = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                output.insert(relative_path);
            }
        }
    }
    output
}

#[test]
fn discovered_web_runtime_modules_match_all_live_modules_in_web_src() {
    let repository_root = detect_cuju_repo_root().expect("test must run inside cuju workspace");
    let web_source = repository_root.join("web").join("src");

    let discovered = discover_web_runtime_modules(&web_source).expect("discover live web/src");
    let discovered_again = discover_web_runtime_modules(&web_source).expect("deterministic repeat");
    assert_eq!(
        discovered, discovered_again,
        "module discovery must be strictly deterministic"
    );
    assert_eq!(
        discovered.last().map(String::as_str),
        Some(WEB_RUNTIME_ENTRY),
        "entry module index.js must appear last in topological post-order"
    );

    let discovered_set: BTreeSet<String> = discovered.iter().cloned().collect();
    assert_eq!(
        discovered_set.len(),
        discovered.len(),
        "discovered module list must not contain duplicates"
    );

    let live_files = collect_all_js_files(&web_source);
    let missing: Vec<_> = live_files.difference(&discovered_set).collect();
    let extra: Vec<_> = discovered_set.difference(&live_files).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "ESM graph discovery mismatch against web/src: missing={missing:?}, extra={extra:?}"
    );
}

#[test]
fn discovers_nested_imports_and_reexports_in_topological_order() {
    let temporary = temp_runtime_dir("esm_nested");
    let root = temporary.file("src");
    write_module(
        &root,
        "index.js",
        "export * from './entry_a.js';\nexport { b } from './nested/entry_b.js';\n",
    );
    write_module(
        &root,
        "entry_a.js",
        "import { leaf } from './shared/leaf.js';\nimport './side_effect.js';\nexport const a = leaf;\n",
    );
    write_module(
        &root,
        "nested/entry_b.js",
        "import {\n  helper,\n  from as aliasedFrom,\n} from '../shared/mid.js';\nexport const b = helper + aliasedFrom;\n",
    );
    write_module(
        &root,
        "shared/mid.js",
        "export * as leafNs from './leaf.js';\nexport const helper = 1;\nexport const from = 2;\n",
    );
    write_module(&root, "shared/leaf.js", "export const leaf = 42;\n");
    write_module(&root, "side_effect.js", "globalThis.__side = true;\n");

    let discovered = discover_web_runtime_modules(&root).expect("discover nested graph");
    assert_eq!(
        discovered,
        vec![
            "shared/leaf.js",
            "side_effect.js",
            "entry_a.js",
            "shared/mid.js",
            "nested/entry_b.js",
            "index.js",
        ]
    );

    // Every acyclic dependency appears before every importer
    let position = |module_name: &str| {
        discovered
            .iter()
            .position(|entry| entry == module_name)
            .unwrap()
    };
    assert!(position("shared/leaf.js") < position("entry_a.js"));
    assert!(position("shared/leaf.js") < position("shared/mid.js"));
    assert!(position("shared/mid.js") < position("nested/entry_b.js"));
    assert!(position("entry_a.js") < position("index.js"));
    assert!(position("nested/entry_b.js") < position("index.js"));
}

#[test]
fn handles_cyclic_and_self_referencing_esm_graphs_deterministically() {
    let temporary = temp_runtime_dir("esm_cycles");
    let root = temporary.file("src");
    write_module(&root, "index.js", "export { a } from './a.js';\n");
    write_module(
        &root,
        "a.js",
        "import { b } from './b.js';\nimport './a.js';\nexport const a = b;\n",
    );
    write_module(
        &root,
        "b.js",
        "import { c } from './sub/c.js';\nexport const b = c;\n",
    );
    write_module(
        &root,
        "sub/c.js",
        "import { a } from '../a.js';\nexport const c = a;\n",
    );

    let first = discover_web_runtime_modules(&root).expect("cycles must terminate cleanly");
    let second = discover_web_runtime_modules(&root).expect("repeat discovery");
    assert_eq!(first, second);
    assert_eq!(first, vec!["sub/c.js", "b.js", "a.js", "index.js"]);
}

#[test]
fn rejects_missing_entry_missing_target_traversal_and_symlink_escapes() {
    // 1. Missing index.js
    let temporary = temp_runtime_dir("esm_errors");
    let empty = temporary.file("empty");
    fs::create_dir_all(&empty).unwrap();
    let error = discover_web_runtime_modules(&empty).expect_err("missing index.js must fail");
    assert!(
        error.to_string().contains("index.js"),
        "unexpected error: {error}"
    );

    // 2. Missing imported file
    let missing_root = temporary.file("missing_target");
    write_module(
        &missing_root,
        "index.js",
        "import { nope } from './does_not_exist.js';\n",
    );
    let error = discover_web_runtime_modules(&missing_root).expect_err("missing target must fail");
    let message = error.to_string();
    assert!(
        message.contains("does_not_exist.js") && message.contains("index.js"),
        "error should cite missing target and importer, got: {message}"
    );

    // 3. Relative traversal escaping runtime root
    let escape_root = temporary.file("escape_root");
    write_module(
        &temporary.file("."),
        "outside.js",
        "export const secret = 1;\n",
    );
    write_module(
        &escape_root,
        "index.js",
        "import { a } from './sub/a.js';\nexport { a };\n",
    );
    write_module(
        &escape_root,
        "sub/a.js",
        "import { secret } from '../../outside.js';\nexport const a = secret;\n",
    );
    let error = discover_web_runtime_modules(&escape_root).expect_err("traversal escape must fail");
    assert!(
        error.to_string().contains("escapes"),
        "expected escape error, got: {error}"
    );

    // 4. Symlink escaping runtime root
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let symlink_root = temporary.file("symlink_root");
        write_module(
            &symlink_root,
            "index.js",
            "import { secret } from './linked.js';\nexport { secret };\n",
        );
        symlink(temporary.file("outside.js"), symlink_root.join("linked.js")).unwrap();
        let error =
            discover_web_runtime_modules(&symlink_root).expect_err("symlink escape must fail");
        assert!(
            error.to_string().contains("escapes"),
            "expected symlink escape error, got: {error}"
        );
    }
}

#[test]
fn esm_specifier_extractor_handles_all_forms_and_ignores_comments_strings_and_regexes() {
    let text = r#"
import a from './a.js';
import {
  x,
  y as from,
} from "../b.js";
import * as ns from './ns.js';
import './side.js';
export * from './re_star.js';
export * as reNs from './re_ns.js';
export { k } from './re_named.js';
const dyn = () => import('./dyn.js');
const worker = new URL(`./worker.js`, import.meta.url);

// import './comment_line.js';
/*
 * import './comment_block.js';
 * export * from './comment_block_2.js';
 */
const fakeStr = "import './in_string.js'; export * from './in_string_2.js';";
const fakeTpl = `prefix ${1 + 2} import './in_tpl.js'`;
const fakeRe = /'import "./in_regex.js"'/g;
const ratio = 10 / 2 / 5;
const bare = import('node:fs');
const obj = { import: './prop.js' };
obj.import('./method_call.js');
export const local = 123;
const dataUrl = new URL('./asset.svg', import.meta.url);
"#;
    assert_eq!(
        extract_relative_esm_specifiers(text),
        vec![
            "./a.js",
            "../b.js",
            "./ns.js",
            "./side.js",
            "./re_star.js",
            "./re_ns.js",
            "./re_named.js",
            "./dyn.js",
            "./worker.js",
        ]
    );
}

#[test]
fn esm_specifier_extractor_does_not_skip_imports_after_asi_local_export() {
    let text = r#"
const helper = 1
export { helper }
import('./lazy.js')
import './side_effect.js'
import { x } from './x.js'
export * as "string-ns" from './string_ns.js'
"#;
    assert_eq!(
        extract_relative_esm_specifiers(text),
        vec!["./lazy.js", "./side_effect.js", "./x.js", "./string_ns.js"]
    );
}

#[test]
fn esm_specifier_extractor_handles_escaped_multibyte_utf8_in_strings_templates_and_regexes() {
    let text = concat!(
        "const single = '\\中';\n",
        "const double = \"\\😀\";\n",
        "const tpl = `prefix \\中 ${1} suffix \\é`;\n",
        "const re = /\\中/u;\n",
        "import './after_utf8.js';\n",
    );
    assert_eq!(
        extract_relative_esm_specifiers(text),
        vec!["./after_utf8.js"]
    );
}

#[test]
fn esm_specifier_extractor_handles_postfix_update_ops_before_division() {
    let text = "let a = 4, b = 2, d = 6, e = 3; const r1 = a++ / b; const p1 = import('./after_inc.js'); const r2 = d-- / e; const p2 = import('./after_dec.js');";
    assert_eq!(
        extract_relative_esm_specifiers(text),
        vec!["./after_inc.js", "./after_dec.js"]
    );
}

#[test]
fn esm_specifier_extractor_ignores_import_class_field_initializers_without_semicolons() {
    let text = r#"
class C {
    import = 1
    export = 2
}
import('./lazy_after_class.js')
import './side_after_class.js'
import { x } from './x_after_class.js'
"#;
    assert_eq!(
        extract_relative_esm_specifiers(text),
        vec![
            "./lazy_after_class.js",
            "./side_after_class.js",
            "./x_after_class.js",
        ]
    );
}

//! Static ESM import graph discovery for the zero-dependency Cuju Web runtime (`web/src/`).
//!
//! Replaces the manually maintained `WEB_RUNTIME_MODULES` whitelist by traversing relative
//! `import` / `export ... from` / dynamic `import(...)` / `new URL(..., import.meta.url)`
//! edges starting from `index.js` with cycle handling, path containment checks, and
//! deterministic topological ordering.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::CliError;

/// Canonical entry module of `<cuju>/web/src/`.
pub const WEB_RUNTIME_ENTRY: &str = "index.js";

/// Discovers all Web runtime ES modules reachable from `index.js` inside `runtime_source_directory`.
///
/// Returns POSIX-normalized relative paths (e.g. `"protocol/constants.js"`, `"index.js"`)
/// in deterministic topological post-order (dependencies before dependents, entry last).
/// Cyclic imports are handled safely without infinite recursion; missing targets or imports
/// escaping `runtime_source_directory` (including via symlinks) fail with a clear validation error.
pub fn discover_web_runtime_modules(
    runtime_source_directory: &Path,
) -> Result<Vec<String>, CliError> {
    if !runtime_source_directory.is_dir() {
        return Err(CliError::validation(format!(
            "web runtime directory `{}` does not exist or is not a directory",
            runtime_source_directory.display()
        )));
    }
    let root_canonical = fs::canonicalize(runtime_source_directory).map_err(|error| {
        CliError::io(
            format!(
                "failed to resolve web runtime directory {}",
                runtime_source_directory.display()
            ),
            error,
        )
    })?;

    let entry_path = runtime_source_directory.join(WEB_RUNTIME_ENTRY);
    if !entry_path.is_file() {
        return Err(CliError::validation(format!(
            "missing web runtime entry `{WEB_RUNTIME_ENTRY}` in `{}`",
            runtime_source_directory.display()
        )));
    }
    let entry_canonical = fs::canonicalize(&entry_path).map_err(|error| {
        CliError::io(
            format!(
                "failed to resolve web runtime entry {}",
                entry_path.display()
            ),
            error,
        )
    })?;
    if !entry_canonical.starts_with(&root_canonical) {
        return Err(CliError::validation(format!(
            "web runtime entry `{WEB_RUNTIME_ENTRY}` escapes `{}` via symlink",
            runtime_source_directory.display()
        )));
    }

    let mut visited = BTreeSet::new();
    let mut order = Vec::new();
    visit_module(
        WEB_RUNTIME_ENTRY,
        &entry_canonical,
        runtime_source_directory,
        &root_canonical,
        &mut visited,
        &mut order,
    )?;
    Ok(order)
}

fn visit_module(
    relative_module: &str,
    absolute_canonical: &Path,
    runtime_source_directory: &Path,
    root_canonical: &Path,
    visited: &mut BTreeSet<String>,
    order: &mut Vec<String>,
) -> Result<(), CliError> {
    if !visited.insert(relative_module.to_owned()) {
        return Ok(());
    }

    let source = fs::read_to_string(absolute_canonical).map_err(|error| {
        CliError::io(
            format!(
                "failed to read web runtime module {}",
                absolute_canonical.display()
            ),
            error,
        )
    })?;

    let mut children = BTreeSet::new();
    for specifier in extract_relative_esm_specifiers(&source) {
        let (child_relative, child_canonical) = resolve_relative_module(
            relative_module,
            &specifier,
            runtime_source_directory,
            root_canonical,
        )?;
        children.insert((child_relative, child_canonical));
    }

    for (child_relative, child_canonical) in children {
        visit_module(
            &child_relative,
            &child_canonical,
            runtime_source_directory,
            root_canonical,
            visited,
            order,
        )?;
    }

    order.push(relative_module.to_owned());
    Ok(())
}

/// Resolves a relative ESM specifier (`./...` or `../...`) against `from_module`, rejecting
/// path traversal or symlink escapes outside `runtime_source_directory` and missing files.
fn resolve_relative_module(
    from_module: &str,
    specifier: &str,
    runtime_source_directory: &Path,
    root_canonical: &Path,
) -> Result<(String, PathBuf), CliError> {
    let clean_specifier = specifier
        .split_once(['?', '#'])
        .map_or(specifier, |(path_part, _)| path_part);

    if clean_specifier.is_empty()
        || clean_specifier.contains('\\')
        || clean_specifier.chars().any(char::is_control)
    {
        return Err(CliError::validation(format!(
            "invalid web runtime import specifier `{specifier}` in `{from_module}`"
        )));
    }

    let mut segments: Vec<&str> = match from_module.rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() => parent.split('/').collect(),
        _ => Vec::new(),
    };

    for segment in clean_specifier.split('/') {
        match segment {
            "." => {}
            ".." => {
                if segments.pop().is_none() {
                    return Err(CliError::validation(format!(
                        "web runtime module `{from_module}` imports `{specifier}` which escapes `{}`",
                        runtime_source_directory.display()
                    )));
                }
            }
            "" => {
                return Err(CliError::validation(format!(
                    "web runtime module `{from_module}` has malformed import specifier `{specifier}`"
                )));
            }
            part => segments.push(part),
        }
    }

    if segments.is_empty() {
        return Err(CliError::validation(format!(
            "web runtime module `{from_module}` imports empty target `{specifier}`"
        )));
    }

    let relative_posix = segments.join("/");
    let mut absolute_path = runtime_source_directory.to_path_buf();
    for part in &segments {
        absolute_path.push(part);
    }

    if !absolute_path.is_file() {
        return Err(CliError::validation(format!(
            "missing web runtime module `{relative_posix}` imported by `{from_module}` (expected at `{}`)",
            absolute_path.display()
        )));
    }

    let absolute_canonical = fs::canonicalize(&absolute_path).map_err(|error| {
        CliError::io(
            format!(
                "failed to resolve web runtime module {}",
                absolute_path.display()
            ),
            error,
        )
    })?;
    if !absolute_canonical.starts_with(root_canonical) {
        return Err(CliError::validation(format!(
            "web runtime module `{from_module}` imports `{specifier}` which escapes `{}` via symlink",
            runtime_source_directory.display()
        )));
    }

    Ok((relative_posix, absolute_canonical))
}

#[derive(Debug, PartialEq, Eq)]
enum JsToken {
    Ident(String),
    StringLit(String),
    Punct(char),
    Other,
}

/// Extracts all relative (`./` or `../`) ESM module specifiers referenced by `source`.
///
/// Recognizes static `import ... from '...'`, side-effect `import '...'`, re-exports
/// `export ... from '...'`, dynamic `import('...')`, and `new URL('./x.js', import.meta.url)`
/// while ignoring comments, string contents, template interpolations, and regex literals.
pub(crate) fn extract_relative_esm_specifiers(source: &str) -> Vec<String> {
    let tokens = tokenize_js(source);
    let mut output = Vec::new();
    let token_count = tokens.len();
    let mut i = 0usize;

    while i < token_count {
        let previous_is_dot = i > 0 && tokens[i - 1] == JsToken::Punct('.');

        match &tokens[i] {
            JsToken::Ident(keyword) if keyword == "import" && !previous_is_dot => {
                if let Some((specifier, next_index)) = parse_import_specifier(&tokens, i) {
                    if is_relative_specifier(&specifier) {
                        output.push(specifier);
                    }
                    i = next_index;
                    continue;
                }
            }
            JsToken::Ident(keyword) if keyword == "export" && !previous_is_dot => {
                if let Some((specifier, next_index)) = parse_reexport_specifier(&tokens, i) {
                    if is_relative_specifier(&specifier) {
                        output.push(specifier);
                    }
                    i = next_index;
                    continue;
                }
            }
            JsToken::Ident(keyword) if keyword == "new" && !previous_is_dot => {
                if let Some((specifier, next_index)) = parse_new_url_specifier(&tokens, i) {
                    if is_relative_specifier(&specifier) && is_js_specifier(&specifier) {
                        output.push(specifier);
                    }
                    i = next_index;
                    continue;
                }
            }
            _ => {}
        }

        i += 1;
    }

    output
}

fn is_relative_specifier(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../")
}

fn is_js_specifier(specifier: &str) -> bool {
    let path = specifier
        .split_once(['?', '#'])
        .map_or(specifier, |(path_part, _)| path_part);
    path.ends_with(".js") || path.ends_with(".mjs")
}

fn parse_import_specifier(tokens: &[JsToken], start: usize) -> Option<(String, usize)> {
    let next = tokens.get(start + 1)?;
    match next {
        // Side-effect import: `import './mod.js'`
        JsToken::StringLit(specifier) => return Some((specifier.clone(), start + 2)),
        // Dynamic import: `import('./mod.js')`
        JsToken::Punct('(') => {
            if let Some(JsToken::StringLit(specifier)) = tokens.get(start + 2) {
                return Some((specifier.clone(), start + 3));
            }
            return None;
        }
        // Static `import <clause> from '<spec>'` can only start with an identifier, `*`, or `{`.
        // Rejects `import.meta`, `{ import: ... }`, `class C { import = 1 }`, `{ import }`, etc.
        JsToken::Ident(_) | JsToken::Punct('*') | JsToken::Punct('{') => {}
        _ => return None,
    }

    // Static `import <clause> from '<spec>'`
    let mut j = start + 1;
    let mut brace_depth = 0usize;
    while j < tokens.len() {
        match &tokens[j] {
            JsToken::Punct('{') => brace_depth += 1,
            JsToken::Punct('}') => {
                if brace_depth == 0 {
                    return None;
                }
                brace_depth -= 1;
            }
            JsToken::Ident(keyword) if brace_depth == 0 && j > start + 1 && keyword == "from" => {
                if let Some(JsToken::StringLit(specifier)) = tokens.get(j + 1) {
                    return Some((specifier.clone(), j + 2));
                }
                return None;
            }
            JsToken::Ident(_) | JsToken::Punct(',') | JsToken::Punct('*') => {}
            JsToken::StringLit(_) if brace_depth > 0 => {}
            _ => return None,
        }
        j += 1;
    }
    None
}

fn parse_reexport_specifier(tokens: &[JsToken], start: usize) -> Option<(String, usize)> {
    let mut j = start + 1;
    // Allow optional `export type { ... } from '...'` / `export type * from '...'`
    if matches!(tokens.get(j), Some(JsToken::Ident(keyword)) if keyword == "type") {
        j += 1;
    }
    // Re-exports only begin with `{` or `*`, with bounded lookahead so ASI local
    // exports like `export { helper }` never scan past subsequent statements.
    match tokens.get(j) {
        Some(JsToken::Punct('{')) => {
            let mut brace_depth = 0usize;
            while j < tokens.len() {
                match &tokens[j] {
                    JsToken::Punct('{') => brace_depth += 1,
                    JsToken::Punct('}') => {
                        brace_depth -= 1;
                        if brace_depth == 0 {
                            return match (tokens.get(j + 1), tokens.get(j + 2)) {
                                (
                                    Some(JsToken::Ident(keyword)),
                                    Some(JsToken::StringLit(specifier)),
                                ) if keyword == "from" => Some((specifier.clone(), j + 3)),
                                _ => None,
                            };
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            None
        }
        Some(JsToken::Punct('*')) => match tokens.get(j + 1) {
            Some(JsToken::Ident(keyword)) if keyword == "from" => {
                if let Some(JsToken::StringLit(specifier)) = tokens.get(j + 2) {
                    return Some((specifier.clone(), j + 3));
                }
                None
            }
            Some(JsToken::Ident(keyword)) if keyword == "as" => {
                match (tokens.get(j + 2), tokens.get(j + 3), tokens.get(j + 4)) {
                    (
                        Some(JsToken::Ident(_) | JsToken::StringLit(_)),
                        Some(JsToken::Ident(from_keyword)),
                        Some(JsToken::StringLit(specifier)),
                    ) if from_keyword == "from" => Some((specifier.clone(), j + 5)),
                    _ => None,
                }
            }
            _ => None,
        },
        _ => None,
    }
}

/// Matches `new URL('<spec>', import.meta.url)`.
fn parse_new_url_specifier(tokens: &[JsToken], start: usize) -> Option<(String, usize)> {
    let slice = tokens.get(start..start + 10)?;
    match slice {
        [
            JsToken::Ident(new_keyword),
            JsToken::Ident(url_keyword),
            JsToken::Punct('('),
            JsToken::StringLit(specifier),
            JsToken::Punct(','),
            JsToken::Ident(import_keyword),
            JsToken::Punct('.'),
            JsToken::Ident(meta_keyword),
            JsToken::Punct('.'),
            JsToken::Ident(url_property),
        ] if new_keyword == "new"
            && url_keyword == "URL"
            && import_keyword == "import"
            && meta_keyword == "meta"
            && url_property == "url" =>
        {
            Some((specifier.clone(), start + 10))
        }
        _ => None,
    }
}

fn tokenize_js(source: &str) -> Vec<JsToken> {
    let bytes = source.as_bytes();
    let length = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    // Tracks `{` nesting inside `${...}` template literal interpolations.
    let mut template_expression_braces: Vec<usize> = Vec::new();

    while i < length {
        let byte = bytes[i];

        // Whitespace
        if byte.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // Line comment `// ...`
        if byte == b'/' && i + 1 < length && bytes[i + 1] == b'/' {
            i += 2;
            while i < length && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Block comment `/* ... */`
        if byte == b'/' && i + 1 < length && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < length && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(length);
            continue;
        }

        // Regex literal `/.../` when `/` cannot be a division operator
        if byte == b'/' && prev_token_allows_regex(tokens.last()) {
            i = skip_regex_literal(source, i);
            tokens.push(JsToken::Other);
            continue;
        }

        // Quoted string literal `'...'` or `"..."`
        if byte == b'\'' || byte == b'"' {
            let (literal, next_index) = read_quoted_string(source, i, byte);
            tokens.push(JsToken::StringLit(literal));
            i = next_index;
            continue;
        }

        // Template literal `` `...` ``
        if byte == b'`' {
            let (token, next_index, entered_expression) = read_template_chunk(source, i + 1, true);
            tokens.push(token);
            i = next_index;
            if entered_expression {
                template_expression_braces.push(0);
            }
            continue;
        }

        // Resume template literal after closing `}` of `${...}`
        if byte == b'}'
            && let Some(depth) = template_expression_braces.last_mut()
        {
            if *depth == 0 {
                template_expression_braces.pop();
                let (_, next_index, entered_expression) = read_template_chunk(source, i + 1, false);
                tokens.push(JsToken::Other);
                i = next_index;
                if entered_expression {
                    template_expression_braces.push(0);
                }
                continue;
            }
            *depth -= 1;
            tokens.push(JsToken::Punct('}'));
            i += 1;
            continue;
        }

        if byte == b'{'
            && let Some(depth) = template_expression_braces.last_mut()
        {
            *depth += 1;
            tokens.push(JsToken::Punct('{'));
            i += 1;
            continue;
        }

        // Identifier / keyword
        if is_ident_start(byte) {
            let start = i;
            i += 1;
            while i < length && is_ident_continue(bytes[i]) {
                i += 1;
            }
            tokens.push(JsToken::Ident(source[start..i].to_owned()));
            continue;
        }

        // Numeric literal
        if byte.is_ascii_digit() {
            i += 1;
            while i < length
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
            {
                i += 1;
            }
            tokens.push(JsToken::Other);
            continue;
        }

        // Update operators `++` / `--` cannot precede a regex literal (e.g. `a++ / b`)
        if (byte == b'+' || byte == b'-') && i + 1 < length && bytes[i + 1] == byte {
            tokens.push(JsToken::Other);
            i += 2;
            continue;
        }

        // Single-character punctuation
        if byte.is_ascii() {
            tokens.push(JsToken::Punct(byte as char));
            i += 1;
        } else {
            // Skip multi-byte UTF-8 non-ASCII identifier or symbol
            let character = source[i..].chars().next().unwrap();
            i += character.len_utf8();
            tokens.push(JsToken::Other);
        }
    }

    tokens
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn prev_token_allows_regex(previous: Option<&JsToken>) -> bool {
    match previous {
        None => true,
        Some(JsToken::Punct(punctuation)) => matches!(
            punctuation,
            '(' | '['
                | '{'
                | ','
                | ';'
                | '='
                | ':'
                | '!'
                | '&'
                | '|'
                | '?'
                | '+'
                | '-'
                | '*'
                | '%'
                | '^'
                | '~'
                | '<'
                | '>'
        ),
        Some(JsToken::Ident(keyword)) => matches!(
            keyword.as_str(),
            "return"
                | "case"
                | "throw"
                | "typeof"
                | "void"
                | "delete"
                | "in"
                | "instanceof"
                | "new"
                | "of"
                | "await"
                | "yield"
                | "else"
                | "do"
        ),
        Some(JsToken::StringLit(_) | JsToken::Other) => false,
    }
}

fn skip_regex_literal(source: &str, start: usize) -> usize {
    let bytes = source.as_bytes();
    let length = bytes.len();
    let mut i = start + 1;
    let mut in_class = false;
    while i < length {
        match bytes[i] {
            b'\\' => {
                if i + 1 < length {
                    let character = source[i + 1..].chars().next().unwrap();
                    i += 1 + character.len_utf8();
                } else {
                    return length;
                }
            }
            b'[' => {
                in_class = true;
                i += 1;
            }
            b']' => {
                in_class = false;
                i += 1;
            }
            b'/' if !in_class => {
                i += 1;
                while i < length && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                return i;
            }
            b'\n' | b'\r' => return i + 1,
            _ => {
                let character = source[i..].chars().next().unwrap();
                i += character.len_utf8();
            }
        }
    }
    length
}

fn read_quoted_string(source: &str, start: usize, quote: u8) -> (String, usize) {
    let bytes = source.as_bytes();
    let length = bytes.len();
    let mut i = start + 1;
    let mut output = String::new();
    while i < length {
        let byte = bytes[i];
        if byte == b'\\' && i + 1 < length {
            let character = source[i + 1..].chars().next().unwrap();
            match character {
                '\\' => output.push('\\'),
                '\'' => output.push('\''),
                '"' => output.push('"'),
                'n' => output.push('\n'),
                'r' => output.push('\r'),
                't' => output.push('\t'),
                other => output.push(other),
            }
            i += 1 + character.len_utf8();
            continue;
        }
        if byte == quote {
            return (output, i + 1);
        }
        let character = source[i..].chars().next().unwrap();
        output.push(character);
        i += character.len_utf8();
    }
    (output, length)
}

/// Scans a template literal chunk starting at `start` (just after `` ` `` or `}`).
/// Returns `(token, next_index, entered_interpolation)`.
fn read_template_chunk(source: &str, start: usize, is_head: bool) -> (JsToken, usize, bool) {
    let bytes = source.as_bytes();
    let length = bytes.len();
    let mut i = start;
    let mut output = String::new();
    while i < length {
        let byte = bytes[i];
        if byte == b'\\' && i + 1 < length {
            let character = source[i + 1..].chars().next().unwrap();
            match character {
                '\\' => output.push('\\'),
                '`' => output.push('`'),
                '$' => output.push('$'),
                'n' => output.push('\n'),
                'r' => output.push('\r'),
                't' => output.push('\t'),
                other => output.push(other),
            }
            i += 1 + character.len_utf8();
            continue;
        }
        if byte == b'`' {
            let token = if is_head {
                JsToken::StringLit(output)
            } else {
                JsToken::Other
            };
            return (token, i + 1, false);
        }
        if byte == b'$' && i + 1 < length && bytes[i + 1] == b'{' {
            return (JsToken::Other, i + 2, true);
        }
        let character = source[i..].chars().next().unwrap();
        output.push(character);
        i += character.len_utf8();
    }
    (JsToken::Other, length, false)
}

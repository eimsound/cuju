//! Escaping and identifier sanitization utilities for cross-platform packaging templates
//! (XML/plist, JSON, Java, YAML, Kotlin Gradle DSL, POSIX shell, PowerShell).

use std::fmt::Write;

const JAVA_RESERVED_KEYWORDS: &[&str] = &[
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "false",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "true",
    "try",
    "void",
    "volatile",
    "while",
];

/// Strips control characters illegal in XML 1.0 and escapes XML special characters
/// (`&`, `<`, `>`, `"`, `'`).
pub(crate) fn escape_xml(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            '\t' | '\n' | '\r' => output.push(character),
            control if control.is_control() => {}
            other => output.push(other),
        }
    }
    output
}

/// Escapes a string for safe embedding inside a JSON double-quoted string literal (RFC 8259).
pub(crate) fn escape_json_string(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\u{0008}' => output.push_str("\\b"),
            '\u{000C}' => output.push_str("\\f"),
            control if (control as u32) < 0x20 || control == '\u{007F}' => {
                let _ = write!(output, "\\u{:04x}", control as u32);
            }
            other => output.push(other),
        }
    }
    output
}

/// Escapes a string for safe embedding inside a Java double-quoted string literal.
pub(crate) fn escape_java_string(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            control if control.is_control() => {
                let _ = write!(output, "\\u{:04x}", control as u32);
            }
            other => output.push(other),
        }
    }
    output
}

/// Escapes a string for safe embedding inside a double-quoted YAML scalar.
pub(crate) fn escape_yaml_double_quoted(text: &str) -> String {
    escape_json_string(text)
}

/// Escapes a string for safe embedding inside a Kotlin Gradle DSL double-quoted literal,
/// neutralizing `$` template interpolation as well as quotes and control characters.
pub(crate) fn escape_kotlin_dsl_string(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '$' => output.push_str("\\$"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            control if control.is_control() => {}
            other => output.push(other),
        }
    }
    output
}

/// Wraps `text` in a POSIX single-quoted string literal (`'...'`), safely escaping single quotes
/// and stripping NUL/newlines to prevent shell command injection.
pub(crate) fn escape_shell_single_quoted(text: &str) -> String {
    let mut output = String::with_capacity(text.len() + 2);
    output.push('\'');
    for character in text.chars() {
        match character {
            '\'' => output.push_str("'\\''"),
            control if control.is_control() => {}
            other => output.push(other),
        }
    }
    output.push('\'');
    output
}

/// Wraps `text` in a PowerShell single-quoted string literal (`'...'`), doubling embedded single
/// quotes and stripping control characters to prevent script injection.
pub(crate) fn escape_powershell_single_quoted(text: &str) -> String {
    let mut output = String::with_capacity(text.len() + 2);
    output.push('\'');
    for character in text.chars() {
        match character {
            '\'' => output.push_str("''"),
            control if control.is_control() => {}
            other => output.push(other),
        }
    }
    output.push('\'');
    output
}

/// Produces a filesystem-safe ASCII bundle/target name (used for `<AppName>.app`, Xcode target
/// names, etc.) that cannot contain path separators, whitespace, shell metacharacters, or XML
/// special characters.
pub(crate) fn sanitize_bundle_filename(raw_name: &str) -> String {
    let mut sanitized = String::with_capacity(raw_name.len());
    let mut previous_was_separator = false;
    for character in raw_name.chars() {
        if character.is_ascii_alphanumeric() {
            sanitized.push(character);
            previous_was_separator = false;
        } else if (character == '-' || character == '_' || character.is_ascii_whitespace())
            && !sanitized.is_empty()
            && !previous_was_separator
        {
            sanitized.push(if character == '-' { '-' } else { '_' });
            previous_was_separator = true;
        }
    }
    let trimmed = sanitized.trim_matches(|character| character == '-' || character == '_');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return String::from("CujuApp");
    }
    if trimmed
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_digit())
    {
        return format!("App_{trimmed}");
    }
    trimmed.to_owned()
}

/// Produces an Apple CFBundleIdentifier-compliant reverse-DNS identifier (`[A-Za-z0-9.-]`, at
/// least two dot-separated segments).
pub(crate) fn sanitize_apple_bundle_identifier(raw_app_id: &str, fallback_name: &str) -> String {
    let mut segments: Vec<String> = raw_app_id
        .split('.')
        .filter_map(|raw_segment| {
            let mut cleaned = String::new();
            for character in raw_segment.chars() {
                if character.is_ascii_alphanumeric() || character == '-' {
                    cleaned.push(character);
                } else if character == '_' || character.is_ascii_whitespace() {
                    cleaned.push('-');
                }
            }
            let trimmed = cleaned.trim_matches('-');
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        })
        .collect();

    if segments.len() < 2 {
        let fallback_segment = sanitize_bundle_filename(fallback_name)
            .replace('_', "-")
            .to_ascii_lowercase();
        let leaf = segments.pop().unwrap_or(fallback_segment);
        return format!("org.cuju.{leaf}");
    }
    segments.join(".")
}

/// Produces a valid Java/Android package identifier (`[a-z][a-z0-9_]*` dot-separated segments, at
/// least two segments, avoiding Java reserved keywords and leading digits).
pub(crate) fn sanitize_android_package_name(raw_app_id: &str, fallback_name: &str) -> String {
    let mut segments: Vec<String> = raw_app_id
        .split('.')
        .filter_map(sanitize_java_identifier_segment)
        .collect();

    if segments.len() < 2 {
        let fallback_segment =
            sanitize_java_identifier_segment(fallback_name).unwrap_or_else(|| String::from("app"));
        let leaf = segments.pop().unwrap_or(fallback_segment);
        return format!("org.cuju.{leaf}");
    }
    segments.join(".")
}

fn sanitize_java_identifier_segment(raw_segment: &str) -> Option<String> {
    let mut cleaned = String::new();
    let mut previous_was_underscore = false;
    for character in raw_segment.chars() {
        if character.is_ascii_alphanumeric() {
            cleaned.push(character.to_ascii_lowercase());
            previous_was_underscore = false;
        } else if (character == '_' || character == '-' || character.is_ascii_whitespace())
            && !cleaned.is_empty()
            && !previous_was_underscore
        {
            cleaned.push('_');
            previous_was_underscore = true;
        }
    }
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        return None;
    }
    let mut identifier = if trimmed
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_digit())
    {
        format!("app_{trimmed}")
    } else {
        trimmed.to_owned()
    };
    if JAVA_RESERVED_KEYWORDS.contains(&identifier.as_str()) {
        identifier.push_str("_app");
    }
    Some(identifier)
}

/// Derives a deterministic positive Android `versionCode` from a SemVer string.
pub(crate) fn derive_android_version_code(version: &str) -> u32 {
    let core = version.split(['-', '+']).next().unwrap_or("0.1.0");
    let mut parts = core
        .split('.')
        .map(|segment| segment.parse::<u32>().unwrap_or(0));
    let major = parts.next().unwrap_or(0).min(200_000);
    let minor = parts.next().unwrap_or(0).min(99);
    let patch = parts.next().unwrap_or(0).min(99);
    major
        .saturating_mul(10_000)
        .saturating_add(minor.saturating_mul(100))
        .saturating_add(patch)
        .max(1)
}

// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: the zero-dependency Android font XML parser (`DEFAULT_ANDROID_FONT_DIRS`,
// `DEFAULT_ANDROID_FONT_XML_FILES`, `AndroidFontsCatalog::parse_xml_with_exists`,
// `resolve_font_path`, `find_tag_end`, `read_tag_name`, `get_attribute` and the `<family>` /
// `<font>` / `<alias>` data structures) is ported from `src/Fuju.Android/Typography/AndroidFontsXml.cs`
// of Fuju (https://github.com/eimsound/Fuju; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"),
// modified (translated from C# to Rust and extended by the Cuju contributors) and remaining under
// the Apache License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other code in this file is offered
// under the MIT License. See `NOTICE` and section 1.5 of `THIRD-PARTY-NOTICES.md`.

//! Pure-Rust parser for Android `/system/etc/fonts.xml`, `/system/etc/font_fallback.xml`,
//! and `/product/etc/fonts_customization.xml` with zero external XML dependencies.
//!
//! Resolves `<alias>` chains (including optional weight overrides), selects closest weight/italic
//! faces within `<family name="...">`, and builds ordered multi-script fallback chains for CJK
//! (`zh-Hans`, `zh-Hant`, `ja`, `ko`), Arabic (`ar`), and Color Emoji (`und-Zsye`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Standard Android system font directories searched in priority order.
pub const DEFAULT_ANDROID_FONT_DIRS: &[&str] =
    &["/system/fonts", "/product/fonts", "/system/product/fonts"];

/// Standard Android font configuration XML files loaded in order.
pub const DEFAULT_ANDROID_FONT_XML_FILES: &[&str] = &[
    "/system/etc/font_fallback.xml",
    "/system/etc/fonts.xml",
    "/product/etc/fonts_customization.xml",
];

/// A single `<font>` entry parsed from Android `fonts.xml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AndroidFontEntry {
    pub path: PathBuf,
    pub face_index: u32,
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub fallback_for: Option<String>,
}

/// A `<family>` group parsed from Android `fonts.xml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AndroidFontFamily {
    pub name: Option<String>,
    pub lang: Option<String>,
    pub fonts: Vec<AndroidFontEntry>,
}

/// An `<alias name="..." to="..." weight="..."/>` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AndroidFontAlias {
    pub name: String,
    pub to: String,
    pub weight: Option<u16>,
}

/// Parsed Android system font catalog capable of resolving named families, aliases,
/// weight/style matching, and multi-script fallback chains.
#[derive(Clone, Debug, Default)]
pub struct AndroidFontsCatalog {
    families: Vec<AndroidFontFamily>,
    named: HashMap<String, usize>,
    aliases: HashMap<String, AndroidFontAlias>,
    font_directories: Vec<PathBuf>,
}

impl AndroidFontsCatalog {
    /// Creates an empty catalog searching [`DEFAULT_ANDROID_FONT_DIRS`].
    pub fn new() -> Self {
        Self::with_font_dirs(DEFAULT_ANDROID_FONT_DIRS)
    }

    /// Creates an empty catalog searching custom font directories.
    pub fn with_font_dirs<I, P>(directories: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        Self {
            families: Vec::new(),
            named: HashMap::new(),
            aliases: HashMap::new(),
            font_directories: directories.into_iter().map(Into::into).collect(),
        }
    }

    /// Loads the standard Android system font XML files from disk (ignoring missing files).
    pub fn load_system() -> Self {
        let mut catalog = Self::new();
        for xml_path in DEFAULT_ANDROID_FONT_XML_FILES {
            if let Ok(content) = std::fs::read_to_string(xml_path) {
                catalog.parse_xml_with_exists(&content, |path| path.is_file());
            }
        }
        catalog
    }

    /// Parses an Android `fonts.xml` / `font_fallback.xml` string using a custom existence check
    /// (ideal for deterministic unit tests without touching `/system/fonts`).
    pub fn parse_xml_with_exists<F>(&mut self, xml: &str, mut file_exists: F)
    where
        F: FnMut(&Path) -> bool,
    {
        struct StackFrame {
            name: Option<String>,
            language: Option<String>,
            fonts: Vec<AndroidFontEntry>,
        }

        let mut family_stack: Vec<StackFrame> = Vec::new();
        let mut inside_font = false;
        let mut font_weight: u16 = 400;
        let mut font_italic = false;
        let mut font_index: u32 = 0;
        let mut font_fallback_for: Option<String> = None;
        let mut text_start: Option<usize> = None;

        let bytes = xml.as_bytes();
        let length = bytes.len();
        let mut position = 0usize;

        while position < length {
            let Some(relative_open_angle) = xml[position..].find('<') else {
                break;
            };
            let open_angle = position + relative_open_angle;

            // XML comment: <!-- ... -->
            if xml[open_angle..].starts_with("<!--") {
                if let Some(relative_comment_end) = xml[open_angle + 4..].find("-->") {
                    position = open_angle + 4 + relative_comment_end + 3;
                } else {
                    break;
                }
                continue;
            }

            // Processing instruction `<?...?>` or declaration `<!...>`
            if open_angle + 1 < length
                && (bytes[open_angle + 1] == b'?' || bytes[open_angle + 1] == b'!')
            {
                if let Some(relative_close_angle) = xml[open_angle + 2..].find('>') {
                    position = open_angle + 2 + relative_close_angle + 1;
                } else {
                    break;
                }
                continue;
            }

            // Capture text content of an open `<font>` before its closing/child tag.
            if inside_font && let Some(start) = text_start.take() {
                let raw_text = xml[start..open_angle].trim();
                let filename = unescape_xml(raw_text);
                if !filename.is_empty()
                    && let Some(top) = family_stack.last_mut()
                    && let Some(resolved) = self.resolve_font_path(&filename, &mut file_exists)
                {
                    let family_name = top.name.clone().unwrap_or_default();
                    top.fonts.push(AndroidFontEntry {
                        path: resolved,
                        face_index: font_index,
                        family: family_name,
                        weight: font_weight,
                        italic: font_italic,
                        fallback_for: font_fallback_for.clone(),
                    });
                }
                inside_font = false;
            }

            let Some(close_angle) = find_tag_end(xml, open_angle + 1) else {
                break;
            };
            let raw_inner = xml[open_angle + 1..close_angle].trim();
            position = close_angle + 1;

            if raw_inner.is_empty() {
                continue;
            }

            // Closing tag `</...>`
            if let Some(rest) = raw_inner.strip_prefix('/') {
                let tag = read_tag_name(rest);
                if tag.eq_ignore_ascii_case("family")
                    && let Some(frame) = family_stack.pop()
                    && !frame.fonts.is_empty()
                {
                    self.add_family(frame.name, frame.language, frame.fonts);
                }
                inside_font = false;
                text_start = None;
                continue;
            }

            let (inner, self_closing) = if let Some(stripped) = raw_inner.strip_suffix('/') {
                (stripped.trim_end(), true)
            } else {
                (raw_inner, false)
            };

            let tag = read_tag_name(inner);
            let attributes = &inner[tag.len()..];

            if tag.eq_ignore_ascii_case("family") {
                let mut family_name = get_attribute(attributes, "name");
                let mut family_language = get_attribute(attributes, "lang");
                // Nested `<family>` inside `<family>` (Android 15+ `font_fallback.xml`) inherits parent attributes.
                if let Some(parent) = family_stack.last() {
                    if family_name.is_none() {
                        family_name = parent.name.clone();
                    }
                    if family_language.is_none() {
                        family_language = parent.language.clone();
                    }
                }
                if !self_closing {
                    family_stack.push(StackFrame {
                        name: family_name,
                        language: family_language,
                        fonts: Vec::new(),
                    });
                }
            } else if tag.eq_ignore_ascii_case("font") && !family_stack.is_empty() {
                font_weight = parse_u16_attribute(attributes, "weight", 400).clamp(100, 900);
                font_italic = get_attribute(attributes, "style")
                    .is_some_and(|style| style.eq_ignore_ascii_case("italic"));
                font_index = parse_u32_attribute(attributes, "index", 0);
                font_fallback_for = get_attribute(attributes, "fallbackFor");
                if !self_closing {
                    inside_font = true;
                    text_start = Some(position);
                }
            } else if tag.eq_ignore_ascii_case("alias")
                && let (Some(alias_name), Some(to)) = (
                    get_attribute(attributes, "name"),
                    get_attribute(attributes, "to"),
                )
                && !alias_name.is_empty()
                && !to.is_empty()
            {
                let weight = try_parse_u16_attribute(attributes, "weight")
                    .map(|weight| weight.clamp(100, 900));
                let key = alias_name.to_ascii_lowercase();
                self.aliases.entry(key).or_insert(AndroidFontAlias {
                    name: alias_name,
                    to,
                    weight,
                });
            }
        }

        // Flush any unclosed `<family>` elements gracefully on truncated XML.
        while let Some(frame) = family_stack.pop() {
            if !frame.fonts.is_empty() {
                self.add_family(frame.name, frame.language, frame.fonts);
            }
        }
    }

    /// Parses an Android `fonts.xml` string accepting every referenced font path as present
    /// (prepended with the first configured font directory when relative).
    pub fn parse_xml_unverified(&mut self, xml: &str) {
        self.parse_xml_with_exists(xml, |_| true);
    }

    pub fn family_count(&self) -> usize {
        self.families.len()
    }

    pub fn alias_count(&self) -> usize {
        self.aliases.len()
    }

    pub fn families(&self) -> &[AndroidFontFamily] {
        &self.families
    }

    /// Resolves `(family, weight)` through `<alias>` entries with cycle protection.
    pub fn resolve_alias(&self, family: &str, weight: u16) -> (String, u16) {
        let mut current = normalize_family_request(family);
        let mut effective_weight = if weight == 0 {
            400
        } else {
            weight.clamp(100, 900)
        };
        let mut seen = HashSet::new();

        for _ in 0..16 {
            let key = current.to_ascii_lowercase();
            if !seen.insert(key.clone()) {
                break;
            }
            let Some(alias) = self.aliases.get(&key) else {
                break;
            };
            if let Some(override_weight) = alias.weight {
                effective_weight = override_weight;
            }
            current = alias.to.clone();
        }

        (current, effective_weight)
    }

    /// Resolves a primary font entry matching `(family, weight, italic)`.
    pub fn match_font(&self, family: &str, weight: u16, italic: bool) -> Option<&AndroidFontEntry> {
        let (resolved_name, effective_weight) = self.resolve_alias(family, weight);
        let key = resolved_name.to_ascii_lowercase();

        if let Some(&family_index) = self.named.get(&key)
            && let Some(entry) =
                select_best_entry(&self.families[family_index].fonts, effective_weight, italic)
        {
            return Some(entry);
        }

        // Fall back to `sans-serif`, then the first available family.
        if let Some(&family_index) = self.named.get("sans-serif")
            && let Some(entry) =
                select_best_entry(&self.families[family_index].fonts, effective_weight, italic)
        {
            return Some(entry);
        }

        self.families
            .first()
            .and_then(|family| select_best_entry(&family.fonts, effective_weight, italic))
    }

    /// Builds an ordered fallback chain of font entries for a target script/language hint
    /// (e.g. `Some("zh-Hans")`, `Some("ja")`, `Some("ko")`, `Some("ar")`, `Some("und-Zsye")`).
    ///
    /// Ordering priority:
    /// 1. Families whose `lang` matches `language_hint` (exact tag match first, then primary subtag).
    /// 2. Named family's own entries matching `fallback_for` (e.g. `serif` fallback variants).
    /// 3. Remaining unnamed script fallback families in `fonts.xml` declaration order.
    pub fn fallback_chain(
        &self,
        primary_family: &str,
        weight: u16,
        italic: bool,
        language_hint: Option<&str>,
    ) -> Vec<&AndroidFontEntry> {
        let (resolved_family, effective_weight) = self.resolve_alias(primary_family, weight);
        let resolved_lower = resolved_family.to_ascii_lowercase();
        let mut output: Vec<&AndroidFontEntry> = Vec::new();
        let mut seen: HashSet<(&Path, u32)> = HashSet::new();

        // Tier 1: Exact language tag match (e.g. "zh-Hans", "und-Zsye").
        if let Some(hint) = language_hint {
            for family in &self.families {
                if family
                    .lang
                    .as_deref()
                    .is_some_and(|language_list| lang_list_matches_exact(language_list, hint))
                    && let Some(best) = select_best_entry_for_fallback(
                        &family.fonts,
                        &resolved_lower,
                        effective_weight,
                        italic,
                    )
                    && seen.insert((best.path.as_path(), best.face_index))
                {
                    output.push(best);
                }
            }
            // Tier 2: Primary language prefix match (e.g. "zh" matches "zh-Hans" / "zh-Hant").
            for family in &self.families {
                if family
                    .lang
                    .as_deref()
                    .is_some_and(|language_list| lang_list_matches_prefix(language_list, hint))
                    && let Some(best) = select_best_entry_for_fallback(
                        &family.fonts,
                        &resolved_lower,
                        effective_weight,
                        italic,
                    )
                    && seen.insert((best.path.as_path(), best.face_index))
                {
                    output.push(best);
                }
            }
        }

        // Tier 3: Unnamed fallback families (and any remaining families) in declaration order.
        for family in &self.families {
            if family.name.is_none()
                && let Some(best) = select_best_entry_for_fallback(
                    &family.fonts,
                    &resolved_lower,
                    effective_weight,
                    italic,
                )
                && seen.insert((best.path.as_path(), best.face_index))
            {
                output.push(best);
            }
        }

        // Tier 4: Named families as last-resort fallback.
        for family in &self.families {
            if family.name.is_some()
                && let Some(best) = select_best_entry(&family.fonts, effective_weight, italic)
                && seen.insert((best.path.as_path(), best.face_index))
            {
                output.push(best);
            }
        }

        output
    }

    fn add_family(
        &mut self,
        name: Option<String>,
        language: Option<String>,
        fonts: Vec<AndroidFontEntry>,
    ) {
        let family_index = self.families.len();
        if let Some(ref family_name) = name
            && !family_name.is_empty()
        {
            self.named
                .entry(family_name.to_ascii_lowercase())
                .or_insert(family_index);
        }
        self.families.push(AndroidFontFamily {
            name,
            lang: language,
            fonts,
        });
    }

    fn resolve_font_path<F>(&self, raw: &str, file_exists: &mut F) -> Option<PathBuf>
    where
        F: FnMut(&Path) -> bool,
    {
        let path = Path::new(raw);
        if path.is_absolute() {
            return file_exists(path).then(|| path.to_path_buf());
        }
        for directory in &self.font_directories {
            let candidate = directory.join(raw);
            if file_exists(&candidate) {
                return Some(candidate);
            }
        }
        None
    }
}

fn normalize_family_request(family: &str) -> String {
    let trimmed = family.trim();
    if trimmed.is_empty() {
        return String::from("sans-serif");
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "system-ui" | "ui-sans-serif" | "sans" | "default" => String::from("sans-serif"),
        "ui-serif" => String::from("serif"),
        "ui-monospace" | "mono" => String::from("monospace"),
        "emoji" | "color-emoji" => String::from("sans-serif"),
        _ => trimmed.to_owned(),
    }
}

/// Selects the closest `(weight, italic)` font entry within a family.
pub fn select_best_entry(
    fonts: &[AndroidFontEntry],
    target_weight: u16,
    target_italic: bool,
) -> Option<&AndroidFontEntry> {
    fonts.iter().min_by_key(|font| {
        let italic_penalty: u32 = if font.italic == target_italic {
            0
        } else {
            10_000
        };
        let fallback_penalty: u32 = if font.fallback_for.is_none() {
            0
        } else {
            1_000
        };
        let weight_difference = u32::from(font.weight.abs_diff(target_weight));
        // Slight preference for heavier weight on exact tie when bold is requested, lighter otherwise.
        let tie_breaker: u32 = if target_weight >= 500 {
            u32::from(font.weight < target_weight)
        } else {
            u32::from(font.weight > target_weight)
        };
        (
            italic_penalty,
            fallback_penalty,
            weight_difference,
            tie_breaker,
        )
    })
}

fn select_best_entry_for_fallback<'a>(
    fonts: &'a [AndroidFontEntry],
    primary_family_lower: &str,
    target_weight: u16,
    target_italic: bool,
) -> Option<&'a AndroidFontEntry> {
    fonts.iter().min_by_key(|font| {
        let fallback_for_rank: u32 = match font.fallback_for.as_deref() {
            Some(fallback_family) if fallback_family.eq_ignore_ascii_case(primary_family_lower) => {
                0
            }
            None => 1,
            Some(_) => 2,
        };
        let italic_penalty: u32 = if font.italic == target_italic {
            0
        } else {
            10_000
        };
        let weight_difference = u32::from(font.weight.abs_diff(target_weight));
        (fallback_for_rank, italic_penalty, weight_difference)
    })
}

fn lang_list_matches_exact(language_attribute: &str, hint: &str) -> bool {
    let normalized_hint = hint.replace('_', "-");
    language_attribute.split([',', ' ']).any(|token| {
        let trimmed = token.trim();
        !trimmed.is_empty()
            && trimmed
                .replace('_', "-")
                .eq_ignore_ascii_case(&normalized_hint)
    })
}

fn lang_list_matches_prefix(language_attribute: &str, hint: &str) -> bool {
    let hint_primary = hint.split(['-', '_']).next().unwrap_or("").trim();
    if hint_primary.is_empty() {
        return false;
    }
    language_attribute.split([',', ' ']).any(|token| {
        let token_primary = token.trim().split(['-', '_']).next().unwrap_or("");
        !token_primary.is_empty() && token_primary.eq_ignore_ascii_case(hint_primary)
    })
}

fn find_tag_end(xml: &str, start: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut index = start;
    let mut quote: Option<u8> = None;
    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(quote_byte) => {
                if byte == quote_byte {
                    quote = None;
                }
            }
            None => {
                if byte == b'"' || byte == b'\'' {
                    quote = Some(byte);
                } else if byte == b'>' {
                    return Some(index);
                }
            }
        }
        index += 1;
    }
    None
}

fn read_tag_name(slice: &str) -> &str {
    let end = slice
        .find(|character: char| {
            character.is_ascii_whitespace() || character == '/' || character == '>'
        })
        .unwrap_or(slice.len());
    &slice[..end]
}

fn get_attribute(attributes: &str, attribute_name: &str) -> Option<String> {
    let bytes = attributes.as_bytes();
    let mut index = 0usize;
    let count = bytes.len();

    while index < count {
        while index < count && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let name_start = index;
        while index < count && !bytes[index].is_ascii_whitespace() && bytes[index] != b'=' {
            index += 1;
        }
        let name = &attributes[name_start..index];
        if name.is_empty() {
            index += 1;
            continue;
        }
        while index < count && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= count || bytes[index] != b'=' {
            continue;
        }
        index += 1;
        while index < count && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= count {
            break;
        }
        let value = if bytes[index] == b'"' || bytes[index] == b'\'' {
            let quote_byte = bytes[index];
            index += 1;
            let value_start = index;
            while index < count && bytes[index] != quote_byte {
                index += 1;
            }
            let slice = &attributes[value_start..index];
            if index < count {
                index += 1;
            }
            slice
        } else {
            let value_start = index;
            while index < count && !bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            &attributes[value_start..index]
        };
        if name.eq_ignore_ascii_case(attribute_name) {
            return Some(unescape_xml(value));
        }
    }
    None
}

fn parse_u16_attribute(attributes: &str, name: &str, default: u16) -> u16 {
    try_parse_u16_attribute(attributes, name).unwrap_or(default)
}

fn try_parse_u16_attribute(attributes: &str, name: &str) -> Option<u16> {
    get_attribute(attributes, name)?.trim().parse::<u16>().ok()
}

fn parse_u32_attribute(attributes: &str, name: &str, default: u32) -> u32 {
    get_attribute(attributes, name)
        .and_then(|value| value.trim().parse::<u32>().ok())
        .unwrap_or(default)
}

fn unescape_xml(slice: &str) -> String {
    if !slice.contains('&') {
        return slice.to_owned();
    }
    slice
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

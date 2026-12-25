//! Automated cross-language protocol parity tests driven by `protocol/schema.toml` (SSOT).
//!
//! Asserts exact agreement across:
//! - `protocol/schema.toml` (canonical machine-readable schema)
//! - `src/core/protocol/*.clvr`, `src/core/render/{text_run,scene/types,scene/order}.clvr`,
//!   `src/app/effect/{types,codec}.clvr`, and `native/*/clever/src/**/*.clvr` (CleverLang)
//! - `native/cuju-platform/src/{protocol,scene,effect,types}.rs` (Rust types, layouts & codecs)
//! - `web/src/protocol/constants.js`, `web/types/cuju-web.d.ts`, `web/src/intl_bridge.js`,
//!   and `web/src/web_platform/dom_input.js` (JavaScript / TypeScript)
//! - `shaders/wgsl/cuju.wgsl` (WGSL GPU primitive struct layouts)

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::mem::{align_of, offset_of, size_of};
use std::path::{Path, PathBuf};

use cuju_platform::{
    A11Y_ACTION_BLUR, A11Y_ACTION_CLICK, A11Y_ACTION_COLLAPSE, A11Y_ACTION_DECREMENT,
    A11Y_ACTION_EXPAND, A11Y_ACTION_FOCUS, A11Y_ACTION_INCREMENT, A11Y_ACTION_SCROLL_INTO_VIEW,
    A11Y_ACTION_SET_VALUE, A11Y_ACTION_SHOW_CONTEXT_MENU, A11Y_FLAG_CHECKED, A11Y_FLAG_CLICKABLE,
    A11Y_FLAG_CONTEXT_MENU, A11Y_FLAG_DISABLED, A11Y_FLAG_EXPANDED, A11Y_FLAG_FOCUSABLE,
    A11Y_FLAG_HIDDEN, A11Y_FLAG_MIXED, A11Y_FLAG_MODAL, A11Y_FLAG_READ_ONLY, A11Y_FLAG_REQUIRED,
    A11Y_FLAG_SELECTED, A11Y_ROLE_ALERT, A11Y_ROLE_BUTTON, A11Y_ROLE_CHECK_BOX, A11Y_ROLE_DIALOG,
    A11Y_ROLE_GENERIC, A11Y_ROLE_GROUP, A11Y_ROLE_HEADING, A11Y_ROLE_IMAGE, A11Y_ROLE_LABEL,
    A11Y_ROLE_LINK, A11Y_ROLE_LIST, A11Y_ROLE_LIST_ITEM, A11Y_ROLE_MENU, A11Y_ROLE_MENU_ITEM,
    A11Y_ROLE_MULTILINE_TEXT_INPUT, A11Y_ROLE_PASSWORD_INPUT, A11Y_ROLE_PROGRESS_INDICATOR,
    A11Y_ROLE_RADIO_BUTTON, A11Y_ROLE_SCROLL_VIEW, A11Y_ROLE_SLIDER, A11Y_ROLE_STATUS,
    A11Y_ROLE_SWITCH, A11Y_ROLE_TAB, A11Y_ROLE_TAB_LIST, A11Y_ROLE_TAB_PANEL, A11Y_ROLE_TEXT_INPUT,
    A11Y_ROLE_TOOLTIP, A11Y_ROLE_WINDOW, A11yDiffOp, AssetKind, ClipRect, CursorShape, DamageRect,
    EFFECT_BATCH_CMD, EFFECT_BATCH_EVENT, EFFECT_EVT_OP_FILE_DATA, EFFECT_EVT_OP_FILES_DROPPED,
    EFFECT_EVT_OP_HTTP_RESPONSE, EFFECT_EVT_OP_NOTIFICATION, EFFECT_EVT_OP_STORAGE_VALUE,
    EFFECT_EVT_OP_TASK_ERROR, EFFECT_EVT_OP_TASK_OK, EFFECT_EVT_OP_TIMER_FIRED,
    EFFECT_EVT_OP_URL_NAVIGATED, EFFECT_MAX_BATCH_ITEMS, EFFECT_MIN_RECORD_BYTES,
    EFFECT_OP_CANCEL_TASK, EFFECT_OP_CLOSE_WINDOW, EFFECT_OP_DELAY, EFFECT_OP_HTTP_REQUEST,
    EFFECT_OP_NOTIFICATION, EFFECT_OP_OPEN_URL, EFFECT_OP_OPEN_WINDOW, EFFECT_OP_READ_FILE,
    EFFECT_OP_STORAGE_GET, EFFECT_OP_STORAGE_REMOVE, EFFECT_OP_STORAGE_SET, EFFECT_OP_WRITE_FILE,
    EFFECT_WIRE_HEADER_BYTES, EFFECT_WIRE_MAGIC, EFFECT_WIRE_VERSION, EffectCmd, EffectEvent,
    FRAME_DELAY_NONE, FrameFlags, FrameHeader, FrameHit, GLYPH_FONT_ID_MONOSPACE,
    GLYPH_FONT_ID_PROPORTIONAL, GLYPH_SPAN_FLAG_BOLD, GLYPH_SPAN_FLAG_ITALIC,
    GLYPH_SPAN_FLAG_MONOSPACE, GpuPathFill, IMAGE_DECODE_KIND_AUTO, IMAGE_DECODE_KIND_RASTER,
    IMAGE_DECODE_KIND_SVG, ImageDecodeKind, InputEvent, KeyModifiers, LayerComposite, MonoAdvances,
    MonoSprite, NATIVE_TEXT_EVENT_BLUR, NATIVE_TEXT_EVENT_FOCUS, NATIVE_TEXT_EVENT_REPLACE,
    NATIVE_TEXT_EVENT_SELECTION, NOTIFICATION_CMD_POST, NOTIFICATION_CMD_WITHDRAW,
    NOTIFICATION_EVENT_ACTION_CLICKED, NOTIFICATION_EVENT_ACTIVATED, NOTIFICATION_EVENT_DISMISSED,
    NOTIFICATION_EVENT_EXPIRED, NOTIFICATION_EVENT_LOST, NOTIFICATION_EVENT_SHOWN,
    NOTIFICATION_EVENT_WITHDRAWN, NOTIFICATION_MAX_ACTIONS, NOTIFICATION_WIRE_MAGIC,
    NOTIFICATION_WIRE_VERSION, NotificationChange, NotificationCmd, NotificationSpec,
    NotificationUrgency, PATH_FILL_RULE_EVEN_ODD, PATH_FILL_RULE_NONZERO, POPUP_FLAG_LIGHT_DISMISS,
    POPUP_FLAG_OPAQUE, POPUP_PLACEMENT_ADJUSTMENTS_MASK, POPUP_PLACEMENT_ADJUSTMENTS_SHIFT,
    POPUP_PLACEMENT_ALIGN_MASK, POPUP_PLACEMENT_ALIGN_SHIFT, POPUP_PLACEMENT_SIDE_MASK,
    PROTOCOL_VERSION, PaintOp, PathFill, PathVertex, PlatformCmd, PointerButton, PolySprite,
    PopupAdjustments, PopupAlignment, PopupSide, Quad, RENDER_FLAG_DISABLE_MEMO,
    RENDER_FLAG_DISABLE_PATCH, RENDER_FLAG_FORCE_FULL_REBUILD, RENDER_MODE_MASK, RenderMode,
    SCENE_MAGIC, SCENE_VERSION, SceneHeader, Shadow, TASK_ID_FIRST, TASK_ID_INVALID,
    TEXT_FIELD_FLAG_DISABLED, TEXT_FIELD_FLAG_FOCUSED, TEXT_FIELD_FLAG_MULTILINE,
    TEXT_FIELD_FLAG_PASSWORD, TEXT_FIELD_FLAG_READ_ONLY, TitleBarStyle, Underline,
    VIRTUAL_FONT_TEX_BOLD, VIRTUAL_FONT_TEX_MONO_BOLD, VIRTUAL_FONT_TEX_MONO_REGULAR,
    VIRTUAL_FONT_TEX_REGULAR, WindowActionKind, WindowMaterial, WindowState, a11y_role_name,
    decode_effect_batch, decode_effect_event_batch, encode_a11y_diff, encode_effect_batch,
    encode_effect_event_batch, encode_input_events, encode_paint_ops, encode_platform_cmds,
    is_virtual_font_texture,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate cuju repository root")
}

fn read_repo_file(relative_path: &str) -> String {
    let path = repo_root().join(relative_path);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()))
}

// =============================================================================
// Minimal zero-dependency parser for `protocol/schema.toml`
// =============================================================================

#[derive(Clone, Debug)]
enum SchemaVal {
    Int(u64),
    Str(String),
    StrArray(Vec<String>),
    IntArray(Vec<u64>),
    IntPairArray(Vec<(u64, u64)>),
    IntTripleArray(Vec<(u64, u64, u64)>),
}

impl SchemaVal {
    fn as_u64(&self) -> u64 {
        match self {
            Self::Int(value) => *value,
            other => panic!("expected integer in schema, got {other:?}"),
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Str(text) => text,
            other => panic!("expected string in schema, got {other:?}"),
        }
    }

    fn as_str_array(&self) -> &[String] {
        match self {
            Self::StrArray(items) => items,
            other => panic!("expected string array in schema, got {other:?}"),
        }
    }

    fn as_int_array(&self) -> &[u64] {
        match self {
            Self::IntArray(items) => items,
            other => panic!("expected integer array in schema, got {other:?}"),
        }
    }

    fn as_int_pair_array(&self) -> &[(u64, u64)] {
        match self {
            Self::IntPairArray(items) => items,
            other => panic!("expected integer pair array in schema, got {other:?}"),
        }
    }

    fn as_int_triple_array(&self) -> &[(u64, u64, u64)] {
        match self {
            Self::IntTripleArray(items) => items,
            other => panic!("expected integer triple array in schema, got {other:?}"),
        }
    }
}

fn bracket_balance(text: &str) -> i32 {
    let mut depth = 0i32;
    let mut in_quote = false;
    let mut previous_backslash = false;
    for character in text.chars() {
        if character == '"' && !previous_backslash {
            in_quote = !in_quote;
        } else if !in_quote {
            if character == '[' {
                depth += 1;
            } else if character == ']' {
                depth -= 1;
            }
        }
        previous_backslash = character == '\\' && !previous_backslash;
    }
    depth
}

fn parse_schema_array(key: &str, value_raw: &str) -> SchemaVal {
    let inner = value_raw
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or_else(|| panic!("unclosed array for `{key}`"))
        .trim();
    if inner.is_empty() {
        return SchemaVal::IntArray(Vec::new());
    }
    if inner.starts_with('[') {
        let mut tuples: Vec<Vec<u64>> = Vec::new();
        let mut cursor = inner;
        while !cursor.is_empty() {
            cursor = cursor.trim_start_matches(|character: char| {
                character == ',' || character.is_whitespace()
            });
            if cursor.is_empty() {
                break;
            }
            let rest = cursor
                .strip_prefix('[')
                .unwrap_or_else(|| panic!("expected nested `[` in `{key}`, got `{cursor}`"));
            let close = rest
                .find(']')
                .unwrap_or_else(|| panic!("unclosed nested array in `{key}`"));
            let element_parts: Vec<u64> = rest[..close]
                .split(',')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(parse_u64_literal)
                .collect();
            assert!(
                element_parts.len() == 2 || element_parts.len() == 3,
                "expected 2- or 3-element tuple in `{key}`, got `{}`",
                &rest[..close]
            );
            tuples.push(element_parts);
            cursor = &rest[close + 1..];
        }
        let tuple_width = tuples.first().map_or(2, Vec::len);
        assert!(
            tuples.iter().all(|tuple| tuple.len() == tuple_width),
            "inconsistent nested tuple width in `{key}`"
        );
        return if tuple_width == 3 {
            SchemaVal::IntTripleArray(
                tuples
                    .into_iter()
                    .map(|tuple| (tuple[0], tuple[1], tuple[2]))
                    .collect(),
            )
        } else {
            SchemaVal::IntPairArray(
                tuples
                    .into_iter()
                    .map(|tuple| (tuple[0], tuple[1]))
                    .collect(),
            )
        };
    }
    if inner.starts_with('"') {
        let mut items = Vec::new();
        for part in inner.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            let item = trimmed
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
                .unwrap_or_else(|| panic!("expected quoted string in array `{key}`: {trimmed}"));
            items.push(item.to_owned());
        }
        return SchemaVal::StrArray(items);
    }
    let items = inner
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(parse_u64_literal)
        .collect();
    SchemaVal::IntArray(items)
}

struct Schema {
    sections: BTreeMap<String, BTreeMap<String, SchemaVal>>,
}

impl Schema {
    fn load() -> Self {
        let source = read_repo_file("protocol/schema.toml");
        let mut sections: BTreeMap<String, BTreeMap<String, SchemaVal>> = BTreeMap::new();
        let mut current_section = String::new();
        let lines: Vec<&str> = source.lines().collect();
        let mut i = 0usize;

        while i < lines.len() {
            let line = strip_toml_comment(lines[i]).trim();
            i += 1;
            if line.is_empty() {
                continue;
            }
            if let Some(section_name) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                current_section = section_name.trim().to_owned();
                sections.entry(current_section.clone()).or_default();
                continue;
            }
            let (key, value_start) = line
                .split_once('=')
                .unwrap_or_else(|| panic!("invalid schema line {i}: {line}"));
            let key = key.trim().to_owned();
            let mut value_raw = value_start.trim().to_owned();
            if value_raw.starts_with('[') {
                while bracket_balance(&value_raw) > 0 && i < lines.len() {
                    value_raw.push(' ');
                    value_raw.push_str(strip_toml_comment(lines[i]).trim());
                    i += 1;
                }
                let parsed = parse_schema_array(&key, &value_raw);
                sections
                    .entry(current_section.clone())
                    .or_default()
                    .insert(key, parsed);
            } else if let Some(text) = value_raw
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
            {
                sections
                    .entry(current_section.clone())
                    .or_default()
                    .insert(key, SchemaVal::Str(text.to_owned()));
            } else {
                let number = parse_u64_literal(&value_raw);
                sections
                    .entry(current_section.clone())
                    .or_default()
                    .insert(key, SchemaVal::Int(number));
            }
        }
        Self { sections }
    }

    fn section(&self, name: &str) -> &BTreeMap<String, SchemaVal> {
        self.sections
            .get(name)
            .unwrap_or_else(|| panic!("missing schema section `[{name}]`"))
    }

    fn int(&self, section: &str, key: &str) -> u64 {
        self.section(section)
            .get(key)
            .unwrap_or_else(|| panic!("missing `{section}.{key}` in protocol/schema.toml"))
            .as_u64()
    }

    fn str_array(&self, section: &str, key: &str) -> &[String] {
        self.section(section)
            .get(key)
            .unwrap_or_else(|| panic!("missing `{section}.{key}` in protocol/schema.toml"))
            .as_str_array()
    }

    fn int_array(&self, section: &str, key: &str) -> &[u64] {
        self.section(section)
            .get(key)
            .unwrap_or_else(|| panic!("missing `{section}.{key}` in protocol/schema.toml"))
            .as_int_array()
    }

    fn int_pair_array(&self, section: &str, key: &str) -> &[(u64, u64)] {
        self.section(section)
            .get(key)
            .unwrap_or_else(|| panic!("missing `{section}.{key}` in protocol/schema.toml"))
            .as_int_pair_array()
    }

    fn int_triple_array(&self, section: &str, key: &str) -> &[(u64, u64, u64)] {
        self.section(section)
            .get(key)
            .unwrap_or_else(|| panic!("missing `{section}.{key}` in protocol/schema.toml"))
            .as_int_triple_array()
    }

    fn int_table(&self, section: &str) -> BTreeMap<String, u64> {
        self.section(section)
            .iter()
            .map(|(key, value)| (key.clone(), value.as_u64()))
            .collect()
    }

    fn layout(&self, section: &str) -> StructLayoutSpec {
        let section_map = self.section(section);
        let size = section_map["size"].as_u64() as usize;
        let align = section_map["align"].as_u64() as usize;
        let clever_constant = section_map
            .get("clever_const")
            .map(|value| value.as_str().to_owned());
        let clever_type = section_map
            .get("clever_type")
            .map(|value| value.as_str().to_owned());
        let wgsl_struct = section_map
            .get("wgsl_struct")
            .map(|value| value.as_str().to_owned());
        let fields = section_map["fields"]
            .as_str_array()
            .iter()
            .map(|entry| {
                let parts: Vec<&str> = entry.split(':').collect();
                assert_eq!(
                    parts.len(),
                    4,
                    "invalid field spec `{entry}` in [{section}]"
                );
                FieldLayoutSpec {
                    name: parts[0].to_owned(),
                    field_type: parts[1].to_owned(),
                    offset: parts[2].parse::<usize>().expect("field offset"),
                    size: parts[3].parse::<usize>().expect("field size"),
                }
            })
            .collect();
        StructLayoutSpec {
            size,
            align,
            clever_constant,
            clever_type,
            wgsl_struct,
            fields,
        }
    }
}

struct FieldLayoutSpec {
    name: String,
    field_type: String,
    offset: usize,
    size: usize,
}

struct StructLayoutSpec {
    size: usize,
    align: usize,
    clever_constant: Option<String>,
    clever_type: Option<String>,
    wgsl_struct: Option<String>,
    fields: Vec<FieldLayoutSpec>,
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_quote = false;
    let mut previous_backslash = false;
    for (index, character) in line.char_indices() {
        if character == '"' && !previous_backslash {
            in_quote = !in_quote;
        } else if character == '#' && !in_quote {
            return &line[..index];
        }
        previous_backslash = character == '\\' && !previous_backslash;
    }
    line
}

fn parse_u64_literal(raw: &str) -> u64 {
    let clean = raw
        .trim()
        .trim_end_matches(';')
        .trim_end_matches('n')
        .trim_end_matches("u64")
        .trim_end_matches("u32")
        .trim_end_matches("u8")
        .replace('_', "");
    if let Some((left, right)) = clean.split_once("<<") {
        let base = parse_u64_literal(left);
        let shift = parse_u64_literal(right);
        return base << shift;
    }
    if let Some(hex) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16)
            .unwrap_or_else(|error| panic!("invalid hex literal `{raw}`: {error}"))
    } else if let Some(binary) = clean
        .strip_prefix("0b")
        .or_else(|| clean.strip_prefix("0B"))
    {
        u64::from_str_radix(binary, 2)
            .unwrap_or_else(|error| panic!("invalid binary literal `{raw}`: {error}"))
    } else {
        clean
            .parse::<u64>()
            .unwrap_or_else(|error| panic!("invalid integer literal `{raw}`: {error}"))
    }
}

fn camel_to_screaming_snake(name: &str) -> String {
    let mut output = String::new();
    let characters: Vec<char> = name.chars().collect();
    for (i, &character) in characters.iter().enumerate() {
        if i > 0
            && character.is_ascii_uppercase()
            && (characters[i - 1].is_ascii_lowercase() || characters[i - 1].is_ascii_digit())
        {
            output.push('_');
        }
        output.push(character.to_ascii_uppercase());
    }
    output
}

// =============================================================================
// Source extractors for CleverLang, JavaScript, and WGSL
// =============================================================================

fn strip_clever_const_prefix(code: &str) -> Option<&str> {
    let mut cursor = code;
    loop {
        if let Some(rest) = cursor.strip_prefix("const ") {
            return Some(rest);
        }
        let next = cursor
            .strip_prefix("public ")
            .or_else(|| cursor.strip_prefix("private "))
            .or_else(|| cursor.strip_prefix("internal "))
            .or_else(|| cursor.strip_prefix("transparent "))
            .or_else(|| cursor.strip_prefix("inline "))
            .or_else(|| cursor.strip_prefix("comptime "))
            .or_else(|| cursor.strip_prefix("export "));
        cursor = next?.trim_start();
    }
}

fn parse_clever_consts(source: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some(rest) = strip_clever_const_prefix(code) else {
            continue;
        };
        let Some((left, right)) = rest.split_once('=') else {
            continue;
        };
        let name = left.split(':').next().unwrap_or("").trim();
        let value_raw = right.trim();
        if !name.is_empty()
            && (value_raw.starts_with("0x")
                || value_raw.starts_with("0X")
                || value_raw
                    .chars()
                    .next()
                    .is_some_and(|character| character.is_ascii_digit()))
            && !value_raw.contains('.')
            && !value_raw.ends_with("i8")
            && !value_raw.ends_with("i16")
            && !value_raw.ends_with("i32")
            && !value_raw.ends_with("i64")
        {
            map.insert(name.to_owned(), parse_u64_literal(value_raw));
        }
    }
    map
}

fn parse_clever_enum(source: &str, enum_name: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    let needle = format!("enum {enum_name}:");
    let mut in_enum = false;
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        if !in_enum {
            if code.contains(&needle) && code.contains('{') {
                if let Some(open_index) = code.find('{') {
                    let rest = &code[open_index + 1..];
                    if let Some(close_index) = rest.find('}') {
                        for item in rest[..close_index].split(',') {
                            let trimmed = item.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            let (variant, value) = trimmed.split_once('=').unwrap_or_else(|| {
                                panic!(
                                    "expected `Variant = N` in Clever enum `{enum_name}`, got `{trimmed}`"
                                )
                            });
                            map.insert(variant.trim().to_owned(), parse_u64_literal(value));
                        }
                        break;
                    }
                }
                in_enum = true;
            }
            continue;
        }
        if code.starts_with('}') {
            break;
        }
        let item = code.trim_end_matches(',').trim();
        if item.is_empty() {
            continue;
        }
        let (variant, value) = item.split_once('=').unwrap_or_else(|| {
            panic!("expected `Variant = N` in Clever enum `{enum_name}`, got `{item}`")
        });
        map.insert(variant.trim().to_owned(), parse_u64_literal(value));
    }
    assert!(
        !map.is_empty(),
        "did not find Clever enum `{enum_name}` in source"
    );
    map
}

/// Counts fields and their scalar byte sizes in a Clever `data Name(...)` declaration.
fn parse_clever_data_byte_size(source: &str, data_name: &str) -> usize {
    let needle = format!("data {data_name}(");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing Clever `data {data_name}`"));
    let after = &source[start + needle.len()..];
    let end = after
        .find(')')
        .unwrap_or_else(|| panic!("unclosed Clever `data {data_name}`"));
    let body = &after[..end];
    let mut total_bytes = 0usize;
    for field in body.split(',') {
        let trimmed_field = field.trim();
        if trimmed_field.is_empty() {
            continue;
        }
        let field_type = trimmed_field
            .split(':')
            .nth(1)
            .unwrap_or_else(|| panic!("missing field type in `{data_name}`: `{trimmed_field}`"))
            .trim();
        total_bytes += match field_type {
            "U8" => 1,
            "U16" | "I16" => 2,
            "U32" | "I32" | "F32" => 4,
            "U64" | "I64" | "F64" => 8,
            other => panic!("unsupported Clever POD field type `{other}` in `{data_name}`"),
        };
    }
    total_bytes
}

fn parse_js_constants(source: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some(rest) = code.strip_prefix("export const ") else {
            continue;
        };
        let Some((name, value)) = rest.split_once('=') else {
            continue;
        };
        map.insert(name.trim().to_owned(), parse_u64_literal(value));
    }
    map
}

#[derive(Debug, PartialEq, Eq)]
struct WgslField {
    name: String,
    field_type: String,
    offset: usize,
    size: usize,
}

fn wgsl_type_layout(field_type: &str) -> (usize, usize) {
    match field_type {
        "u32" | "i32" | "f32" => (4, 4),
        "vec2<f32>" | "vec2<u32>" | "vec2<i32>" => (8, 8),
        "vec3<f32>" | "vec3<u32>" | "vec3<i32>" => (12, 16),
        "vec4<f32>" | "vec4<u32>" | "vec4<i32>" => (16, 16),
        other => panic!("unsupported WGSL field type `{other}`"),
    }
}

fn align_up(offset: usize, align: usize) -> usize {
    (offset + align - 1) & !(align - 1)
}

fn parse_wgsl_struct(source: &str, struct_name: &str) -> (usize, Vec<WgslField>) {
    let needle = format!("struct {struct_name} {{");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing WGSL `struct {struct_name}` in shaders/wgsl/cuju.wgsl"));
    let after = &source[start + needle.len()..];
    let end = after
        .find('}')
        .unwrap_or_else(|| panic!("unclosed WGSL `struct {struct_name}`"));
    let body = &after[..end];

    let mut offset = 0usize;
    let mut maximum_align = 1usize;
    let mut fields = Vec::new();
    for line in body.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        let clean = code.trim_end_matches(',').trim();
        let (name, field_type) = clean
            .split_once(':')
            .unwrap_or_else(|| panic!("malformed WGSL field in `{struct_name}`: `{clean}`"));
        let name = name.trim().to_owned();
        let field_type = field_type.trim().to_owned();
        let (size, align) = wgsl_type_layout(&field_type);
        offset = align_up(offset, align);
        maximum_align = maximum_align.max(align);
        fields.push(WgslField {
            name,
            field_type,
            offset,
            size,
        });
        offset += size;
    }
    let total_size = align_up(offset, maximum_align);
    (total_size, fields)
}

fn assert_js_prefixed_parity(
    javascript_constants: &BTreeMap<String, u64>,
    schema_table: &BTreeMap<String, u64>,
    prefix: &str,
    label: &str,
) {
    let mut expected_keys = BTreeSet::new();
    for (variant, &expected) in schema_table {
        let javascript_name = format!("{prefix}{}", camel_to_screaming_snake(variant));
        expected_keys.insert(javascript_name.clone());
        let actual = javascript_constants
            .get(&javascript_name)
            .unwrap_or_else(|| panic!("{label}: missing JS constant `{javascript_name}`"));
        assert_eq!(
            *actual, expected,
            "{label}: JS `{javascript_name}` ({actual}) != schema ({expected})"
        );
    }
    let extra: Vec<&String> = javascript_constants
        .keys()
        .filter(|key| key.starts_with(prefix) && !expected_keys.contains(*key))
        .collect();
    assert!(
        extra.is_empty(),
        "{label}: JS has unexpected `{prefix}*` constants not in schema: {extra:?}"
    );
}

// =============================================================================
// 1. Schema <-> Rust live constants, codecs, and POD layouts
// =============================================================================

#[test]
fn protocol_schema_matches_rust_constants_and_live_tlv_opcodes() {
    let schema = Schema::load();

    // Wire constants
    assert_eq!(
        u64::from(PROTOCOL_VERSION),
        schema.int("wire", "protocol_version")
    );
    assert_eq!(u64::from(SCENE_MAGIC), schema.int("wire", "scene_magic"));
    assert_eq!(
        u64::from(SCENE_VERSION),
        schema.int("wire", "scene_version")
    );
    assert_eq!(FRAME_DELAY_NONE, schema.int("wire", "no_next_frame"));
    assert_eq!(
        u64::from(RenderMode::GpuScene.as_u32()),
        schema.int("wire", "render_mode_gpu_scene")
    );
    assert_eq!(
        u64::from(RenderMode::PaintSink.as_u32()),
        schema.int("wire", "render_mode_paint_sink")
    );
    assert_eq!(
        u64::from(RENDER_MODE_MASK),
        schema.int("wire", "render_mode_mask")
    );
    assert_eq!(
        u64::from(RENDER_FLAG_DISABLE_MEMO),
        schema.int("wire", "render_flag_disable_memo")
    );
    assert_eq!(
        u64::from(RENDER_FLAG_DISABLE_PATCH),
        schema.int("wire", "render_flag_disable_patch")
    );
    assert_eq!(
        u64::from(RENDER_FLAG_FORCE_FULL_REBUILD),
        schema.int("wire", "render_flag_force_full_rebuild")
    );
    assert_eq!(
        u64::from(FrameFlags::HAS_FRAME_CHANGES.bits()),
        schema.int("wire", "frame_flag_has_changes")
    );
    assert_eq!(
        u64::from(FrameFlags::FULL_REDRAW.bits()),
        schema.int("wire", "frame_flag_full_redraw")
    );
    assert_eq!(
        u64::from(FrameFlags::QUIT_REQUESTED.bits()),
        schema.int("wire", "frame_flag_quit_requested")
    );
    assert_eq!(
        u64::from(FrameFlags::HAS_A11Y_DIFF.bits()),
        schema.int("wire", "frame_flag_has_a11y_diff")
    );

    // Effect wire constants
    assert_eq!(
        u64::from(EFFECT_WIRE_MAGIC),
        schema.int("effect_wire", "magic")
    );
    assert_eq!(
        u64::from(EFFECT_WIRE_VERSION),
        schema.int("effect_wire", "version")
    );
    assert_eq!(
        u64::from(EFFECT_BATCH_CMD),
        schema.int("effect_wire", "batch_cmd")
    );
    assert_eq!(
        u64::from(EFFECT_BATCH_EVENT),
        schema.int("effect_wire", "batch_event")
    );
    assert_eq!(
        EFFECT_WIRE_HEADER_BYTES as u64,
        schema.int("effect_wire", "header_bytes")
    );
    assert_eq!(
        EFFECT_MIN_RECORD_BYTES as u64,
        schema.int("effect_wire", "min_record_bytes")
    );
    assert_eq!(
        u64::from(EFFECT_MAX_BATCH_ITEMS),
        schema.int("effect_wire", "max_batch_items")
    );
    assert_eq!(
        TASK_ID_INVALID,
        schema.int("effect_wire", "task_id_invalid")
    );
    assert_eq!(TASK_ID_FIRST, schema.int("effect_wire", "task_id_first"));

    // Verify 6-byte record header size directly via empty-payload records
    let record_header = schema.int("wire", "record_header_bytes") as usize;
    assert_eq!(
        encode_input_events(&[InputEvent::PointerLeave]).len(),
        record_header
    );
    assert_eq!(encode_paint_ops(&[PaintOp::Reset]).len(), record_header);
    assert_eq!(
        encode_platform_cmds(&[PlatformCmd::RequestClipboard]).len(),
        record_header
    );

    // Live InputEvent TLV opcode parity (all 23 variants)
    let input_samples: &[(&str, InputEvent)] = &[
        (
            "PointerMove",
            InputEvent::PointerMove {
                x: 0.0,
                y: 0.0,
                modifiers: 0,
            },
        ),
        (
            "PointerDown",
            InputEvent::PointerDown {
                x: 0.0,
                y: 0.0,
                button: 1,
                click_count: 1,
                modifiers: 0,
            },
        ),
        (
            "PointerUp",
            InputEvent::PointerUp {
                x: 0.0,
                y: 0.0,
                button: 1,
                modifiers: 0,
            },
        ),
        ("PointerLeave", InputEvent::PointerLeave),
        ("PointerCancel", InputEvent::PointerCancel),
        (
            "Scroll",
            InputEvent::Scroll {
                x: 0.0,
                y: 0.0,
                dx: 0.0,
                dy: 0.0,
                modifiers: 0,
            },
        ),
        (
            "KeyDown",
            InputEvent::KeyDown {
                key_code: 65,
                modifiers: 0,
                repeat: false,
            },
        ),
        (
            "KeyUp",
            InputEvent::KeyUp {
                key_code: 65,
                modifiers: 0,
            },
        ),
        (
            "TextInput",
            InputEvent::TextInput {
                text: String::new(),
            },
        ),
        (
            "ImePreedit",
            InputEvent::ImePreedit {
                cursor_start: 0,
                cursor_end: 0,
                text: String::new(),
            },
        ),
        (
            "Resize",
            InputEvent::Resize {
                width_pixels: 1,
                height_pixels: 1,
                scale: 1.0,
            },
        ),
        ("Focus", InputEvent::Focus { focused: true }),
        (
            "Appearance",
            InputEvent::Appearance {
                dark: false,
                high_contrast: false,
                reduced_motion: false,
                accent_rgba8: 0,
            },
        ),
        (
            "ClipboardData",
            InputEvent::ClipboardData {
                text: String::new(),
            },
        ),
        (
            "NativeTextFieldEvent",
            InputEvent::NativeTextFieldEvent {
                field_id: 1,
                kind: 1,
                selection_start: 0,
                selection_end: 0,
                text: String::new(),
            },
        ),
        (
            "Tick",
            InputEvent::Tick {
                timestamp_milliseconds: 1,
            },
        ),
        (
            "A11yAction",
            InputEvent::A11yAction {
                node_id: 1,
                action: 1,
                value: String::new(),
            },
        ),
        ("CloseRequested", InputEvent::CloseRequested),
        (
            "FileDialogResult",
            InputEvent::FileDialogResult {
                request_id: 1,
                accepted: false,
                path: String::new(),
            },
        ),
        (
            "ImageDecoded",
            InputEvent::ImageDecoded {
                request_id: 1,
                bitmap_id: 1,
                width: 1,
                height: 1,
                ok: true,
            },
        ),
        (
            "FontMetrics",
            InputEvent::FontMetrics(MonoAdvances::default()),
        ),
        ("BoldAdvances", InputEvent::BoldAdvances(vec![500])),
        ("RegularAdvances", InputEvent::RegularAdvances(vec![500])),
        (
            "ImeDeleteSurrounding",
            InputEvent::ImeDeleteSurrounding {
                before_bytes: 3,
                after_bytes: 6,
            },
        ),
    ];
    let input_schema = schema.int_table("opcodes.input_event");
    assert_eq!(input_samples.len(), input_schema.len());
    for (name, event) in input_samples {
        let encoded = encode_input_events(std::slice::from_ref(event));
        assert_eq!(
            u64::from(encoded[0]),
            input_schema[*name],
            "Rust InputEvent::{name} wire opcode mismatch"
        );
    }

    // Live PaintOp TLV opcode parity (all 21 variants)
    let paint_samples: &[(&str, PaintOp)] = &[
        ("Reset", PaintOp::Reset),
        (
            "FrameClear",
            PaintOp::FrameClear {
                rgba8: 0,
                scale: 1.0,
                width_pixels: 1,
                height_pixels: 1,
            },
        ),
        (
            "BeginNode",
            PaintOp::BeginNode {
                node_id: 1,
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
                test_id: String::new(),
            },
        ),
        ("EndNode", PaintOp::EndNode),
        (
            "RetainNode",
            PaintOp::RetainNode {
                node_id: 1,
                x: 0.0,
                y: 0.0,
            },
        ),
        ("DropNode", PaintOp::DropNode { node_id: 1 }),
        (
            "FillQuad",
            PaintOp::FillQuad {
                bounds: [0.0; 4],
                background: [0.0; 4],
                border_color: [0.0; 4],
                border_widths: [0.0; 4],
                radii: [0.0; 4],
            },
        ),
        (
            "DrawShadow",
            PaintOp::DrawShadow {
                bounds: [0.0; 4],
                radii: [0.0; 4],
                offset: [0.0; 2],
                sigma: 1.0,
                spread: 0.0,
                color: [0.0; 4],
                inset: false,
            },
        ),
        (
            "DrawUnderline",
            PaintOp::DrawUnderline {
                bounds: [0.0; 4],
                color: [0.0; 4],
                thickness: 1.0,
                wavy: false,
            },
        ),
        (
            "PushClip",
            PaintOp::PushClip {
                bounds: [0.0; 4],
                radii: [0.0; 4],
            },
        ),
        ("PopClip", PaintOp::PopClip),
        (
            "PushLayer",
            PaintOp::PushLayer {
                opacity: 1.0,
                bounds: [0.0; 4],
                radii: [0.0; 4],
                blur_sigma: 0.0,
            },
        ),
        ("PopLayer", PaintOp::PopLayer),
        (
            "PushTransform",
            PaintOp::PushTransform {
                scale: 1.0,
                translate_x: 0.0,
                translate_y: 0.0,
                pivot_x: 0.0,
                pivot_y: 0.0,
            },
        ),
        ("PopTransform", PaintOp::PopTransform),
        (
            "DrawGlyphSpan",
            PaintOp::DrawGlyphSpan {
                x: 0.0,
                y: 0.0,
                font_id: 0,
                size: 14.0,
                color_rgba8: 0,
                span_flags: 0,
                text: String::new(),
                advances: Vec::new(),
            },
        ),
        (
            "DefinePath",
            PaintOp::DefinePath {
                path_id: 1,
                fill_rule: 0,
                viewbox: [0.0; 4],
                svg: String::new(),
            },
        ),
        (
            "DrawPath",
            PaintOp::DrawPath {
                path_id: 1,
                bounds: [0.0; 4],
                is_stroke: false,
                stroke_width: 1.0,
                color_rgba8: 0,
            },
        ),
        (
            "DrawImage",
            PaintOp::DrawImage {
                bitmap_id: 1,
                source: [0.0; 4],
                destination: [0.0; 4],
                radii: [0.0; 4],
                tint_rgba8: 0,
                nearest: false,
            },
        ),
        ("ReleaseBitmap", PaintOp::ReleaseBitmap { bitmap_id: 1 }),
        (
            "PlaceTextField",
            PaintOp::PlaceTextField {
                field_id: 1,
                bounds: [0.0; 4],
                field_flags: 0,
                selection_start: 0,
                selection_end: 0,
                font_size: 14.0,
                text_color_rgba8: 0,
                text: String::new(),
            },
        ),
    ];
    let paint_schema = schema.int_table("opcodes.paint_op");
    assert_eq!(paint_samples.len(), paint_schema.len());
    for (name, operation) in paint_samples {
        let encoded = encode_paint_ops(std::slice::from_ref(operation));
        assert_eq!(
            u64::from(encoded[0]),
            paint_schema[*name],
            "Rust PaintOp::{name} wire opcode mismatch"
        );
    }

    // Live PlatformCmd TLV opcode parity (all 13 variants)
    let platform_samples: &[(&str, PlatformCmd)] = &[
        ("SetCursor", PlatformCmd::SetCursor { shape: 0 }),
        (
            "SetTitle",
            PlatformCmd::SetTitle {
                title: String::new(),
            },
        ),
        (
            "SetClipboard",
            PlatformCmd::SetClipboard {
                text: String::new(),
            },
        ),
        ("RequestClipboard", PlatformCmd::RequestClipboard),
        (
            "SetImeEnabled",
            PlatformCmd::SetImeEnabled {
                enabled: false,
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
        ),
        (
            "OpenPopup",
            PlatformCmd::OpenPopup {
                popup_id: 1,
                anchor: [0.0; 4],
                width: 1.0,
                height: 1.0,
                placement: 0,
            },
        ),
        ("ClosePopup", PlatformCmd::ClosePopup { popup_id: 1 }),
        (
            "WindowAction",
            PlatformCmd::WindowAction {
                action: 0,
                edge_flags: 0,
            },
        ),
        (
            "OpenFileDialog",
            PlatformCmd::OpenFileDialog {
                request_id: 1,
                mode: 0,
                title: String::new(),
            },
        ),
        (
            "RequestImageDecode",
            PlatformCmd::RequestImageDecode {
                request_id: 1,
                kind: 0,
                width_pixels: 0,
                height_pixels: 0,
                data: Vec::new(),
            },
        ),
        (
            "SetWindowMaterial",
            PlatformCmd::SetWindowMaterial {
                material: 0,
                blur_radius: 0.0,
            },
        ),
        (
            "SetFontConfig",
            PlatformCmd::SetFontConfig {
                family: String::new(),
                monospace_family: String::new(),
            },
        ),
        ("ReleaseBitmap", PlatformCmd::ReleaseBitmap { bitmap_id: 1 }),
    ];
    let platform_schema = schema.int_table("opcodes.platform_cmd");
    assert_eq!(platform_samples.len(), platform_schema.len());
    for (name, command) in platform_samples {
        let encoded = encode_platform_cmds(std::slice::from_ref(command));
        assert_eq!(
            u64::from(encoded[0]),
            platform_schema[*name],
            "Rust PlatformCmd::{name} wire opcode mismatch"
        );
    }

    // Live A11yDiffOp TLV opcode parity (all 4 variants)
    let a11y_samples: &[(&str, A11yDiffOp)] = &[
        (
            "SetRoot",
            A11yDiffOp::SetRoot {
                root_id: 1,
                focus_id: 0,
            },
        ),
        (
            "UpsertNode",
            A11yDiffOp::UpsertNode {
                node_id: 1,
                parent_id: 0,
                role: 0,
                flags: 0,
                bounds: [0.0; 4],
                children: Vec::new(),
                label: String::new(),
                value: String::new(),
            },
        ),
        ("RemoveNode", A11yDiffOp::RemoveNode { node_id: 1 }),
        ("SetFocus", A11yDiffOp::SetFocus { node_id: 1 }),
    ];
    let a11y_schema = schema.int_table("opcodes.a11y_diff");
    assert_eq!(a11y_samples.len(), a11y_schema.len());
    for (name, operation) in a11y_samples {
        let encoded = encode_a11y_diff(std::slice::from_ref(operation));
        assert_eq!(
            u64::from(encoded[0]),
            a11y_schema[*name],
            "Rust A11yDiffOp::{name} wire opcode mismatch"
        );
    }

    // Live EffectCmd TLV opcode parity + exported constants (all 12 variants)
    let effect_command_constants: &[(&str, u8, EffectCmd)] = &[
        (
            "Delay",
            EFFECT_OP_DELAY,
            EffectCmd::Delay {
                task_id: 1,
                delay_milliseconds: 1,
            },
        ),
        (
            "HttpRequest",
            EFFECT_OP_HTTP_REQUEST,
            EffectCmd::HttpRequest {
                task_id: 1,
                method: String::from("GET"),
                url: String::new(),
                headers: String::new(),
                body: Vec::new(),
            },
        ),
        (
            "ReadFile",
            EFFECT_OP_READ_FILE,
            EffectCmd::ReadFile {
                task_id: 1,
                path: String::new(),
            },
        ),
        (
            "WriteFile",
            EFFECT_OP_WRITE_FILE,
            EffectCmd::WriteFile {
                task_id: 1,
                path: String::new(),
                data: Vec::new(),
            },
        ),
        (
            "OpenUrl",
            EFFECT_OP_OPEN_URL,
            EffectCmd::OpenUrl {
                task_id: 1,
                url: String::new(),
            },
        ),
        (
            "StorageGet",
            EFFECT_OP_STORAGE_GET,
            EffectCmd::StorageGet {
                task_id: 1,
                key: String::new(),
            },
        ),
        (
            "StorageSet",
            EFFECT_OP_STORAGE_SET,
            EffectCmd::StorageSet {
                task_id: 1,
                key: String::new(),
                value: Vec::new(),
            },
        ),
        (
            "StorageRemove",
            EFFECT_OP_STORAGE_REMOVE,
            EffectCmd::StorageRemove {
                task_id: 1,
                key: String::new(),
            },
        ),
        (
            "CancelTask",
            EFFECT_OP_CANCEL_TASK,
            EffectCmd::CancelTask {
                task_id: 1,
                target_task_id: 1,
            },
        ),
        (
            "OpenWindow",
            EFFECT_OP_OPEN_WINDOW,
            EffectCmd::OpenWindow {
                task_id: 1,
                window_id: 1,
                parent_window_id: 0,
                width_pixels: 100,
                height_pixels: 100,
                modal: false,
                title: String::new(),
            },
        ),
        (
            "CloseWindow",
            EFFECT_OP_CLOSE_WINDOW,
            EffectCmd::CloseWindow {
                task_id: 1,
                window_id: 1,
            },
        ),
        (
            "Notification",
            EFFECT_OP_NOTIFICATION,
            EffectCmd::Notification {
                task_id: 1,
                command: NotificationCmd::Withdraw { notification_id: 1 },
            },
        ),
    ];
    let effect_command_schema = schema.int_table("opcodes.effect_cmd");
    assert_eq!(effect_command_constants.len(), effect_command_schema.len());
    for (name, rust_constant, command) in effect_command_constants {
        assert_eq!(u64::from(*rust_constant), effect_command_schema[*name]);
        let encoded = encode_effect_batch(std::slice::from_ref(command));
        assert_eq!(
            u64::from(encoded[EFFECT_WIRE_HEADER_BYTES]),
            effect_command_schema[*name],
            "Rust EffectCmd::{name} wire opcode mismatch"
        );
    }

    // Live EffectEvent TLV opcode parity + exported constants (all 9 variants)
    let effect_event_constants: &[(&str, u8, EffectEvent)] = &[
        (
            "TimerFired",
            EFFECT_EVT_OP_TIMER_FIRED,
            EffectEvent::TimerFired { task_id: 1 },
        ),
        (
            "HttpResponse",
            EFFECT_EVT_OP_HTTP_RESPONSE,
            EffectEvent::HttpResponse {
                task_id: 1,
                status_code: 200,
                body: Vec::new(),
            },
        ),
        (
            "FileData",
            EFFECT_EVT_OP_FILE_DATA,
            EffectEvent::FileData {
                task_id: 1,
                data: Vec::new(),
            },
        ),
        (
            "StorageValue",
            EFFECT_EVT_OP_STORAGE_VALUE,
            EffectEvent::StorageValue {
                task_id: 1,
                found: false,
                key: String::new(),
                value: Vec::new(),
            },
        ),
        (
            "TaskOk",
            EFFECT_EVT_OP_TASK_OK,
            EffectEvent::TaskOk { task_id: 1 },
        ),
        (
            "TaskError",
            EFFECT_EVT_OP_TASK_ERROR,
            EffectEvent::TaskError {
                task_id: 1,
                error_code: 1,
                message: String::new(),
            },
        ),
        (
            "FilesDropped",
            EFFECT_EVT_OP_FILES_DROPPED,
            EffectEvent::FilesDropped {
                task_id: 0,
                paths: String::new(),
            },
        ),
        (
            "UrlNavigated",
            EFFECT_EVT_OP_URL_NAVIGATED,
            EffectEvent::UrlNavigated {
                task_id: 0,
                url_path: String::new(),
            },
        ),
        (
            "Notification",
            EFFECT_EVT_OP_NOTIFICATION,
            EffectEvent::Notification {
                task_id: 1,
                change: NotificationChange::Shown { interactive: false },
            },
        ),
    ];
    let effect_event_schema = schema.int_table("opcodes.effect_event");
    assert_eq!(effect_event_constants.len(), effect_event_schema.len());
    for (name, rust_constant, event) in effect_event_constants {
        assert_eq!(u64::from(*rust_constant), effect_event_schema[*name]);
        let encoded = encode_effect_event_batch(std::slice::from_ref(event));
        assert_eq!(
            u64::from(encoded[EFFECT_WIRE_HEADER_BYTES]),
            effect_event_schema[*name],
            "Rust EffectEvent::{name} wire opcode mismatch"
        );
    }

    // Shared Rust enums: exact variant-to-discriminant parity + exhaustiveness check
    macro_rules! assert_rust_enum_parity {
        ($section:expr, $ty:ty, [ $( $variant:ident ),+ $(,)? ]) => {{
            let table = schema.int_table($section);
            let variants: &[(&str, $ty)] = &[
                $( (stringify!($variant), <$ty>::$variant) ),+
            ];
            let exhaustive_name = |value: $ty| match value {
                $( <$ty>::$variant => stringify!($variant), )+
            };
            assert_eq!(
                variants.len(),
                table.len(),
                "{}: Rust variant count ({}) != schema count ({})",
                $section,
                variants.len(),
                table.len()
            );
            let mut maximum_value = 0u32;
            let mut expected_values = BTreeSet::new();
            for &(name, variant) in variants {
                let expected = *table.get(name).unwrap_or_else(|| {
                    panic!("{}: Rust variant `{name}` missing from schema", $section)
                });
                let discriminant = variant as u32;
                assert_eq!(
                    u64::from(discriminant),
                    expected,
                    "{}: Rust `{}::{name}` discriminant ({discriminant}) != schema ({expected})",
                    $section,
                    stringify!($ty)
                );
                assert_eq!(
                    <$ty>::from_u32(discriminant),
                    Some(variant),
                    "{}: `{}::from_u32({discriminant})` did not round-trip to `{name}`",
                    $section,
                    stringify!($ty)
                );
                assert_eq!(exhaustive_name(variant), name);
                maximum_value = maximum_value.max(discriminant);
                expected_values.insert(discriminant);
            }
            for probe in (0..=maximum_value.saturating_add(1)).chain(std::iter::once(u32::MAX)) {
                if !expected_values.contains(&probe) {
                    assert_eq!(
                        <$ty>::from_u32(probe),
                        None,
                        "{}: `{}::from_u32({probe})` unexpectedly accepted undocumented value",
                        $section,
                        stringify!($ty)
                    );
                }
            }
        }};
    }

    assert_rust_enum_parity!(
        "enums.pointer_button",
        PointerButton,
        [None, Primary, Secondary, Middle]
    );
    assert_rust_enum_parity!(
        "enums.cursor_shape",
        CursorShape,
        [
            Default, Pointer, Text, Crosshair, Move, Grab, Grabbing, Wait, Progress, NotAllowed,
            ResizeN, ResizeS, ResizeE, ResizeW, ResizeNe, ResizeNw, ResizeSe, ResizeSw, ResizeEw,
            ResizeNs, ResizeNesw, ResizeNwse, Hidden
        ]
    );
    assert_rust_enum_parity!(
        "enums.window_action",
        WindowActionKind,
        [
            Close,
            Minimize,
            Maximize,
            Restore,
            BeginDrag,
            BeginResize,
            SetFullscreen,
            UnsetFullscreen
        ]
    );
    assert_rust_enum_parity!(
        "enums.window_material",
        WindowMaterial,
        [None, Blur, Acrylic, Mica, MicaAlt, Vibrancy]
    );
    assert_rust_enum_parity!("enums.popup_side", PopupSide, [Below, Above, Left, Right]);
    assert_rust_enum_parity!(
        "enums.popup_alignment",
        PopupAlignment,
        [Leading, Center, Trailing]
    );
}

macro_rules! assert_rust_pod_layout {
    ($schema:expr, $section:expr, $ty:ty, [ $( $field:ident ),+ $(,)? ]) => {{
        let specification = $schema.layout($section);
        assert_eq!(
            size_of::<$ty>(),
            specification.size,
            "{}: Rust size_of ({}) != schema ({})",
            $section,
            size_of::<$ty>(),
            specification.size
        );
        assert_eq!(
            align_of::<$ty>(),
            specification.align,
            "{}: Rust align_of ({}) != schema ({})",
            $section,
            align_of::<$ty>(),
            specification.align
        );
        let rust_offsets: &[(&str, usize)] = &[
            $( (stringify!($field), offset_of!($ty, $field)) ),+
        ];
        assert_eq!(
            rust_offsets.len(),
            specification.fields.len(),
            "{}: Rust field count != schema field count",
            $section
        );
        for ((rust_name, rust_offset), field_specification) in
            rust_offsets.iter().zip(specification.fields.iter())
        {
            assert_eq!(
                *rust_name, field_specification.name,
                "{}: field order mismatch",
                $section
            );
            assert_eq!(
                *rust_offset, field_specification.offset,
                "{}.{}: Rust offset ({}) != schema ({})",
                $section, field_specification.name, rust_offset, field_specification.offset
            );
        }
    }};
}

#[test]
fn protocol_schema_matches_rust_pod_struct_sizes_alignments_and_field_offsets() {
    let schema = Schema::load();

    assert_rust_pod_layout!(
        schema,
        "headers.FrameHeader",
        FrameHeader,
        [
            frame_id,
            next_frame_delay_ms,
            protocol_version,
            render_mode,
            flags,
            clear_color_rgba8,
            clip_count,
            quad_count,
            shadow_count,
            underline_count,
            mono_sprite_count,
            poly_sprite_count,
            layer_count,
            path_fill_count,
        ]
    );

    assert_rust_pod_layout!(
        schema,
        "headers.SceneHeader",
        SceneHeader,
        [
            magic,
            version,
            clip_count,
            quad_count,
            shadow_count,
            underline_count,
            mono_sprite_count,
            poly_sprite_count,
            layer_count,
            path_fill_count,
            path_vertex_count,
            damage_rect_count,
            reserved,
        ]
    );

    // All 8 GPU primitives
    assert_rust_pod_layout!(
        schema,
        "gpu_primitives.ClipRect",
        ClipRect,
        [bounds, corner_radii, transform, clip_flags]
    );
    assert_rust_pod_layout!(
        schema,
        "gpu_primitives.Quad",
        Quad,
        [
            order,
            clip,
            layer,
            reserved1,
            bounds,
            background,
            border_color,
            corner_radii,
            border_widths,
        ]
    );
    assert_rust_pod_layout!(
        schema,
        "gpu_primitives.Shadow",
        Shadow,
        [
            order,
            clip,
            layer,
            inset,
            bounds,
            corner_radii,
            shape_bounds,
            shape_radii,
            color,
            sigma,
            reserved0,
            reserved1,
            reserved2,
        ]
    );
    assert_rust_pod_layout!(
        schema,
        "gpu_primitives.Underline",
        Underline,
        [
            order, clip, wavy, layer, bounds, color, thickness, amplitude, wavelength, reserved0,
        ]
    );
    assert_rust_pod_layout!(
        schema,
        "gpu_primitives.MonoSprite",
        MonoSprite,
        [order, clip, texture_id, layer, bounds, color, source]
    );
    assert_rust_pod_layout!(
        schema,
        "gpu_primitives.PolySprite",
        PolySprite,
        [
            order,
            clip,
            texture_id,
            layer,
            bounds,
            source,
            corner_radii,
            tint,
            nearest,
            reserved0,
            reserved1,
            reserved2,
        ]
    );
    assert_rust_pod_layout!(
        schema,
        "gpu_primitives.LayerComposite",
        LayerComposite,
        [
            order,
            clip,
            layer,
            source,
            bounds,
            corner_radii,
            content_bounds,
            opacity,
            backdrop_sigma,
            flags,
            reserved0,
        ]
    );
    assert_rust_pod_layout!(
        schema,
        "gpu_primitives.GpuPathFill",
        GpuPathFill,
        [
            order,
            clip,
            piece_count,
            layer,
            bounds,
            color,
            is_color,
            coverage_layer,
            coverage_offset,
        ]
    );
    // Wire-only and auxiliary fixed-size GPU stream records
    assert_rust_pod_layout!(
        schema,
        "scene_records.PathFill",
        PathFill,
        [
            order,
            clip,
            vertex_count,
            layer,
            bounds,
            color,
            fill_rule,
            vertex_start,
        ]
    );
    assert_rust_pod_layout!(schema, "scene_records.PathVertex", PathVertex, [x, y, u, v]);
    assert_rust_pod_layout!(
        schema,
        "scene_records.DamageRect",
        DamageRect,
        [x, y, width, height]
    );
}

// =============================================================================
// 2. Schema <-> CleverLang (`src/core/protocol/*.clvr`, `src/app/effect/*.clvr`)
// =============================================================================

#[test]
fn protocol_schema_matches_clever_sources() {
    let schema = Schema::load();

    let wire_clever = read_repo_file("src/core/protocol/wire.clvr");
    let frame_clever = read_repo_file("src/core/protocol/frame.clvr");
    let input_clever = read_repo_file("src/core/protocol/input.clvr");
    let paint_clever = read_repo_file("src/core/protocol/paint.clvr");
    let platform_clever = read_repo_file("src/core/protocol/platform.clvr");
    let a11y_clever = read_repo_file("src/core/protocol/a11y.clvr");
    let scene_types_clever = read_repo_file("src/core/protocol/scene_types.clvr");
    let scene_vertex_damage_clever = read_repo_file("src/core/protocol/scene_vertex_damage.clvr");
    let effect_types_clever = read_repo_file("src/app/effect/types.clvr");
    let effect_codec_clever = read_repo_file("src/app/effect/codec.clvr");

    let wire_constants = parse_clever_consts(&wire_clever);
    let frame_constants = parse_clever_consts(&frame_clever);
    let scene_constants = parse_clever_consts(&scene_types_clever);
    let vertex_damage_constants = parse_clever_consts(&scene_vertex_damage_clever);
    let a11y_constants = parse_clever_consts(&a11y_clever);
    let effect_constants = parse_clever_consts(&effect_codec_clever);

    // Wire & frame constants
    assert_eq!(
        wire_constants["RECORD_HEADER_BYTES"],
        schema.int("wire", "record_header_bytes")
    );
    assert_eq!(
        frame_constants["CUJU_PROTOCOL_VERSION"],
        schema.int("wire", "protocol_version")
    );
    assert_eq!(
        frame_constants["CUJU_NO_NEXT_FRAME"],
        schema.int("wire", "no_next_frame")
    );
    assert_eq!(
        frame_constants["FRAME_HEADER_BYTES"],
        schema.int("wire", "frame_header_bytes")
    );
    assert_eq!(
        frame_constants["RENDER_MODE_MASK"],
        schema.int("wire", "render_mode_mask")
    );
    assert_eq!(
        frame_constants["RENDER_FLAG_DISABLE_MEMO"],
        schema.int("wire", "render_flag_disable_memo")
    );
    assert_eq!(
        frame_constants["RENDER_FLAG_DISABLE_PATCH"],
        schema.int("wire", "render_flag_disable_patch")
    );
    assert_eq!(
        frame_constants["RENDER_FLAG_FORCE_FULL_REBUILD"],
        schema.int("wire", "render_flag_force_full_rebuild")
    );
    assert_eq!(
        frame_constants["FRAME_FLAG_HAS_CHANGES"],
        schema.int("wire", "frame_flag_has_changes")
    );
    assert_eq!(
        frame_constants["FRAME_FLAG_FULL_REDRAW"],
        schema.int("wire", "frame_flag_full_redraw")
    );
    assert_eq!(
        frame_constants["FRAME_FLAG_QUIT_REQUESTED"],
        schema.int("wire", "frame_flag_quit_requested")
    );
    assert_eq!(
        frame_constants["FRAME_FLAG_HAS_A11Y_DIFF"],
        schema.int("wire", "frame_flag_has_a11y_diff")
    );

    let render_mode = parse_clever_enum(&frame_clever, "RenderMode");
    assert_eq!(
        render_mode["GpuScene"],
        schema.int("wire", "render_mode_gpu_scene")
    );
    assert_eq!(
        render_mode["PaintSink"],
        schema.int("wire", "render_mode_paint_sink")
    );

    // Scene header & magic constants
    assert_eq!(
        scene_constants["CUJU_SCENE_MAGIC"],
        schema.int("wire", "scene_magic")
    );
    assert_eq!(
        scene_constants["CUJU_SCENE_VERSION"],
        schema.int("wire", "scene_version")
    );
    assert_eq!(
        scene_constants["SCENE_HEADER_BYTES"],
        schema.int("wire", "scene_header_bytes")
    );

    // CJEF effect wire constants & batch tag enum
    assert_eq!(
        effect_constants["EFFECT_WIRE_MAGIC"],
        schema.int("effect_wire", "magic")
    );
    assert_eq!(
        effect_constants["EFFECT_WIRE_VERSION"],
        schema.int("effect_wire", "version")
    );
    assert_eq!(
        effect_constants["EFFECT_WIRE_HEADER_BYTES"],
        schema.int("effect_wire", "header_bytes")
    );
    assert_eq!(
        effect_constants["EFFECT_MIN_RECORD_BYTES"],
        schema.int("effect_wire", "min_record_bytes")
    );
    assert_eq!(
        effect_constants["EFFECT_MAX_BATCH_ITEMS"],
        schema.int("effect_wire", "max_batch_items")
    );
    let effect_queue_constants = parse_clever_consts(&read_repo_file("src/app/effect/queue.clvr"));
    assert_eq!(
        effect_queue_constants["TASK_ID_INVALID"],
        schema.int("effect_wire", "task_id_invalid")
    );
    assert_eq!(
        effect_queue_constants["TASK_ID_FIRST"],
        schema.int("effect_wire", "task_id_first")
    );
    let effect_batch = parse_clever_enum(&effect_codec_clever, "EffectBatchTag");
    assert_eq!(effect_batch["Cmd"], schema.int("effect_wire", "batch_cmd"));
    assert_eq!(
        effect_batch["Event"],
        schema.int("effect_wire", "batch_event")
    );

    // All 6 TLV opcode enums (exact bidirectional equality)
    assert_eq!(
        parse_clever_enum(&input_clever, "InputOp"),
        schema.int_table("opcodes.input_event")
    );
    assert_eq!(
        parse_clever_enum(&paint_clever, "PaintOpcode"),
        schema.int_table("opcodes.paint_op")
    );
    assert_eq!(
        parse_clever_enum(&platform_clever, "PlatformOp"),
        schema.int_table("opcodes.platform_cmd")
    );
    assert_eq!(
        parse_clever_enum(&a11y_clever, "A11yOp"),
        schema.int_table("opcodes.a11y_diff")
    );
    assert_eq!(
        parse_clever_enum(&effect_types_clever, "EffectCmdKind"),
        schema.int_table("opcodes.effect_cmd")
    );
    assert_eq!(
        parse_clever_enum(&effect_types_clever, "EffectEventKind"),
        schema.int_table("opcodes.effect_event")
    );

    // Shared Clever wire enums & bitmasks
    assert_eq!(
        parse_clever_enum(&input_clever, "PointerButton"),
        schema.int_table("enums.pointer_button")
    );
    assert_eq!(
        parse_clever_enum(&input_clever, "NativeTextEventKind"),
        schema.int_table("enums.native_text_event_kind")
    );
    assert_eq!(
        parse_clever_enum(&platform_clever, "CursorShape"),
        schema.int_table("enums.cursor_shape")
    );
    assert_eq!(
        parse_clever_enum(&platform_clever, "WindowActionKind"),
        schema.int_table("enums.window_action")
    );
    assert_eq!(
        parse_clever_enum(&a11y_clever, "A11yRole"),
        schema.int_table("enums.a11y_role")
    );
    assert_eq!(
        parse_clever_enum(&a11y_clever, "A11yAction"),
        schema.int_table("enums.a11y_action")
    );
    for (flag, value) in schema.int_table("enums.a11y_flag") {
        let constant_name = format!("A11Y_FLAG_{}", camel_to_screaming_snake(&flag));
        assert_eq!(
            a11y_constants[&constant_name], value,
            "Clever `{constant_name}` mismatch"
        );
    }

    // Header & scene wire record byte sizes + Clever `data` struct field totals
    let frame_specification = schema.layout("headers.FrameHeader");
    assert_eq!(
        frame_constants[frame_specification
            .clever_constant
            .as_deref()
            .expect("missing clever_const in [headers.FrameHeader]")] as usize,
        frame_specification.size
    );
    assert_eq!(
        parse_clever_data_byte_size(
            &frame_clever,
            frame_specification
                .clever_type
                .as_deref()
                .expect("missing clever_type in [headers.FrameHeader]")
        ),
        frame_specification.size
    );

    let scene_header_specification = schema.layout("headers.SceneHeader");
    assert_eq!(
        scene_constants[scene_header_specification
            .clever_constant
            .as_deref()
            .expect("missing clever_const in [headers.SceneHeader]")] as usize,
        scene_header_specification.size
    );
    assert_eq!(
        parse_clever_data_byte_size(
            &scene_types_clever,
            scene_header_specification
                .clever_type
                .as_deref()
                .expect("missing clever_type in [headers.SceneHeader]")
        ),
        scene_header_specification.size
    );

    for primitive in [
        "gpu_primitives.ClipRect",
        "gpu_primitives.Quad",
        "gpu_primitives.Shadow",
        "gpu_primitives.Underline",
        "gpu_primitives.MonoSprite",
        "gpu_primitives.PolySprite",
        "gpu_primitives.LayerComposite",
        "scene_records.PathFill",
    ] {
        let specification = schema.layout(primitive);
        let clever_constant = specification
            .clever_constant
            .as_deref()
            .unwrap_or_else(|| panic!("missing `clever_const` in [{primitive}]"));
        let clever_type = specification
            .clever_type
            .as_deref()
            .unwrap_or_else(|| panic!("missing `clever_type` in [{primitive}]"));
        assert_eq!(
            scene_constants[clever_constant] as usize, specification.size,
            "Clever `{clever_constant}` size mismatch"
        );
        assert_eq!(
            parse_clever_data_byte_size(&scene_types_clever, clever_type),
            specification.size,
            "Clever `data {clever_type}` total field bytes mismatch"
        );
    }

    for record in ["scene_records.PathVertex", "scene_records.DamageRect"] {
        let specification = schema.layout(record);
        let clever_constant = specification
            .clever_constant
            .as_deref()
            .unwrap_or_else(|| panic!("missing `clever_const` in [{record}]"));
        let clever_type = specification
            .clever_type
            .as_deref()
            .unwrap_or_else(|| panic!("missing `clever_type` in [{record}]"));
        assert_eq!(
            vertex_damage_constants[clever_constant] as usize,
            specification.size
        );
        assert_eq!(
            parse_clever_data_byte_size(&scene_vertex_damage_clever, clever_type),
            specification.size
        );
    }
}

// =============================================================================
// 3. Schema <-> JavaScript (`web/src/protocol/constants.js`)
// =============================================================================

#[test]
fn protocol_schema_matches_js_constants() {
    let schema = Schema::load();
    let javascript_source = read_repo_file("web/src/protocol/constants.js");
    let javascript_constants = parse_js_constants(&javascript_source);

    assert_eq!(
        javascript_constants["CUJU_PROTOCOL_VERSION"],
        schema.int("wire", "protocol_version")
    );
    assert_eq!(
        javascript_constants["CUJU_SCENE_MAGIC"],
        schema.int("wire", "scene_magic")
    );
    assert_eq!(
        javascript_constants["CUJU_SCENE_VERSION"],
        schema.int("wire", "scene_version")
    );
    assert_eq!(
        javascript_constants["CUJU_NO_NEXT_FRAME"],
        schema.int("wire", "no_next_frame")
    );
    assert_eq!(
        javascript_constants["FRAME_HEADER_BYTES"],
        schema.int("wire", "frame_header_bytes")
    );
    assert_eq!(
        javascript_constants["RECORD_HEADER_BYTES"],
        schema.int("wire", "record_header_bytes")
    );
    assert_eq!(
        javascript_constants["RENDER_MODE_GPU_SCENE"],
        schema.int("wire", "render_mode_gpu_scene")
    );
    assert_eq!(
        javascript_constants["RENDER_MODE_PAINT_SINK"],
        schema.int("wire", "render_mode_paint_sink")
    );
    assert_eq!(
        javascript_constants["RENDER_MODE_MASK"],
        schema.int("wire", "render_mode_mask")
    );
    assert_eq!(
        javascript_constants["RENDER_FLAG_DISABLE_MEMO"],
        schema.int("wire", "render_flag_disable_memo")
    );
    assert_eq!(
        javascript_constants["RENDER_FLAG_DISABLE_PATCH"],
        schema.int("wire", "render_flag_disable_patch")
    );
    assert_eq!(
        javascript_constants["RENDER_FLAG_FORCE_FULL_REBUILD"],
        schema.int("wire", "render_flag_force_full_rebuild")
    );
    assert_eq!(
        javascript_constants["FRAME_FLAG_HAS_CHANGES"],
        schema.int("wire", "frame_flag_has_changes")
    );
    assert_eq!(
        javascript_constants["FRAME_FLAG_FULL_REDRAW"],
        schema.int("wire", "frame_flag_full_redraw")
    );
    assert_eq!(
        javascript_constants["FRAME_FLAG_QUIT_REQUESTED"],
        schema.int("wire", "frame_flag_quit_requested")
    );
    assert_eq!(
        javascript_constants["FRAME_FLAG_HAS_A11Y_DIFF"],
        schema.int("wire", "frame_flag_has_a11y_diff")
    );

    assert_eq!(
        javascript_constants["EFFECT_WIRE_MAGIC"],
        schema.int("effect_wire", "magic")
    );
    assert_eq!(
        javascript_constants["EFFECT_WIRE_VERSION"],
        schema.int("effect_wire", "version")
    );
    assert_eq!(
        javascript_constants["EFFECT_BATCH_CMD"],
        schema.int("effect_wire", "batch_cmd")
    );
    assert_eq!(
        javascript_constants["EFFECT_BATCH_EVENT"],
        schema.int("effect_wire", "batch_event")
    );
    assert_eq!(
        javascript_constants["EFFECT_WIRE_HEADER_BYTES"],
        schema.int("effect_wire", "header_bytes")
    );
    assert_eq!(
        javascript_constants["EFFECT_MIN_RECORD_BYTES"],
        schema.int("effect_wire", "min_record_bytes")
    );
    assert_eq!(
        javascript_constants["EFFECT_MAX_BATCH_ITEMS"],
        schema.int("effect_wire", "max_batch_items")
    );
    assert_eq!(
        javascript_constants["TASK_ID_INVALID"],
        schema.int("effect_wire", "task_id_invalid")
    );
    assert_eq!(
        javascript_constants["TASK_ID_FIRST"],
        schema.int("effect_wire", "task_id_first")
    );

    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("opcodes.input_event"),
        "OP_INPUT_",
        "InputEvent",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("opcodes.paint_op"),
        "OP_PAINT_",
        "PaintOp",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("opcodes.platform_cmd"),
        "OP_PLAT_",
        "PlatformCmd",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("opcodes.a11y_diff"),
        "OP_A11Y_",
        "A11yDiffOp",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("opcodes.effect_cmd"),
        "EFFECT_OP_",
        "EffectCmd",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("opcodes.effect_event"),
        "EFFECT_EVT_OP_",
        "EffectEvent",
    );

    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("enums.pointer_button"),
        "POINTER_BTN_",
        "PointerButton",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("enums.native_text_event_kind"),
        "NATIVE_TEXT_EVENT_",
        "NativeTextEventKind",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("enums.cursor_shape"),
        "CURSOR_",
        "CursorShape",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("enums.window_action"),
        "WINDOW_ACTION_",
        "WindowAction",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("enums.window_material"),
        "WINDOW_MATERIAL_",
        "WindowMaterial",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("enums.a11y_role"),
        "A11Y_ROLE_",
        "A11yRole",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("enums.a11y_flag"),
        "A11Y_FLAG_",
        "A11yFlag",
    );
    assert_js_prefixed_parity(
        &javascript_constants,
        &schema.int_table("enums.a11y_action"),
        "A11Y_ACTION_",
        "A11yAction",
    );
}

// =============================================================================
// 4. Schema <-> WGSL (`shaders/wgsl/cuju.wgsl`)
// =============================================================================

#[test]
fn protocol_schema_matches_wgsl_gpu_primitive_layouts() {
    let schema = Schema::load();
    let wgsl_source = read_repo_file("shaders/wgsl/cuju.wgsl");

    let gpu_primitives = [
        "gpu_primitives.ClipRect",
        "gpu_primitives.Quad",
        "gpu_primitives.Shadow",
        "gpu_primitives.Underline",
        "gpu_primitives.MonoSprite",
        "gpu_primitives.PolySprite",
        "gpu_primitives.LayerComposite",
        "gpu_primitives.GpuPathFill",
    ];
    assert_eq!(gpu_primitives.len(), 8);

    for section in gpu_primitives {
        let specification = schema.layout(section);
        let wgsl_name = specification
            .wgsl_struct
            .as_deref()
            .unwrap_or_else(|| panic!("missing `wgsl_struct` in [{section}]"));
        let (wgsl_size, wgsl_fields) = parse_wgsl_struct(&wgsl_source, wgsl_name);

        assert_eq!(
            wgsl_size, specification.size,
            "WGSL struct `{wgsl_name}` total size ({wgsl_size}) != schema ({})",
            specification.size
        );
        assert_eq!(
            wgsl_fields.len(),
            specification.fields.len(),
            "WGSL struct `{wgsl_name}` field count mismatch"
        );
        for (actual, expected) in wgsl_fields.iter().zip(specification.fields.iter()) {
            assert_eq!(
                actual.name, expected.name,
                "WGSL `{wgsl_name}` field name mismatch"
            );
            assert_eq!(
                actual.field_type, expected.field_type,
                "WGSL `{wgsl_name}.{}` type mismatch",
                expected.name
            );
            assert_eq!(
                actual.offset, expected.offset,
                "WGSL `{wgsl_name}.{}` offset ({}) != schema ({})",
                expected.name, actual.offset, expected.offset
            );
            assert_eq!(
                actual.size, expected.size,
                "WGSL `{wgsl_name}.{}` size ({}) != schema ({})",
                expected.name, actual.size, expected.size
            );
        }
    }
}

// =============================================================================
// 5. Schema <-> Host Config Wire (`src/app/host.clvr`, `native/cuju-platform/src/protocol/host.rs`)
// =============================================================================

fn parse_rust_consts(source: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let rest = code
            .strip_prefix("pub const ")
            .or_else(|| code.strip_prefix("const "));
        let Some(rest) = rest else {
            continue;
        };
        let Some((left, right)) = rest.split_once('=') else {
            continue;
        };
        let name = left.split(':').next().unwrap_or("").trim();
        let value_raw = right.trim().trim_end_matches(';');
        if !name.is_empty()
            && (value_raw.starts_with("0x")
                || value_raw.starts_with("0X")
                || value_raw.chars().next().is_some_and(|c| c.is_ascii_digit()))
            && !value_raw.contains('.')
        {
            map.insert(name.to_owned(), parse_u64_literal(value_raw));
        }
    }
    map
}

#[test]
fn protocol_schema_matches_host_config_wire_and_enums() {
    let schema = Schema::load();
    let host_clever = read_repo_file("src/app/host.clvr");
    let host_rust_codec = read_repo_file("native/cuju-platform/src/protocol/host.rs");

    let clever_constants = parse_clever_consts(&host_clever);
    let rust_constants = parse_rust_consts(&host_rust_codec);

    let expected_magic = schema.int("host_config_wire", "magic");
    let expected_version = schema.int("host_config_wire", "version");
    let expected_header_bytes = schema.int("host_config_wire", "header_bytes");

    assert_eq!(clever_constants["CUJU_HOST_CONFIG_MAGIC"], expected_magic);
    assert_eq!(
        clever_constants["CUJU_HOST_CONFIG_VERSION"],
        expected_version
    );
    assert!(
        host_clever.contains(&format!("bytes.len < {expected_header_bytes}u64")),
        "src/app/host.clvr decodeCujuAppConfig must enforce {expected_header_bytes}-byte header"
    );

    assert_eq!(
        u64::from(cuju_platform::CUJU_HOST_CONFIG_MAGIC),
        expected_magic
    );
    assert_eq!(
        u64::from(cuju_platform::CUJU_HOST_CONFIG_VERSION),
        expected_version
    );
    assert_eq!(rust_constants["CUJU_HOST_CONFIG_MAGIC"], expected_magic);
    assert_eq!(rust_constants["CUJU_HOST_CONFIG_VERSION"], expected_version);
    assert!(
        host_rust_codec.contains(&format!("bytes.len() < {expected_header_bytes}")),
        "native/cuju-platform/src/protocol/host.rs must enforce {expected_header_bytes}-byte header"
    );

    // Clever enums
    let theme_mode_schema = schema.int_table("enums.cuju_theme_mode");
    assert_eq!(
        parse_clever_enum(&host_clever, "CujuThemeMode"),
        theme_mode_schema
    );
    let title_bar_schema = schema.int_table("enums.cuju_title_bar_style");
    assert_eq!(
        parse_clever_enum(&host_clever, "CujuTitleBarStyle"),
        title_bar_schema
    );

    // Rust `cuju_platform::TitleBarStyle` discriminants
    assert_eq!(
        u64::from(TitleBarStyle::System as u8),
        title_bar_schema["System"]
    );
    assert_eq!(
        u64::from(TitleBarStyle::Custom as u8),
        title_bar_schema["Custom"]
    );
    assert_eq!(title_bar_schema.len(), 2);

    // Rust `native/cuju-platform/src/protocol/host.rs` wire discriminants for theme mode and title bar
    assert!(host_rust_codec.contains(&format!("{} => None,", theme_mode_schema["System"])));
    assert!(host_rust_codec.contains(&format!("{} => Some(false),", theme_mode_schema["Light"])));
    assert!(host_rust_codec.contains(&format!("{} => Some(true),", theme_mode_schema["Dark"])));
    assert!(host_rust_codec.contains(&format!(
        "{} => TitleBarStyle::System,",
        title_bar_schema["System"]
    )));
    assert!(host_rust_codec.contains(&format!(
        "{} => TitleBarStyle::Custom,",
        title_bar_schema["Custom"]
    )));
}

// =============================================================================
// 6. Schema <-> Font Metrics (`advance.clvr`, `glyph_atlas/cells.rs`, `glyph_metrics.js`)
// =============================================================================

fn parse_clever_codepoint_ranges(source: &str, function_name: &str) -> Vec<(u64, u64)> {
    let needle = format!("fun {function_name}(");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing `{needle}` in Clever source"));
    let after = &source[start..];
    let mut ranges = Vec::new();
    for line in after.lines().skip(1) {
        if line.trim().is_empty() {
            break;
        }
        let code = line.split("//").next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        if code == "}" {
            break;
        }
        let mut cursor = code;
        loop {
            let next_ge = cursor.find("codepoint >=");
            let next_eq = cursor.find("codepoint ==");
            match (next_ge, next_eq) {
                (Some(ge_index), Some(eq_index)) if eq_index < ge_index => {
                    let after_eq = &cursor[eq_index + "codepoint ==".len()..];
                    let value_raw = after_eq
                        .split(|character: char| {
                            character == ')' || character == '|' || character.is_whitespace()
                        })
                        .find(|part| !part.is_empty())
                        .expect("single codepoint value");
                    let value = parse_u64_literal(value_raw);
                    ranges.push((value, value));
                    cursor = after_eq;
                }
                (Some(ge_index), _) => {
                    let after_ge = &cursor[ge_index + "codepoint >=".len()..];
                    let Some((low_raw, rest)) = after_ge.split_once("&&") else {
                        break;
                    };
                    let Some(le_index) = rest.find("codepoint <=") else {
                        break;
                    };
                    let after_le = &rest[le_index + "codepoint <=".len()..];
                    let high_raw = after_le
                        .split(|character: char| {
                            character == ')' || character == '|' || character.is_whitespace()
                        })
                        .find(|part| !part.is_empty())
                        .expect("range upper bound");
                    ranges.push((parse_u64_literal(low_raw), parse_u64_literal(high_raw)));
                    cursor = after_le;
                }
                (None, Some(eq_index)) => {
                    let after_eq = &cursor[eq_index + "codepoint ==".len()..];
                    let value_raw = after_eq
                        .split(|character: char| {
                            character == ')' || character == '|' || character.is_whitespace()
                        })
                        .find(|part| !part.is_empty())
                        .expect("single codepoint value");
                    let value = parse_u64_literal(value_raw);
                    ranges.push((value, value));
                    cursor = after_eq;
                }
                (None, None) => break,
            }
        }
    }
    ranges
}

fn parse_clever_special_advances(source: &str) -> BTreeMap<u64, u64> {
    let needle = "fun uiCodepointAdvanceMilli(";
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing `{needle}` in advance.clvr"));
    let after = &source[start..];
    let mut table = BTreeMap::new();
    for line in after.lines().skip(1) {
        let code = line.split("//").next().unwrap_or("").trim();
        if code == "}" {
            break;
        }
        let Some(after_if) = code.strip_prefix("if (codepoint ==") else {
            continue;
        };
        let Some((codepoint_raw, rest)) = after_if.split_once(')') else {
            continue;
        };
        let Some(after_return) = rest.split("return").nth(1) else {
            continue;
        };
        let advance_raw = after_return.trim().trim_end_matches('}').trim();
        let codepoint = parse_u64_literal(codepoint_raw);
        let advance_milli = parse_u64_literal(advance_raw);
        assert!(
            table.insert(codepoint, advance_milli).is_none(),
            "duplicate special advance for codepoint 0x{codepoint:04X} in advance.clvr"
        );
    }
    table
}

fn parse_clever_ascii_advances(source: &str) -> Vec<u64> {
    let mut table = BTreeMap::new();
    for function_name in ["asciiSymbolAdvanceMilli", "asciiLetterAdvanceMilli"] {
        let needle = format!("fun {function_name}(");
        let start = source
            .find(&needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in advance.clvr"));
        let after = &source[start..];
        for line in after.lines().skip(1) {
            let code = line.split("//").next().unwrap_or("").trim();
            if code == "}" {
                break;
            }
            let Some((left, right)) = code.split_once("->") else {
                continue;
            };
            let left_trimmed = left.trim();
            if left_trimmed == "else" {
                continue;
            }
            table.insert(parse_u64_literal(left_trimmed), parse_u64_literal(right));
        }
    }
    assert_eq!(
        table.len(),
        95,
        "expected 95 ASCII advance entries (32..=126)"
    );
    (32u64..=126u64)
        .map(|codepoint| table[&codepoint])
        .collect()
}

fn parse_js_number_array(source: &str, name: &str) -> Vec<u64> {
    let needle = format!("const {name} = [");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing `{needle}` in JS source"));
    let after = &source[start + needle.len()..];
    let end = after
        .find(']')
        .unwrap_or_else(|| panic!("unclosed JS array `{name}`"));
    after[..end]
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(parse_u64_literal)
        .collect()
}

fn parse_js_codepoint_ranges(source: &str, function_name: &str) -> Vec<(u64, u64)> {
    let needle = format!("function {function_name}(");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing `{needle}` in glyph_metrics.js"));
    let after = &source[start..];
    let end = after
        .find('}')
        .unwrap_or_else(|| panic!("unclosed `{needle}`"));
    let mut ranges = Vec::new();
    for line in after[..end].lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let mut cursor = code;
        loop {
            let next_ge = cursor.find("codepoint >=");
            let next_eq = cursor.find("codepoint ===");
            match (next_ge, next_eq) {
                (Some(ge_index), Some(eq_index)) if eq_index < ge_index => {
                    let after_eq = &cursor[eq_index + "codepoint ===".len()..];
                    let value_raw = after_eq
                        .split(|character: char| {
                            character == ')'
                                || character == '|'
                                || character == ';'
                                || character.is_whitespace()
                        })
                        .find(|part| !part.is_empty())
                        .expect("JS single codepoint value");
                    let value = parse_u64_literal(value_raw);
                    ranges.push((value, value));
                    cursor = after_eq;
                }
                (Some(ge_index), _) => {
                    let after_ge = &cursor[ge_index + "codepoint >=".len()..];
                    let Some((low_raw, rest)) = after_ge.split_once("&&") else {
                        break;
                    };
                    let Some(le_index) = rest.find("codepoint <=") else {
                        break;
                    };
                    let after_le = &rest[le_index + "codepoint <=".len()..];
                    let high_raw = after_le
                        .split(|character: char| {
                            character == ')'
                                || character == '|'
                                || character == ';'
                                || character.is_whitespace()
                        })
                        .find(|part| !part.is_empty())
                        .expect("JS range upper bound");
                    ranges.push((parse_u64_literal(low_raw), parse_u64_literal(high_raw)));
                    cursor = after_le;
                }
                (None, Some(eq_index)) => {
                    let after_eq = &cursor[eq_index + "codepoint ===".len()..];
                    let value_raw = after_eq
                        .split(|character: char| {
                            character == ')'
                                || character == '|'
                                || character == ';'
                                || character.is_whitespace()
                        })
                        .find(|part| !part.is_empty())
                        .expect("JS single codepoint value");
                    let value = parse_u64_literal(value_raw);
                    ranges.push((value, value));
                    cursor = after_eq;
                }
                (None, None) => break,
            }
        }
    }
    ranges
}

fn parse_js_special_advances(source: &str) -> BTreeMap<u64, u64> {
    let needle = "function heuristicCodepointAdvanceMilli(";
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing `{needle}` in glyph_metrics.js"));
    let after = &source[start..];
    let end = after
        .find('}')
        .unwrap_or_else(|| panic!("unclosed `{needle}`"));
    let mut table = BTreeMap::new();
    for line in after[..end].lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some(after_if) = code.strip_prefix("if (codepoint ===") else {
            continue;
        };
        let Some((codepoint_raw, rest)) = after_if.split_once(')') else {
            continue;
        };
        let Some(after_return) = rest.split("return").nth(1) else {
            continue;
        };
        let advance_raw = after_return.trim().trim_end_matches(';').trim();
        let codepoint = parse_u64_literal(codepoint_raw);
        let advance_milli = parse_u64_literal(advance_raw);
        assert!(
            table.insert(codepoint, advance_milli).is_none(),
            "duplicate special advance for codepoint 0x{codepoint:04X} in glyph_metrics.js"
        );
    }
    table
}

fn parse_clever_u32_array(source: &str, constant_name: &str) -> Vec<u64> {
    let needle = format!("const {constant_name}:");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing `{needle}` in Clever source"));
    let after = &source[start + needle.len()..];
    let open = after
        .find('[')
        .unwrap_or_else(|| panic!("missing `[` for `{constant_name}`"));
    let body = &after[open + 1..];
    let close = body
        .find(']')
        .unwrap_or_else(|| panic!("unclosed `[` for `{constant_name}`"));
    body[..close]
        .split(',')
        .map(|part| part.split("//").next().unwrap_or("").trim())
        .filter(|part| !part.is_empty())
        .map(parse_u64_literal)
        .collect()
}

fn parse_clever_extended_pictographic(source: &str) -> ((u64, u64), Vec<(u64, u64)>) {
    let needle = "fun unicodeIsExtendedPictographic(";
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing `{needle}` in grapheme_data.clvr"));
    let after = &source[start..];
    let mut excluded_range: Option<(u64, u64)> = None;
    let mut included_ranges = Vec::new();
    for line in after.lines().skip(1) {
        let code = line.split("//").next().unwrap_or("").trim();
        if code == "}" {
            break;
        }
        if code.is_empty() {
            continue;
        }
        let line_ranges = parse_clever_codepoint_ranges(&format!("fun line(\n{code}\n"), "line");
        if code.contains("return false") {
            assert_eq!(
                line_ranges.len(),
                1,
                "expected single skin-tone exclusion range in unicodeIsExtendedPictographic"
            );
            excluded_range = Some(line_ranges[0]);
        } else {
            included_ranges.extend(line_ranges);
        }
    }
    (
        excluded_range.expect("missing skin-tone exclusion in unicodeIsExtendedPictographic"),
        included_ranges,
    )
}

fn parse_clever_symbol_advance_spec(source: &str) -> (Vec<(u64, u64, u64)>, u64) {
    let needle = "fun symbolAdvanceMilli(";
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing `{needle}` in symbol_advance.clvr"));
    let after = &source[start..];
    let mut ranges = Vec::new();
    let mut emoji_advance: Option<u64> = None;
    let mut saw_zero_advance = false;
    for line in after.lines().skip(1) {
        let code = line.split("//").next().unwrap_or("").trim();
        if code == "}" {
            break;
        }
        if code.contains("isZeroAdvanceCodepoint(codepoint)") && code.contains("return Some(0u32)")
        {
            saw_zero_advance = true;
            continue;
        }
        if code.contains("isEmojiCodepoint(codepoint)") {
            let value_raw = code
                .split("Some(")
                .nth(1)
                .and_then(|rest| rest.split(')').next())
                .expect("emoji advance value in symbolAdvanceMilli");
            emoji_advance = Some(parse_u64_literal(value_raw));
            continue;
        }
        if !code.starts_with("if (codepoint") || !code.contains("return Some(") {
            continue;
        }
        let value_raw = code
            .split("Some(")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .expect("symbol advance value in symbolAdvanceMilli");
        let advance_milli = parse_u64_literal(value_raw);
        let parsed = parse_clever_codepoint_ranges(&format!("fun line(\n{code}\n"), "line");
        assert_eq!(
            parsed.len(),
            1,
            "expected single codepoint or range in `{code}`"
        );
        ranges.push((parsed[0].0, parsed[0].1, advance_milli));
    }
    assert!(
        saw_zero_advance,
        "symbolAdvanceMilli in symbol_advance.clvr must check isZeroAdvanceCodepoint"
    );
    (
        ranges,
        emoji_advance.expect("symbolAdvanceMilli in symbol_advance.clvr must check isEmojiCodepoint"),
    )
}

fn parse_js_symbol_advance_spec(source: &str) -> (Vec<(u64, u64, u64)>, u64) {
    let needle = "function symbolAdvanceMilli(";
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing `{needle}` in glyph_metrics.js"));
    let after = &source[start..];
    let end = after
        .find('}')
        .unwrap_or_else(|| panic!("unclosed `{needle}`"));
    let mut ranges = Vec::new();
    let mut emoji_advance: Option<u64> = None;
    let mut saw_zero_advance = false;
    for line in after[..end].lines().skip(1) {
        let code = line.split("//").next().unwrap_or("").trim();
        if code.contains("isZeroAdvanceCodepoint(codepoint)") && code.contains("return 0;") {
            saw_zero_advance = true;
            continue;
        }
        if code.contains("isEmojiCodepoint(codepoint)") {
            let value_raw = code
                .split("return")
                .nth(1)
                .expect("emoji advance return in JS symbolAdvanceMilli")
                .trim()
                .trim_end_matches(';');
            emoji_advance = Some(parse_u64_literal(value_raw));
            continue;
        }
        if !code.starts_with("if (codepoint") || !code.contains("return ") || code.contains("return null")
        {
            continue;
        }
        let value_raw = code
            .split("return")
            .nth(1)
            .expect("symbol advance return in JS symbolAdvanceMilli")
            .trim()
            .trim_end_matches(';');
        let advance_milli = parse_u64_literal(value_raw);
        let parsed = parse_js_codepoint_ranges(&format!("function line() {{ {code} }}"), "line");
        assert_eq!(
            parsed.len(),
            1,
            "expected single codepoint or range in `{code}`"
        );
        ranges.push((parsed[0].0, parsed[0].1, advance_milli));
    }
    assert!(
        saw_zero_advance,
        "symbolAdvanceMilli in glyph_metrics.js must check isZeroAdvanceCodepoint"
    );
    (
        ranges,
        emoji_advance.expect("symbolAdvanceMilli in glyph_metrics.js must check isEmojiCodepoint"),
    )
}

fn ranges_overlap(first: (u64, u64), second: (u64, u64)) -> bool {
    first.0 <= second.1 && second.0 <= first.1
}

#[test]
fn protocol_schema_matches_font_metrics_across_clever_rust_and_js() {
    let schema = Schema::load();
    let advance_clever = read_repo_file("src/core/text/unicode/advance.clvr");
    let grapheme_data_clever = read_repo_file("src/core/text/unicode/grapheme_data.clvr");
    let symbol_advance_clever = read_repo_file("src/core/text/unicode/symbol_advance.clvr");
    let cells_rust = read_repo_file("native/cuju-platform/src/glyph_atlas/cells.rs");
    let metrics_js = read_repo_file("web/src/dom_paint_sink/glyph_metrics.js");

    let max_advance_milli = schema.int("font_metrics", "max_advance_milli");
    let proportional_count = schema.int("font_metrics", "proportional_advance_count");
    let extra_codepoints = schema.int_array("font_metrics", "bold_advance_extra_codepoints");
    let mono_probes = schema.int_array("font_metrics", "mono_probe_codepoints");
    let mono_default_narrow = schema.int("font_metrics", "mono_default_narrow_milli");
    let mono_default_wide = schema.int("font_metrics", "mono_default_wide_milli");
    let mono_default_emoji = schema.int("font_metrics", "mono_default_emoji_milli");
    let emoji_advance_milli = schema.int("font_metrics", "emoji_advance_milli");
    let default_fallback_advance_milli =
        schema.int("font_metrics", "default_fallback_advance_milli");
    let wide_cjk_ranges = schema.int_pair_array("font_metrics", "wide_cjk_ranges");
    let emoji_wide_range = schema.int_array("font_metrics", "emoji_wide_range");
    let skin_tone_modifier_range = schema.int_array("font_metrics", "skin_tone_modifier_range");
    let zero_width_ranges = schema.int_pair_array("font_metrics", "zero_width_ranges");
    let combining_mark_ranges = schema.int_pair_array("font_metrics", "combining_mark_ranges");
    let emoji_symbol_bitmap_range = schema.int_array("font_metrics", "emoji_symbol_bitmap_range");
    let emoji_symbol_bitmap = schema.int_array("font_metrics", "emoji_symbol_bitmap");
    let extended_pictographic_low_ranges =
        schema.int_pair_array("font_metrics", "extended_pictographic_low_ranges");
    let symbol_advance_ranges = schema.int_triple_array("font_metrics", "symbol_advance_ranges");
    let special_advance_pairs = schema.int_pair_array("font_metrics", "special_advance_milli");
    let ascii_advance_milli = schema.int_array("font_metrics", "ascii_advance_milli");

    let mut special_advance_map = BTreeMap::new();
    for &(codepoint, advance_milli) in special_advance_pairs {
        assert!(
            special_advance_map
                .insert(codepoint, advance_milli)
                .is_none(),
            "duplicate special_advance_milli codepoint 0x{codepoint:04X} in schema.toml"
        );
    }

    assert_eq!(emoji_wide_range.len(), 2);
    assert_eq!(skin_tone_modifier_range.len(), 2);
    assert_eq!(emoji_symbol_bitmap_range.len(), 2);
    let expected_bitmap_words =
        (emoji_symbol_bitmap_range[1] - emoji_symbol_bitmap_range[0] + 1).div_ceil(32);
    assert_eq!(emoji_symbol_bitmap.len() as u64, expected_bitmap_words);
    assert_eq!(ascii_advance_milli.len(), 95);
    assert_eq!(
        95 + extra_codepoints.len() as u64,
        proportional_count,
        "proportional_advance_count must equal 95 ASCII + extra codepoints"
    );

    // Structural invariant: wide CJK ranges must never overlap zero-width, combining marks,
    // skin tones, emoji wide range, or proportional symbol advance ranges.
    let skin_tone_pair = (skin_tone_modifier_range[0], skin_tone_modifier_range[1]);
    let emoji_wide_pair = (emoji_wide_range[0], emoji_wide_range[1]);
    for &wide_range in wide_cjk_ranges {
        assert!(
            !ranges_overlap(wide_range, skin_tone_pair),
            "wide_cjk_ranges {wide_range:#x?} overlaps skin_tone_modifier_range"
        );
        assert!(
            !ranges_overlap(wide_range, emoji_wide_pair),
            "wide_cjk_ranges {wide_range:#x?} overlaps emoji_wide_range"
        );
        for &zero_range in zero_width_ranges {
            assert!(
                !ranges_overlap(wide_range, zero_range),
                "wide_cjk_ranges {wide_range:#x?} overlaps zero_width_ranges {zero_range:#x?}"
            );
        }
        for &mark_range in combining_mark_ranges {
            assert!(
                !ranges_overlap(wide_range, mark_range),
                "wide_cjk_ranges {wide_range:#x?} overlaps combining_mark_ranges {mark_range:#x?}"
            );
        }
        for &(symbol_low, symbol_high, _) in symbol_advance_ranges {
            assert!(
                !ranges_overlap(wide_range, (symbol_low, symbol_high)),
                "wide_cjk_ranges {wide_range:#x?} overlaps symbol_advance_ranges ({symbol_low:#x}, {symbol_high:#x})"
            );
        }
    }

    // 1. Clever `src/core/text/unicode/{advance,grapheme_data,symbol_advance}.clvr`
    let advance_constants = parse_clever_consts(&advance_clever);
    assert_eq!(advance_constants["BOLD_ADVANCE_COUNT"], proportional_count);
    assert!(advance_clever.contains(&format!("advanceThousandths <= {max_advance_milli}u32")));
    assert!(advance_clever.contains(&format!("regular = {mono_default_narrow}u32")));
    assert!(advance_clever.contains(&format!("regularWide = {mono_default_wide}u32")));
    assert!(advance_clever.contains(&format!("emoji = {mono_default_emoji}u32")));
    assert!(advance_clever.contains(&format!(
        "symbolAdvanceMilli(codepoint) ?: {default_fallback_advance_milli}u32"
    )));
    assert_eq!(
        parse_clever_codepoint_ranges(&advance_clever, "uiIsWideCodepoint"),
        wide_cjk_ranges
    );
    assert_eq!(
        parse_clever_codepoint_ranges(&advance_clever, "uiIsEmojiWideCodepoint"),
        vec![emoji_wide_pair]
    );
    assert_eq!(
        parse_clever_codepoint_ranges(&advance_clever, "uiIsZeroWidthCodepoint"),
        zero_width_ranges
    );
    assert_eq!(
        parse_clever_special_advances(&advance_clever),
        special_advance_map
    );
    assert_eq!(
        parse_clever_ascii_advances(&advance_clever),
        ascii_advance_milli
    );
    for &codepoint in &extra_codepoints[..4] {
        assert!(
            advance_clever.contains(&format!("0x{codepoint:04X}u32")),
            "advance.clvr missing extra codepoint 0x{codepoint:04X}"
        );
    }

    assert_eq!(
        parse_clever_codepoint_ranges(&grapheme_data_clever, "unicodeIsCombiningMark"),
        combining_mark_ranges
    );
    let (clever_extended_pictographic_excluded, clever_extended_pictographic_ranges) =
        parse_clever_extended_pictographic(&grapheme_data_clever);
    assert_eq!(clever_extended_pictographic_excluded, skin_tone_pair);
    let bitmap_pair = (emoji_symbol_bitmap_range[0], emoji_symbol_bitmap_range[1]);
    let clever_extended_pictographic_low: Vec<(u64, u64)> = clever_extended_pictographic_ranges
        .into_iter()
        .filter(|&(low, high)| low >= 0x2300 && high < 0x2C00 && (low, high) != bitmap_pair)
        .collect();
    assert_eq!(
        clever_extended_pictographic_low,
        extended_pictographic_low_ranges
    );

    assert_eq!(
        parse_clever_u32_array(&symbol_advance_clever, "EMOJI_SYMBOLS"),
        emoji_symbol_bitmap
    );
    assert_eq!(
        parse_clever_codepoint_ranges(&symbol_advance_clever, "isZeroAdvanceCodepoint"),
        vec![skin_tone_pair]
    );
    assert_eq!(
        parse_clever_codepoint_ranges(&symbol_advance_clever, "isEmojiCodepoint"),
        vec![bitmap_pair]
    );
    let (clever_symbol_ranges, clever_emoji_advance) =
        parse_clever_symbol_advance_spec(&symbol_advance_clever);
    assert_eq!(clever_symbol_ranges, symbol_advance_ranges);
    assert_eq!(clever_emoji_advance, emoji_advance_milli);

    // 2. Rust `native/cuju-platform/src/glyph_atlas/cells.rs`
    let rust_cell_constants = parse_rust_consts(&cells_rust);
    assert_eq!(rust_cell_constants["MAX_ADVANCE_MILLI"], max_advance_milli);
    assert_eq!(
        rust_cell_constants["DEFAULT_NARROW_MILLI"],
        mono_default_narrow
    );
    for &codepoint in extra_codepoints {
        let character = char::from_u32(codepoint as u32).expect("valid extra codepoint");
        let escaped = format!("'\\u{{{:04x}}}'", codepoint);
        let escaped_upper = format!("'\\u{{{:04X}}}'", codepoint);
        let literal = format!("'{character}'");
        assert!(
            cells_rust.contains(&escaped)
                || cells_rust.contains(&escaped_upper)
                || cells_rust.contains(&literal),
            "cells.rs missing proportional extra codepoint U+{codepoint:04X}"
        );
    }
    for &codepoint in mono_probes {
        let character = char::from_u32(codepoint as u32).expect("valid mono probe codepoint");
        let literal = format!("\"{character}\"");
        assert!(
            cells_rust.contains(&literal),
            "cells.rs missing mono probe codepoint U+{codepoint:04X} ({literal})"
        );
    }

    // 3. JavaScript `web/src/dom_paint_sink/glyph_metrics.js`
    assert!(
        !metrics_js.contains("\\p{"),
        "glyph_metrics.js must use canonical schema tables, never runtime \\p{{...}} Unicode regexes"
    );
    assert_eq!(
        parse_js_number_array(&metrics_js, "ASCII_ADVANCE_MILLIS"),
        ascii_advance_milli
    );
    assert_eq!(
        parse_js_number_array(&metrics_js, "EMOJI_SYMBOLS"),
        emoji_symbol_bitmap
    );
    assert!(
        metrics_js.contains(&format!("const MAX_ADVANCE_MILLIS = {max_advance_milli};")),
        "glyph_metrics.js MAX_ADVANCE_MILLIS mismatch"
    );
    assert!(
        metrics_js.contains(&format!(
            "return symbolAdvanceMilli(codepoint) ?? {default_fallback_advance_milli};"
        )),
        "glyph_metrics.js fallback advance mismatch"
    );
    assert_eq!(
        parse_js_codepoint_ranges(&metrics_js, "isWideCodepoint"),
        wide_cjk_ranges
    );
    assert_eq!(
        parse_js_codepoint_ranges(&metrics_js, "isEmojiWideCodepoint"),
        vec![emoji_wide_pair]
    );
    assert_eq!(
        parse_js_codepoint_ranges(&metrics_js, "isZeroWidthCodepoint"),
        zero_width_ranges
    );
    assert_eq!(
        parse_js_codepoint_ranges(&metrics_js, "isCombiningMarkCodepoint"),
        combining_mark_ranges
    );
    assert_eq!(
        parse_js_codepoint_ranges(&metrics_js, "isExtendedPictographicLowCodepoint"),
        extended_pictographic_low_ranges
    );
    assert_eq!(
        parse_js_codepoint_ranges(&metrics_js, "isZeroAdvanceCodepoint"),
        vec![skin_tone_pair]
    );
    assert_eq!(
        parse_js_codepoint_ranges(&metrics_js, "isEmojiCodepoint"),
        vec![bitmap_pair]
    );
    let (js_symbol_ranges, js_emoji_advance) = parse_js_symbol_advance_spec(&metrics_js);
    assert_eq!(js_symbol_ranges, symbol_advance_ranges);
    assert_eq!(js_emoji_advance, emoji_advance_milli);
    assert_eq!(parse_js_special_advances(&metrics_js), special_advance_map);
}

// =============================================================================
// 7. Schema <-> Keycodes, Modifiers, Virtual Font Textures, PrimRank, and RTL
// =============================================================================

fn parse_ts_numeric_constants(source: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some(rest) = code.strip_prefix("export const ") else {
            continue;
        };
        let Some((name, value_raw)) = rest.split_once(':') else {
            continue;
        };
        let trimmed = value_raw.trim().trim_end_matches(';').trim();
        if trimmed == "bigint" || trimmed == "number" || trimmed == "string" || trimmed == "boolean"
        {
            continue;
        }
        if trimmed.starts_with("0x")
            || trimmed.starts_with("0X")
            || trimmed
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_digit())
        {
            map.insert(name.trim().to_owned(), parse_u64_literal(trimmed));
        }
    }
    map
}

fn parse_js_local_numeric_constants(source: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some(rest) = code.strip_prefix("const ") else {
            continue;
        };
        let Some((name, value_raw)) = rest.split_once('=') else {
            continue;
        };
        let trimmed = value_raw.trim().trim_end_matches(';').trim();
        if trimmed.starts_with("0x")
            || trimmed.starts_with("0X")
            || trimmed
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_digit())
        {
            map.insert(name.trim().to_owned(), parse_u64_literal(trimmed));
        }
    }
    map
}

fn assert_prefixed_const_map_parity(
    actual_constants: &BTreeMap<String, u64>,
    schema_table: &BTreeMap<String, u64>,
    prefix: &str,
    excluded_prefix: Option<&str>,
    extra_allowed: &[(&str, u64)],
    label: &str,
) {
    let mut expected_keys = BTreeSet::new();
    for (variant, &expected) in schema_table {
        let constant_name = format!("{prefix}{}", camel_to_screaming_snake(variant));
        expected_keys.insert(constant_name.clone());
        let actual = actual_constants
            .get(&constant_name)
            .unwrap_or_else(|| panic!("{label}: missing constant `{constant_name}`"));
        assert_eq!(
            *actual, expected,
            "{label}: `{constant_name}` ({actual}) != schema ({expected})"
        );
    }
    for &(name, expected) in extra_allowed {
        expected_keys.insert(name.to_owned());
        let actual = actual_constants
            .get(name)
            .unwrap_or_else(|| panic!("{label}: missing constant `{name}`"));
        assert_eq!(
            *actual, expected,
            "{label}: `{name}` ({actual}) != expected ({expected})"
        );
    }
    let extra: Vec<&String> = actual_constants
        .keys()
        .filter(|key| {
            key.starts_with(prefix)
                && excluded_prefix.is_none_or(|excluded| !key.starts_with(excluded))
                && !expected_keys.contains(*key)
        })
        .collect();
    assert!(
        extra.is_empty(),
        "{label}: unexpected `{prefix}*` constants not in schema: {extra:?}"
    );
}

fn parse_clever_when_rank_arms(
    source: &str,
    function_name: &str,
    variant_prefix: &str,
    name_aliases: &[(&str, &str)],
) -> BTreeMap<String, u64> {
    let needle = format!("fun {function_name}(");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing `{needle}`"));
    let after = &source[start..];
    let open = after
        .find('{')
        .unwrap_or_else(|| panic!("missing `{{` in `{needle}`"));
    let body = &after[open + 1..];
    let close = body
        .find('}')
        .unwrap_or_else(|| panic!("unclosed `{needle}`"));
    let mut ranks = BTreeMap::new();
    for line in body[..close].lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some((left, right)) = code.split_once("->") else {
            continue;
        };
        let key_raw = left.trim();
        if key_raw == "else" {
            continue;
        }
        let stripped = key_raw.strip_prefix(variant_prefix).unwrap_or_else(|| {
            panic!("unexpected arm `{key_raw}` in `{function_name}` (expected prefix `{variant_prefix}`)")
        });
        let canonical = name_aliases
            .iter()
            .find_map(|&(alias, target)| {
                if alias == stripped {
                    Some(target)
                } else {
                    None
                }
            })
            .unwrap_or(stripped);
        assert!(
            ranks
                .insert(canonical.to_owned(), parse_u64_literal(right))
                .is_none(),
            "duplicate rank arm `{canonical}` in `{function_name}`"
        );
    }
    ranks
}

fn parse_clever_if_rank_branches(
    source: &str,
    function_name: &str,
    name_aliases: &[(&str, &str)],
) -> BTreeMap<String, u64> {
    let needle = format!("fun {function_name}(");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing `{needle}`"));
    let after = &source[start..];
    let mut ranks = BTreeMap::new();
    let mut pending_kind: Option<String> = None;
    for line in after.lines().skip(1) {
        let code = line.split("//").next().unwrap_or("").trim();
        if code.is_empty() {
            if !ranks.is_empty() {
                break;
            }
            continue;
        }
        if let Some(after_eq) = code.split("kind ==").nth(1) {
            let kind_constant = after_eq
                .split(')')
                .next()
                .expect("closing paren in kindRank")
                .trim();
            let canonical = name_aliases
                .iter()
                .find_map(|&(alias, target)| {
                    if alias == kind_constant {
                        Some(target)
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| {
                    panic!("unexpected kind constant `{kind_constant}` in `{function_name}`")
                });
            pending_kind = Some(canonical.to_owned());
            continue;
        }
        if let Some(kind_name) = pending_kind.take() {
            assert!(
                ranks
                    .insert(kind_name.clone(), parse_u64_literal(code))
                    .is_none(),
                "duplicate rank branch `{kind_name}` in `{function_name}`"
            );
        }
    }
    ranks
}

fn parse_clever_byte_slice_literals(source: &str, function_name: &str) -> Vec<String> {
    let needle = format!("fun {function_name}(");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing `{needle}`"));
    let after = &source[start..];
    let mut values = Vec::new();
    for line in after.lines().skip(1) {
        let code = line.split("//").next().unwrap_or("").trim();
        if code.is_empty() {
            break;
        }
        let mut cursor = code;
        while let Some(index) = cursor.find("b\"") {
            let rest = &cursor[index + 2..];
            let end = rest.find('"').expect("unclosed byte literal");
            values.push(rest[..end].to_owned());
            cursor = &rest[end + 1..];
        }
    }
    values
}

fn parse_clever_string_eq_literals(source: &str, function_name: &str) -> Vec<String> {
    let needle = format!("fun {function_name}(");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing `{needle}`"));
    let after = &source[start..];
    let mut values = Vec::new();
    for line in after.lines().skip(1) {
        let code = line.split("//").next().unwrap_or("").trim();
        if code.is_empty() {
            break;
        }
        let mut cursor = code;
        while let Some(index) = cursor.find("== \"") {
            let rest = &cursor[index + 4..];
            let end = rest.find('"').expect("unclosed string literal");
            values.push(rest[..end].to_ascii_lowercase());
            cursor = &rest[end + 1..];
        }
    }
    values
}

fn parse_js_string_set(source: &str, set_name: &str) -> Vec<String> {
    let needle = format!("const {set_name} = new Set([");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing `{needle}` in JS source"));
    let after = &source[start + needle.len()..];
    let end = after
        .find("]);")
        .unwrap_or_else(|| panic!("unclosed JS Set `{set_name}`"));
    let mut values = Vec::new();
    for line in after[..end].lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let trimmed = code.trim_end_matches(',').trim();
        if trimmed.is_empty() {
            continue;
        }
        let literal = trimmed
            .strip_prefix('\'')
            .and_then(|rest| rest.strip_suffix('\''))
            .or_else(|| {
                trimmed
                    .strip_prefix('"')
                    .and_then(|rest| rest.strip_suffix('"'))
            })
            .unwrap_or_else(|| panic!("expected string literal in `{set_name}`, got `{trimmed}`"));
        values.push(literal.to_owned());
    }
    values
}

fn assert_unique_string_set_eq(actual: &[String], expected: &[String], label: &str) {
    let actual_set: BTreeSet<&str> = actual.iter().map(String::as_str).collect();
    assert_eq!(
        actual_set.len(),
        actual.len(),
        "{label}: duplicate entries found in {actual:?}"
    );
    let expected_set: BTreeSet<&str> = expected.iter().map(String::as_str).collect();
    assert_eq!(
        expected_set.len(),
        expected.len(),
        "{label}: duplicate entries in schema {expected:?}"
    );
    assert_eq!(actual_set, expected_set, "{label}: set mismatch vs schema");
}

#[test]
fn protocol_schema_matches_keys_and_modifiers_across_clever_rust_and_web() {
    let schema = Schema::load();
    let virtual_keys = schema.int_table("keys.virtual_codes");
    let host_virtual_keys = schema.int_table("keys.host_virtual_codes");
    let key_modifiers = schema.int_table("enums.key_modifier");

    // 1. Clever core `src/core/protocol/keys.clvr`
    let keys_clever = read_repo_file("src/core/protocol/keys.clvr");
    let keys_clever_consts = parse_clever_consts(&keys_clever);
    assert_prefixed_const_map_parity(
        &keys_clever_consts,
        &virtual_keys,
        "KEY_",
        None,
        &[],
        "src/core/protocol/keys.clvr KEY_*",
    );
    assert_prefixed_const_map_parity(
        &keys_clever_consts,
        &key_modifiers,
        "MOD_",
        None,
        &[],
        "src/core/protocol/keys.clvr MOD_*",
    );

    // 2. Clever platform `native/cuju-platform/clever/src/shortcut.clvr`
    let shortcut_clever = read_repo_file("native/cuju-platform/clever/src/shortcut.clvr");
    let shortcut_consts = parse_clever_consts(&shortcut_clever);
    assert_prefixed_const_map_parity(
        &shortcut_consts,
        &key_modifiers,
        "MOD_",
        None,
        &[],
        "native/cuju-platform/clever/src/shortcut.clvr MOD_*",
    );

    // 3. Clever Wayland `native/cuju-wayland/clever/src/keyboard.clvr`
    let wayland_keyboard = read_repo_file("native/cuju-wayland/clever/src/keyboard.clvr");
    let wayland_consts = parse_clever_consts(&wayland_keyboard);
    let mut all_wayland_keys = BTreeMap::new();
    for (variant, &code) in &host_virtual_keys {
        assert!(
            all_wayland_keys.insert(variant.clone(), code).is_none(),
            "overlapping key `{variant}` between virtual_codes and host_virtual_codes"
        );
    }
    for (variant, &code) in &virtual_keys {
        let is_ascii_letter = variant.len() == 1 && variant.bytes().all(|b| b.is_ascii_uppercase());
        let is_function_key =
            variant.starts_with('F') && variant[1..].bytes().all(|b| b.is_ascii_digit());
        if is_ascii_letter {
            // Wayland maps ASCII letters dynamically via uppercase codepoints.
            continue;
        }
        if is_function_key {
            let number: u64 = variant[1..].parse().expect("function key number");
            assert_eq!(
                wayland_consts["VK_F1"] + (number - 1),
                code,
                "Wayland VK_F1 base does not match schema KEY_{variant}"
            );
            continue;
        }
        assert!(
            all_wayland_keys.insert(variant.clone(), code).is_none(),
            "overlapping key `{variant}` between virtual_codes and host_virtual_codes"
        );
    }
    assert_prefixed_const_map_parity(
        &wayland_consts,
        &all_wayland_keys,
        "VK_",
        None,
        &[],
        "native/cuju-wayland/clever/src/keyboard.clvr VK_*",
    );

    // 4. Rust live `KeyModifiers` bitflags in `native/cuju-platform/src/types.rs`
    let rust_modifiers: &[(&str, KeyModifiers)] = &[
        ("Shift", KeyModifiers::SHIFT),
        ("Control", KeyModifiers::CONTROL),
        ("Alt", KeyModifiers::ALT),
        ("Meta", KeyModifiers::META),
        ("CapsLock", KeyModifiers::CAPS_LOCK),
        ("NumLock", KeyModifiers::NUM_LOCK),
    ];
    assert_eq!(rust_modifiers.len(), key_modifiers.len());
    let mut combined_schema_bits = 0u32;
    for &(variant, flag) in rust_modifiers {
        let expected = key_modifiers[variant];
        assert_eq!(
            u64::from(flag.bits()),
            expected,
            "Rust KeyModifiers::{variant} mismatch vs schema"
        );
        combined_schema_bits |= expected as u32;
    }
    assert_eq!(
        KeyModifiers::all().bits(),
        combined_schema_bits,
        "Rust KeyModifiers::all() contains undocumented bitflag not in schema"
    );

    // 5. Web JS `web/src/protocol/constants.js` & TS `web/types/cuju-web.d.ts`
    let js_constants = parse_js_constants(&read_repo_file("web/src/protocol/constants.js"));
    let ts_constants = parse_ts_numeric_constants(&read_repo_file("web/types/cuju-web.d.ts"));

    assert_prefixed_const_map_parity(
        &js_constants,
        &virtual_keys,
        "KEY_",
        Some("KEY_MOD_"),
        &[],
        "web/src/protocol/constants.js KEY_*",
    );
    assert_prefixed_const_map_parity(
        &js_constants,
        &key_modifiers,
        "KEY_MOD_",
        None,
        &[("KEY_MOD_NONE", 0)],
        "web/src/protocol/constants.js KEY_MOD_*",
    );
    assert_prefixed_const_map_parity(
        &ts_constants,
        &virtual_keys,
        "KEY_",
        Some("KEY_MOD_"),
        &[],
        "web/types/cuju-web.d.ts KEY_*",
    );
    assert_prefixed_const_map_parity(
        &ts_constants,
        &key_modifiers,
        "KEY_MOD_",
        None,
        &[("KEY_MOD_NONE", 0)],
        "web/types/cuju-web.d.ts KEY_MOD_*",
    );

    // Ensure every numeric protocol constant in constants.js matches cuju-web.d.ts
    for (name, &js_value) in &js_constants {
        if js_value > (1u64 << 53) {
            // BigInt constants (`CUJU_NO_NEXT_FRAME`) are typed as `: bigint` in `.d.ts`.
            continue;
        }
        if name == "TASK_ID_INVALID" || name == "TASK_ID_FIRST" {
            continue;
        }
        let ts_value = ts_constants
            .get(name)
            .unwrap_or_else(|| panic!("web/types/cuju-web.d.ts missing constant `{name}`"));
        assert_eq!(
            *ts_value, js_value,
            "web/types/cuju-web.d.ts `{name}` ({ts_value}) != constants.js ({js_value})"
        );
    }

    // 6. Web DOM input `web/src/web_platform/dom_input.js` host keycode constants
    let dom_input_js = read_repo_file("web/src/web_platform/dom_input.js");
    let dom_input_consts = parse_js_local_numeric_constants(&dom_input_js);
    for (variant, const_name) in [
        ("Shift", "DOM_KEY_SHIFT"),
        ("Control", "DOM_KEY_CONTROL"),
        ("Alt", "DOM_KEY_ALT"),
        ("CapsLock", "DOM_KEY_CAPS_LOCK"),
        ("Insert", "DOM_KEY_INSERT"),
        ("Meta", "DOM_KEY_META"),
        ("F1", "DOM_KEY_F1"),
        ("NumLock", "DOM_KEY_NUM_LOCK"),
    ] {
        assert_eq!(
            dom_input_consts[const_name], host_virtual_keys[variant],
            "web/src/web_platform/dom_input.js `{const_name}` mismatch vs schema"
        );
    }
    assert!(
        dom_input_js.contains("return KEY_CONTEXT_MENU;"),
        "web/src/web_platform/dom_input.js must return KEY_CONTEXT_MENU instead of bare 93"
    );
}

#[test]
fn protocol_schema_matches_virtual_font_textures_across_clever_and_rust() {
    let schema = Schema::load();
    let font_textures = schema.int_table("virtual_font_textures");

    // 1. Clever `src/core/render/text_run.clvr`
    let text_run_clever = read_repo_file("src/core/render/text_run.clvr");
    let text_run_consts = parse_clever_consts(&text_run_clever);
    assert_prefixed_const_map_parity(
        &text_run_consts,
        &font_textures,
        "VIRTUAL_FONT_TEX_",
        None,
        &[],
        "src/core/render/text_run.clvr VIRTUAL_FONT_TEX_*",
    );

    // 2. Rust source `native/cuju-platform/src/scene/primitives.rs`
    let primitives_rust = read_repo_file("native/cuju-platform/src/scene/primitives.rs");
    let primitives_consts = parse_rust_consts(&primitives_rust);
    assert_prefixed_const_map_parity(
        &primitives_consts,
        &font_textures,
        "VIRTUAL_FONT_TEX_",
        None,
        &[],
        "native/cuju-platform/src/scene/primitives.rs VIRTUAL_FONT_TEX_*",
    );

    // 3. Rust live exported constants and `is_virtual_font_texture`
    let live_sentinels = [
        ("Regular", VIRTUAL_FONT_TEX_REGULAR),
        ("Bold", VIRTUAL_FONT_TEX_BOLD),
        ("MonoRegular", VIRTUAL_FONT_TEX_MONO_REGULAR),
        ("MonoBold", VIRTUAL_FONT_TEX_MONO_BOLD),
    ];
    assert_eq!(live_sentinels.len(), font_textures.len());
    for (name, sentinel) in live_sentinels {
        assert_eq!(
            u64::from(sentinel),
            font_textures[name],
            "Rust live VIRTUAL_FONT_TEX_{name} mismatch vs schema"
        );
        assert!(
            is_virtual_font_texture(sentinel),
            "is_virtual_font_texture(0x{sentinel:08X}) must be true"
        );
    }
}

#[test]
fn protocol_schema_matches_prim_rank_across_core_vulkan_and_software_renderer() {
    let schema = Schema::load();
    let prim_rank = schema.int_table("enums.prim_rank");

    // 1. Clever core `src/core/render/scene/types.clvr` & `order.clvr`
    let scene_types_clever = read_repo_file("src/core/render/scene/types.clvr");
    assert_eq!(
        parse_clever_enum(&scene_types_clever, "PrimRank"),
        prim_rank,
        "src/core/render/scene/types.clvr enum PrimRank mismatch"
    );

    let scene_order_clever = read_repo_file("src/core/render/scene/order.clvr");
    assert_eq!(
        parse_clever_when_rank_arms(&scene_order_clever, "primRankCode", "PrimRank.", &[]),
        prim_rank,
        "src/core/render/scene/order.clvr primRankCode mismatch"
    );

    // 2. Clever Vulkan `native/cuju-vulkan/clever/src/batch.clvr`
    let vulkan_batch_clever = read_repo_file("native/cuju-vulkan/clever/src/batch.clvr");
    let vulkan_aliases = [
        ("SHADOW", "Shadow"),
        ("QUAD", "Quad"),
        ("UNDERLINE", "Underline"),
        ("MONO_SPRITE", "MonoSprite"),
        ("POLY_SPRITE", "PolySprite"),
        ("LAYER", "Layer"),
        ("PATH", "PathFill"),
    ];
    assert_eq!(
        parse_clever_when_rank_arms(
            &vulkan_batch_clever,
            "primKindRank",
            "PRIM_KIND_",
            &vulkan_aliases,
        ),
        prim_rank,
        "native/cuju-vulkan/clever/src/batch.clvr primKindRank mismatch"
    );

    // 3. Clever software renderer `native/cuju-testing/clever/src/software_renderer/scene.clvr`
    let software_scene_clever =
        read_repo_file("native/cuju-testing/clever/src/software_renderer/scene.clvr");
    let software_aliases = [
        ("KIND_SHADOW", "Shadow"),
        ("KIND_QUAD", "Quad"),
        ("KIND_UNDERLINE", "Underline"),
        ("KIND_MONO_SPRITE", "MonoSprite"),
        ("KIND_POLY_SPRITE", "PolySprite"),
        ("KIND_LAYER", "Layer"),
        ("KIND_PATH", "PathFill"),
    ];
    assert_eq!(
        parse_clever_if_rank_branches(&software_scene_clever, "kindRank", &software_aliases),
        prim_rank,
        "native/cuju-testing/clever/src/software_renderer/scene.clvr kindRank mismatch"
    );
}

#[test]
fn protocol_schema_matches_rtl_tables_across_cli_web_and_optional_clever_i18n() {
    let schema = Schema::load();
    let expected_scripts = schema.str_array("rtl", "scripts");
    let expected_languages = schema.str_array("rtl", "languages");

    assert_eq!(expected_scripts.len(), 12);
    assert_eq!(expected_languages.len(), 20);
    for script in expected_scripts {
        assert_eq!(script.len(), 4, "RTL script `{script}` must be 4 letters");
        assert!(
            script.bytes().all(|byte| byte.is_ascii_lowercase()),
            "RTL script `{script}` must be lowercase ASCII"
        );
    }
    for language in expected_languages {
        assert!(
            (2..=3).contains(&language.len()),
            "RTL language `{language}` must be 2..=3 letters"
        );
        assert!(
            language.bytes().all(|byte| byte.is_ascii_lowercase()),
            "RTL language `{language}` must be lowercase ASCII"
        );
    }

    // 1. Clever CLI `native/cuju-cli/clever/src/locale.clvr`
    let cli_locale_clever = read_repo_file("native/cuju-cli/clever/src/locale.clvr");
    assert_unique_string_set_eq(
        &parse_clever_byte_slice_literals(&cli_locale_clever, "isRtlScriptSubtag"),
        expected_scripts,
        "native/cuju-cli/clever/src/locale.clvr isRtlScriptSubtag",
    );
    assert_unique_string_set_eq(
        &parse_clever_byte_slice_literals(&cli_locale_clever, "isRtlLanguageSubtag"),
        expected_languages,
        "native/cuju-cli/clever/src/locale.clvr isRtlLanguageSubtag",
    );

    // 2. Web JS `web/src/intl_bridge.js`
    let intl_bridge_js = read_repo_file("web/src/intl_bridge.js");
    assert_unique_string_set_eq(
        &parse_js_string_set(&intl_bridge_js, "RTL_SCRIPTS"),
        expected_scripts,
        "web/src/intl_bridge.js RTL_SCRIPTS",
    );
    assert_unique_string_set_eq(
        &parse_js_string_set(&intl_bridge_js, "RTL_LANGUAGES"),
        expected_languages,
        "web/src/intl_bridge.js RTL_LANGUAGES",
    );

    // 3. Optional sibling `../clever-i18n/runtime/src/locale.clvr` (when checked out alongside cuju)
    let sibling_i18n_locale = repo_root().join("../clever-i18n/runtime/src/locale.clvr");
    if sibling_i18n_locale.is_file() {
        let i18n_source = fs::read_to_string(&sibling_i18n_locale).unwrap_or_else(|error| {
            panic!("failed to read {}: {error}", sibling_i18n_locale.display())
        });
        assert_unique_string_set_eq(
            &parse_clever_string_eq_literals(&i18n_source, "isRtlScript"),
            expected_scripts,
            "../clever-i18n/runtime/src/locale.clvr isRtlScript",
        );
        assert_unique_string_set_eq(
            &parse_clever_string_eq_literals(&i18n_source, "isRtlLanguage"),
            expected_languages,
            "../clever-i18n/runtime/src/locale.clvr isRtlLanguage",
        );
    }
}

fn assert_exact_prefix(
    actual: &BTreeMap<String, u64>,
    prefix: &str,
    expected: &[(&str, u64)],
    label: &str,
) {
    let mut expected_keys = BTreeSet::new();
    for &(name, value) in expected {
        assert!(
            expected_keys.insert(name),
            "{label}: duplicate expected key `{name}`"
        );
        let actual_value = actual
            .get(name)
            .unwrap_or_else(|| panic!("{label}: missing Clever constant `{name}`"));
        assert_eq!(
            *actual_value, value,
            "{label}: Clever `{name}` ({actual_value}) != expected ({value})"
        );
    }
    let extra: Vec<&String> = actual
        .keys()
        .filter(|key| key.starts_with(prefix) && !expected_keys.contains(key.as_str()))
        .collect();
    assert!(
        extra.is_empty(),
        "{label}: unexpected `{prefix}*` Clever constants: {extra:?}"
    );
}

#[test]
fn wayland_clever_wire_constants_match_schema_and_platform_types() {
    let schema = Schema::load();
    let cursor_shapes = schema.int_table("enums.cursor_shape");
    let pointer_buttons = schema.int_table("enums.pointer_button");
    let window_actions = schema.int_table("enums.window_action");

    let csd_consts =
        parse_clever_consts(&read_repo_file("native/cuju-wayland/clever/src/csd.clvr"));
    let wayland_popup_consts =
        parse_clever_consts(&read_repo_file("native/cuju-wayland/clever/src/popup.clvr"));
    let testing_popup_consts = parse_clever_consts(&read_repo_file(
        "native/cuju-testing/clever/src/headless/popup.clvr",
    ));

    // 1. csd.clvr: FRAME_HIT_* == cuju_platform::FrameHit (#[repr(u8)])
    assert_exact_prefix(
        &csd_consts,
        "FRAME_HIT_",
        &[
            ("FRAME_HIT_CLIENT", u64::from(FrameHit::Client as u8)),
            ("FRAME_HIT_CAPTION", u64::from(FrameHit::Caption as u8)),
            ("FRAME_HIT_CLOSE", u64::from(FrameHit::Close as u8)),
            ("FRAME_HIT_MAXIMIZE", u64::from(FrameHit::Maximize as u8)),
            ("FRAME_HIT_MINIMIZE", u64::from(FrameHit::Minimize as u8)),
            ("FRAME_HIT_RESIZE_N", u64::from(FrameHit::ResizeN as u8)),
            ("FRAME_HIT_RESIZE_S", u64::from(FrameHit::ResizeS as u8)),
            ("FRAME_HIT_RESIZE_E", u64::from(FrameHit::ResizeE as u8)),
            ("FRAME_HIT_RESIZE_W", u64::from(FrameHit::ResizeW as u8)),
            ("FRAME_HIT_RESIZE_NE", u64::from(FrameHit::ResizeNe as u8)),
            ("FRAME_HIT_RESIZE_NW", u64::from(FrameHit::ResizeNw as u8)),
            ("FRAME_HIT_RESIZE_SE", u64::from(FrameHit::ResizeSe as u8)),
            ("FRAME_HIT_RESIZE_SW", u64::from(FrameHit::ResizeSw as u8)),
        ],
        "native/cuju-wayland/clever/src/csd.clvr FRAME_HIT_*",
    );

    // 2. csd.clvr: CURSOR_SHAPE_* == schema [enums.cursor_shape] & cuju_platform::CursorShape
    let resize_cursor_variants = [
        ("CURSOR_SHAPE_RESIZE_N", "ResizeN", CursorShape::ResizeN),
        ("CURSOR_SHAPE_RESIZE_S", "ResizeS", CursorShape::ResizeS),
        ("CURSOR_SHAPE_RESIZE_E", "ResizeE", CursorShape::ResizeE),
        ("CURSOR_SHAPE_RESIZE_W", "ResizeW", CursorShape::ResizeW),
        ("CURSOR_SHAPE_RESIZE_NE", "ResizeNe", CursorShape::ResizeNe),
        ("CURSOR_SHAPE_RESIZE_NW", "ResizeNw", CursorShape::ResizeNw),
        ("CURSOR_SHAPE_RESIZE_SE", "ResizeSe", CursorShape::ResizeSe),
        ("CURSOR_SHAPE_RESIZE_SW", "ResizeSw", CursorShape::ResizeSw),
    ];
    let mut expected_cursor_consts: Vec<(&str, u64)> =
        vec![("CURSOR_SHAPE_NONE", u64::from(u32::MAX))];
    for &(const_name, schema_key, rust_shape) in &resize_cursor_variants {
        let schema_value = cursor_shapes[schema_key];
        assert_eq!(u64::from(rust_shape.as_u32()), schema_value);
        expected_cursor_consts.push((const_name, schema_value));
    }
    assert_exact_prefix(
        &csd_consts,
        "CURSOR_SHAPE_",
        &expected_cursor_consts,
        "native/cuju-wayland/clever/src/csd.clvr CURSOR_SHAPE_*",
    );

    // 3. csd.clvr: POINTER_BTN_* == schema [enums.pointer_button] & cuju_platform::PointerButton
    assert_eq!(
        u64::from(PointerButton::Primary as u32),
        pointer_buttons["Primary"]
    );
    assert_eq!(
        u64::from(PointerButton::Secondary as u32),
        pointer_buttons["Secondary"]
    );
    assert_exact_prefix(
        &csd_consts,
        "POINTER_BTN_",
        &[
            ("POINTER_BTN_PRIMARY", pointer_buttons["Primary"]),
            ("POINTER_BTN_SECONDARY", pointer_buttons["Secondary"]),
        ],
        "native/cuju-wayland/clever/src/csd.clvr POINTER_BTN_*",
    );

    // 4. csd.clvr: WINDOW_STATE_* == cuju_platform::WindowState (#[repr(u8)])
    assert_exact_prefix(
        &csd_consts,
        "WINDOW_STATE_",
        &[
            ("WINDOW_STATE_NORMAL", u64::from(WindowState::Normal as u8)),
            (
                "WINDOW_STATE_MAXIMIZED",
                u64::from(WindowState::Maximized as u8),
            ),
        ],
        "native/cuju-wayland/clever/src/csd.clvr WINDOW_STATE_*",
    );

    // 5. csd.clvr: WINDOW_ACTION_* == schema [enums.window_action] & cuju_platform::WindowActionKind
    let window_action_variants = [
        ("WINDOW_ACTION_CLOSE", "Close", WindowActionKind::Close),
        (
            "WINDOW_ACTION_MINIMIZE",
            "Minimize",
            WindowActionKind::Minimize,
        ),
        (
            "WINDOW_ACTION_MAXIMIZE",
            "Maximize",
            WindowActionKind::Maximize,
        ),
        (
            "WINDOW_ACTION_RESTORE",
            "Restore",
            WindowActionKind::Restore,
        ),
    ];
    let mut expected_action_consts: Vec<(&str, u64)> =
        vec![("WINDOW_ACTION_NONE", u64::from(u32::MAX))];
    for &(const_name, schema_key, rust_action) in &window_action_variants {
        let schema_value = window_actions[schema_key];
        assert_eq!(u64::from(rust_action as u32), schema_value);
        expected_action_consts.push((const_name, schema_value));
    }
    assert_exact_prefix(
        &csd_consts,
        "WINDOW_ACTION_",
        &expected_action_consts,
        "native/cuju-wayland/clever/src/csd.clvr WINDOW_ACTION_*",
    );

    // 6-8. Wayland & headless testing popup.clvr: POPUP_SIDE_*, POPUP_ALIGN_*, POPUP_ADJ_*
    //      must stay in exact parity with cuju_platform::{PopupSide, PopupAlignment, PopupAdjustments}.
    let expected_popup_sides = [
        ("POPUP_SIDE_BELOW", u64::from(PopupSide::Below as u8)),
        ("POPUP_SIDE_ABOVE", u64::from(PopupSide::Above as u8)),
        ("POPUP_SIDE_LEFT", u64::from(PopupSide::Left as u8)),
        ("POPUP_SIDE_RIGHT", u64::from(PopupSide::Right as u8)),
    ];
    let expected_popup_aligns = [
        (
            "POPUP_ALIGN_LEADING",
            u64::from(PopupAlignment::Leading as u8),
        ),
        (
            "POPUP_ALIGN_CENTER",
            u64::from(PopupAlignment::Center as u8),
        ),
        (
            "POPUP_ALIGN_TRAILING",
            u64::from(PopupAlignment::Trailing as u8),
        ),
    ];
    let expected_popup_adjustments = [
        ("POPUP_ADJ_FLIP", u64::from(PopupAdjustments::FLIP.bits())),
        ("POPUP_ADJ_SLIDE", u64::from(PopupAdjustments::SLIDE.bits())),
        (
            "POPUP_ADJ_SHRINK",
            u64::from(PopupAdjustments::SHRINK.bits()),
        ),
    ];

    for (path, popup_consts) in [
        (
            "native/cuju-wayland/clever/src/popup.clvr",
            &wayland_popup_consts,
        ),
        (
            "native/cuju-testing/clever/src/headless/popup.clvr",
            &testing_popup_consts,
        ),
    ] {
        assert_exact_prefix(
            popup_consts,
            "POPUP_SIDE_",
            &expected_popup_sides,
            &format!("{path} POPUP_SIDE_*"),
        );
        assert_exact_prefix(
            popup_consts,
            "POPUP_ALIGN_",
            &expected_popup_aligns,
            &format!("{path} POPUP_ALIGN_*"),
        );
        assert_exact_prefix(
            popup_consts,
            "POPUP_ADJ_",
            &expected_popup_adjustments,
            &format!("{path} POPUP_ADJ_*"),
        );
    }
}

#[test]
fn asset_kind_constants_and_enums_match_across_clever_and_rust() {
    let expected_rust_variants = [
        ("Image", u64::from(AssetKind::Image as u32), 1u64),
        ("Svg", u64::from(AssetKind::Svg as u32), 2u64),
        ("Font", u64::from(AssetKind::Font as u32), 3u64),
        ("Raw", u64::from(AssetKind::Raw as u32), 4u64),
    ];
    for &(variant, rust_value, expected_value) in &expected_rust_variants {
        assert_eq!(
            rust_value, expected_value,
            "cuju_platform::AssetKind::{variant} ({rust_value}) != expected ({expected_value})"
        );
    }

    // 1. src/app/platform/assets.clvr enum AssetKind == cuju_platform::AssetKind (#[repr(u32)])
    let app_asset_enum =
        parse_clever_enum(&read_repo_file("src/app/platform/assets.clvr"), "AssetKind");
    assert_eq!(
        app_asset_enum.len(),
        expected_rust_variants.len(),
        "src/app/platform/assets.clvr AssetKind variant count mismatch: {app_asset_enum:?}"
    );
    for &(variant, rust_value, _) in &expected_rust_variants {
        let clever_value = app_asset_enum
            .get(variant)
            .unwrap_or_else(|| panic!("src/app/platform/assets.clvr: missing AssetKind.{variant}"));
        assert_eq!(
            *clever_value, rust_value,
            "src/app/platform/assets.clvr AssetKind.{variant} ({clever_value}) != Rust ({rust_value})"
        );
    }

    // 2. native/cuju-platform/clever/src/asset.clvr ASSET_KIND_* == cuju_platform::AssetKind
    let platform_asset_consts = parse_clever_consts(&read_repo_file(
        "native/cuju-platform/clever/src/asset.clvr",
    ));
    assert_exact_prefix(
        &platform_asset_consts,
        "ASSET_KIND_",
        &[
            ("ASSET_KIND_IMAGE", u64::from(AssetKind::Image as u32)),
            ("ASSET_KIND_SVG", u64::from(AssetKind::Svg as u32)),
            ("ASSET_KIND_FONT", u64::from(AssetKind::Font as u32)),
            ("ASSET_KIND_RAW", u64::from(AssetKind::Raw as u32)),
        ],
        "native/cuju-platform/clever/src/asset.clvr ASSET_KIND_*",
    );

    // 3. native/cuju-cli/clever/src/codegen_assets.clvr ASSET_KIND_*_U32 == cuju_platform::AssetKind
    let cli_asset_consts = parse_clever_consts(&read_repo_file(
        "native/cuju-cli/clever/src/codegen_assets.clvr",
    ));
    assert_exact_prefix(
        &cli_asset_consts,
        "ASSET_KIND_",
        &[
            ("ASSET_KIND_IMAGE_U32", u64::from(AssetKind::Image as u32)),
            ("ASSET_KIND_SVG_U32", u64::from(AssetKind::Svg as u32)),
            ("ASSET_KIND_FONT_U32", u64::from(AssetKind::Font as u32)),
        ],
        "native/cuju-cli/clever/src/codegen_assets.clvr ASSET_KIND_*",
    );

    // 4. native/cuju-platform/src/effect/asset.rs runtime FFI classification roundtrip
    assert_eq!(
        AssetKind::from_logical_path("icons/a.png"),
        AssetKind::Image
    );
    assert_eq!(AssetKind::from_logical_path("icons/a.svg"), AssetKind::Svg);
    assert_eq!(AssetKind::from_logical_path("fonts/a.ttf"), AssetKind::Font);
    assert_eq!(AssetKind::from_logical_path("data/a.bin"), AssetKind::Raw);
}

// =============================================================================
// 8. X8 — Accessibility Wire Constants & Role Names (Rust + Clever Inspector/Query)
// =============================================================================

fn parse_clever_when_u32_to_string_arms(
    source: &str,
    function_name: &str,
) -> (BTreeMap<u64, String>, Option<String>) {
    let needle = format!("fun {function_name}(");
    let start = source
        .find(&needle)
        .unwrap_or_else(|| panic!("missing `{needle}`"));
    let after = &source[start..];
    let open = after
        .find('{')
        .unwrap_or_else(|| panic!("missing `{{` in `{needle}`"));
    let body = &after[open + 1..];
    let close = body
        .find('}')
        .unwrap_or_else(|| panic!("unclosed `{needle}`"));
    let mut arms = BTreeMap::new();
    let mut fallback = None;
    for line in body[..close].lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some((left, right)) = code.split_once("->") else {
            continue;
        };
        let key_raw = left.trim();
        let label = right
            .trim()
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
            .unwrap_or_else(|| {
                panic!("expected string literal in `{function_name}`, got `{right}`")
            })
            .to_owned();
        if key_raw == "else" {
            fallback = Some(label);
            continue;
        }
        let code_value = parse_u64_literal(key_raw);
        assert!(
            arms.insert(code_value, label).is_none(),
            "duplicate arm `{code_value}` in `{function_name}`"
        );
    }
    (arms, fallback)
}

#[test]
fn protocol_schema_matches_a11y_constants_and_role_names_across_rust_and_clever() {
    let schema = Schema::load();
    let role_table = schema.int_table("enums.a11y_role");
    let flag_table = schema.int_table("enums.a11y_flag");
    let action_table = schema.int_table("enums.a11y_action");

    // 1. All 28 `cuju_platform::A11Y_ROLE_*` constants + `a11y_role_name`
    let rust_roles: &[(&str, u32)] = &[
        ("Generic", A11Y_ROLE_GENERIC),
        ("Window", A11Y_ROLE_WINDOW),
        ("Group", A11Y_ROLE_GROUP),
        ("Label", A11Y_ROLE_LABEL),
        ("Button", A11Y_ROLE_BUTTON),
        ("TextInput", A11Y_ROLE_TEXT_INPUT),
        ("MultilineTextInput", A11Y_ROLE_MULTILINE_TEXT_INPUT),
        ("PasswordInput", A11Y_ROLE_PASSWORD_INPUT),
        ("CheckBox", A11Y_ROLE_CHECK_BOX),
        ("Switch", A11Y_ROLE_SWITCH),
        ("RadioButton", A11Y_ROLE_RADIO_BUTTON),
        ("Slider", A11Y_ROLE_SLIDER),
        ("ProgressIndicator", A11Y_ROLE_PROGRESS_INDICATOR),
        ("Heading", A11Y_ROLE_HEADING),
        ("Image", A11Y_ROLE_IMAGE),
        ("Link", A11Y_ROLE_LINK),
        ("List", A11Y_ROLE_LIST),
        ("ListItem", A11Y_ROLE_LIST_ITEM),
        ("Menu", A11Y_ROLE_MENU),
        ("MenuItem", A11Y_ROLE_MENU_ITEM),
        ("TabList", A11Y_ROLE_TAB_LIST),
        ("Tab", A11Y_ROLE_TAB),
        ("TabPanel", A11Y_ROLE_TAB_PANEL),
        ("ScrollView", A11Y_ROLE_SCROLL_VIEW),
        ("Dialog", A11Y_ROLE_DIALOG),
        ("Tooltip", A11Y_ROLE_TOOLTIP),
        ("Status", A11Y_ROLE_STATUS),
        ("Alert", A11Y_ROLE_ALERT),
    ];
    assert_eq!(rust_roles.len(), role_table.len());
    let mut maximum_role = 0u32;
    for &(variant, value) in rust_roles {
        assert_eq!(
            u64::from(value),
            role_table[variant],
            "cuju_platform::A11Y_ROLE_{variant} mismatch vs schema"
        );
        assert_eq!(
            a11y_role_name(value),
            variant,
            "cuju_platform::a11y_role_name({value}) mismatch vs schema"
        );
        maximum_role = maximum_role.max(value);
    }
    assert_eq!(a11y_role_name(maximum_role + 1), "Unknown");
    assert_eq!(a11y_role_name(u32::MAX), "Unknown");

    // 2. All 12 `cuju_platform::A11Y_FLAG_*` constants
    let rust_flags: &[(&str, u32)] = &[
        ("Focusable", A11Y_FLAG_FOCUSABLE),
        ("Clickable", A11Y_FLAG_CLICKABLE),
        ("Disabled", A11Y_FLAG_DISABLED),
        ("ReadOnly", A11Y_FLAG_READ_ONLY),
        ("Hidden", A11Y_FLAG_HIDDEN),
        ("Checked", A11Y_FLAG_CHECKED),
        ("Mixed", A11Y_FLAG_MIXED),
        ("Selected", A11Y_FLAG_SELECTED),
        ("Expanded", A11Y_FLAG_EXPANDED),
        ("Modal", A11Y_FLAG_MODAL),
        ("Required", A11Y_FLAG_REQUIRED),
        ("ContextMenu", A11Y_FLAG_CONTEXT_MENU),
    ];
    assert_eq!(rust_flags.len(), flag_table.len());
    for &(variant, value) in rust_flags {
        assert_eq!(
            u64::from(value),
            flag_table[variant],
            "cuju_platform::A11Y_FLAG_{variant} mismatch vs schema"
        );
    }

    // 3. All 10 `cuju_platform::A11Y_ACTION_*` constants
    let rust_actions: &[(&str, u32)] = &[
        ("Click", A11Y_ACTION_CLICK),
        ("Focus", A11Y_ACTION_FOCUS),
        ("Blur", A11Y_ACTION_BLUR),
        ("SetValue", A11Y_ACTION_SET_VALUE),
        ("Increment", A11Y_ACTION_INCREMENT),
        ("Decrement", A11Y_ACTION_DECREMENT),
        ("Expand", A11Y_ACTION_EXPAND),
        ("Collapse", A11Y_ACTION_COLLAPSE),
        ("ScrollIntoView", A11Y_ACTION_SCROLL_INTO_VIEW),
        ("ShowContextMenu", A11Y_ACTION_SHOW_CONTEXT_MENU),
    ];
    assert_eq!(rust_actions.len(), action_table.len());
    for &(variant, value) in rust_actions {
        assert_eq!(
            u64::from(value),
            action_table[variant],
            "cuju_platform::A11Y_ACTION_{variant} mismatch vs schema"
        );
    }

    // Bidirectional Rust source check on `native/cuju-platform/src/protocol/a11y.rs`
    let a11y_rust_consts =
        parse_rust_consts(&read_repo_file("native/cuju-platform/src/protocol/a11y.rs"));
    assert_prefixed_const_map_parity(
        &a11y_rust_consts,
        &role_table,
        "A11Y_ROLE_",
        None,
        &[],
        "native/cuju-platform/src/protocol/a11y.rs A11Y_ROLE_*",
    );
    assert_prefixed_const_map_parity(
        &a11y_rust_consts,
        &flag_table,
        "A11Y_FLAG_",
        None,
        &[],
        "native/cuju-platform/src/protocol/a11y.rs A11Y_FLAG_*",
    );
    assert_prefixed_const_map_parity(
        &a11y_rust_consts,
        &action_table,
        "A11Y_ACTION_",
        None,
        &[],
        "native/cuju-platform/src/protocol/a11y.rs A11Y_ACTION_*",
    );

    // 4. Clever inspector `inA11yRoleName` (`native/cuju-testing/clever/src/inspector/a11y.clvr`)
    let inspector_a11y_clever =
        read_repo_file("native/cuju-testing/clever/src/inspector/a11y.clvr");
    let (clever_role_names, clever_fallback) =
        parse_clever_when_u32_to_string_arms(&inspector_a11y_clever, "inA11yRoleName");
    assert_eq!(clever_fallback.as_deref(), Some("Unknown"));
    let expected_code_to_name: BTreeMap<u64, String> = role_table
        .iter()
        .map(|(name, &code)| (code, name.clone()))
        .collect();
    assert_eq!(
        clever_role_names, expected_code_to_name,
        "native/cuju-testing/clever/src/inspector/a11y.clvr inA11yRoleName mismatch vs schema"
    );

    // 5. Clever UI query `UI_INTERACTIVE_FLAGS_MASK` (`native/cuju-testing/clever/src/ui_dsl/query.clvr`)
    let query_consts = parse_clever_consts(&read_repo_file(
        "native/cuju-testing/clever/src/ui_dsl/query.clvr",
    ));
    let expected_interactive_mask = flag_table["Focusable"] | flag_table["Clickable"];
    assert_eq!(
        query_consts["UI_INTERACTIVE_FLAGS_MASK"], expected_interactive_mask,
        "native/cuju-testing/clever/src/ui_dsl/query.clvr UI_INTERACTIVE_FLAGS_MASK != Focusable | Clickable"
    );
    assert_eq!(
        u64::from(A11Y_FLAG_FOCUSABLE | A11Y_FLAG_CLICKABLE),
        expected_interactive_mask
    );
}

// =============================================================================
// 9. X10 — PathFillRule & LayerComposite Flags (Clever, Rust, WGSL, Web)
// =============================================================================

fn parse_wgsl_u32_consts(source: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some(rest) = code.strip_prefix("const ") else {
            continue;
        };
        let Some((left, right)) = rest.split_once('=') else {
            continue;
        };
        let name = left.split(':').next().unwrap_or("").trim();
        let value_raw = right
            .trim()
            .trim_end_matches(';')
            .trim()
            .trim_end_matches('u');
        if !name.is_empty()
            && (value_raw.starts_with("0x")
                || value_raw.starts_with("0X")
                || value_raw.chars().next().is_some_and(|c| c.is_ascii_digit()))
            && !value_raw.contains('.')
        {
            map.insert(name.to_owned(), parse_u64_literal(value_raw));
        }
    }
    map
}

#[test]
fn protocol_schema_matches_path_fill_rules_and_layer_flags_across_all_languages() {
    let schema = Schema::load();
    let path_fill_rules = schema.int_table("enums.path_fill_rule");
    let layer_flags = schema.int_table("enums.layer_flag");

    // 1. Clever core `src/core/render/path/types.clvr` (`enum PathFillRule`)
    let path_types_clever = read_repo_file("src/core/render/path/types.clvr");
    assert_eq!(
        parse_clever_enum(&path_types_clever, "PathFillRule"),
        path_fill_rules,
        "src/core/render/path/types.clvr PathFillRule mismatch vs schema"
    );

    // 2. Rust `cuju_platform` constants & `LayerComposite::{SHAPE_FLAG, BACKDROP_FLAG}`
    assert_eq!(
        u64::from(PATH_FILL_RULE_NONZERO),
        path_fill_rules["NonZero"]
    );
    assert_eq!(
        u64::from(PATH_FILL_RULE_EVEN_ODD),
        path_fill_rules["EvenOdd"]
    );
    assert_eq!(path_fill_rules.len(), 2);
    let primitives_consts = parse_rust_consts(&read_repo_file(
        "native/cuju-platform/src/scene/primitives.rs",
    ));
    assert_exact_prefix(
        &primitives_consts,
        "PATH_FILL_RULE_",
        &[
            ("PATH_FILL_RULE_NONZERO", path_fill_rules["NonZero"]),
            ("PATH_FILL_RULE_EVEN_ODD", path_fill_rules["EvenOdd"]),
        ],
        "native/cuju-platform/src/scene/primitives.rs PATH_FILL_RULE_*",
    );
    assert_eq!(u64::from(LayerComposite::SHAPE_FLAG), layer_flags["Shape"]);
    assert_eq!(
        u64::from(LayerComposite::BACKDROP_FLAG),
        layer_flags["Backdrop"]
    );
    assert_eq!(layer_flags.len(), 2);

    // 3. Clever Vulkan `native/cuju-vulkan/clever/src/batch.clvr`
    let vulkan_batch_consts =
        parse_clever_consts(&read_repo_file("native/cuju-vulkan/clever/src/batch.clvr"));
    assert_eq!(
        vulkan_batch_consts["PATH_FILL_RULE_EVEN_ODD"],
        path_fill_rules["EvenOdd"]
    );
    assert_eq!(
        vulkan_batch_consts["LAYER_BACKDROP_FLAG"],
        layer_flags["Backdrop"]
    );

    // 4. Clever software renderer (`path.clvr` & `damage.clvr`)
    let software_path_consts = parse_clever_consts(&read_repo_file(
        "native/cuju-testing/clever/src/software_renderer/path.clvr",
    ));
    assert_eq!(
        software_path_consts["PATH_FILL_RULE_EVEN_ODD_FLAG"],
        path_fill_rules["EvenOdd"]
    );
    let software_damage_consts = parse_clever_consts(&read_repo_file(
        "native/cuju-testing/clever/src/software_renderer/damage.clvr",
    ));
    assert_eq!(
        software_damage_consts["LAYER_SHAPE_FLAG"],
        layer_flags["Shape"]
    );
    assert_eq!(
        software_damage_consts["LAYER_BACKDROP_FLAG"],
        layer_flags["Backdrop"]
    );

    // 5. Web JS `web/src/protocol/constants.js` & TS `web/types/cuju-web.d.ts`
    let js_constants = parse_js_constants(&read_repo_file("web/src/protocol/constants.js"));
    let ts_constants = parse_ts_numeric_constants(&read_repo_file("web/types/cuju-web.d.ts"));
    let expected_path_fill_rules = [
        ("PATH_FILL_RULE_NONZERO", path_fill_rules["NonZero"]),
        ("PATH_FILL_RULE_EVEN_ODD", path_fill_rules["EvenOdd"]),
    ];
    assert_exact_prefix(
        &js_constants,
        "PATH_FILL_RULE_",
        &expected_path_fill_rules,
        "web/src/protocol/constants.js PATH_FILL_RULE_*",
    );
    assert_exact_prefix(
        &ts_constants,
        "PATH_FILL_RULE_",
        &expected_path_fill_rules,
        "web/types/cuju-web.d.ts PATH_FILL_RULE_*",
    );

    // 6. WGSL `shaders/wgsl/cuju.wgsl` (`LAYER_FLAG_SHAPE`, `LAYER_FLAG_BACKDROP`)
    let wgsl_source = read_repo_file("shaders/wgsl/cuju.wgsl");
    let wgsl_consts = parse_wgsl_u32_consts(&wgsl_source);
    assert_prefixed_const_map_parity(
        &wgsl_consts,
        &layer_flags,
        "LAYER_FLAG_",
        None,
        &[],
        "shaders/wgsl/cuju.wgsl LAYER_FLAG_*",
    );
    assert!(
        wgsl_source.contains("composite.flags & LAYER_FLAG_SHAPE"),
        "shaders/wgsl/cuju.wgsl must mask composite.flags with LAYER_FLAG_SHAPE"
    );
    assert!(
        wgsl_source.contains("composite.flags & LAYER_FLAG_BACKDROP"),
        "shaders/wgsl/cuju.wgsl must mask composite.flags with LAYER_FLAG_BACKDROP"
    );
    assert!(
        !wgsl_source.contains("composite.flags & 1u")
            && !wgsl_source.contains("composite.flags & 2u"),
        "shaders/wgsl/cuju.wgsl must not use bare 1u/2u literals for composite.flags"
    );
}

// =============================================================================
// 10. X11 — OpenPopup Placement & PlaceTextField Flags (Clever, Rust, Web)
// =============================================================================

#[test]
fn protocol_schema_matches_popup_placement_and_text_field_flags_across_all_languages() {
    let schema = Schema::load();
    let popup_sides = schema.int_table("enums.popup_side");
    let popup_alignments = schema.int_table("enums.popup_alignment");
    let popup_flags = schema.int_table("enums.popup_flag");
    let popup_adjustments = schema.int_table("enums.popup_adjustment");
    let text_field_flags = schema.int_table("enums.text_field_flag");

    // 1. Clever canonical protocol definitions (`src/core/protocol/{platform,paint}.clvr`)
    let platform_clever = read_repo_file("src/core/protocol/platform.clvr");
    assert_eq!(
        parse_clever_enum(&platform_clever, "PopupPlacement"),
        popup_sides,
        "src/core/protocol/platform.clvr PopupPlacement mismatch vs schema"
    );
    let platform_clever_consts = parse_clever_consts(&platform_clever);
    assert_prefixed_const_map_parity(
        &platform_clever_consts,
        &popup_flags,
        "POPUP_FLAG_",
        None,
        &[],
        "src/core/protocol/platform.clvr POPUP_FLAG_*",
    );

    // Headless `OverlaySide` emits its discriminant directly into `PlatformCmd.OpenPopup.placement`
    let overlay_sides = parse_clever_enum(
        &read_repo_file("src/headless/primitives/overlay_placement.clvr"),
        "OverlaySide",
    );
    assert_eq!(overlay_sides.len(), popup_sides.len());
    assert_eq!(overlay_sides["Bottom"], popup_sides["Below"]);
    assert_eq!(overlay_sides["Top"], popup_sides["Above"]);
    assert_eq!(overlay_sides["Left"], popup_sides["Left"]);
    assert_eq!(overlay_sides["Right"], popup_sides["Right"]);

    let paint_clever_consts = parse_clever_consts(&read_repo_file("src/core/protocol/paint.clvr"));
    assert_prefixed_const_map_parity(
        &paint_clever_consts,
        &text_field_flags,
        "TEXT_FIELD_FLAG_",
        None,
        &[],
        "src/core/protocol/paint.clvr TEXT_FIELD_FLAG_*",
    );

    // 2. Rust `cuju_platform` live constants, enums & bitflags
    assert_eq!(u64::from(PopupSide::Below.as_u32()), popup_sides["Below"]);
    assert_eq!(u64::from(PopupSide::Above.as_u32()), popup_sides["Above"]);
    assert_eq!(u64::from(PopupSide::Left.as_u32()), popup_sides["Left"]);
    assert_eq!(u64::from(PopupSide::Right.as_u32()), popup_sides["Right"]);
    assert_eq!(
        u64::from(PopupAlignment::Leading.as_u32()),
        popup_alignments["Leading"]
    );
    assert_eq!(
        u64::from(PopupAlignment::Center.as_u32()),
        popup_alignments["Center"]
    );
    assert_eq!(
        u64::from(PopupAlignment::Trailing.as_u32()),
        popup_alignments["Trailing"]
    );
    assert_eq!(
        u64::from(PopupAdjustments::FLIP.bits()),
        popup_adjustments["Flip"]
    );
    assert_eq!(
        u64::from(PopupAdjustments::SLIDE.bits()),
        popup_adjustments["Slide"]
    );
    assert_eq!(
        u64::from(PopupAdjustments::SHRINK.bits()),
        popup_adjustments["Shrink"]
    );
    assert_eq!(popup_adjustments.len(), 3);
    assert_eq!(
        u64::from(PopupAdjustments::ALL.bits()),
        popup_adjustments["Flip"] | popup_adjustments["Slide"] | popup_adjustments["Shrink"]
    );

    assert_eq!(
        u64::from(POPUP_FLAG_LIGHT_DISMISS),
        popup_flags["LightDismiss"]
    );
    assert_eq!(u64::from(POPUP_FLAG_OPAQUE), popup_flags["Opaque"]);
    assert_eq!(popup_flags.len(), 2);

    // Verify packed `OpenPopup.placement` bitfield fields are pairwise disjoint
    let side_bits = POPUP_PLACEMENT_SIDE_MASK;
    let align_bits = POPUP_PLACEMENT_ALIGN_MASK << POPUP_PLACEMENT_ALIGN_SHIFT;
    let flag_bits = POPUP_FLAG_LIGHT_DISMISS | POPUP_FLAG_OPAQUE;
    let adj_bits = POPUP_PLACEMENT_ADJUSTMENTS_MASK << POPUP_PLACEMENT_ADJUSTMENTS_SHIFT;
    assert_eq!(side_bits & align_bits, 0);
    assert_eq!((side_bits | align_bits) & flag_bits, 0);
    assert_eq!((side_bits | align_bits | flag_bits) & adj_bits, 0);

    let types_rust_consts = parse_rust_consts(&read_repo_file("native/cuju-platform/src/types.rs"));
    assert_prefixed_const_map_parity(
        &types_rust_consts,
        &popup_flags,
        "POPUP_FLAG_",
        None,
        &[],
        "native/cuju-platform/src/types.rs POPUP_FLAG_*",
    );

    let rust_text_field_flags: &[(&str, u32)] = &[
        ("Multiline", TEXT_FIELD_FLAG_MULTILINE),
        ("Password", TEXT_FIELD_FLAG_PASSWORD),
        ("ReadOnly", TEXT_FIELD_FLAG_READ_ONLY),
        ("Disabled", TEXT_FIELD_FLAG_DISABLED),
        ("Focused", TEXT_FIELD_FLAG_FOCUSED),
    ];
    assert_eq!(rust_text_field_flags.len(), text_field_flags.len());
    for &(variant, value) in rust_text_field_flags {
        assert_eq!(
            u64::from(value),
            text_field_flags[variant],
            "cuju_platform::TEXT_FIELD_FLAG_{variant} mismatch vs schema"
        );
    }
    let paint_rust_consts = parse_rust_consts(&read_repo_file(
        "native/cuju-platform/src/protocol/paint.rs",
    ));
    assert_prefixed_const_map_parity(
        &paint_rust_consts,
        &text_field_flags,
        "TEXT_FIELD_FLAG_",
        None,
        &[],
        "native/cuju-platform/src/protocol/paint.rs TEXT_FIELD_FLAG_*",
    );

    // 3. Web JS `web/src/protocol/constants.js` & TS `web/types/cuju-web.d.ts`
    let js_constants = parse_js_constants(&read_repo_file("web/src/protocol/constants.js"));
    let ts_constants = parse_ts_numeric_constants(&read_repo_file("web/types/cuju-web.d.ts"));

    assert_prefixed_const_map_parity(
        &js_constants,
        &popup_sides,
        "POPUP_PLACE_",
        None,
        &[],
        "web/src/protocol/constants.js POPUP_PLACE_*",
    );
    assert_prefixed_const_map_parity(
        &ts_constants,
        &popup_sides,
        "POPUP_PLACE_",
        None,
        &[],
        "web/types/cuju-web.d.ts POPUP_PLACE_*",
    );
    assert_prefixed_const_map_parity(
        &js_constants,
        &popup_flags,
        "POPUP_FLAG_",
        None,
        &[],
        "web/src/protocol/constants.js POPUP_FLAG_*",
    );
    assert_prefixed_const_map_parity(
        &ts_constants,
        &popup_flags,
        "POPUP_FLAG_",
        None,
        &[],
        "web/types/cuju-web.d.ts POPUP_FLAG_*",
    );
    assert_prefixed_const_map_parity(
        &js_constants,
        &text_field_flags,
        "TEXT_FIELD_FLAG_",
        None,
        &[],
        "web/src/protocol/constants.js TEXT_FIELD_FLAG_*",
    );
    assert_prefixed_const_map_parity(
        &ts_constants,
        &text_field_flags,
        "TEXT_FIELD_FLAG_",
        None,
        &[],
        "web/types/cuju-web.d.ts TEXT_FIELD_FLAG_*",
    );
}

// =============================================================================
// 11. Software Renderer Clever POD Strides & Clever Const Parser Hardening
// =============================================================================

#[test]
fn protocol_schema_matches_software_renderer_pod_strides_and_const_parser_modifiers() {
    let schema = Schema::load();

    // Every wire POD u32-word stride in `native/cuju-testing/clever/src/software_renderer/*.clvr`
    // must equal `schema.layout(section).size / 4`.
    let stride_checks = [
        (
            "native/cuju-testing/clever/src/software_renderer/geometry.clvr",
            "CLIP_STRIDE",
            "gpu_primitives.ClipRect",
        ),
        (
            "native/cuju-testing/clever/src/software_renderer/quad.clvr",
            "QUAD_STRIDE",
            "gpu_primitives.Quad",
        ),
        (
            "native/cuju-testing/clever/src/software_renderer/shadow.clvr",
            "SHADOW_STRIDE",
            "gpu_primitives.Shadow",
        ),
        (
            "native/cuju-testing/clever/src/software_renderer/underline.clvr",
            "UNDERLINE_STRIDE",
            "gpu_primitives.Underline",
        ),
        (
            "native/cuju-testing/clever/src/software_renderer/sprite.clvr",
            "MONO_SPRITE_STRIDE",
            "gpu_primitives.MonoSprite",
        ),
        (
            "native/cuju-testing/clever/src/software_renderer/sprite.clvr",
            "POLY_SPRITE_STRIDE",
            "gpu_primitives.PolySprite",
        ),
        (
            "native/cuju-testing/clever/src/software_renderer/damage.clvr",
            "LAYER_COMPOSITE_STRIDE",
            "gpu_primitives.LayerComposite",
        ),
        (
            "native/cuju-testing/clever/src/software_renderer/damage.clvr",
            "DAMAGE_RECT_STRIDE",
            "scene_records.DamageRect",
        ),
        (
            "native/cuju-testing/clever/src/software_renderer/path.clvr",
            "WIRE_PATH_FILL_STRIDE",
            "scene_records.PathFill",
        ),
        (
            "native/cuju-testing/clever/src/software_renderer/path.clvr",
            "GPU_PATH_FILL_STRIDE",
            "gpu_primitives.GpuPathFill",
        ),
        (
            "native/cuju-testing/clever/src/software_renderer/scene.clvr",
            "PATH_VERTEX_STRIDE",
            "scene_records.PathVertex",
        ),
    ];

    for (file_path, constant_name, schema_section) in stride_checks {
        let specification = schema.layout(schema_section);
        assert_eq!(
            specification.size % 4,
            0,
            "[{schema_section}] byte size must be a multiple of 4"
        );
        let expected_words = (specification.size / 4) as u64;
        let clever_consts = parse_clever_consts(&read_repo_file(file_path));
        let actual_words = clever_consts
            .get(constant_name)
            .unwrap_or_else(|| panic!("{file_path}: missing constant `{constant_name}`"));
        assert_eq!(
            *actual_words, expected_words,
            "{file_path}: `{constant_name}` ({actual_words} words) != [{schema_section}] ({expected_words} words)"
        );
    }

    // Verify `parse_clever_consts` strips arbitrary modifier combinations including
    // `public`, `transparent`, `inline`, and `comptime`
    let synthetic_source = "\
        const A: U32 = 1u32\n\
        private const B: U32 = 2u32\n\
        internal const C: U32 = 3u32\n\
        transparent const D: U32 = 4u32\n\
        export const E: U32 = 5u32\n\
        private transparent const F: U32 = 6u32\n\
        internal transparent const G: U32 = 7u32\n\
        public const H: U32 = 8u32\n\
        inline const I: U32 = 9u32\n\
        comptime const J: U32 = 10u32\n\
        public inline comptime const K: U32 = 11u32\n\
    ";
    let parsed = parse_clever_consts(synthetic_source);
    assert_eq!(parsed.len(), 11);
    assert_eq!(parsed["A"], 1);
    assert_eq!(parsed["B"], 2);
    assert_eq!(parsed["C"], 3);
    assert_eq!(parsed["D"], 4);
    assert_eq!(parsed["E"], 5);
    assert_eq!(parsed["F"], 6);
    assert_eq!(parsed["G"], 7);
    assert_eq!(parsed["H"], 8);
    assert_eq!(parsed["I"], 9);
    assert_eq!(parsed["J"], 10);
    assert_eq!(parsed["K"], 11);
}

// =============================================================================
// 12. X12–X16 — ImageDecodeKind, OpenPopup Bitfield, NativeTextEventKind,
//     CJNT System Notifications, and DrawGlyphSpan Flags/FontIds
// =============================================================================

#[test]
fn protocol_schema_matches_image_decode_kind_across_all_languages() {
    let schema = Schema::load();
    let image_decode_kinds = schema.int_table("enums.image_decode_kind");

    // 1. Clever `src/core/protocol/platform.clvr` (`enum ImageDecodeKind`)
    let platform_clever = read_repo_file("src/core/protocol/platform.clvr");
    assert_eq!(
        parse_clever_enum(&platform_clever, "ImageDecodeKind"),
        image_decode_kinds,
        "src/core/protocol/platform.clvr ImageDecodeKind mismatch vs schema"
    );

    // 2. Rust `cuju_platform::{ImageDecodeKind, IMAGE_DECODE_KIND_*}`
    let rust_kinds = [
        ("Auto", ImageDecodeKind::Auto, IMAGE_DECODE_KIND_AUTO),
        ("Svg", ImageDecodeKind::Svg, IMAGE_DECODE_KIND_SVG),
        ("Raster", ImageDecodeKind::Raster, IMAGE_DECODE_KIND_RASTER),
    ];
    assert_eq!(rust_kinds.len(), image_decode_kinds.len());
    for (variant, enum_value, const_value) in rust_kinds {
        let expected = image_decode_kinds[variant];
        assert_eq!(u64::from(enum_value.as_u32()), expected);
        assert_eq!(u64::from(const_value), expected);
        assert_eq!(ImageDecodeKind::from_u32(const_value), Some(enum_value));
    }
    assert_eq!(ImageDecodeKind::from_u32(u32::MAX), None);

    let platform_cmd_rust_consts = parse_rust_consts(&read_repo_file(
        "native/cuju-platform/src/protocol/platform_cmd.rs",
    ));
    assert_prefixed_const_map_parity(
        &platform_cmd_rust_consts,
        &image_decode_kinds,
        "IMAGE_DECODE_KIND_",
        None,
        &[],
        "native/cuju-platform/src/protocol/platform_cmd.rs IMAGE_DECODE_KIND_*",
    );

    // 3. Web JS `web/src/protocol/constants.js` & TS `web/types/cuju-web.d.ts`
    let js_constants = parse_js_constants(&read_repo_file("web/src/protocol/constants.js"));
    let ts_constants = parse_ts_numeric_constants(&read_repo_file("web/types/cuju-web.d.ts"));
    assert_prefixed_const_map_parity(
        &js_constants,
        &image_decode_kinds,
        "IMAGE_DECODE_KIND_",
        None,
        &[],
        "web/src/protocol/constants.js IMAGE_DECODE_KIND_*",
    );
    assert_prefixed_const_map_parity(
        &ts_constants,
        &image_decode_kinds,
        "IMAGE_DECODE_KIND_",
        None,
        &[],
        "web/types/cuju-web.d.ts IMAGE_DECODE_KIND_*",
    );

    // Guard against re-introducing the Native<->Web SVG/Raster inversion in `platform_cmds.js`
    let web_platform_cmds = read_repo_file("web/src/web_platform/platform_cmds.js");
    assert!(
        web_platform_cmds.contains("command.kind === IMAGE_DECODE_KIND_SVG"),
        "web/src/web_platform/platform_cmds.js must check IMAGE_DECODE_KIND_SVG for SVG MIME type"
    );
    assert!(
        !web_platform_cmds.contains("command.kind === 2"),
        "web/src/web_platform/platform_cmds.js must not map kind=2 (Raster) to image/svg+xml"
    );
}

#[test]
fn protocol_schema_matches_popup_placement_bitfield_across_rust_and_web() {
    let schema = Schema::load();
    let expected_bits = [
        (
            "POPUP_PLACEMENT_SIDE_MASK",
            schema.int("popup_placement_bits", "side_mask"),
            u64::from(POPUP_PLACEMENT_SIDE_MASK),
        ),
        (
            "POPUP_PLACEMENT_ALIGN_SHIFT",
            schema.int("popup_placement_bits", "align_shift"),
            u64::from(POPUP_PLACEMENT_ALIGN_SHIFT),
        ),
        (
            "POPUP_PLACEMENT_ALIGN_MASK",
            schema.int("popup_placement_bits", "align_mask"),
            u64::from(POPUP_PLACEMENT_ALIGN_MASK),
        ),
        (
            "POPUP_PLACEMENT_ADJUSTMENTS_SHIFT",
            schema.int("popup_placement_bits", "adjustments_shift"),
            u64::from(POPUP_PLACEMENT_ADJUSTMENTS_SHIFT),
        ),
        (
            "POPUP_PLACEMENT_ADJUSTMENTS_MASK",
            schema.int("popup_placement_bits", "adjustments_mask"),
            u64::from(POPUP_PLACEMENT_ADJUSTMENTS_MASK),
        ),
    ];
    assert_eq!(
        schema.section("popup_placement_bits").len(),
        expected_bits.len()
    );
    for (name, schema_value, rust_value) in expected_bits {
        assert_eq!(
            rust_value, schema_value,
            "cuju_platform::{name} ({rust_value}) != schema ({schema_value})"
        );
    }

    let expected_pairs: Vec<(&str, u64)> = expected_bits
        .iter()
        .map(|&(name, value, _)| (name, value))
        .collect();

    let types_rust_consts = parse_rust_consts(&read_repo_file("native/cuju-platform/src/types.rs"));
    assert_exact_prefix(
        &types_rust_consts,
        "POPUP_PLACEMENT_",
        &expected_pairs,
        "native/cuju-platform/src/types.rs POPUP_PLACEMENT_*",
    );

    let js_constants = parse_js_constants(&read_repo_file("web/src/protocol/constants.js"));
    let ts_constants = parse_ts_numeric_constants(&read_repo_file("web/types/cuju-web.d.ts"));
    assert_exact_prefix(
        &js_constants,
        "POPUP_PLACEMENT_",
        &expected_pairs,
        "web/src/protocol/constants.js POPUP_PLACEMENT_*",
    );
    assert_exact_prefix(
        &ts_constants,
        "POPUP_PLACEMENT_",
        &expected_pairs,
        "web/types/cuju-web.d.ts POPUP_PLACEMENT_*",
    );

    let web_popups = read_repo_file("web/src/web_platform/popups.js");
    assert!(
        web_popups.contains("placement & POPUP_PLACEMENT_SIDE_MASK"),
        "web/src/web_platform/popups.js must mask side with POPUP_PLACEMENT_SIDE_MASK"
    );
    assert!(
        !web_popups.contains("placement & 0x0f"),
        "web/src/web_platform/popups.js must not mask placement with 0x0f (corrupts alignment bits)"
    );
}

#[test]
fn protocol_schema_matches_native_text_event_kinds_across_all_languages() {
    let schema = Schema::load();
    let event_kinds = schema.int_table("enums.native_text_event_kind");

    // 1. Rust live `cuju_platform::NATIVE_TEXT_EVENT_*` & source check
    let rust_kinds = [
        ("Replace", NATIVE_TEXT_EVENT_REPLACE),
        ("Selection", NATIVE_TEXT_EVENT_SELECTION),
        ("Focus", NATIVE_TEXT_EVENT_FOCUS),
        ("Blur", NATIVE_TEXT_EVENT_BLUR),
    ];
    assert_eq!(rust_kinds.len(), event_kinds.len());
    for (variant, value) in rust_kinds {
        assert_eq!(
            u64::from(value),
            event_kinds[variant],
            "cuju_platform::NATIVE_TEXT_EVENT_{variant} mismatch vs schema"
        );
    }
    let input_rust_consts = parse_rust_consts(&read_repo_file(
        "native/cuju-platform/src/protocol/input.rs",
    ));
    assert_prefixed_const_map_parity(
        &input_rust_consts,
        &event_kinds,
        "NATIVE_TEXT_EVENT_",
        None,
        &[],
        "native/cuju-platform/src/protocol/input.rs NATIVE_TEXT_EVENT_*",
    );

    // 2. Clever `src/core/protocol/input.clvr` (`enum NativeTextEventKind`)
    assert_eq!(
        parse_clever_enum(
            &read_repo_file("src/core/protocol/input.clvr"),
            "NativeTextEventKind"
        ),
        event_kinds,
        "src/core/protocol/input.clvr NativeTextEventKind mismatch vs schema"
    );

    // 3. Web JS & TS `NATIVE_TEXT_EVENT_*`
    let js_constants = parse_js_constants(&read_repo_file("web/src/protocol/constants.js"));
    let ts_constants = parse_ts_numeric_constants(&read_repo_file("web/types/cuju-web.d.ts"));
    assert_prefixed_const_map_parity(
        &js_constants,
        &event_kinds,
        "NATIVE_TEXT_EVENT_",
        None,
        &[],
        "web/src/protocol/constants.js NATIVE_TEXT_EVENT_*",
    );
    assert_prefixed_const_map_parity(
        &ts_constants,
        &event_kinds,
        "NATIVE_TEXT_EVENT_",
        None,
        &[],
        "web/types/cuju-web.d.ts NATIVE_TEXT_EVENT_*",
    );

    // 4. Clever headless testing `native/cuju-testing/clever/src/headless/text_field.clvr` (`TF_EVENT_*`)
    let headless_tf_consts = parse_clever_consts(&read_repo_file(
        "native/cuju-testing/clever/src/headless/text_field.clvr",
    ));
    assert_exact_prefix(
        &headless_tf_consts,
        "TF_EVENT_",
        &[
            ("TF_EVENT_TEXT_CHANGE", event_kinds["Replace"]),
            ("TF_EVENT_SELECTION_CHANGE", event_kinds["Selection"]),
            ("TF_EVENT_FOCUS", event_kinds["Focus"]),
            ("TF_EVENT_BLUR", event_kinds["Blur"]),
        ],
        "native/cuju-testing/clever/src/headless/text_field.clvr TF_EVENT_*",
    );
}

#[test]
fn protocol_schema_matches_notification_wire_across_clever_and_rust() {
    let schema = Schema::load();
    let expected_magic = schema.int("notification_wire", "magic");
    let expected_version = schema.int("notification_wire", "version");
    let expected_max_actions = schema.int("notification_wire", "max_actions");
    let cmd_kinds = schema.int_table("enums.notification_cmd_kind");
    let urgencies = schema.int_table("enums.notification_urgency");
    let event_kinds = schema.int_table("enums.notification_event_kind");

    // 1. Clever `src/app/desktop/wire.clvr` & `src/app/desktop/notification.clvr`
    let desktop_wire_consts = parse_clever_consts(&read_repo_file("src/app/desktop/wire.clvr"));
    assert_eq!(desktop_wire_consts["DESKTOP_NOTIF_MAGIC"], expected_magic);
    assert_eq!(
        desktop_wire_consts["DESKTOP_WIRE_VERSION"],
        expected_version
    );
    assert_eq!(
        desktop_wire_consts["DESKTOP_MAX_ITEMS"],
        expected_max_actions
    );

    let notification_clever = read_repo_file("src/app/desktop/notification.clvr");
    assert_eq!(
        parse_clever_enum(&notification_clever, "SystemNotificationCmdKind"),
        cmd_kinds,
        "src/app/desktop/notification.clvr SystemNotificationCmdKind mismatch vs schema"
    );
    assert_eq!(
        parse_clever_enum(&notification_clever, "NotificationUrgency"),
        urgencies,
        "src/app/desktop/notification.clvr NotificationUrgency mismatch vs schema"
    );
    assert_eq!(
        parse_clever_enum(&notification_clever, "NotificationEventKind"),
        event_kinds,
        "src/app/desktop/notification.clvr NotificationEventKind mismatch vs schema"
    );

    // 2. Rust `cuju_platform` live constants, enums & codec wire bytes
    assert_eq!(u64::from(NOTIFICATION_WIRE_MAGIC), expected_magic);
    assert_eq!(u64::from(NOTIFICATION_WIRE_VERSION), expected_version);
    assert_eq!(u64::from(NOTIFICATION_MAX_ACTIONS), expected_max_actions);
    assert_eq!(u64::from(NOTIFICATION_CMD_POST), cmd_kinds["Post"]);
    assert_eq!(u64::from(NOTIFICATION_CMD_WITHDRAW), cmd_kinds["Withdraw"]);
    assert_eq!(cmd_kinds.len(), 2);

    let rust_urgencies = [
        ("Low", NotificationUrgency::Low),
        ("Normal", NotificationUrgency::Normal),
        ("Critical", NotificationUrgency::Critical),
    ];
    assert_eq!(rust_urgencies.len(), urgencies.len());
    for (variant, urgency) in rust_urgencies {
        let expected = urgencies[variant];
        assert_eq!(u64::from(urgency.as_u8()), expected);
        assert_eq!(NotificationUrgency::from_u8(expected as u8), Some(urgency));
    }
    assert_eq!(NotificationUrgency::from_u8(u8::MAX), None);

    let rust_events = [
        (
            "Shown",
            NOTIFICATION_EVENT_SHOWN,
            NotificationChange::Shown { interactive: true },
        ),
        (
            "Activated",
            NOTIFICATION_EVENT_ACTIVATED,
            NotificationChange::Activated,
        ),
        (
            "ActionClicked",
            NOTIFICATION_EVENT_ACTION_CLICKED,
            NotificationChange::ActionClicked {
                action_id: String::from("reply"),
            },
        ),
        (
            "Dismissed",
            NOTIFICATION_EVENT_DISMISSED,
            NotificationChange::Dismissed,
        ),
        (
            "Withdrawn",
            NOTIFICATION_EVENT_WITHDRAWN,
            NotificationChange::Withdrawn,
        ),
        (
            "Expired",
            NOTIFICATION_EVENT_EXPIRED,
            NotificationChange::Expired,
        ),
        ("Lost", NOTIFICATION_EVENT_LOST, NotificationChange::Lost),
    ];
    assert_eq!(rust_events.len(), event_kinds.len());
    for (variant, const_value, change) in &rust_events {
        let expected = event_kinds[*variant];
        assert_eq!(u64::from(*const_value), expected);
        assert_eq!(u64::from(change.wire_code()), expected);
        let wire = encode_effect_event_batch(&[EffectEvent::Notification {
            task_id: 99,
            change: change.clone(),
        }]);
        let decoded = decode_effect_event_batch(&wire).expect("decode notification event");
        assert_eq!(
            decoded,
            vec![EffectEvent::Notification {
                task_id: 99,
                change: change.clone(),
            }]
        );
    }

    // Live CJNT payload header & cmd opcode verification through `encode_effect_batch`
    let post_batch = encode_effect_batch(&[EffectCmd::Notification {
        task_id: 1,
        command: NotificationCmd::Show {
            notification_id: 42,
            specification: NotificationSpec {
                title: String::from("Hi"),
                urgency: NotificationUrgency::Critical,
                ..NotificationSpec::default()
            },
        },
    }]);
    let decoded_post = decode_effect_batch(&post_batch).expect("decode post notification batch");
    assert_eq!(decoded_post.len(), 1);
    // CJEF header (16 bytes) + record header (op:1 + flags:1 + task_id:8 + payload_len:4 = 14) + payload_bytes_len (4)
    let payload_offset = EFFECT_WIRE_HEADER_BYTES + EFFECT_MIN_RECORD_BYTES + 4;
    let payload_magic = u32::from_le_bytes(
        post_batch[payload_offset..payload_offset + 4]
            .try_into()
            .expect("4-byte magic"),
    );
    let payload_version = u32::from_le_bytes(
        post_batch[payload_offset + 4..payload_offset + 8]
            .try_into()
            .expect("4-byte version"),
    );
    assert_eq!(u64::from(payload_magic), expected_magic);
    assert_eq!(u64::from(payload_version), expected_version);
    assert_eq!(u64::from(post_batch[payload_offset + 8]), cmd_kinds["Post"]);

    let notification_rust_consts = parse_rust_consts(&read_repo_file(
        "native/cuju-platform/src/effect/notification.rs",
    ));
    assert_prefixed_const_map_parity(
        &notification_rust_consts,
        &cmd_kinds,
        "NOTIFICATION_CMD_",
        None,
        &[],
        "native/cuju-platform/src/effect/notification.rs NOTIFICATION_CMD_*",
    );
    assert_prefixed_const_map_parity(
        &notification_rust_consts,
        &event_kinds,
        "NOTIFICATION_EVENT_",
        None,
        &[],
        "native/cuju-platform/src/effect/notification.rs NOTIFICATION_EVENT_*",
    );
}

#[test]
fn protocol_schema_matches_glyph_span_flags_and_font_ids_across_all_languages() {
    let schema = Schema::load();
    let span_flags = schema.int_table("enums.glyph_span_flag");
    let font_ids = schema.int_table("enums.glyph_font_id");

    // 1. Clever `src/core/protocol/paint.clvr`
    let paint_clever_consts = parse_clever_consts(&read_repo_file("src/core/protocol/paint.clvr"));
    assert_prefixed_const_map_parity(
        &paint_clever_consts,
        &span_flags,
        "GLYPH_SPAN_FLAG_",
        None,
        &[],
        "src/core/protocol/paint.clvr GLYPH_SPAN_FLAG_*",
    );
    assert_prefixed_const_map_parity(
        &paint_clever_consts,
        &font_ids,
        "GLYPH_FONT_ID_",
        None,
        &[],
        "src/core/protocol/paint.clvr GLYPH_FONT_ID_*",
    );

    // 2. Rust `cuju_platform` live constants & source check
    let rust_span_flags = [
        ("Bold", GLYPH_SPAN_FLAG_BOLD),
        ("Monospace", GLYPH_SPAN_FLAG_MONOSPACE),
        ("Italic", GLYPH_SPAN_FLAG_ITALIC),
    ];
    assert_eq!(rust_span_flags.len(), span_flags.len());
    for (variant, value) in rust_span_flags {
        assert_eq!(u64::from(value), span_flags[variant]);
    }
    let rust_font_ids = [
        ("Proportional", GLYPH_FONT_ID_PROPORTIONAL),
        ("Monospace", GLYPH_FONT_ID_MONOSPACE),
    ];
    assert_eq!(rust_font_ids.len(), font_ids.len());
    for (variant, value) in rust_font_ids {
        assert_eq!(u64::from(value), font_ids[variant]);
    }
    let paint_rust_consts = parse_rust_consts(&read_repo_file(
        "native/cuju-platform/src/protocol/paint.rs",
    ));
    assert_prefixed_const_map_parity(
        &paint_rust_consts,
        &span_flags,
        "GLYPH_SPAN_FLAG_",
        None,
        &[],
        "native/cuju-platform/src/protocol/paint.rs GLYPH_SPAN_FLAG_*",
    );
    assert_prefixed_const_map_parity(
        &paint_rust_consts,
        &font_ids,
        "GLYPH_FONT_ID_",
        None,
        &[],
        "native/cuju-platform/src/protocol/paint.rs GLYPH_FONT_ID_*",
    );

    // 3. Web JS `web/src/protocol/constants.js` & TS `web/types/cuju-web.d.ts`
    let js_constants = parse_js_constants(&read_repo_file("web/src/protocol/constants.js"));
    let ts_constants = parse_ts_numeric_constants(&read_repo_file("web/types/cuju-web.d.ts"));
    assert_prefixed_const_map_parity(
        &js_constants,
        &span_flags,
        "GLYPH_SPAN_FLAG_",
        None,
        &[],
        "web/src/protocol/constants.js GLYPH_SPAN_FLAG_*",
    );
    assert_prefixed_const_map_parity(
        &ts_constants,
        &span_flags,
        "GLYPH_SPAN_FLAG_",
        None,
        &[],
        "web/types/cuju-web.d.ts GLYPH_SPAN_FLAG_*",
    );
    assert_prefixed_const_map_parity(
        &js_constants,
        &font_ids,
        "GLYPH_FONT_ID_",
        None,
        &[],
        "web/src/protocol/constants.js GLYPH_FONT_ID_*",
    );
    assert_prefixed_const_map_parity(
        &ts_constants,
        &font_ids,
        "GLYPH_FONT_ID_",
        None,
        &[],
        "web/types/cuju-web.d.ts GLYPH_FONT_ID_*",
    );
}

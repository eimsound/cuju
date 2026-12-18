//! Native text field double with input simulation.
//!
//! Pure UTF-8 char-boundary snapping, selection clamping, and zero-copy replacement
//! logic live in `native/cuju-testing/clever/src/headless/text_field.clvr`.

use cuju_platform::{InputEvent, NativeTextField, NativeTextFieldState};

use crate::clever_ffi;

/// Test double implementing [`cuju_platform::NativeTextField`].
#[derive(Clone, Debug)]
pub struct TestNativeTextField {
    field_id: u64,
    state: NativeTextFieldState,
    text: String,
    selection: (u32, u32),
    focused: bool,
    update_count: usize,
    set_text_count: usize,
    set_selection_count: usize,
    set_focused_count: usize,
}

impl TestNativeTextField {
    /// Creates a new test native text field bound to `field_id`.
    pub fn new(field_id: u64) -> Self {
        Self {
            field_id,
            state: NativeTextFieldState {
                field_id,
                ..Default::default()
            },
            text: String::new(),
            selection: (0, 0),
            focused: false,
            update_count: 0,
            set_text_count: 0,
            set_selection_count: 0,
            set_focused_count: 0,
        }
    }

    /// Latest state pushed via [`NativeTextField::update`].
    pub fn state(&self) -> &NativeTextFieldState {
        &self.state
    }

    /// Current text held by the field.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Current `(start, end)` selection offsets.
    pub const fn selection(&self) -> (u32, u32) {
        self.selection
    }

    /// Whether the field currently holds keyboard focus.
    pub const fn is_focused(&self) -> bool {
        self.focused
    }

    /// Number of [`NativeTextField::update`] calls.
    pub const fn update_count(&self) -> usize {
        self.update_count
    }

    /// Number of [`NativeTextField::set_text`] calls.
    pub const fn set_text_count(&self) -> usize {
        self.set_text_count
    }

    /// Number of [`NativeTextField::set_selection`] calls.
    pub const fn set_selection_count(&self) -> usize {
        self.set_selection_count
    }

    /// Number of [`NativeTextField::set_focused`] calls.
    pub const fn set_focused_count(&self) -> usize {
        self.set_focused_count
    }

    /// Simulates user typing `input` over the active selection and returns the corresponding
    /// [`InputEvent::NativeTextFieldEvent`] (`kind = 1` for text change).
    pub fn simulate_type(&mut self, input: &str) -> InputEvent {
        let plan = clever_ffi::hl_tf_plan_replace(
            self.text.as_bytes(),
            self.selection.0,
            self.selection.1,
            input.len(),
        );
        let new_length = usize::try_from(plan.newLength).expect("edited text length fits in usize");
        let mut output_bytes = vec![0u8; new_length];
        let applied = clever_ffi::hl_tf_apply_replace(
            self.text.as_bytes(),
            input.as_bytes(),
            self.selection.0,
            self.selection.1,
            &mut output_bytes,
        );
        self.text = String::from_utf8(output_bytes)
            .expect("UTF-8 char-boundary replacement always yields valid UTF-8");
        let caret = applied.newCaret;
        self.selection = (caret, caret);
        InputEvent::NativeTextFieldEvent {
            field_id: self.field_id,
            kind: applied.kind,
            selection_start: caret,
            selection_end: caret,
            text: self.text.clone(),
        }
    }

    /// Simulates user changing the selection range (`kind = 2` for selection change).
    pub fn simulate_select(&mut self, start: u32, end: u32) -> InputEvent {
        let selection = clever_ffi::hl_tf_clamp_selection(self.text.len(), start, end);
        self.selection = (selection.start, selection.end);
        InputEvent::NativeTextFieldEvent {
            field_id: self.field_id,
            kind: selection.kind,
            selection_start: selection.start,
            selection_end: selection.end,
            text: self.text.clone(),
        }
    }

    /// Simulates user focusing or blurring the field (`kind = 3` focus, `kind = 4` blur).
    pub fn simulate_focus(&mut self, focused: bool) -> InputEvent {
        self.focused = focused;
        let kind = clever_ffi::hl_tf_focus_event_kind(focused);
        InputEvent::NativeTextFieldEvent {
            field_id: self.field_id,
            kind,
            selection_start: self.selection.0,
            selection_end: self.selection.1,
            text: self.text.clone(),
        }
    }
}

impl NativeTextField for TestNativeTextField {
    fn field_id(&self) -> u64 {
        self.field_id
    }

    fn update(&mut self, state: &NativeTextFieldState) {
        self.state = state.clone();
        self.text.clone_from(&state.text);
        self.selection = (state.selection_start, state.selection_end);
        self.update_count += 1;
    }

    fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.text.push_str(text);
        self.set_text_count += 1;
    }

    fn set_selection(&mut self, start: u32, end: u32) {
        self.selection = (start, end);
        self.set_selection_count += 1;
    }

    fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
        self.set_focused_count += 1;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::Path;

    use cuju_platform::{
        NATIVE_TEXT_EVENT_BLUR, NATIVE_TEXT_EVENT_FOCUS, NATIVE_TEXT_EVENT_REPLACE,
        NATIVE_TEXT_EVENT_SELECTION,
    };

    use super::*;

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

    fn parse_clever_u32_consts(relative_path: &str) -> BTreeMap<String, u32> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative_path);
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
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
            let raw = right.trim().trim_end_matches("u32").replace('_', "");
            let parsed =
                if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    raw.parse::<u32>().ok()
                };
            if let Some(value) = parsed {
                map.insert(name.to_owned(), value);
            }
        }
        map
    }

    #[test]
    fn text_field_event_kind_constants_and_live_events_match_platform() {
        let clever_consts = parse_clever_u32_consts("clever/src/headless/text_field.clvr");
        let expected = [
            ("TF_EVENT_TEXT_CHANGE", NATIVE_TEXT_EVENT_REPLACE),
            ("TF_EVENT_SELECTION_CHANGE", NATIVE_TEXT_EVENT_SELECTION),
            ("TF_EVENT_FOCUS", NATIVE_TEXT_EVENT_FOCUS),
            ("TF_EVENT_BLUR", NATIVE_TEXT_EVENT_BLUR),
        ];
        let mut seen = BTreeSet::new();
        for (name, expected_value) in expected {
            assert!(seen.insert(name));
            let actual_value = clever_consts
                .get(name)
                .unwrap_or_else(|| panic!("headless/text_field.clvr: missing `{name}`"));
            assert_eq!(
                *actual_value, expected_value,
                "headless/text_field.clvr `{name}` ({actual_value}) != cuju_platform ({expected_value})"
            );
        }
        let extra: Vec<&String> = clever_consts
            .keys()
            .filter(|key| key.starts_with("TF_EVENT_") && !seen.contains(key.as_str()))
            .collect();
        assert!(
            extra.is_empty(),
            "headless/text_field.clvr: unexpected `TF_EVENT_*` constants: {extra:?}"
        );

        let mut field = TestNativeTextField::new(42);
        assert!(matches!(
            field.simulate_type("abc"),
            InputEvent::NativeTextFieldEvent {
                field_id: 42,
                kind: NATIVE_TEXT_EVENT_REPLACE,
                ..
            }
        ));
        assert!(matches!(
            field.simulate_select(0, 2),
            InputEvent::NativeTextFieldEvent {
                field_id: 42,
                kind: NATIVE_TEXT_EVENT_SELECTION,
                ..
            }
        ));
        assert!(matches!(
            field.simulate_focus(true),
            InputEvent::NativeTextFieldEvent {
                field_id: 42,
                kind: NATIVE_TEXT_EVENT_FOCUS,
                ..
            }
        ));
        assert!(matches!(
            field.simulate_focus(false),
            InputEvent::NativeTextFieldEvent {
                field_id: 42,
                kind: NATIVE_TEXT_EVENT_BLUR,
                ..
            }
        ));
    }
}

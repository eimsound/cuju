//! Hardware keyboard (`UIKeyboardHIDUsage` / `UIKeyModifierFlags`), multi-touch / Apple Pencil
//! (`UITouch`), and O(N) UTF-16 ↔ UTF-8 conversion helpers for iOS / iPadOS.

use std::collections::BTreeMap;

use cuju_platform::{KeyModifiers, PointerButton, WindowEvent};

use crate::abi::uikit;

/// Standard Cuju virtual key codes matching `cuju-wayland::keyboard::vk` and DOM VK codes.
pub mod vk {
    pub const BACKSPACE: u32 = 8;
    pub const TAB: u32 = 9;
    pub const ENTER: u32 = 13;
    pub const SHIFT: u32 = 16;
    pub const CONTROL: u32 = 17;
    pub const ALT: u32 = 18;
    pub const PAUSE: u32 = 19;
    pub const CAPS_LOCK: u32 = 20;
    pub const ESCAPE: u32 = 27;
    pub const SPACE: u32 = 32;
    pub const PAGE_UP: u32 = 33;
    pub const PAGE_DOWN: u32 = 34;
    pub const END: u32 = 35;
    pub const HOME: u32 = 36;
    pub const ARROW_LEFT: u32 = 37;
    pub const ARROW_UP: u32 = 38;
    pub const ARROW_RIGHT: u32 = 39;
    pub const ARROW_DOWN: u32 = 40;
    pub const PRINT_SCREEN: u32 = 44;
    pub const INSERT: u32 = 45;
    pub const DELETE: u32 = 46;
    pub const META: u32 = 91;
    pub const CONTEXT_MENU: u32 = 93;
    pub const F1: u32 = 112;
    pub const NUM_LOCK: u32 = 144;
    pub const SCROLL_LOCK: u32 = 145;
}

/// USB HID Keyboard Usage IDs matching Apple's `UIKeyboardHIDUsage`.
pub mod hid {
    pub const KEYBOARD_A: u32 = 0x04;
    pub const KEYBOARD_Z: u32 = 0x1D;
    pub const KEYBOARD_1: u32 = 0x1E;
    pub const KEYBOARD_9: u32 = 0x26;
    pub const KEYBOARD_0: u32 = 0x27;
    pub const RETURN_OR_ENTER: u32 = 0x28;
    pub const ESCAPE: u32 = 0x29;
    pub const DELETE_OR_BACKSPACE: u32 = 0x2A;
    pub const TAB: u32 = 0x2B;
    pub const SPACEBAR: u32 = 0x2C;
    pub const HYPHEN: u32 = 0x2D;
    pub const EQUAL_SIGN: u32 = 0x2E;
    pub const OPEN_BRACKET: u32 = 0x2F;
    pub const CLOSE_BRACKET: u32 = 0x30;
    pub const BACKSLASH: u32 = 0x31;
    pub const SEMICOLON: u32 = 0x33;
    pub const QUOTE: u32 = 0x34;
    pub const GRAVE_ACCENT: u32 = 0x35;
    pub const COMMA: u32 = 0x36;
    pub const PERIOD: u32 = 0x37;
    pub const SLASH: u32 = 0x38;
    pub const CAPS_LOCK: u32 = 0x39;
    pub const F1: u32 = 0x3A;
    pub const F12: u32 = 0x45;
    pub const PRINT_SCREEN: u32 = 0x46;
    pub const SCROLL_LOCK: u32 = 0x47;
    pub const PAUSE: u32 = 0x48;
    pub const INSERT: u32 = 0x49;
    pub const HOME: u32 = 0x4A;
    pub const PAGE_UP: u32 = 0x4B;
    pub const DELETE_FORWARD: u32 = 0x4C;
    pub const END: u32 = 0x4D;
    pub const PAGE_DOWN: u32 = 0x4E;
    pub const RIGHT_ARROW: u32 = 0x4F;
    pub const LEFT_ARROW: u32 = 0x50;
    pub const DOWN_ARROW: u32 = 0x51;
    pub const UP_ARROW: u32 = 0x52;
    pub const KEYPAD_NUM_LOCK: u32 = 0x53;
    pub const KEYPAD_SLASH: u32 = 0x54;
    pub const KEYPAD_ASTERISK: u32 = 0x55;
    pub const KEYPAD_HYPHEN: u32 = 0x56;
    pub const KEYPAD_PLUS: u32 = 0x57;
    pub const KEYPAD_ENTER: u32 = 0x58;
    pub const KEYPAD_1: u32 = 0x59;
    pub const KEYPAD_9: u32 = 0x61;
    pub const KEYPAD_0: u32 = 0x62;
    pub const KEYPAD_PERIOD: u32 = 0x63;
    pub const APPLICATION: u32 = 0x65;
    pub const F13: u32 = 0x68;
    pub const F24: u32 = 0x73;
    pub const LEFT_CONTROL: u32 = 0xE0;
    pub const LEFT_SHIFT: u32 = 0xE1;
    pub const LEFT_ALT: u32 = 0xE2;
    pub const LEFT_GUI: u32 = 0xE3;
    pub const RIGHT_CONTROL: u32 = 0xE4;
    pub const RIGHT_SHIFT: u32 = 0xE5;
    pub const RIGHT_ALT: u32 = 0xE6;
    pub const RIGHT_GUI: u32 = 0xE7;
}

/// Maps a UIKit `UIKeyboardHIDUsage` value into a Cuju virtual `key_code: u32`.
pub const fn hid_usage_to_keycode(usage: u32) -> u32 {
    if usage >= hid::KEYBOARD_A && usage <= hid::KEYBOARD_Z {
        return (b'A' as u32) + (usage - hid::KEYBOARD_A);
    }
    if usage >= hid::KEYBOARD_1 && usage <= hid::KEYBOARD_9 {
        return (b'1' as u32) + (usage - hid::KEYBOARD_1);
    }
    if usage == hid::KEYBOARD_0 || usage == hid::KEYPAD_0 {
        return b'0' as u32;
    }
    if usage >= hid::KEYPAD_1 && usage <= hid::KEYPAD_9 {
        return (b'1' as u32) + (usage - hid::KEYPAD_1);
    }
    if usage >= hid::F1 && usage <= hid::F12 {
        return vk::F1 + (usage - hid::F1);
    }
    if usage >= hid::F13 && usage <= hid::F24 {
        return vk::F1 + 12 + (usage - hid::F13);
    }

    match usage {
        hid::RETURN_OR_ENTER | hid::KEYPAD_ENTER => vk::ENTER,
        hid::ESCAPE => vk::ESCAPE,
        hid::DELETE_OR_BACKSPACE => vk::BACKSPACE,
        hid::TAB => vk::TAB,
        hid::SPACEBAR => vk::SPACE,
        hid::HYPHEN | hid::KEYPAD_HYPHEN => b'-' as u32,
        hid::EQUAL_SIGN => b'=' as u32,
        hid::OPEN_BRACKET => b'[' as u32,
        hid::CLOSE_BRACKET => b']' as u32,
        hid::BACKSLASH => b'\\' as u32,
        hid::SEMICOLON => b';' as u32,
        hid::QUOTE => b'\'' as u32,
        hid::GRAVE_ACCENT => b'`' as u32,
        hid::COMMA => b',' as u32,
        hid::PERIOD | hid::KEYPAD_PERIOD => b'.' as u32,
        hid::SLASH | hid::KEYPAD_SLASH => b'/' as u32,
        hid::KEYPAD_ASTERISK => b'*' as u32,
        hid::KEYPAD_PLUS => b'+' as u32,
        hid::CAPS_LOCK => vk::CAPS_LOCK,
        hid::PRINT_SCREEN => vk::PRINT_SCREEN,
        hid::SCROLL_LOCK => vk::SCROLL_LOCK,
        hid::PAUSE => vk::PAUSE,
        hid::INSERT => vk::INSERT,
        hid::HOME => vk::HOME,
        hid::PAGE_UP => vk::PAGE_UP,
        hid::DELETE_FORWARD => vk::DELETE,
        hid::END => vk::END,
        hid::PAGE_DOWN => vk::PAGE_DOWN,
        hid::RIGHT_ARROW => vk::ARROW_RIGHT,
        hid::LEFT_ARROW => vk::ARROW_LEFT,
        hid::DOWN_ARROW => vk::ARROW_DOWN,
        hid::UP_ARROW => vk::ARROW_UP,
        hid::KEYPAD_NUM_LOCK => vk::NUM_LOCK,
        hid::APPLICATION => vk::CONTEXT_MENU,
        hid::LEFT_CONTROL | hid::RIGHT_CONTROL => vk::CONTROL,
        hid::LEFT_SHIFT | hid::RIGHT_SHIFT => vk::SHIFT,
        hid::LEFT_ALT | hid::RIGHT_ALT => vk::ALT,
        hid::LEFT_GUI | hid::RIGHT_GUI => vk::META,
        _ => usage,
    }
}

/// Converts UIKit `UIKeyModifierFlags` (and the pressed modifier HID usage on key-down) into
/// Cuju [`KeyModifiers`].
pub const fn uikey_modifier_flags_to_cuju(flags: u64, usage: u32, is_down: bool) -> KeyModifiers {
    let mut bits = 0u32;
    if (flags & uikit::KEY_MODIFIER_SHIFT) != 0 {
        bits |= KeyModifiers::SHIFT.bits();
    }
    if (flags & uikit::KEY_MODIFIER_CONTROL) != 0 {
        bits |= KeyModifiers::CONTROL.bits();
    }
    if (flags & uikit::KEY_MODIFIER_ALTERNATE) != 0 {
        bits |= KeyModifiers::ALT.bits();
    }
    if (flags & uikit::KEY_MODIFIER_COMMAND) != 0 {
        bits |= KeyModifiers::META.bits();
    }
    if (flags & uikit::KEY_MODIFIER_ALPHA_SHIFT) != 0 {
        bits |= KeyModifiers::CAPS_LOCK.bits();
    }
    if (flags & uikit::KEY_MODIFIER_NUMERIC_PAD) != 0 {
        bits |= KeyModifiers::NUM_LOCK.bits();
    }

    if is_down {
        match usage {
            hid::LEFT_SHIFT | hid::RIGHT_SHIFT => bits |= KeyModifiers::SHIFT.bits(),
            hid::LEFT_CONTROL | hid::RIGHT_CONTROL => bits |= KeyModifiers::CONTROL.bits(),
            hid::LEFT_ALT | hid::RIGHT_ALT => bits |= KeyModifiers::ALT.bits(),
            hid::LEFT_GUI | hid::RIGHT_GUI => bits |= KeyModifiers::META.bits(),
            hid::CAPS_LOCK => bits |= KeyModifiers::CAPS_LOCK.bits(),
            _ => {}
        }
    }

    KeyModifiers::from_bits_truncate(bits)
}

/// Result of translating a hardware `UIKey` press or release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslatedUiKey {
    pub key_code: u32,
    pub modifiers: KeyModifiers,
    pub text: Option<String>,
}

/// Translates a `UIKey` (`keyCode`, `modifierFlags`, `characters`, `charactersIgnoringModifiers`)
/// into a Cuju virtual key code, modifiers, and optional printable text (suppressed on
/// Control/Command shortcuts and non-printable/private-use UIKit function keys `U+F700..=U+F8FF`).
pub fn translate_ui_key(
    usage: u32,
    modifier_flags: u64,
    characters: &str,
    characters_ignoring_modifiers: &str,
    is_down: bool,
) -> TranslatedUiKey {
    let key_code = hid_usage_to_keycode(usage);
    let modifiers = uikey_modifier_flags_to_cuju(modifier_flags, usage, is_down);

    let text = if !is_down
        || modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::META)
        || is_non_text_hid_usage(usage)
    {
        None
    } else {
        let candidate = if characters.is_empty() {
            characters_ignoring_modifiers
        } else {
            characters
        };
        let printable = !candidate.is_empty()
            && !candidate.chars().all(|ch| {
                ch < ' ' || ch == '\x7F' || ('\u{F700}'..='\u{F8FF}').contains(&ch)
            });
        printable.then(|| candidate.to_owned())
    };

    TranslatedUiKey {
        key_code,
        modifiers,
        text,
    }
}

const fn is_non_text_hid_usage(usage: u32) -> bool {
    matches!(
        usage,
        hid::RETURN_OR_ENTER
            | hid::KEYPAD_ENTER
            | hid::ESCAPE
            | hid::DELETE_OR_BACKSPACE
            | hid::TAB
            | hid::CAPS_LOCK
            | hid::PRINT_SCREEN
            | hid::SCROLL_LOCK
            | hid::PAUSE
            | hid::INSERT
            | hid::HOME
            | hid::PAGE_UP
            | hid::DELETE_FORWARD
            | hid::END
            | hid::PAGE_DOWN
            | hid::RIGHT_ARROW
            | hid::LEFT_ARROW
            | hid::DOWN_ARROW
            | hid::UP_ARROW
            | hid::KEYPAD_NUM_LOCK
            | hid::APPLICATION
            | hid::LEFT_CONTROL
            | hid::LEFT_SHIFT
            | hid::LEFT_ALT
            | hid::LEFT_GUI
            | hid::RIGHT_CONTROL
            | hid::RIGHT_SHIFT
            | hid::RIGHT_ALT
            | hid::RIGHT_GUI
    ) || (usage >= hid::F1 && usage <= hid::F12)
        || (usage >= hid::F13 && usage <= hid::F24)
}

/// Phase of a UIKit `UITouch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Began,
    Moved,
    Stationary,
    Ended,
    Cancelled,
}

impl TouchPhase {
    pub const fn from_uikit(raw: isize) -> Self {
        match raw {
            uikit::TOUCH_PHASE_BEGAN => Self::Began,
            uikit::TOUCH_PHASE_MOVED => Self::Moved,
            uikit::TOUCH_PHASE_STATIONARY => Self::Stationary,
            uikit::TOUCH_PHASE_ENDED => Self::Ended,
            _ => Self::Cancelled,
        }
    }
}

/// Device kind of a UIKit `UITouch` (`UITouchType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TouchKind {
    #[default]
    Direct,
    Indirect,
    Pencil,
    IndirectPointer,
}

impl TouchKind {
    pub const fn from_uikit(raw: isize) -> Self {
        match raw {
            uikit::TOUCH_TYPE_INDIRECT => Self::Indirect,
            uikit::TOUCH_TYPE_PENCIL => Self::Pencil,
            uikit::TOUCH_TYPE_INDIRECT_POINTER => Self::IndirectPointer,
            _ => Self::Direct,
        }
    }
}

/// Snapshot of a single `UITouch` sample (including Apple Pencil pressure & tilt metadata).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchSample {
    pub touch_id: usize,
    pub x: f32,
    pub y: f32,
    pub phase: TouchPhase,
    pub tap_count: u32,
    pub kind: TouchKind,
    /// Raw `UITouch.force` (Apple Pencil / 3D Touch).
    pub force: f32,
    /// Raw `UITouch.maximumPossibleForce` (0.0 when pressure is unavailable).
    pub max_force: f32,
    /// Apple Pencil altitude angle in radians (`0..=pi/2`).
    pub altitude_rad: f32,
    /// Apple Pencil azimuth angle in radians (`-pi..=pi`).
    pub azimuth_rad: f32,
}

impl TouchSample {
    /// Returns normalized pressure in `[0.0, 1.0]` (defaults to `1.0` for standard finger touches
    /// when `max_force <= 0`).
    pub fn normalized_pressure(&self) -> f32 {
        if self.max_force.is_finite() && self.max_force > 0.0 && self.force.is_finite() {
            (self.force / self.max_force).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

/// Tracks active multi-touch `UITouch` pointers and Apple Pencil hover state, emitting Cuju
/// [`WindowEvent`]s for the primary pointer without losing state across multi-finger gestures.
#[derive(Clone, Debug, Default)]
pub struct MultiTouchTracker {
    active: BTreeMap<usize, TouchSample>,
    primary_id: Option<usize>,
    hover_position: Option<[f32; 2]>,
    last_pencil_pressure: f32,
}

impl MultiTouchTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of currently active simultaneous touches.
    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    /// Currently active primary touch ID, if any.
    pub const fn primary_touch_id(&self) -> Option<usize> {
        self.primary_id
    }

    /// Most recent normalized Apple Pencil pressure in `[0.0, 1.0]`.
    pub const fn last_pencil_pressure(&self) -> f32 {
        self.last_pencil_pressure
    }

    /// Most recent Apple Pencil / trackpad hover position, if hovering.
    pub const fn hover_position(&self) -> Option<[f32; 2]> {
        self.hover_position
    }

    /// Processes a batch of `UITouch` updates and returns the resulting Cuju [`WindowEvent`]s.
    pub fn process_touches(
        &mut self,
        samples: &[TouchSample],
        modifiers: KeyModifiers,
    ) -> Vec<WindowEvent> {
        let mut events = Vec::new();
        for &sample in samples {
            if sample.kind == TouchKind::Pencil {
                self.last_pencil_pressure = sample.normalized_pressure();
            }

            match sample.phase {
                TouchPhase::Began => {
                    self.active.insert(sample.touch_id, sample);
                    if self.primary_id.is_none() {
                        self.primary_id = Some(sample.touch_id);
                        events.push(WindowEvent::PointerDown {
                            x: sample.x,
                            y: sample.y,
                            button: PointerButton::Primary,
                            click_count: sample.tap_count.max(1),
                            modifiers,
                        });
                    }
                }
                TouchPhase::Moved => {
                    self.active.insert(sample.touch_id, sample);
                    if self.primary_id == Some(sample.touch_id) {
                        events.push(WindowEvent::PointerMove {
                            x: sample.x,
                            y: sample.y,
                            modifiers,
                        });
                    }
                }
                TouchPhase::Stationary => {
                    self.active.insert(sample.touch_id, sample);
                }
                TouchPhase::Ended => {
                    self.active.remove(&sample.touch_id);
                    if self.primary_id == Some(sample.touch_id) {
                        events.push(WindowEvent::PointerUp {
                            x: sample.x,
                            y: sample.y,
                            button: PointerButton::Primary,
                            modifiers,
                        });
                        // Promote another remaining finger if present, or clear primary.
                        self.primary_id = self.active.keys().next().copied();
                    }
                }
                TouchPhase::Cancelled => {
                    self.active.remove(&sample.touch_id);
                    if self.primary_id == Some(sample.touch_id) {
                        events.push(WindowEvent::PointerCancel);
                        self.primary_id = self.active.keys().next().copied();
                    }
                }
            }
        }
        events
    }

    /// Records Apple Pencil Hover (`UIHoverGestureRecognizer`) or iPad pointer hover movement.
    pub fn on_hover_move(&mut self, x: f32, y: f32, modifiers: KeyModifiers) -> WindowEvent {
        self.hover_position = Some([x, y]);
        WindowEvent::PointerMove { x, y, modifiers }
    }

    /// Records Apple Pencil Hover or iPad pointer exit.
    pub fn on_hover_exit(&mut self) -> WindowEvent {
        self.hover_position = None;
        WindowEvent::PointerLeave
    }

    /// Clears all active touches (e.g. on scene background or teardown).
    pub fn reset(&mut self) {
        self.active.clear();
        self.primary_id = None;
        self.hover_position = None;
    }
}

/// Converts a UTF-16 code-unit index inside `text` into the corresponding UTF-8 byte offset in
/// `O(N)` time without ever splitting a multi-byte UTF-8 scalar value.
///
/// - Clamps out-of-range UTF-16 indices to `text.len()`.
/// - If `utf16_idx` points to the trailing surrogate of a 4-byte emoji/supplementary scalar,
///   returns the start byte offset of that scalar (never an invalid mid-char byte offset).
pub fn utf16_index_to_utf8_byte(text: &str, utf16_idx: usize) -> usize {
    let mut utf16_pos = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        let len16 = ch.len_utf16();
        if utf16_idx < utf16_pos + len16 {
            return byte_idx;
        }
        utf16_pos += len16;
    }
    text.len()
}

/// Builds an `O(N)` lookup table mapping every UTF-16 code-unit offset `0..=utf16_len` in `text`
/// to its valid UTF-8 byte offset in `text`.
///
/// Both code units of a UTF-16 surrogate pair map to the start UTF-8 byte offset of that character,
/// and the final entry (`table[utf16_len]`) equals `text.len()`.
pub fn utf16_to_utf8_table(text: &str) -> Vec<usize> {
    let mut table = Vec::with_capacity(text.len() + 1);
    for (byte_idx, ch) in text.char_indices() {
        for _ in 0..ch.len_utf16() {
            table.push(byte_idx);
        }
    }
    table.push(text.len());
    table
}

/// Converts a UTF-8 byte index inside `text` into the corresponding UTF-16 code-unit offset in
/// `O(N)` time (safe even if `byte_idx` falls in the middle of a multi-byte character).
pub fn utf8_byte_to_utf16_index(text: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(text.len());
    let mut utf16_pos = 0usize;
    for (idx, ch) in text.char_indices() {
        if idx >= clamped {
            break;
        }
        utf16_pos += ch.len_utf16();
    }
    utf16_pos
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uikey_hid_usage_and_modifiers_translate_correctly() {
        assert_eq!(hid_usage_to_keycode(hid::KEYBOARD_A), b'A' as u32);
        assert_eq!(hid_usage_to_keycode(hid::KEYBOARD_Z), b'Z' as u32);
        assert_eq!(hid_usage_to_keycode(hid::KEYBOARD_0), b'0' as u32);
        assert_eq!(hid_usage_to_keycode(hid::KEYBOARD_9), b'9' as u32);
        assert_eq!(hid_usage_to_keycode(hid::RETURN_OR_ENTER), vk::ENTER);
        assert_eq!(hid_usage_to_keycode(hid::ESCAPE), vk::ESCAPE);
        assert_eq!(hid_usage_to_keycode(hid::DELETE_OR_BACKSPACE), vk::BACKSPACE);
        assert_eq!(hid_usage_to_keycode(hid::DELETE_FORWARD), vk::DELETE);
        assert_eq!(hid_usage_to_keycode(hid::LEFT_ARROW), vk::ARROW_LEFT);
        assert_eq!(hid_usage_to_keycode(hid::F12), vk::F1 + 11);

        // Plain Shift+A emits uppercase 'A' text
        let shift_a = translate_ui_key(
            hid::KEYBOARD_A,
            uikit::KEY_MODIFIER_SHIFT,
            "A",
            "a",
            true,
        );
        assert_eq!(shift_a.key_code, b'A' as u32);
        assert_eq!(shift_a.modifiers, KeyModifiers::SHIFT);
        assert_eq!(shift_a.text.as_deref(), Some("A"));

        // Command+C shortcut suppresses text and sets META
        let cmd_c = translate_ui_key(
            hid::KEYBOARD_A + 2,
            uikit::KEY_MODIFIER_COMMAND,
            "c",
            "c",
            true,
        );
        assert_eq!(cmd_c.key_code, b'C' as u32);
        assert!(cmd_c.modifiers.contains(KeyModifiers::META));
        assert_eq!(cmd_c.text, None);

        // Arrow key suppresses UIKit private-use char U+F702
        let left = translate_ui_key(hid::LEFT_ARROW, 0, "\u{F702}", "\u{F702}", true);
        assert_eq!(left.key_code, vk::ARROW_LEFT);
        assert_eq!(left.text, None);
    }

    #[test]
    fn multi_touch_and_apple_pencil_tracking() {
        let mut tracker = MultiTouchTracker::new();
        let finger1 = TouchSample {
            touch_id: 0x100,
            x: 50.0,
            y: 80.0,
            phase: TouchPhase::Began,
            tap_count: 2,
            kind: TouchKind::Direct,
            force: 0.0,
            max_force: 0.0,
            altitude_rad: 0.0,
            azimuth_rad: 0.0,
        };
        let ev1 = tracker.process_touches(&[finger1], KeyModifiers::empty());
        assert_eq!(
            ev1,
            vec![WindowEvent::PointerDown {
                x: 50.0,
                y: 80.0,
                button: PointerButton::Primary,
                click_count: 2,
                modifiers: KeyModifiers::empty(),
            }]
        );
        assert_eq!(tracker.active_count(), 1);
        assert_eq!(tracker.primary_touch_id(), Some(0x100));

        // Second finger begins -> tracked without emitting duplicate primary PointerDown
        let pencil2 = TouchSample {
            touch_id: 0x200,
            x: 120.0,
            y: 140.0,
            phase: TouchPhase::Began,
            tap_count: 1,
            kind: TouchKind::Pencil,
            force: 2.0,
            max_force: 4.0,
            altitude_rad: 1.0,
            azimuth_rad: 0.5,
        };
        let ev2 = tracker.process_touches(&[pencil2], KeyModifiers::empty());
        assert!(ev2.is_empty());
        assert_eq!(tracker.active_count(), 2);
        assert!((tracker.last_pencil_pressure() - 0.5).abs() < 1e-5);

        // Primary finger moves then ends; second touch becomes primary
        let ev3 = tracker.process_touches(
            &[
                TouchSample {
                    x: 60.0,
                    y: 90.0,
                    phase: TouchPhase::Moved,
                    ..finger1
                },
                TouchSample {
                    x: 60.0,
                    y: 90.0,
                    phase: TouchPhase::Ended,
                    ..finger1
                },
            ],
            KeyModifiers::empty(),
        );
        assert_eq!(ev3.len(), 2);
        assert_eq!(tracker.primary_touch_id(), Some(0x200));

        // Cancel remaining touch
        let ev4 = tracker.process_touches(
            &[TouchSample {
                phase: TouchPhase::Cancelled,
                ..pencil2
            }],
            KeyModifiers::empty(),
        );
        assert_eq!(ev4, vec![WindowEvent::PointerCancel]);
        assert_eq!(tracker.active_count(), 0);
        assert_eq!(tracker.primary_touch_id(), None);

        // Apple Pencil hover
        let h_move = tracker.on_hover_move(200.0, 210.0, KeyModifiers::empty());
        assert_eq!(tracker.hover_position(), Some([200.0, 210.0]));
        assert!(matches!(h_move, WindowEvent::PointerMove { x: 200.0, y: 210.0, .. }));
        assert_eq!(tracker.on_hover_exit(), WindowEvent::PointerLeave);
        assert_eq!(tracker.hover_position(), None);
    }

    #[test]
    fn utf16_utf8_conversion_handles_ascii_cjk_and_emoji_surrogate_pairs() {
        // "A" (1B, 1 u16), "你" (3B, 1 u16), "🦀" (4B, 2 u16), "!" (1B, 1 u16)
        // UTF-8 byte offsets:  A=0, 你=1, 🦀=4, !=8, end=9
        // UTF-16 unit offsets: A=0, 你=1, 🦀=2..4, !=4, end=5
        let s = "A你🦀!";
        let table = utf16_to_utf8_table(s);
        assert_eq!(table, vec![0, 1, 4, 4, 8, 9]);

        assert_eq!(utf16_index_to_utf8_byte(s, 0), 0);
        assert_eq!(utf16_index_to_utf8_byte(s, 1), 1);
        assert_eq!(utf16_index_to_utf8_byte(s, 2), 4);
        // Mid-surrogate pair must snap safely to emoji start byte 4 (valid UTF-8 char boundary!)
        assert_eq!(utf16_index_to_utf8_byte(s, 3), 4);
        assert_eq!(utf16_index_to_utf8_byte(s, 4), 8);
        assert_eq!(utf16_index_to_utf8_byte(s, 5), 9);
        assert_eq!(utf16_index_to_utf8_byte(s, 99), 9);

        for &b in &table {
            assert!(s.is_char_boundary(b));
        }

        assert_eq!(utf8_byte_to_utf16_index(s, 0), 0);
        assert_eq!(utf8_byte_to_utf16_index(s, 1), 1);
        assert_eq!(utf8_byte_to_utf16_index(s, 4), 2);
        assert_eq!(utf8_byte_to_utf16_index(s, 8), 4);
        assert_eq!(utf8_byte_to_utf16_index(s, 9), 5);
    }

    #[test]
    fn vk_constants_match_protocol_schema_ssot() {
        use std::collections::BTreeMap;
        use std::fs;
        use std::path::Path;

        fn parse_u32_literal(raw_value: &str, context: &str) -> u32 {
            let cleaned = raw_value.trim().replace('_', "");
            if let Some(hex_digits) = cleaned
                .strip_prefix("0x")
                .or_else(|| cleaned.strip_prefix("0X"))
            {
                u32::from_str_radix(hex_digits, 16)
                    .unwrap_or_else(|error| panic!("invalid hex u32 `{raw_value}` for {context}: {error}"))
            } else {
                cleaned
                    .parse::<u32>()
                    .unwrap_or_else(|error| panic!("invalid u32 `{raw_value}` for {context}: {error}"))
            }
        }

        fn screaming_snake_to_pascal_case(identifier: &str) -> String {
            let mut pascal = String::with_capacity(identifier.len());
            for segment in identifier.split('_') {
                if segment.is_empty() {
                    continue;
                }
                let mut characters = segment.chars();
                if let Some(first_character) = characters.next() {
                    pascal.push(first_character.to_ascii_uppercase());
                    for character in characters {
                        pascal.push(character.to_ascii_lowercase());
                    }
                }
            }
            pascal
        }

        fn parse_pub_mod_vk_constants(source: &str) -> BTreeMap<String, u32> {
            let mut constants = BTreeMap::new();
            let mut inside_vk_module = false;
            let mut brace_depth: usize = 0;
            let mut found_vk_module = false;

            for line in source.lines() {
                let code_portion = line.split("//").next().unwrap_or("").trim();
                if !inside_vk_module {
                    if code_portion == "pub mod vk {" {
                        inside_vk_module = true;
                        found_vk_module = true;
                        brace_depth = 1;
                    }
                    continue;
                }

                let open_braces = code_portion.chars().filter(|&character| character == '{').count();
                let close_braces = code_portion.chars().filter(|&character| character == '}').count();
                brace_depth += open_braces;
                if close_braces >= brace_depth {
                    break;
                }
                brace_depth -= close_braces;

                if code_portion.is_empty() || code_portion.starts_with("#[") {
                    continue;
                }

                let declaration = code_portion
                    .strip_prefix("pub const ")
                    .and_then(|rest| rest.strip_suffix(';'))
                    .unwrap_or_else(|| {
                        panic!("unexpected statement inside `pub mod vk`: `{code_portion}`")
                    });
                let (name_and_type, raw_value) = declaration
                    .split_once('=')
                    .unwrap_or_else(|| panic!("invalid const declaration in `pub mod vk`: `{code_portion}`"));
                let (constant_name, constant_type) = name_and_type
                    .split_once(':')
                    .unwrap_or_else(|| panic!("missing type annotation in `pub mod vk`: `{code_portion}`"));
                assert_eq!(
                    constant_type.trim(),
                    "u32",
                    "expected `: u32` constant in `pub mod vk`, got `{code_portion}`"
                );
                let name = constant_name.trim().to_owned();
                let value = parse_u32_literal(raw_value, &format!("vk::{name}"));
                assert!(
                    constants.insert(name.clone(), value).is_none(),
                    "duplicate constant `vk::{name}` inside `pub mod vk`"
                );
            }

            assert!(
                found_vk_module,
                "failed to locate `pub mod vk {{` in native/cuju-ios/src/input.rs"
            );
            assert!(
                !constants.is_empty(),
                "`pub mod vk` parsed zero constants in native/cuju-ios/src/input.rs"
            );
            constants
        }

        fn schema_key_to_hid_usages(schema_name: &str) -> Option<&'static [u32]> {
            match schema_name {
                "Backspace" => Some(&[hid::DELETE_OR_BACKSPACE]),
                "Tab" => Some(&[hid::TAB]),
                "Enter" => Some(&[hid::RETURN_OR_ENTER, hid::KEYPAD_ENTER]),
                "Shift" => Some(&[hid::LEFT_SHIFT, hid::RIGHT_SHIFT]),
                "Control" => Some(&[hid::LEFT_CONTROL, hid::RIGHT_CONTROL]),
                "Alt" => Some(&[hid::LEFT_ALT, hid::RIGHT_ALT]),
                "Pause" => Some(&[hid::PAUSE]),
                "CapsLock" => Some(&[hid::CAPS_LOCK]),
                "Escape" => Some(&[hid::ESCAPE]),
                "Space" => Some(&[hid::SPACEBAR]),
                "PageUp" => Some(&[hid::PAGE_UP]),
                "PageDown" => Some(&[hid::PAGE_DOWN]),
                "End" => Some(&[hid::END]),
                "Home" => Some(&[hid::HOME]),
                "ArrowLeft" => Some(&[hid::LEFT_ARROW]),
                "ArrowUp" => Some(&[hid::UP_ARROW]),
                "ArrowRight" => Some(&[hid::RIGHT_ARROW]),
                "ArrowDown" => Some(&[hid::DOWN_ARROW]),
                "PrintScreen" => Some(&[hid::PRINT_SCREEN]),
                "Insert" => Some(&[hid::INSERT]),
                "Delete" => Some(&[hid::DELETE_FORWARD]),
                "A" => Some(&[hid::KEYBOARD_A]),
                "C" => Some(&[hid::KEYBOARD_A + 2]),
                "V" => Some(&[hid::KEYBOARD_A + 21]),
                "X" => Some(&[hid::KEYBOARD_A + 23]),
                "Y" => Some(&[hid::KEYBOARD_A + 24]),
                "Z" => Some(&[hid::KEYBOARD_Z]),
                "Meta" => Some(&[hid::LEFT_GUI, hid::RIGHT_GUI]),
                "ContextMenu" => Some(&[hid::APPLICATION]),
                "F1" => Some(&[hid::F1]),
                "F4" => Some(&[hid::F1 + 3]),
                "F10" => Some(&[hid::F1 + 9]),
                "NumLock" => Some(&[hid::KEYPAD_NUM_LOCK]),
                "ScrollLock" => Some(&[hid::SCROLL_LOCK]),
                _ => None,
            }
        }

        // Audited allowlist for schema keys that have no USB HID keyboard usage on iOS.
        // Every current key in `[keys.virtual_codes]` and `[keys.host_virtual_codes]` maps cleanly.
        const NO_HID_MAPPING_ALLOWLIST: &[&str] = &[];

        // Audited allowlist for verified extended `pub mod vk` constants not listed verbatim in
        // `protocol/schema.toml` (for example, `F2..=F12` checked as `F1 + offset`).
        const VERIFIED_EXTENDED_VK_CONSTANTS: &[(&str, &str, u32)] = &[];

        let schema_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol/schema.toml");
        let schema_source = fs::read_to_string(&schema_path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", schema_path.display()));

        let mut current_section = String::new();
        let mut schema_keys: BTreeMap<String, u32> = BTreeMap::new();
        let mut virtual_code_count: usize = 0;
        let mut host_virtual_code_count: usize = 0;
        for line in schema_source.lines() {
            let trimmed = line.split('#').next().unwrap_or("").trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(section) = trimmed
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                current_section = section.trim().to_owned();
                continue;
            }
            if (current_section == "keys.virtual_codes"
                || current_section == "keys.host_virtual_codes")
                && let Some((name, raw_value)) = trimmed.split_once('=')
            {
                let key_name = name.trim().to_owned();
                let parsed = parse_u32_literal(raw_value, &format!("schema `{key_name}`"));
                assert!(
                    schema_keys.insert(key_name.clone(), parsed).is_none(),
                    "duplicate schema key `{key_name}` across [keys.virtual_codes] and [keys.host_virtual_codes]"
                );
                if current_section == "keys.virtual_codes" {
                    virtual_code_count += 1;
                } else {
                    host_virtual_code_count += 1;
                }
            }
        }
        assert!(
            virtual_code_count > 0 && host_virtual_code_count > 0,
            "failed to parse both [keys.virtual_codes] ({virtual_code_count}) and [keys.host_virtual_codes] ({host_virtual_code_count})"
        );

        for &allowlisted_name in NO_HID_MAPPING_ALLOWLIST {
            assert!(
                schema_keys.contains_key(allowlisted_name),
                "stale entry `{allowlisted_name}` in NO_HID_MAPPING_ALLOWLIST"
            );
        }

        // Direction (a): Every key in `[keys.virtual_codes]` and `[keys.host_virtual_codes]`
        // must map from its USB HID usage(s) via `hid_usage_to_keycode` to the exact schema value.
        for (schema_name, &expected_code) in &schema_keys {
            if let Some(hid_usages) = schema_key_to_hid_usages(schema_name) {
                assert!(
                    !hid_usages.is_empty(),
                    "empty HID usage list for schema key `{schema_name}`"
                );
                for &usage in hid_usages {
                    assert_eq!(
                        hid_usage_to_keycode(usage),
                        expected_code,
                        "hid_usage_to_keycode(0x{usage:02X}) for schema key `{schema_name}` drifted from protocol/schema.toml"
                    );
                }
            } else if !NO_HID_MAPPING_ALLOWLIST.contains(&schema_name.as_str()) {
                panic!(
                    "protocol/schema.toml key `{schema_name} = {expected_code}` has no HID mapping check in cuju-ios::input"
                );
            }
        }

        // Verify contiguous F1..=F12 HID range matches `F1` base in `protocol/schema.toml`.
        let schema_f1 = schema_keys["F1"];
        for offset in 0u32..12u32 {
            assert_eq!(
                hid_usage_to_keycode(hid::F1 + offset),
                schema_f1 + offset,
                "hid_usage_to_keycode for F{} drifted from schema F1 base",
                offset + 1
            );
        }

        // Direction (b): Every `pub const` inside `pub mod vk` must be accounted for against
        // `protocol/schema.toml` (directly or via `VERIFIED_EXTENDED_VK_CONSTANTS`).
        let parsed_vk_constants = parse_pub_mod_vk_constants(include_str!("input.rs"));
        for &(constant_name, _, _) in VERIFIED_EXTENDED_VK_CONSTANTS {
            assert!(
                parsed_vk_constants.contains_key(constant_name),
                "stale entry `{constant_name}` in VERIFIED_EXTENDED_VK_CONSTANTS"
            );
        }
        for (constant_name, &actual_code) in &parsed_vk_constants {
            let schema_name = screaming_snake_to_pascal_case(constant_name);
            if let Some(&expected_code) = schema_keys.get(&schema_name) {
                assert_eq!(
                    actual_code, expected_code,
                    "vk::{constant_name} ({actual_code}) drifted from protocol/schema.toml `{schema_name}` ({expected_code})"
                );
            } else if let Some(&(_, base_schema_name, offset)) = VERIFIED_EXTENDED_VK_CONSTANTS
                .iter()
                .find(|&&(entry_name, _, _)| entry_name == constant_name)
            {
                let base_code = schema_keys
                    .get(base_schema_name)
                    .copied()
                    .unwrap_or_else(|| {
                        panic!("extended vk::{constant_name} references missing schema base `{base_schema_name}`")
                    });
                assert_eq!(
                    actual_code,
                    base_code + offset,
                    "extended vk::{constant_name} ({actual_code}) drifted from `{base_schema_name}` + {offset}"
                );
            } else {
                panic!(
                    "vk::{constant_name} = {actual_code} has no matching `{schema_name}` entry in protocol/schema.toml and is not in VERIFIED_EXTENDED_VK_CONSTANTS"
                );
            }
        }
    }
}

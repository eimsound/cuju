//! Android keycode/modifier translation, multi-touch `MotionEvent` state machine,
//! `InputConnection` UTF-16 <-> UTF-8 IME preedit/commit offset conversion, and predictive
//! back-gesture handling.

use cuju_platform::{KeyModifiers, PointerButton, WindowEvent};

use crate::abi;

/// Standard Cuju virtual key codes.
///
/// Divided into two explicitly audited groups:
/// 1. **Protocol-schema key codes**: 1-to-1 aligned with `protocol/schema.toml`
///    `[keys.virtual_codes]` and `[keys.host_virtual_codes]` (guarded by the host SSOT parity
///    unit test `virtual_key_codes_match_protocol_schema_ssot`).
/// 2. **Standard Win32 / DOM extended virtual key codes**: `0x30..=0x39`, `0x41..=0x5A`,
///    `F1..=F12` (`0x70..=0x7B`), `VK_BROWSER_BACK` (`0xA6`), `VK_BROWSER_FORWARD` (`0xA7`),
///    and `VK_OEM_1..=VK_OEM_7` (`0xBA..=0xDE`), defined by Win32 `WinUser.h` and W3C UI Events
///    (standard DOM/Win32 VK codes) and guarded by unit tests.
pub mod vk {
    // ---- (a) Schema-defined virtual key codes (`protocol/schema.toml`) ----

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

    /// All named constants backed directly by `protocol/schema.toml`
    /// `[keys.virtual_codes]` and `[keys.host_virtual_codes]` (ASCII letters `A..=Z` and
    /// function keys `F2..=F12` are derived dynamically from `b'A'` and `F1` in
    /// [`crate::input::android_keycode_to_vk`]).
    pub const SCHEMA_DEFINED_CONSTANTS: &[(&str, u32)] = &[
        ("Backspace", BACKSPACE),
        ("Tab", TAB),
        ("Enter", ENTER),
        ("Shift", SHIFT),
        ("Control", CONTROL),
        ("Alt", ALT),
        ("Pause", PAUSE),
        ("CapsLock", CAPS_LOCK),
        ("Escape", ESCAPE),
        ("Space", SPACE),
        ("PageUp", PAGE_UP),
        ("PageDown", PAGE_DOWN),
        ("End", END),
        ("Home", HOME),
        ("ArrowLeft", ARROW_LEFT),
        ("ArrowUp", ARROW_UP),
        ("ArrowRight", ARROW_RIGHT),
        ("ArrowDown", ARROW_DOWN),
        ("PrintScreen", PRINT_SCREEN),
        ("Insert", INSERT),
        ("Delete", DELETE),
        ("Meta", META),
        ("ContextMenu", CONTEXT_MENU),
        ("F1", F1),
        ("NumLock", NUM_LOCK),
        ("ScrollLock", SCROLL_LOCK),
    ];

    // ---- (b) Standard Win32 (`WinUser.h`) / W3C UI Events extended VK codes ----
    //
    // ASCII digits (`0x30..=0x39`), ASCII letters (`0x41..=0x5A`), and function keys `F1..=F12`
    // (`0x70..=0x7B`) are mapped arithmetically in `android_keycode_to_vk`. The browser
    // navigation and US-ANSI OEM punctuation constants below match standard Win32 `WinUser.h` /
    // W3C UI Events `keyCode` assignments.

    /// Standard Win32 `VK_BROWSER_BACK` (`0xA6`).
    pub const BROWSER_BACK: u32 = 0xA6;
    /// Standard Win32 `VK_BROWSER_FORWARD` (`0xA7`).
    pub const BROWSER_FORWARD: u32 = 0xA7;
    /// Standard Win32 `VK_OEM_1` (`0xBA`, `';:'` on US ANSI).
    pub const SEMICOLON: u32 = 0xBA;
    /// Standard Win32 `VK_OEM_PLUS` (`0xBB`, `'=+'`).
    pub const EQUAL: u32 = 0xBB;
    /// Standard Win32 `VK_OEM_COMMA` (`0xBC`, `',<'`).
    pub const COMMA: u32 = 0xBC;
    /// Standard Win32 `VK_OEM_MINUS` (`0xBD`, `'-_'`).
    pub const MINUS: u32 = 0xBD;
    /// Standard Win32 `VK_OEM_PERIOD` (`0xBE`, `'.>'`).
    pub const PERIOD: u32 = 0xBE;
    /// Standard Win32 `VK_OEM_2` (`0xBF`, `'/?'` on US ANSI).
    pub const SLASH: u32 = 0xBF;
    /// Standard Win32 `VK_OEM_3` (`0xC0`, `` '`~' `` on US ANSI).
    pub const BACKQUOTE: u32 = 0xC0;
    /// Standard Win32 `VK_OEM_4` (`0xDB`, `'[{'` on US ANSI).
    pub const BRACKET_LEFT: u32 = 0xDB;
    /// Standard Win32 `VK_OEM_5` (`0xDC`, `'\\|'` on US ANSI).
    pub const BACKSLASH: u32 = 0xDC;
    /// Standard Win32 `VK_OEM_6` (`0xDD`, `']}'` on US ANSI).
    pub const BRACKET_RIGHT: u32 = 0xDD;
    /// Standard Win32 `VK_OEM_7` (`0xDE`, `'\'"'` on US ANSI).
    pub const QUOTE: u32 = 0xDE;

    /// Complete table of standard Win32 / DOM extended VK codes defined outside `protocol/schema.toml`.
    pub const EXTENDED_WIN32_DOM_CONSTANTS: &[(&str, u32)] = &[
        ("VK_BROWSER_BACK", BROWSER_BACK),
        ("VK_BROWSER_FORWARD", BROWSER_FORWARD),
        ("VK_OEM_1", SEMICOLON),
        ("VK_OEM_PLUS", EQUAL),
        ("VK_OEM_COMMA", COMMA),
        ("VK_OEM_MINUS", MINUS),
        ("VK_OEM_PERIOD", PERIOD),
        ("VK_OEM_2", SLASH),
        ("VK_OEM_3", BACKQUOTE),
        ("VK_OEM_4", BRACKET_LEFT),
        ("VK_OEM_5", BACKSLASH),
        ("VK_OEM_6", BRACKET_RIGHT),
        ("VK_OEM_7", QUOTE),
    ];
}

/// Maps Android `AMETA_*` meta state bits into Cuju [`KeyModifiers`].
///
/// When `is_key_down` is `true`, also folds in the modifier corresponding to `keycode` itself
/// (matching Android's behavior where pressing Shift may report `AMETA_NONE` on the initial down).
pub const fn android_meta_to_modifiers(
    meta_state: i32,
    keycode: i32,
    is_key_down: bool,
) -> KeyModifiers {
    let mut bits = 0u32;
    if (meta_state & (abi::AMETA_SHIFT_ON | abi::AMETA_SHIFT_LEFT_ON | abi::AMETA_SHIFT_RIGHT_ON))
        != 0
    {
        bits |= KeyModifiers::SHIFT.bits();
    }
    if (meta_state & (abi::AMETA_CTRL_ON | abi::AMETA_CTRL_LEFT_ON | abi::AMETA_CTRL_RIGHT_ON)) != 0
    {
        bits |= KeyModifiers::CONTROL.bits();
    }
    if (meta_state & (abi::AMETA_ALT_ON | abi::AMETA_ALT_LEFT_ON | abi::AMETA_ALT_RIGHT_ON)) != 0 {
        bits |= KeyModifiers::ALT.bits();
    }
    if (meta_state & (abi::AMETA_META_ON | abi::AMETA_META_LEFT_ON | abi::AMETA_META_RIGHT_ON)) != 0
    {
        bits |= KeyModifiers::META.bits();
    }
    if (meta_state & abi::AMETA_CAPS_LOCK_ON) != 0 {
        bits |= KeyModifiers::CAPS_LOCK.bits();
    }
    if (meta_state & abi::AMETA_NUM_LOCK_ON) != 0 {
        bits |= KeyModifiers::NUM_LOCK.bits();
    }

    if is_key_down {
        match keycode {
            abi::AKEYCODE_SHIFT_LEFT | abi::AKEYCODE_SHIFT_RIGHT => {
                bits |= KeyModifiers::SHIFT.bits();
            }
            abi::AKEYCODE_CTRL_LEFT | abi::AKEYCODE_CTRL_RIGHT => {
                bits |= KeyModifiers::CONTROL.bits();
            }
            abi::AKEYCODE_ALT_LEFT | abi::AKEYCODE_ALT_RIGHT => {
                bits |= KeyModifiers::ALT.bits();
            }
            abi::AKEYCODE_META_LEFT | abi::AKEYCODE_META_RIGHT => {
                bits |= KeyModifiers::META.bits();
            }
            _ => {}
        }
    }

    KeyModifiers::from_bits_truncate(bits)
}

/// Maps an Android `AKEYCODE_*` constant to a Cuju virtual key code (`u32`).
pub const fn android_keycode_to_vk(keycode: i32) -> u32 {
    if keycode >= abi::AKEYCODE_A && keycode <= abi::AKEYCODE_Z {
        return (b'A' as u32) + (keycode - abi::AKEYCODE_A) as u32;
    }
    if keycode >= abi::AKEYCODE_0 && keycode <= abi::AKEYCODE_9 {
        return (b'0' as u32) + (keycode - abi::AKEYCODE_0) as u32;
    }
    if keycode >= abi::AKEYCODE_NUMPAD_0 && keycode <= abi::AKEYCODE_NUMPAD_9 {
        return (b'0' as u32) + (keycode - abi::AKEYCODE_NUMPAD_0) as u32;
    }
    if keycode >= abi::AKEYCODE_F1 && keycode <= abi::AKEYCODE_F12 {
        return vk::F1 + (keycode - abi::AKEYCODE_F1) as u32;
    }

    match keycode {
        abi::AKEYCODE_DEL => vk::BACKSPACE,
        abi::AKEYCODE_FORWARD_DEL => vk::DELETE,
        abi::AKEYCODE_ENTER | abi::AKEYCODE_NUMPAD_ENTER | abi::AKEYCODE_DPAD_CENTER => vk::ENTER,
        abi::AKEYCODE_TAB => vk::TAB,
        abi::AKEYCODE_SPACE => vk::SPACE,
        abi::AKEYCODE_ESCAPE => vk::ESCAPE,
        abi::AKEYCODE_CAPS_LOCK => vk::CAPS_LOCK,
        abi::AKEYCODE_NUM_LOCK => vk::NUM_LOCK,
        abi::AKEYCODE_SCROLL_LOCK => vk::SCROLL_LOCK,
        abi::AKEYCODE_INSERT => vk::INSERT,
        abi::AKEYCODE_MOVE_HOME => vk::HOME,
        abi::AKEYCODE_MOVE_END => vk::END,
        abi::AKEYCODE_PAGE_UP => vk::PAGE_UP,
        abi::AKEYCODE_PAGE_DOWN => vk::PAGE_DOWN,
        abi::AKEYCODE_DPAD_LEFT => vk::ARROW_LEFT,
        abi::AKEYCODE_DPAD_RIGHT => vk::ARROW_RIGHT,
        abi::AKEYCODE_DPAD_UP => vk::ARROW_UP,
        abi::AKEYCODE_DPAD_DOWN => vk::ARROW_DOWN,
        abi::AKEYCODE_SHIFT_LEFT | abi::AKEYCODE_SHIFT_RIGHT => vk::SHIFT,
        abi::AKEYCODE_CTRL_LEFT | abi::AKEYCODE_CTRL_RIGHT => vk::CONTROL,
        abi::AKEYCODE_ALT_LEFT | abi::AKEYCODE_ALT_RIGHT => vk::ALT,
        abi::AKEYCODE_META_LEFT | abi::AKEYCODE_META_RIGHT => vk::META,
        abi::AKEYCODE_SYSRQ => vk::PRINT_SCREEN,
        abi::AKEYCODE_BREAK => vk::PAUSE,
        abi::AKEYCODE_MENU => vk::CONTEXT_MENU,
        abi::AKEYCODE_BACK => vk::BROWSER_BACK,
        abi::AKEYCODE_FORWARD => vk::BROWSER_FORWARD,
        abi::AKEYCODE_SEMICOLON => vk::SEMICOLON,
        abi::AKEYCODE_EQUALS | abi::AKEYCODE_NUMPAD_EQUALS => vk::EQUAL,
        abi::AKEYCODE_COMMA | abi::AKEYCODE_NUMPAD_COMMA => vk::COMMA,
        abi::AKEYCODE_MINUS | abi::AKEYCODE_NUMPAD_SUBTRACT => vk::MINUS,
        abi::AKEYCODE_PERIOD | abi::AKEYCODE_NUMPAD_DOT => vk::PERIOD,
        abi::AKEYCODE_SLASH | abi::AKEYCODE_NUMPAD_DIVIDE => vk::SLASH,
        abi::AKEYCODE_GRAVE => vk::BACKQUOTE,
        abi::AKEYCODE_LEFT_BRACKET => vk::BRACKET_LEFT,
        abi::AKEYCODE_BACKSLASH => vk::BACKSLASH,
        abi::AKEYCODE_RIGHT_BRACKET => vk::BRACKET_RIGHT,
        abi::AKEYCODE_APOSTROPHE => vk::QUOTE,
        _ => {
            if keycode >= 0 {
                keycode as u32
            } else {
                0
            }
        }
    }
}

/// Translates an Android `KeyEvent` (down/up, repeat count, optional Unicode scalar) into Cuju
/// [`WindowEvent`]s (`KeyDown`/`KeyUp` plus optional `TextInput` for printable un-shortcut keys).
pub fn translate_android_key_event(
    keycode: i32,
    meta_state: i32,
    is_down: bool,
    repeat_count: u32,
    unicode_char: u32,
) -> Vec<WindowEvent> {
    let modifiers = android_meta_to_modifiers(meta_state, keycode, is_down);
    let virtual_key_code = android_keycode_to_vk(keycode);
    let mut output = Vec::with_capacity(2);
    if is_down {
        output.push(WindowEvent::KeyDown {
            key_code: virtual_key_code,
            modifiers,
            repeat: repeat_count > 0,
        });
        let shortcut = modifiers.contains(KeyModifiers::CONTROL)
            || modifiers.contains(KeyModifiers::ALT)
            || modifiers.contains(KeyModifiers::META);
        if !shortcut
            && unicode_char >= 0x20
            && unicode_char != 0x7F
            && let Some(character) = char::from_u32(unicode_char)
        {
            output.push(WindowEvent::TextInput {
                text: character.to_string(),
            });
        }
    } else {
        output.push(WindowEvent::KeyUp {
            key_code: virtual_key_code,
            modifiers,
        });
    }
    output
}

// ---- Multi-touch MotionEvent pointer state machine ----

/// A single pointer sample extracted from an Android `MotionEvent`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchPointerSample {
    pub pointer_id: i32,
    /// X coordinate in physical surface pixels.
    pub x_pixels: f32,
    /// Y coordinate in physical surface pixels.
    pub y_pixels: f32,
    pub tool_type: i32,
    pub pressure: f32,
}

/// Snapshot of an Android `MotionEvent` delivered to [`TouchPointerTracker`].
#[derive(Clone, Debug, PartialEq)]
pub struct AndroidMotionInput {
    /// Raw `MotionEvent.getAction()` value (action code in low byte, pointer index in bits 8..15).
    pub raw_action: i32,
    /// Event timestamp in milliseconds.
    pub event_time_milliseconds: u64,
    /// Active button bitmask (`AMOTION_EVENT_BUTTON_*`).
    pub button_state: i32,
    /// Active modifier bitmask (`AMETA_*`).
    pub meta_state: i32,
    /// Vertical scroll axis (`AMOTION_EVENT_AXIS_VSCROLL`), positive = up.
    pub vertical_scroll: f32,
    /// Horizontal scroll axis (`AMOTION_EVENT_AXIS_HSCROLL`), positive = right.
    pub horizontal_scroll: f32,
    /// Active pointers in this `MotionEvent`.
    pub pointers: Vec<TouchPointerSample>,
}

/// Tracks active touch/mouse pointers, primary pointer promotion on pointer-up, tap count,
/// touch slop, and scroll conversion across Android `MotionEvent` batches.
#[derive(Clone, Debug)]
pub struct TouchPointerTracker {
    /// Currently tracked primary pointer ID (`None` when no contact is active).
    primary_pointer_id: Option<i32>,
    /// Ordered list of active pointer IDs with their last logical `(x, y)` coordinates.
    active_pointers: Vec<(i32, f32, f32)>,
    /// Active primary button.
    primary_button: PointerButton,
    /// Last tap timestamp (ms), logical `(x, y)`, and consecutive tap count.
    last_tap_milliseconds: u64,
    last_tap_position: (f32, f32),
    tap_count: u32,
    /// Multi-tap window in milliseconds (Android default ~300 ms).
    double_tap_timeout_milliseconds: u64,
    /// Touch slop radius in logical pixels (Android default ~8–24 dp for double tap).
    touch_slop_logical: f32,
    /// Scroll wheel step multiplier in logical pixels per axis unit.
    scroll_step_logical: f32,
    /// Position where the current primary touch began (for slop tracking).
    down_position: Option<(f32, f32)>,
    /// Whether the current gesture exceeded touch slop (dragging).
    slop_exceeded: bool,
}

impl Default for TouchPointerTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl TouchPointerTracker {
    pub const DEFAULT_DOUBLE_TAP_TIMEOUT_MS: u64 = 300;
    pub const DEFAULT_TOUCH_SLOP_DP: f32 = 16.0;
    pub const DEFAULT_SCROLL_STEP_DP: f32 = 48.0;

    pub const fn new() -> Self {
        Self {
            primary_pointer_id: None,
            active_pointers: Vec::new(),
            primary_button: PointerButton::Primary,
            last_tap_milliseconds: 0,
            last_tap_position: (0.0, 0.0),
            tap_count: 0,
            double_tap_timeout_milliseconds: Self::DEFAULT_DOUBLE_TAP_TIMEOUT_MS,
            touch_slop_logical: Self::DEFAULT_TOUCH_SLOP_DP,
            scroll_step_logical: Self::DEFAULT_SCROLL_STEP_DP,
            down_position: None,
            slop_exceeded: false,
        }
    }

    /// Returns the currently active primary pointer ID, if any.
    pub const fn primary_pointer_id(&self) -> Option<i32> {
        self.primary_pointer_id
    }

    /// Returns the number of currently active contacts.
    pub fn active_pointer_count(&self) -> usize {
        self.active_pointers.len()
    }

    /// Returns `true` if the active primary pointer has moved beyond `touch_slop_logical`.
    pub const fn is_dragging(&self) -> bool {
        self.slop_exceeded
    }

    /// Resets all active pointer state (e.g. when a window loses focus or is cancelled).
    pub fn reset(&mut self) {
        self.primary_pointer_id = None;
        self.active_pointers.clear();
        self.down_position = None;
        self.slop_exceeded = false;
    }

    /// Processes an [`AndroidMotionInput`] at display density `scale` and emits zero or more
    /// Cuju [`WindowEvent`]s in logical pixels.
    pub fn process_motion(&mut self, input: &AndroidMotionInput, scale: f32) -> Vec<WindowEvent> {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let action = input.raw_action & abi::AMOTION_EVENT_ACTION_MASK;
        let action_index = ((input.raw_action & abi::AMOTION_EVENT_ACTION_POINTER_INDEX_MASK)
            >> abi::AMOTION_EVENT_ACTION_POINTER_INDEX_SHIFT) as usize;
        let modifiers = android_meta_to_modifiers(input.meta_state, abi::AKEYCODE_UNKNOWN, false);
        let mut output = Vec::new();

        match action {
            abi::AMOTION_EVENT_ACTION_DOWN => {
                let Some(pointer) = input
                    .pointers
                    .get(action_index)
                    .or_else(|| input.pointers.first())
                else {
                    return output;
                };
                let x = pointer.x_pixels / scale;
                let y = pointer.y_pixels / scale;
                let button = button_from_state(input.button_state, pointer.tool_type);

                let within_time = self.last_tap_milliseconds > 0
                    && input
                        .event_time_milliseconds
                        .saturating_sub(self.last_tap_milliseconds)
                        <= self.double_tap_timeout_milliseconds;
                let delta_x = x - self.last_tap_position.0;
                let delta_y = y - self.last_tap_position.1;
                let within_slop =
                    (delta_x * delta_x + delta_y * delta_y).sqrt() <= self.touch_slop_logical * 2.0;
                if within_time && within_slop {
                    self.tap_count = self.tap_count.saturating_add(1);
                } else {
                    self.tap_count = 1;
                }
                self.last_tap_milliseconds = input.event_time_milliseconds;
                self.last_tap_position = (x, y);

                self.active_pointers.clear();
                self.active_pointers.push((pointer.pointer_id, x, y));
                self.primary_pointer_id = Some(pointer.pointer_id);
                self.primary_button = button;
                self.down_position = Some((x, y));
                self.slop_exceeded = false;

                output.push(WindowEvent::PointerDown {
                    x,
                    y,
                    button,
                    click_count: self.tap_count,
                    modifiers,
                });
            }
            abi::AMOTION_EVENT_ACTION_POINTER_DOWN => {
                if let Some(pointer) = input.pointers.get(action_index) {
                    let x = pointer.x_pixels / scale;
                    let y = pointer.y_pixels / scale;
                    self.upsert_active_pointer(pointer.pointer_id, x, y);
                    if self.primary_pointer_id.is_none() {
                        self.primary_pointer_id = Some(pointer.pointer_id);
                        self.down_position = Some((x, y));
                        self.slop_exceeded = false;
                        output.push(WindowEvent::PointerDown {
                            x,
                            y,
                            button: self.primary_button,
                            click_count: 1,
                            modifiers,
                        });
                    }
                }
            }
            abi::AMOTION_EVENT_ACTION_MOVE => {
                // Refresh all tracked pointer positions.
                for pointer in &input.pointers {
                    let x = pointer.x_pixels / scale;
                    let y = pointer.y_pixels / scale;
                    self.upsert_active_pointer(pointer.pointer_id, x, y);
                }
                if let Some(primary_id) = self.primary_pointer_id
                    && let Some(pointer) = input
                        .pointers
                        .iter()
                        .find(|sample| sample.pointer_id == primary_id)
                {
                    let x = pointer.x_pixels / scale;
                    let y = pointer.y_pixels / scale;
                    if let Some((down_x, down_y)) = self.down_position {
                        let distance = ((x - down_x).powi(2) + (y - down_y).powi(2)).sqrt();
                        if distance >= self.touch_slop_logical {
                            self.slop_exceeded = true;
                        }
                    }
                    output.push(WindowEvent::PointerMove { x, y, modifiers });
                }
            }
            abi::AMOTION_EVENT_ACTION_POINTER_UP => {
                let Some(lifted_pointer) = input.pointers.get(action_index) else {
                    return output;
                };
                let lifted_id = lifted_pointer.pointer_id;
                let lifted_x = lifted_pointer.x_pixels / scale;
                let lifted_y = lifted_pointer.y_pixels / scale;
                self.active_pointers.retain(|(id, _, _)| *id != lifted_id);

                // Refresh remaining pointers from the batch.
                for (index, pointer) in input.pointers.iter().enumerate() {
                    if index != action_index {
                        self.upsert_active_pointer(
                            pointer.pointer_id,
                            pointer.x_pixels / scale,
                            pointer.y_pixels / scale,
                        );
                    }
                }

                if self.primary_pointer_id == Some(lifted_id) {
                    // Promote the next remaining pointer to primary (Android pointer-up index shift).
                    if let Some(&(next_id, next_x, next_y)) = self.active_pointers.first() {
                        self.primary_pointer_id = Some(next_id);
                        self.down_position = Some((next_x, next_y));
                        output.push(WindowEvent::PointerMove {
                            x: next_x,
                            y: next_y,
                            modifiers,
                        });
                    } else {
                        self.primary_pointer_id = None;
                        self.down_position = None;
                        self.slop_exceeded = false;
                        output.push(WindowEvent::PointerUp {
                            x: lifted_x,
                            y: lifted_y,
                            button: self.primary_button,
                            modifiers,
                        });
                    }
                }
            }
            abi::AMOTION_EVENT_ACTION_UP => {
                let (x, y) = input
                    .pointers
                    .get(action_index)
                    .or_else(|| input.pointers.first())
                    .map(|pointer| (pointer.x_pixels / scale, pointer.y_pixels / scale))
                    .or_else(|| {
                        self.active_pointers
                            .first()
                            .map(|&(_, last_x, last_y)| (last_x, last_y))
                    })
                    .unwrap_or((0.0, 0.0));
                let had_primary = self.primary_pointer_id.is_some();
                self.reset();
                if had_primary {
                    output.push(WindowEvent::PointerUp {
                        x,
                        y,
                        button: self.primary_button,
                        modifiers,
                    });
                }
            }
            abi::AMOTION_EVENT_ACTION_CANCEL => {
                if self.primary_pointer_id.is_some() || !self.active_pointers.is_empty() {
                    self.reset();
                    output.push(WindowEvent::PointerCancel);
                }
            }
            abi::AMOTION_EVENT_ACTION_HOVER_MOVE | abi::AMOTION_EVENT_ACTION_HOVER_ENTER => {
                if let Some(pointer) = input.pointers.first() {
                    output.push(WindowEvent::PointerMove {
                        x: pointer.x_pixels / scale,
                        y: pointer.y_pixels / scale,
                        modifiers,
                    });
                }
            }
            abi::AMOTION_EVENT_ACTION_HOVER_EXIT => {
                output.push(WindowEvent::PointerLeave);
            }
            abi::AMOTION_EVENT_ACTION_SCROLL => {
                let (x, y) = input
                    .pointers
                    .first()
                    .map(|pointer| (pointer.x_pixels / scale, pointer.y_pixels / scale))
                    .unwrap_or((0.0, 0.0));
                // Android AXIS_VSCROLL is positive when scrolling up; invert to match standard
                // screen-space scroll deltas (positive dy = scroll down).
                let delta_x = sanitize_finite(input.horizontal_scroll) * self.scroll_step_logical;
                let delta_y = -sanitize_finite(input.vertical_scroll) * self.scroll_step_logical;
                if delta_x != 0.0 || delta_y != 0.0 {
                    output.push(WindowEvent::Scroll {
                        x,
                        y,
                        dx: delta_x,
                        dy: delta_y,
                        modifiers,
                    });
                }
            }
            _ => {}
        }

        output
    }

    fn upsert_active_pointer(&mut self, pointer_id: i32, x: f32, y: f32) {
        if let Some(entry) = self
            .active_pointers
            .iter_mut()
            .find(|(id, _, _)| *id == pointer_id)
        {
            entry.1 = x;
            entry.2 = y;
        } else {
            self.active_pointers.push((pointer_id, x, y));
        }
    }
}

fn button_from_state(button_state: i32, _tool_type: i32) -> PointerButton {
    if (button_state & abi::AMOTION_EVENT_BUTTON_SECONDARY) != 0 {
        PointerButton::Secondary
    } else if (button_state & abi::AMOTION_EVENT_BUTTON_TERTIARY) != 0 {
        PointerButton::Middle
    } else {
        PointerButton::Primary
    }
}

#[inline]
fn sanitize_finite(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

// ---- InputConnection UTF-16 <-> UTF-8 IME conversion & state ----

/// Converts a UTF-16 code-unit offset inside `text` to the corresponding UTF-8 byte offset.
///
/// Clamps to `text.len()` if `utf16_offset` exceeds the string's UTF-16 length, and snaps to the
/// start of the enclosing scalar value if `utf16_offset` lands inside a surrogate pair (e.g. emoji
/// or supplementary CJK Plane 2 ideographs).
pub fn utf16_offset_to_utf8_byte(text: &str, utf16_offset: usize) -> usize {
    let mut utf16_position = 0usize;
    for (byte_index, character) in text.char_indices() {
        let utf16_length = character.len_utf16();
        if utf16_offset <= utf16_position {
            return byte_index;
        }
        if utf16_offset < utf16_position + utf16_length {
            // Landed between high and low surrogate: snap cleanly to scalar boundary.
            return byte_index;
        }
        utf16_position += utf16_length;
    }
    text.len()
}

/// Converts a UTF-8 byte offset inside `text` to the corresponding UTF-16 code-unit offset.
///
/// Clamps to `text.len()` and snaps backwards to the nearest UTF-8 character boundary if
/// `utf8_byte_offset` falls inside a multi-byte character.
pub fn utf8_byte_to_utf16_offset(text: &str, utf8_byte_offset: usize) -> usize {
    let clamped = utf8_byte_offset.min(text.len());
    let mut utf16_position = 0usize;
    for (byte_index, character) in text.char_indices() {
        if byte_index >= clamped {
            break;
        }
        if byte_index + character.len_utf8() > clamped {
            break;
        }
        utf16_position += character.len_utf16();
    }
    utf16_position
}

/// Converts an Android `InputConnection` UTF-16 selection range `(start_utf16, end_utf16)` into
/// an ordered `(start_utf8, end_utf8)` byte range inside `text`.
pub fn utf16_range_to_utf8(text: &str, start_utf16: usize, end_utf16: usize) -> (u32, u32) {
    let (lower, upper) = if start_utf16 <= end_utf16 {
        (start_utf16, end_utf16)
    } else {
        (end_utf16, start_utf16)
    };
    let start_byte = utf16_offset_to_utf8_byte(text, lower) as u32;
    let end_byte = utf16_offset_to_utf8_byte(text, upper) as u32;
    (start_byte, end_byte)
}

/// Tracks active Android `InputConnection` IME composition state and produces Cuju
/// [`WindowEvent::ImePreedit`] / [`WindowEvent::TextInput`] events with UTF-8 byte offsets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AndroidImeState {
    composing: bool,
    composing_text: String,
    cursor_utf8: u32,
}

impl AndroidImeState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_composing(&self) -> bool {
        self.composing
    }

    pub fn composing_text(&self) -> &str {
        &self.composing_text
    }

    /// Handles `InputConnection.setComposingText(text, newCursorPosition)`.
    ///
    /// Per Android `InputConnection` semantics:
    /// - `new_cursor_position > 0` places the caret relative to the end of `text` (`1` = immediately
    ///   after `text`, clamped to `text.len_utf16()`).
    /// - `new_cursor_position <= 0` places the caret relative to the start of `text` (`0` = at the
    ///   start of `text`, negative values = before the start of `text`, clamped to `0` within the
    ///   composing span).
    pub fn set_composing_text(&mut self, text: &str, new_cursor_position: i32) -> Vec<WindowEvent> {
        if text.is_empty() {
            if self.composing {
                self.composing = false;
                self.composing_text.clear();
                self.cursor_utf8 = 0;
                return vec![WindowEvent::ImePreedit {
                    cursor_start: 0,
                    cursor_end: 0,
                    text: String::new(),
                }];
            }
            return Vec::new();
        }

        let utf16_length = text.encode_utf16().count();
        let caret_utf16 = if new_cursor_position > 0 {
            utf16_length
                .saturating_add((new_cursor_position - 1) as usize)
                .min(utf16_length)
        } else {
            0
        };
        let caret_utf8 = utf16_offset_to_utf8_byte(text, caret_utf16) as u32;

        self.composing = true;
        self.composing_text.clear();
        self.composing_text.push_str(text);
        self.cursor_utf8 = caret_utf8;

        vec![WindowEvent::ImePreedit {
            cursor_start: caret_utf8,
            cursor_end: caret_utf8,
            text: self.composing_text.clone(),
        }]
    }

    /// Handles `InputConnection.commitText(text, newCursorPosition)`.
    pub fn commit_text(&mut self, text: &str) -> Vec<WindowEvent> {
        let was_composing = self.composing;
        self.composing = false;
        self.composing_text.clear();
        self.cursor_utf8 = 0;

        let mut events = Vec::with_capacity(2);
        if was_composing {
            events.push(WindowEvent::ImePreedit {
                cursor_start: 0,
                cursor_end: 0,
                text: String::new(),
            });
        }
        if !text.is_empty() {
            events.push(WindowEvent::TextInput {
                text: text.to_owned(),
            });
        }
        events
    }

    /// Handles `InputConnection.finishComposingText()`.
    pub fn finish_composing_text(&mut self) -> Vec<WindowEvent> {
        if !self.composing {
            return Vec::new();
        }
        let pending = std::mem::take(&mut self.composing_text);
        self.composing = false;
        self.cursor_utf8 = 0;
        let mut events = vec![WindowEvent::ImePreedit {
            cursor_start: 0,
            cursor_end: 0,
            text: String::new(),
        }];
        if !pending.is_empty() {
            events.push(WindowEvent::TextInput { text: pending });
        }
        events
    }

    /// Drops composition state without committing (e.g. focus lost or user tapped elsewhere).
    pub fn cancel_composing(&mut self) -> Option<WindowEvent> {
        if !self.composing {
            return None;
        }
        self.composing = false;
        self.composing_text.clear();
        self.cursor_utf8 = 0;
        Some(WindowEvent::ImePreedit {
            cursor_start: 0,
            cursor_end: 0,
            text: String::new(),
        })
    }
}

// ---- Predictive Back Gesture State Machine (Android 14+ `OnBackInvokedCallback`) ----

/// Edge from which an Android predictive back gesture originated.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BackGestureEdge {
    #[default]
    Left = 0,
    Right = 1,
}

/// Outcome of a predictive back gesture event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BackGestureAction {
    /// Gesture in progress (`progress` in `0.0..=1.0`); host may animate preview.
    Progress {
        progress: f32,
        edge: BackGestureEdge,
    },
    /// Gesture cancelled; restore normal state.
    Cancelled,
    /// Gesture committed while at least one popup was open: close the topmost popup.
    DismissTopPopup,
    /// Gesture committed with no popups open: forward to app as `Escape` / `CloseRequested`.
    DispatchAppBack,
}

/// Tracks Android 14+ predictive back gestures (`onBackStarted` / `onBackProgressed` /
/// `onBackCancelled` / `onBackInvoked`) and prioritizes dismissing open popups before app back.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BackGestureState {
    active: bool,
    edge: BackGestureEdge,
    progress: f32,
}

impl BackGestureState {
    pub const fn new() -> Self {
        Self {
            active: false,
            edge: BackGestureEdge::Left,
            progress: 0.0,
        }
    }

    pub const fn is_active(&self) -> bool {
        self.active
    }

    pub const fn progress(&self) -> f32 {
        self.progress
    }

    pub fn on_started(&mut self, edge: BackGestureEdge) -> BackGestureAction {
        self.active = true;
        self.edge = edge;
        self.progress = 0.0;
        BackGestureAction::Progress {
            progress: 0.0,
            edge,
        }
    }

    pub fn on_progressed(&mut self, progress: f32, edge: BackGestureEdge) -> BackGestureAction {
        let clamped = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.active = true;
        self.edge = edge;
        self.progress = clamped;
        BackGestureAction::Progress {
            progress: clamped,
            edge,
        }
    }

    pub fn on_cancelled(&mut self) -> BackGestureAction {
        self.active = false;
        self.progress = 0.0;
        BackGestureAction::Cancelled
    }

    pub fn on_invoked(&mut self, has_open_popups: bool) -> BackGestureAction {
        self.active = false;
        self.progress = 0.0;
        if has_open_popups {
            BackGestureAction::DismissTopPopup
        } else {
            BackGestureAction::DispatchAppBack
        }
    }
}

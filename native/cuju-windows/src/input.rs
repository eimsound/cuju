//! Win32 keyboard (`VK_*`), UTF-16 surrogate pair `WM_CHAR`, IMM32 composition/preedit state
//! machine, multi-click tracker, cursor shape (`IDC_*`) mapping, and `WM_POINTER*` / mouse wheel
//! delta conversion.

use cuju_platform::{CursorShape, KeyModifiers, PointerButton, WindowEvent};

/// Standard Win32 mouse wheel notch increment (`WHEEL_DELTA = 120`).
pub const WHEEL_DELTA: i16 = 120;

/// Default logical pixels scrolled per wheel notch (matches Win32 3 lines × 16 px = 48 px).
pub const DEFAULT_PIXELS_PER_NOTCH: f32 = 48.0;

/// Win32 virtual key constants (`winuser.h`).
pub mod win_vk {
    pub const VK_BACK: u32 = 0x08;
    pub const VK_TAB: u32 = 0x09;
    pub const VK_RETURN: u32 = 0x0D;
    pub const VK_SHIFT: u32 = 0x10;
    pub const VK_CONTROL: u32 = 0x11;
    pub const VK_MENU: u32 = 0x12;
    pub const VK_PAUSE: u32 = 0x13;
    pub const VK_CAPITAL: u32 = 0x14;
    pub const VK_ESCAPE: u32 = 0x1B;
    pub const VK_SPACE: u32 = 0x20;
    pub const VK_PRIOR: u32 = 0x21;
    pub const VK_NEXT: u32 = 0x22;
    pub const VK_END: u32 = 0x23;
    pub const VK_HOME: u32 = 0x24;
    pub const VK_LEFT: u32 = 0x25;
    pub const VK_UP: u32 = 0x26;
    pub const VK_RIGHT: u32 = 0x27;
    pub const VK_DOWN: u32 = 0x28;
    pub const VK_SNAPSHOT: u32 = 0x2C;
    pub const VK_INSERT: u32 = 0x2D;
    pub const VK_DELETE: u32 = 0x2E;
    pub const VK_LWIN: u32 = 0x5B;
    pub const VK_RWIN: u32 = 0x5C;
    pub const VK_APPS: u32 = 0x5D;
    pub const VK_NUMPAD0: u32 = 0x60;
    pub const VK_NUMPAD7: u32 = 0x67;
    pub const VK_NUMPAD9: u32 = 0x69;
    pub const VK_F1: u32 = 0x70;
    pub const VK_F12: u32 = 0x7B;
    pub const VK_F24: u32 = 0x87;
    pub const VK_NUMLOCK: u32 = 0x90;
    pub const VK_SCROLL: u32 = 0x91;
    pub const VK_LSHIFT: u32 = 0xA0;
    pub const VK_RSHIFT: u32 = 0xA1;
    pub const VK_LCONTROL: u32 = 0xA2;
    pub const VK_RCONTROL: u32 = 0xA3;
    pub const VK_LMENU: u32 = 0xA4;
    pub const VK_RMENU: u32 = 0xA5;
    pub const VK_PROCESSKEY: u32 = 0xE5;
    pub const VK_PACKET: u32 = 0xE7;
}

/// Cuju canonical virtual key codes (matching `cuju-wayland::keyboard::vk` & DOM/VK codes).
pub mod cuju_vk {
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

/// Standard Win32 cursor resource IDs (`MAKEINTRESOURCEW(IDC_*)`).
pub mod idc {
    pub const IDC_ARROW: usize = 32512;
    pub const IDC_IBEAM: usize = 32513;
    pub const IDC_WAIT: usize = 32514;
    pub const IDC_CROSS: usize = 32515;
    pub const IDC_SIZENWSE: usize = 32642;
    pub const IDC_SIZENESW: usize = 32643;
    pub const IDC_SIZEWE: usize = 32644;
    pub const IDC_SIZENS: usize = 32645;
    pub const IDC_SIZEALL: usize = 32646;
    pub const IDC_NO: usize = 32648;
    pub const IDC_HAND: usize = 32649;
    pub const IDC_APPSTARTING: usize = 32650;
}

/// Decoded metadata extracted from a Win32 `WM_KEYDOWN` / `WM_KEYUP` / `WM_SYSKEY*` `lParam`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Win32KeyLParam {
    pub repeat_count: u16,
    pub scan_code: u8,
    pub extended: bool,
    pub previous_key_state: bool,
    pub transition_up: bool,
}

impl Win32KeyLParam {
    /// Unpacks `lParam` from a Win32 key message.
    #[inline]
    pub const fn decode(l_param: isize) -> Self {
        let bits = l_param as usize;
        Self {
            repeat_count: (bits & 0xFFFF) as u16,
            scan_code: ((bits >> 16) & 0xFF) as u8,
            extended: (bits & (1 << 24)) != 0,
            previous_key_state: (bits & (1 << 30)) != 0,
            transition_up: (bits & (1 << 31)) != 0,
        }
    }

    /// Returns the extended scan code (`0xE000 | scan_code` when `extended` is set).
    #[inline]
    pub const fn full_scan_code(self) -> u16 {
        if self.extended {
            0xE000 | (self.scan_code as u16)
        } else {
            self.scan_code as u16
        }
    }
}

/// Snapshot of Win32 modifier key states (`GetKeyState` high bit & toggle bit).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Win32ModifierSnapshot {
    pub shift_down: bool,
    pub control_down: bool,
    pub alt_down: bool,
    pub left_win_down: bool,
    pub right_win_down: bool,
    pub caps_lock_toggled: bool,
    pub num_lock_toggled: bool,
}

impl Win32ModifierSnapshot {
    /// Converts the snapshot into Cuju [`KeyModifiers`].
    pub const fn to_key_modifiers(self) -> KeyModifiers {
        let mut bits = 0u32;
        if self.shift_down {
            bits |= KeyModifiers::SHIFT.bits();
        }
        if self.control_down {
            bits |= KeyModifiers::CONTROL.bits();
        }
        if self.alt_down {
            bits |= KeyModifiers::ALT.bits();
        }
        if self.left_win_down || self.right_win_down {
            bits |= KeyModifiers::META.bits();
        }
        if self.caps_lock_toggled {
            bits |= KeyModifiers::CAPS_LOCK.bits();
        }
        if self.num_lock_toggled {
            bits |= KeyModifiers::NUM_LOCK.bits();
        }
        KeyModifiers::from_bits_truncate(bits)
    }
}

/// Translates a Win32 virtual key (`wParam`) + scan code + extended flag into Cuju's canonical
/// `key_code: u32`.
///
/// - Normalizes `VK_LSHIFT`/`VK_RSHIFT` → `SHIFT`, `VK_LCONTROL`/`VK_RCONTROL` → `CONTROL`,
///   `VK_LMENU`/`VK_RMENU` → `ALT`, `VK_LWIN`/`VK_RWIN` → `META`.
/// - Preserves uppercase ASCII `'A'..='Z'` (`65..=90`), `'0'..='9'` (`48..=57`), `F1..=F24`
///   (`112..=135`), navigation/editing keys, and extended numpad Enter (`0xE01C` → `ENTER`).
/// - Returns `None` for `VK_PROCESSKEY` (consumed by active IME) and `VK_PACKET` (delivered via
///   `WM_CHAR`).
pub fn translate_win32_vk(vk: u32, scan_code: u8, extended: bool) -> Option<u32> {
    if vk == win_vk::VK_PROCESSKEY || vk == win_vk::VK_PACKET || vk == 0 {
        return None;
    }

    // Extended Enter on numpad (`scan_code = 0x1C`, `extended = true`) still maps to ENTER.
    if vk == win_vk::VK_RETURN && extended && scan_code == 0x1C {
        return Some(cuju_vk::ENTER);
    }

    if (win_vk::VK_F1..=win_vk::VK_F24).contains(&vk) {
        return Some(cuju_vk::F1 + (vk - win_vk::VK_F1));
    }

    // Numpad digits normalize to ASCII digits when NumLock is active (`VK_NUMPAD0..=9`).
    if (win_vk::VK_NUMPAD0..=win_vk::VK_NUMPAD9).contains(&vk) {
        return Some(u32::from(b'0') + (vk - win_vk::VK_NUMPAD0));
    }

    let code = match vk {
        win_vk::VK_BACK => cuju_vk::BACKSPACE,
        win_vk::VK_TAB => cuju_vk::TAB,
        win_vk::VK_RETURN => cuju_vk::ENTER,
        win_vk::VK_SHIFT | win_vk::VK_LSHIFT | win_vk::VK_RSHIFT => cuju_vk::SHIFT,
        win_vk::VK_CONTROL | win_vk::VK_LCONTROL | win_vk::VK_RCONTROL => cuju_vk::CONTROL,
        win_vk::VK_MENU | win_vk::VK_LMENU | win_vk::VK_RMENU => cuju_vk::ALT,
        win_vk::VK_PAUSE | 0x03 => cuju_vk::PAUSE,
        win_vk::VK_CAPITAL => cuju_vk::CAPS_LOCK,
        win_vk::VK_ESCAPE => cuju_vk::ESCAPE,
        win_vk::VK_SPACE => cuju_vk::SPACE,
        win_vk::VK_PRIOR => cuju_vk::PAGE_UP,
        win_vk::VK_NEXT => cuju_vk::PAGE_DOWN,
        win_vk::VK_END => cuju_vk::END,
        win_vk::VK_HOME => cuju_vk::HOME,
        win_vk::VK_LEFT => cuju_vk::ARROW_LEFT,
        win_vk::VK_UP => cuju_vk::ARROW_UP,
        win_vk::VK_RIGHT => cuju_vk::ARROW_RIGHT,
        win_vk::VK_DOWN => cuju_vk::ARROW_DOWN,
        win_vk::VK_SNAPSHOT => cuju_vk::PRINT_SCREEN,
        win_vk::VK_INSERT => cuju_vk::INSERT,
        win_vk::VK_DELETE => cuju_vk::DELETE,
        win_vk::VK_LWIN | win_vk::VK_RWIN => cuju_vk::META,
        win_vk::VK_APPS => cuju_vk::CONTEXT_MENU,
        win_vk::VK_NUMLOCK => cuju_vk::NUM_LOCK,
        win_vk::VK_SCROLL => cuju_vk::SCROLL_LOCK,
        // '0'..='9' and 'A'..='Z' match ASCII / DOM / Cuju directly.
        0x30..=0x39 | 0x41..=0x5A => vk,
        other => other,
    };
    Some(code)
}

/// Translates a Win32 `WM_KEYDOWN` / `WM_KEYUP` message into a [`WindowEvent`].
pub fn translate_key_message(
    is_down: bool,
    vk: u32,
    l_param: isize,
    modifiers: KeyModifiers,
) -> Option<WindowEvent> {
    let info = Win32KeyLParam::decode(l_param);
    let key_code = translate_win32_vk(vk, info.scan_code, info.extended)?;
    if is_down {
        Some(WindowEvent::KeyDown {
            key_code,
            modifiers,
            repeat: info.previous_key_state,
        })
    } else {
        Some(WindowEvent::KeyUp {
            key_code,
            modifiers,
        })
    }
}

/// Stateful UTF-16 surrogate pair decoder for Win32 `WM_CHAR` messages.
///
/// Windows sends supplementary Unicode characters (emoji, CJK Extension B+, math symbols `U+10000`
/// and above) as two consecutive `WM_CHAR` messages: first a high surrogate (`0xD800..=0xDBFF`),
/// then a low surrogate (`0xDC00..=0xDFFF`). This decoder reassembles valid pairs into a UTF-8
/// string, safely discards unpaired surrogates, and filters ASCII control characters (`< 0x20`
/// and `0x7F`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Utf16SurrogateDecoder {
    pending_high: Option<u16>,
}

impl Utf16SurrogateDecoder {
    /// Creates a fresh decoder with no pending surrogate.
    pub const fn new() -> Self {
        Self { pending_high: None }
    }

    /// Clears any stale pending high surrogate (e.g. on focus loss or `WM_KEYDOWN`).
    pub fn reset(&mut self) {
        self.pending_high = None;
    }

    /// Returns the currently buffered high surrogate, if any.
    pub const fn pending_high(&self) -> Option<u16> {
        self.pending_high
    }

    /// Feeds one UTF-16 code unit from `WM_CHAR` (`wParam as u16`).
    ///
    /// Returns `Some(String)` containing the decoded UTF-8 character when complete and printable,
    /// or `None` when buffering a high surrogate, discarding an unpaired surrogate, or ignoring a
    /// control character.
    pub fn push_code_unit(&mut self, unit: u16) -> Option<String> {
        if (0xD800..=0xDBFF).contains(&unit) {
            // High surrogate: replace any stale previous unpaired high surrogate cleanly.
            self.pending_high = Some(unit);
            return None;
        }

        if (0xDC00..=0xDFFF).contains(&unit) {
            // Low surrogate: pair with pending high surrogate or discard if unpaired.
            let high = self.pending_high.take()?;
            let high_ten = u32::from(high - 0xD800);
            let low_ten = u32::from(unit - 0xDC00);
            let scalar = 0x10000 + ((high_ten << 10) | low_ten);
            let ch = char::from_u32(scalar)?;
            return Some(ch.to_string());
        }

        // Non-surrogate BMP code unit: discard any stale unpaired high surrogate first.
        self.pending_high = None;

        // Ignore ASCII control characters (Ctrl+C = 0x03, Backspace = 0x08, CR = 0x0D, ESC = 0x1B, DEL = 0x7F).
        if unit < 0x20 || unit == 0x7F {
            return None;
        }

        let ch = char::from_u32(u32::from(unit))?;
        Some(ch.to_string())
    }
}

/// Stateful IMM32 composition / preedit state machine translating `WM_IME_STARTCOMPOSITION`,
/// `WM_IME_COMPOSITION`, and `WM_IME_ENDCOMPOSITION` into ordered Cuju [`WindowEvent`]s.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImeCompositionState {
    composing: bool,
    preedit_text: String,
    cursor_start: u32,
    cursor_end: u32,
}

impl ImeCompositionState {
    /// Creates an idle IME composition tracker.
    pub const fn new() -> Self {
        Self {
            composing: false,
            preedit_text: String::new(),
            cursor_start: 0,
            cursor_end: 0,
        }
    }

    /// Returns `true` while an IMM32 composition session is active.
    #[inline]
    pub const fn is_composing(&self) -> bool {
        self.composing
    }

    /// Returns the current preedit string.
    #[inline]
    pub fn preedit_text(&self) -> &str {
        &self.preedit_text
    }

    /// Handles `WM_IME_STARTCOMPOSITION`.
    pub fn on_start_composition(&mut self) {
        self.composing = true;
        self.preedit_text.clear();
        self.cursor_start = 0;
        self.cursor_end = 0;
    }

    /// Handles `WM_IME_COMPOSITION` given optional committed result string (`GCS_RESULTSTR`),
    /// optional updated preedit string (`GCS_COMPSTR`), and cursor position in UTF-16 code units
    /// (`GCS_CURSORPOS`).
    ///
    /// Returns the ordered [`WindowEvent`]s to emit (`ImePreedit` clear + `TextInput` on commit,
    /// and/or updated `ImePreedit` with UTF-8 byte cursor offsets).
    pub fn on_composition_update(
        &mut self,
        result_str: Option<&str>,
        comp_str: Option<&str>,
        cursor_utf16_offset: Option<u32>,
    ) -> Vec<WindowEvent> {
        let mut events = Vec::new();

        if let Some(committed) = result_str {
            if !self.preedit_text.is_empty() {
                self.preedit_text.clear();
                self.cursor_start = 0;
                self.cursor_end = 0;
                events.push(WindowEvent::ImePreedit {
                    cursor_start: 0,
                    cursor_end: 0,
                    text: String::new(),
                });
            }
            if !committed.is_empty() {
                events.push(WindowEvent::TextInput {
                    text: committed.to_owned(),
                });
            }
        }

        if let Some(preedit) = comp_str {
            self.composing = true;
            self.preedit_text.clear();
            self.preedit_text.push_str(preedit);
            let byte_offset = utf16_offset_to_utf8_byte_index(
                &self.preedit_text,
                cursor_utf16_offset.unwrap_or(u32::MAX),
            ) as u32;
            self.cursor_start = byte_offset;
            self.cursor_end = byte_offset;
            events.push(WindowEvent::ImePreedit {
                cursor_start: byte_offset,
                cursor_end: byte_offset,
                text: self.preedit_text.clone(),
            });
        }

        events
    }

    /// Handles `WM_IME_ENDCOMPOSITION`, emitting a clearing `ImePreedit` if one was active.
    pub fn on_end_composition(&mut self) -> Option<WindowEvent> {
        let had_preedit = !self.preedit_text.is_empty();
        self.composing = false;
        self.preedit_text.clear();
        self.cursor_start = 0;
        self.cursor_end = 0;
        if had_preedit {
            Some(WindowEvent::ImePreedit {
                cursor_start: 0,
                cursor_end: 0,
                text: String::new(),
            })
        } else {
            None
        }
    }
}

/// Converts a UTF-16 code-unit offset (as returned by `GCS_CURSORPOS`) into a valid UTF-8 byte
/// index in `s`.
pub fn utf16_offset_to_utf8_byte_index(s: &str, utf16_offset: u32) -> usize {
    let mut u16_seen = 0u32;
    for (byte_idx, ch) in s.char_indices() {
        if u16_seen >= utf16_offset {
            return byte_idx;
        }
        u16_seen = u16_seen.saturating_add(ch.len_utf16() as u32);
    }
    s.len()
}

/// System double-click time and DPI-scaled spatial tolerance (`GetDoubleClickTime`,
/// `SM_CXDOUBLECLK`, `SM_CYDOUBLECLK`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DoubleClickMetrics {
    pub time_ms: u32,
    pub cx_px: i32,
    pub cy_px: i32,
}

impl Default for DoubleClickMetrics {
    fn default() -> Self {
        Self {
            time_ms: 500,
            cx_px: 4,
            cy_px: 4,
        }
    }
}

/// Tracks multi-click sequences (single, double, triple, …) matching Win32's
/// `GetDoubleClickTime()` and DPI-scaled `SM_CXDOUBLECLK` / `SM_CYDOUBLECLK` bounds.
#[derive(Clone, Debug)]
pub struct MultiClickTracker {
    last_button: PointerButton,
    last_time_ms: u32,
    last_x_px: i32,
    last_y_px: i32,
    click_count: u32,
    has_last: bool,
}

impl Default for MultiClickTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl MultiClickTracker {
    /// Creates a fresh click tracker.
    pub const fn new() -> Self {
        Self {
            last_button: PointerButton::None,
            last_time_ms: 0,
            last_x_px: 0,
            last_y_px: 0,
            click_count: 0,
            has_last: false,
        }
    }

    /// Resets click history (e.g. on focus loss or pointer cancel).
    pub fn reset(&mut self) {
        self.has_last = false;
        self.click_count = 0;
        self.last_button = PointerButton::None;
    }

    /// Registers a button press at device-pixel coordinates `(x_px, y_px)` with message timestamp
    /// `time_ms`, returning the resolved `click_count` (`1`, `2`, `3`, …).
    pub fn register_press(
        &mut self,
        button: PointerButton,
        x_px: i32,
        y_px: i32,
        time_ms: u32,
        metrics: DoubleClickMetrics,
    ) -> u32 {
        let half_x = (metrics.cx_px.max(2) + 1) / 2;
        let half_y = (metrics.cy_px.max(2) + 1) / 2;
        let elapsed = time_ms.wrapping_sub(self.last_time_ms);

        let within_sequence = self.has_last
            && self.last_button == button
            && elapsed <= metrics.time_ms
            && (x_px - self.last_x_px).abs() <= half_x
            && (y_px - self.last_y_px).abs() <= half_y;

        if within_sequence {
            self.click_count = self.click_count.saturating_add(1);
        } else {
            self.click_count = 1;
        }
        self.last_button = button;
        self.last_time_ms = time_ms;
        self.last_x_px = x_px;
        self.last_y_px = y_px;
        self.has_last = true;
        self.click_count
    }
}

/// Maps a Cuju [`CursorShape`] to its standard Win32 `IDC_*` resource ID (`None` for `Hidden`).
pub const fn cursor_shape_to_idc(shape: CursorShape) -> Option<usize> {
    match shape {
        CursorShape::Default => Some(idc::IDC_ARROW),
        CursorShape::Pointer => Some(idc::IDC_HAND),
        CursorShape::Text => Some(idc::IDC_IBEAM),
        CursorShape::Crosshair => Some(idc::IDC_CROSS),
        CursorShape::Move | CursorShape::Grab | CursorShape::Grabbing => Some(idc::IDC_SIZEALL),
        CursorShape::Wait => Some(idc::IDC_WAIT),
        CursorShape::Progress => Some(idc::IDC_APPSTARTING),
        CursorShape::NotAllowed => Some(idc::IDC_NO),
        CursorShape::ResizeN | CursorShape::ResizeS | CursorShape::ResizeNs => {
            Some(idc::IDC_SIZENS)
        }
        CursorShape::ResizeE | CursorShape::ResizeW | CursorShape::ResizeEw => {
            Some(idc::IDC_SIZEWE)
        }
        CursorShape::ResizeNe | CursorShape::ResizeSw | CursorShape::ResizeNesw => {
            Some(idc::IDC_SIZENESW)
        }
        CursorShape::ResizeNw | CursorShape::ResizeSe | CursorShape::ResizeNwse => {
            Some(idc::IDC_SIZENWSE)
        }
        CursorShape::Hidden => None,
    }
}

/// Converts a Win32 `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL` signed `wParam` high-word delta
/// (in `WHEEL_DELTA = 120` increments) into logical scroll pixels.
///
/// For vertical wheel (`WM_MOUSEWHEEL`), positive `raw_delta` scrolls UP (content moves down,
/// negative `dy` in Cuju's screen-down coordinate convention). For horizontal wheel
/// (`WM_MOUSEHWHEEL`), positive `raw_delta` scrolls RIGHT (positive `dx`).
#[inline]
pub fn wheel_delta_to_scroll_px(
    raw_delta: i16,
    horizontal: bool,
    pixels_per_notch: f32,
) -> (f32, f32) {
    let notches = f32::from(raw_delta) / f32::from(WHEEL_DELTA);
    let px = notches * pixels_per_notch;
    if horizontal { (px, 0.0) } else { (0.0, -px) }
}

/// Extracts the signed 16-bit wheel delta from a Win32 `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL` `wParam`.
#[inline]
pub const fn wheel_delta_from_wparam(w_param: usize) -> i16 {
    ((w_param >> 16) & 0xFFFF) as u16 as i16
}

/// Extracts signed `(x, y)` coordinates from a Win32 mouse/pointer `lParam` (`GET_X_LPARAM` / `GET_Y_LPARAM`).
#[inline]
pub const fn point_from_lparam(l_param: isize) -> (i32, i32) {
    let x = (l_param & 0xFFFF) as u16 as i16 as i32;
    let y = ((l_param >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

/// Extracts the Win32 `WM_POINTER*` pointer ID (`GET_POINTERID_WPARAM`).
#[inline]
pub const fn pointer_id_from_wparam(w_param: usize) -> u16 {
    (w_param & 0xFFFF) as u16
}

/// Decodes a `WM_POINTER*` button from `POINTER_INFO` flags (`POINTER_FLAG_FIRSTBUTTON` = `0x10`,
/// `POINTER_FLAG_SECONDBUTTON` = `0x20`, `POINTER_FLAG_THIRDBUTTON` = `0x40`).
#[inline]
pub const fn pointer_button_from_flags(pointer_flags: u32) -> PointerButton {
    const POINTER_FLAG_FIRSTBUTTON: u32 = 0x0000_0010;
    const POINTER_FLAG_SECONDBUTTON: u32 = 0x0000_0020;
    const POINTER_FLAG_THIRDBUTTON: u32 = 0x0000_0040;

    if pointer_flags & POINTER_FLAG_SECONDBUTTON != 0 {
        PointerButton::Secondary
    } else if pointer_flags & POINTER_FLAG_THIRDBUTTON != 0 {
        PointerButton::Middle
    } else if pointer_flags & POINTER_FLAG_FIRSTBUTTON != 0 {
        PointerButton::Primary
    } else {
        PointerButton::None
    }
}

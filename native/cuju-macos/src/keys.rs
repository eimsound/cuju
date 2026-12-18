//! macOS `NSEvent` virtual keycode (`kVK_*`), modifier flag, cursor shape, and backdrop material
//! mappings to Cuju domain types.

use cuju_platform::{CursorShape, KeyModifiers, WindowMaterial};

use crate::abi::appkit;
use crate::abi::{NSInteger, NSUInteger};

/// Standard Cuju/DOM virtual key codes matching `cuju_wayland::keyboard::vk`.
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
    pub const SEMICOLON: u32 = b';' as u32;
    pub const EQUAL: u32 = b'=' as u32;
    pub const COMMA: u32 = b',' as u32;
    pub const MINUS: u32 = b'-' as u32;
    pub const PERIOD: u32 = b'.' as u32;
    pub const SLASH: u32 = b'/' as u32;
    pub const BACKQUOTE: u32 = b'`' as u32;
    pub const BRACKET_LEFT: u32 = b'[' as u32;
    pub const BACKSLASH: u32 = b'\\' as u32;
    pub const BRACKET_RIGHT: u32 = b']' as u32;
    pub const QUOTE: u32 = b'\'' as u32;
}

/// Carbon/AppKit virtual key code constants (`kVK_*` from `<HIToolbox/Events.h>`).
pub mod kvk {
    pub const ANSI_A: u16 = 0x00;
    pub const ANSI_S: u16 = 0x01;
    pub const ANSI_D: u16 = 0x02;
    pub const ANSI_F: u16 = 0x03;
    pub const ANSI_H: u16 = 0x04;
    pub const ANSI_G: u16 = 0x05;
    pub const ANSI_Z: u16 = 0x06;
    pub const ANSI_X: u16 = 0x07;
    pub const ANSI_C: u16 = 0x08;
    pub const ANSI_V: u16 = 0x09;
    pub const ANSI_B: u16 = 0x0B;
    pub const ANSI_Q: u16 = 0x0C;
    pub const ANSI_W: u16 = 0x0D;
    pub const ANSI_E: u16 = 0x0E;
    pub const ANSI_R: u16 = 0x0F;
    pub const ANSI_Y: u16 = 0x10;
    pub const ANSI_T: u16 = 0x11;
    pub const ANSI_1: u16 = 0x12;
    pub const ANSI_2: u16 = 0x13;
    pub const ANSI_3: u16 = 0x14;
    pub const ANSI_4: u16 = 0x15;
    pub const ANSI_6: u16 = 0x16;
    pub const ANSI_5: u16 = 0x17;
    pub const ANSI_EQUAL: u16 = 0x18;
    pub const ANSI_9: u16 = 0x19;
    pub const ANSI_7: u16 = 0x1A;
    pub const ANSI_MINUS: u16 = 0x1B;
    pub const ANSI_8: u16 = 0x1C;
    pub const ANSI_0: u16 = 0x1D;
    pub const ANSI_RIGHT_BRACKET: u16 = 0x1E;
    pub const ANSI_O: u16 = 0x1F;
    pub const ANSI_U: u16 = 0x20;
    pub const ANSI_LEFT_BRACKET: u16 = 0x21;
    pub const ANSI_I: u16 = 0x22;
    pub const ANSI_P: u16 = 0x23;
    pub const RETURN: u16 = 0x24;
    pub const ANSI_L: u16 = 0x25;
    pub const ANSI_J: u16 = 0x26;
    pub const ANSI_QUOTE: u16 = 0x27;
    pub const ANSI_K: u16 = 0x28;
    pub const ANSI_SEMICOLON: u16 = 0x29;
    pub const ANSI_BACKSLASH: u16 = 0x2A;
    pub const ANSI_COMMA: u16 = 0x2B;
    pub const ANSI_SLASH: u16 = 0x2C;
    pub const ANSI_N: u16 = 0x2D;
    pub const ANSI_M: u16 = 0x2E;
    pub const ANSI_PERIOD: u16 = 0x2F;
    pub const TAB: u16 = 0x30;
    pub const SPACE: u16 = 0x31;
    pub const ANSI_GRAVE: u16 = 0x32;
    pub const DELETE: u16 = 0x33;
    pub const ENTER_NUMPAD_ISO: u16 = 0x34;
    pub const ESCAPE: u16 = 0x35;
    pub const RIGHT_COMMAND: u16 = 0x36;
    pub const COMMAND: u16 = 0x37;
    pub const SHIFT: u16 = 0x38;
    pub const CAPS_LOCK: u16 = 0x39;
    pub const OPTION: u16 = 0x3A;
    pub const CONTROL: u16 = 0x3B;
    pub const RIGHT_SHIFT: u16 = 0x3C;
    pub const RIGHT_OPTION: u16 = 0x3D;
    pub const RIGHT_CONTROL: u16 = 0x3E;
    pub const FUNCTION: u16 = 0x3F;
    pub const F17: u16 = 0x40;
    pub const ANSI_KEYPAD_CLEAR: u16 = 0x47;
    pub const ANSI_KEYPAD_ENTER: u16 = 0x4C;
    pub const F18: u16 = 0x4F;
    pub const F19: u16 = 0x50;
    pub const ANSI_KEYPAD_0: u16 = 0x52;
    pub const ANSI_KEYPAD_1: u16 = 0x53;
    pub const ANSI_KEYPAD_2: u16 = 0x54;
    pub const ANSI_KEYPAD_3: u16 = 0x55;
    pub const ANSI_KEYPAD_4: u16 = 0x56;
    pub const ANSI_KEYPAD_5: u16 = 0x57;
    pub const ANSI_KEYPAD_6: u16 = 0x58;
    pub const ANSI_KEYPAD_7: u16 = 0x59;
    pub const F20: u16 = 0x5A;
    pub const ANSI_KEYPAD_8: u16 = 0x5B;
    pub const ANSI_KEYPAD_9: u16 = 0x5C;
    pub const F5: u16 = 0x60;
    pub const F6: u16 = 0x61;
    pub const F7: u16 = 0x62;
    pub const F3: u16 = 0x63;
    pub const F8: u16 = 0x64;
    pub const F9: u16 = 0x65;
    pub const F11: u16 = 0x67;
    pub const F13: u16 = 0x69;
    pub const F16: u16 = 0x6A;
    pub const F14: u16 = 0x6B;
    pub const F10: u16 = 0x6D;
    pub const CONTEXT_MENU: u16 = 0x6E;
    pub const F12: u16 = 0x6F;
    pub const F15: u16 = 0x71;
    pub const HELP: u16 = 0x72;
    pub const HOME: u16 = 0x73;
    pub const PAGE_UP: u16 = 0x74;
    pub const FORWARD_DELETE: u16 = 0x75;
    pub const F4: u16 = 0x76;
    pub const END: u16 = 0x77;
    pub const F2: u16 = 0x78;
    pub const PAGE_DOWN: u16 = 0x79;
    pub const F1: u16 = 0x7A;
    pub const LEFT_ARROW: u16 = 0x7B;
    pub const RIGHT_ARROW: u16 = 0x7C;
    pub const DOWN_ARROW: u16 = 0x7D;
    pub const UP_ARROW: u16 = 0x7E;
}

/// Translates a macOS `NSEvent.keyCode` (`kVK_*`, `0x00..=0x7F`) into a Cuju virtual `key_code: u32`.
///
/// Letters map to uppercase ASCII (`65..=90`), digits to `48..=57`, navigation/editing/function
/// keys to standard DOM/VK codes matching `cuju-wayland`, and unknown key codes return `0`.
pub const fn mac_keycode_to_cuju(virtual_key: u16) -> u32 {
    match virtual_key {
        kvk::ANSI_A => b'A' as u32,
        kvk::ANSI_B => b'B' as u32,
        kvk::ANSI_C => b'C' as u32,
        kvk::ANSI_D => b'D' as u32,
        kvk::ANSI_E => b'E' as u32,
        kvk::ANSI_F => b'F' as u32,
        kvk::ANSI_G => b'G' as u32,
        kvk::ANSI_H => b'H' as u32,
        kvk::ANSI_I => b'I' as u32,
        kvk::ANSI_J => b'J' as u32,
        kvk::ANSI_K => b'K' as u32,
        kvk::ANSI_L => b'L' as u32,
        kvk::ANSI_M => b'M' as u32,
        kvk::ANSI_N => b'N' as u32,
        kvk::ANSI_O => b'O' as u32,
        kvk::ANSI_P => b'P' as u32,
        kvk::ANSI_Q => b'Q' as u32,
        kvk::ANSI_R => b'R' as u32,
        kvk::ANSI_S => b'S' as u32,
        kvk::ANSI_T => b'T' as u32,
        kvk::ANSI_U => b'U' as u32,
        kvk::ANSI_V => b'V' as u32,
        kvk::ANSI_W => b'W' as u32,
        kvk::ANSI_X => b'X' as u32,
        kvk::ANSI_Y => b'Y' as u32,
        kvk::ANSI_Z => b'Z' as u32,
        kvk::ANSI_0 | kvk::ANSI_KEYPAD_0 => b'0' as u32,
        kvk::ANSI_1 | kvk::ANSI_KEYPAD_1 => b'1' as u32,
        kvk::ANSI_2 | kvk::ANSI_KEYPAD_2 => b'2' as u32,
        kvk::ANSI_3 | kvk::ANSI_KEYPAD_3 => b'3' as u32,
        kvk::ANSI_4 | kvk::ANSI_KEYPAD_4 => b'4' as u32,
        kvk::ANSI_5 | kvk::ANSI_KEYPAD_5 => b'5' as u32,
        kvk::ANSI_6 | kvk::ANSI_KEYPAD_6 => b'6' as u32,
        kvk::ANSI_7 | kvk::ANSI_KEYPAD_7 => b'7' as u32,
        kvk::ANSI_8 | kvk::ANSI_KEYPAD_8 => b'8' as u32,
        kvk::ANSI_9 | kvk::ANSI_KEYPAD_9 => b'9' as u32,
        kvk::ANSI_EQUAL => vk::EQUAL,
        kvk::ANSI_MINUS => vk::MINUS,
        kvk::ANSI_LEFT_BRACKET => vk::BRACKET_LEFT,
        kvk::ANSI_RIGHT_BRACKET => vk::BRACKET_RIGHT,
        kvk::ANSI_QUOTE => vk::QUOTE,
        kvk::ANSI_SEMICOLON => vk::SEMICOLON,
        kvk::ANSI_BACKSLASH => vk::BACKSLASH,
        kvk::ANSI_COMMA => vk::COMMA,
        kvk::ANSI_SLASH => vk::SLASH,
        kvk::ANSI_PERIOD => vk::PERIOD,
        kvk::ANSI_GRAVE => vk::BACKQUOTE,
        kvk::RETURN | kvk::ENTER_NUMPAD_ISO | kvk::ANSI_KEYPAD_ENTER => vk::ENTER,
        kvk::TAB => vk::TAB,
        kvk::SPACE => vk::SPACE,
        kvk::DELETE => vk::BACKSPACE,
        kvk::FORWARD_DELETE => vk::DELETE,
        kvk::ESCAPE => vk::ESCAPE,
        kvk::COMMAND | kvk::RIGHT_COMMAND => vk::META,
        kvk::SHIFT | kvk::RIGHT_SHIFT => vk::SHIFT,
        kvk::CAPS_LOCK => vk::CAPS_LOCK,
        kvk::OPTION | kvk::RIGHT_OPTION => vk::ALT,
        kvk::CONTROL | kvk::RIGHT_CONTROL => vk::CONTROL,
        kvk::ANSI_KEYPAD_CLEAR => vk::NUM_LOCK,
        kvk::CONTEXT_MENU => vk::CONTEXT_MENU,
        kvk::HELP => vk::INSERT,
        kvk::HOME => vk::HOME,
        kvk::END => vk::END,
        kvk::PAGE_UP => vk::PAGE_UP,
        kvk::PAGE_DOWN => vk::PAGE_DOWN,
        kvk::LEFT_ARROW => vk::ARROW_LEFT,
        kvk::RIGHT_ARROW => vk::ARROW_RIGHT,
        kvk::DOWN_ARROW => vk::ARROW_DOWN,
        kvk::UP_ARROW => vk::ARROW_UP,
        kvk::F1 => vk::F1,
        kvk::F2 => vk::F1 + 1,
        kvk::F3 => vk::F1 + 2,
        kvk::F4 => vk::F1 + 3,
        kvk::F5 => vk::F1 + 4,
        kvk::F6 => vk::F1 + 5,
        kvk::F7 => vk::F1 + 6,
        kvk::F8 => vk::F1 + 7,
        kvk::F9 => vk::F1 + 8,
        kvk::F10 => vk::F1 + 9,
        kvk::F11 => vk::F1 + 10,
        kvk::F12 => vk::F1 + 11,
        kvk::F13 => vk::F1 + 12,
        kvk::F14 => vk::F1 + 13,
        kvk::F15 => vk::F1 + 14,
        kvk::F16 => vk::F1 + 15,
        kvk::F17 => vk::F1 + 16,
        kvk::F18 => vk::F1 + 17,
        kvk::F19 => vk::F1 + 18,
        kvk::F20 => vk::F1 + 19,
        _ => 0,
    }
}

/// Translates `NSEventModifierFlags` into Cuju [`KeyModifiers`].
pub const fn translate_modifiers(ns_flags: NSUInteger) -> KeyModifiers {
    let mut bits = 0u32;
    if (ns_flags & appkit::MOD_FLAG_SHIFT) != 0 {
        bits |= KeyModifiers::SHIFT.bits();
    }
    if (ns_flags & appkit::MOD_FLAG_CONTROL) != 0 {
        bits |= KeyModifiers::CONTROL.bits();
    }
    if (ns_flags & appkit::MOD_FLAG_OPTION) != 0 {
        bits |= KeyModifiers::ALT.bits();
    }
    if (ns_flags & appkit::MOD_FLAG_COMMAND) != 0 {
        bits |= KeyModifiers::META.bits();
    }
    if (ns_flags & appkit::MOD_FLAG_CAPS_LOCK) != 0 {
        bits |= KeyModifiers::CAPS_LOCK.bits();
    }
    if (ns_flags & appkit::MOD_FLAG_NUMERIC_PAD) != 0 {
        bits |= KeyModifiers::NUM_LOCK.bits();
    }
    KeyModifiers::from_bits_truncate(bits)
}

/// Decoded `flagsChanged:` modifier key transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModifierKeyTransition {
    pub key_code: u32,
    pub modifiers: KeyModifiers,
    pub is_down: bool,
    pub is_caps_lock: bool,
}

/// Translates a macOS `flagsChanged:` `(virtual_key, modifier_flags)` event into a key press or
/// release transition using IOKit's left/right device-dependent modifier masks.
pub const fn translate_flags_changed(
    virtual_key: u16,
    ns_flags: NSUInteger,
) -> Option<ModifierKeyTransition> {
    let (mask, key_code) = match virtual_key {
        kvk::SHIFT => (appkit::DEVICE_LEFT_SHIFT, vk::SHIFT),
        kvk::RIGHT_SHIFT => (appkit::DEVICE_RIGHT_SHIFT, vk::SHIFT),
        kvk::CONTROL => (appkit::DEVICE_LEFT_CONTROL, vk::CONTROL),
        kvk::RIGHT_CONTROL => (appkit::DEVICE_RIGHT_CONTROL, vk::CONTROL),
        kvk::OPTION => (appkit::DEVICE_LEFT_OPTION, vk::ALT),
        kvk::RIGHT_OPTION => (appkit::DEVICE_RIGHT_OPTION, vk::ALT),
        kvk::COMMAND => (appkit::DEVICE_LEFT_COMMAND, vk::META),
        kvk::RIGHT_COMMAND => (appkit::DEVICE_RIGHT_COMMAND, vk::META),
        kvk::CAPS_LOCK => (appkit::MOD_FLAG_CAPS_LOCK, vk::CAPS_LOCK),
        _ => return None,
    };

    let is_caps_lock = virtual_key == kvk::CAPS_LOCK;
    let is_down = is_caps_lock || (ns_flags & mask) != 0;
    Some(ModifierKeyTransition {
        key_code,
        modifiers: translate_modifiers(ns_flags),
        is_down,
        is_caps_lock,
    })
}

/// AppKit cursor lookup recipe for a [`CursorShape`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacCursorRecipe {
    /// Hide the cursor (`[NSCursor hide]`).
    Hidden,
    /// Zero-argument class selector on `NSCursor` (e.g. `"arrowCursor"`).
    Selector(&'static str),
    /// macOS 15+ `[NSCursor frameResizeCursorFromPosition:inDirections:]` with fallback selector.
    FrameResize {
        position: NSUInteger,
        fallback_selector: &'static str,
    },
}

/// Maps a Cuju [`CursorShape`] to its AppKit `NSCursor` selector or macOS 15 frame resize recipe.
pub const fn map_cursor_shape(shape: CursorShape) -> MacCursorRecipe {
    match shape {
        CursorShape::Hidden => MacCursorRecipe::Hidden,
        CursorShape::Pointer => MacCursorRecipe::Selector("pointingHandCursor"),
        CursorShape::Text => MacCursorRecipe::Selector("IBeamCursor"),
        CursorShape::Crosshair => MacCursorRecipe::Selector("crosshairCursor"),
        CursorShape::Grab => MacCursorRecipe::Selector("openHandCursor"),
        CursorShape::Grabbing => MacCursorRecipe::Selector("closedHandCursor"),
        CursorShape::NotAllowed => MacCursorRecipe::Selector("operationNotAllowedCursor"),
        CursorShape::ResizeN | CursorShape::ResizeS | CursorShape::ResizeNs => {
            MacCursorRecipe::FrameResize {
                position: appkit::FRAME_RESIZE_TOP,
                fallback_selector: "resizeUpDownCursor",
            }
        }
        CursorShape::ResizeE | CursorShape::ResizeW | CursorShape::ResizeEw => {
            MacCursorRecipe::FrameResize {
                position: appkit::FRAME_RESIZE_LEFT,
                fallback_selector: "resizeLeftRightCursor",
            }
        }
        CursorShape::ResizeNw | CursorShape::ResizeSe | CursorShape::ResizeNwse => {
            MacCursorRecipe::FrameResize {
                position: appkit::FRAME_RESIZE_TOP | appkit::FRAME_RESIZE_LEFT,
                fallback_selector: "arrowCursor",
            }
        }
        CursorShape::ResizeNe | CursorShape::ResizeSw | CursorShape::ResizeNesw => {
            MacCursorRecipe::FrameResize {
                position: appkit::FRAME_RESIZE_TOP | appkit::FRAME_RESIZE_RIGHT,
                fallback_selector: "arrowCursor",
            }
        }
        CursorShape::Default | CursorShape::Move | CursorShape::Wait | CursorShape::Progress => {
            MacCursorRecipe::Selector("arrowCursor")
        }
    }
}

/// Returns the primary `NSCursor` selector name for `shape` (`None` for [`CursorShape::Hidden`]).
pub const fn cursor_selector_name(shape: CursorShape) -> Option<&'static str> {
    match map_cursor_shape(shape) {
        MacCursorRecipe::Hidden => None,
        MacCursorRecipe::Selector(selector) => Some(selector),
        MacCursorRecipe::FrameResize {
            fallback_selector, ..
        } => Some(fallback_selector),
    }
}

/// Native macOS backdrop material recipe (`NSVisualEffectView` or macOS 26 `NSGlassEffectView`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacMaterialRecipe {
    /// No system material (opaque or custom-drawn window background).
    None,
    /// `NSVisualEffectView` with explicit `NSVisualEffectMaterial` and `NSVisualEffectBlendingMode`.
    VisualEffect {
        material: NSInteger,
        blending_mode: NSInteger,
        state: NSInteger,
    },
    /// macOS 26+ `NSGlassEffectView` (Liquid Glass) with `NSGlassEffectViewStyle`.
    Glass { style: NSInteger },
}

/// Maps Cuju [`WindowMaterial`] to the corresponding macOS `NSVisualEffectView` or
/// `NSGlassEffectView` recipe.
///
/// When `glass_available` is `true` (runtime `objc_getClass("NSGlassEffectView") != null` on
/// macOS 26+), [`WindowMaterial::Vibrancy`] selects `NSGlassEffectView` (regular Liquid Glass),
/// falling back cleanly to `NSVisualEffectMaterialPopover` behind-window vibrancy on earlier macOS.
pub const fn map_window_material(
    material: WindowMaterial,
    glass_available: bool,
) -> MacMaterialRecipe {
    match material {
        WindowMaterial::None => MacMaterialRecipe::None,
        WindowMaterial::Blur => MacMaterialRecipe::VisualEffect {
            material: appkit::VISUAL_EFFECT_MATERIAL_HUD_WINDOW,
            blending_mode: appkit::VISUAL_EFFECT_BLENDING_BEHIND_WINDOW,
            state: appkit::VISUAL_EFFECT_STATE_ACTIVE,
        },
        WindowMaterial::Acrylic => MacMaterialRecipe::VisualEffect {
            material: appkit::VISUAL_EFFECT_MATERIAL_MENU,
            blending_mode: appkit::VISUAL_EFFECT_BLENDING_BEHIND_WINDOW,
            state: appkit::VISUAL_EFFECT_STATE_ACTIVE,
        },
        WindowMaterial::Mica => MacMaterialRecipe::VisualEffect {
            material: appkit::VISUAL_EFFECT_MATERIAL_UNDER_WINDOW_BACKGROUND,
            blending_mode: appkit::VISUAL_EFFECT_BLENDING_BEHIND_WINDOW,
            state: appkit::VISUAL_EFFECT_STATE_FOLLOWS_WINDOW_ACTIVE,
        },
        WindowMaterial::MicaAlt => MacMaterialRecipe::VisualEffect {
            material: appkit::VISUAL_EFFECT_MATERIAL_SIDEBAR,
            blending_mode: appkit::VISUAL_EFFECT_BLENDING_BEHIND_WINDOW,
            state: appkit::VISUAL_EFFECT_STATE_FOLLOWS_WINDOW_ACTIVE,
        },
        WindowMaterial::Vibrancy => {
            if glass_available {
                MacMaterialRecipe::Glass {
                    style: appkit::GLASS_EFFECT_STYLE_REGULAR,
                }
            } else {
                MacMaterialRecipe::VisualEffect {
                    material: appkit::VISUAL_EFFECT_MATERIAL_POPOVER,
                    blending_mode: appkit::VISUAL_EFFECT_BLENDING_BEHIND_WINDOW,
                    state: appkit::VISUAL_EFFECT_STATE_ACTIVE,
                }
            }
        }
    }
}

/// Converts a UTF-16 code-unit index inside `text` into its corresponding UTF-8 byte offset.
///
/// Indices pointing into the middle of a UTF-16 surrogate pair snap to the start byte of that
/// Unicode scalar value; indices at or past the end of `text` clamp to `text.len()`.
pub fn utf16_index_to_utf8_byte(text: &str, utf16_index: usize) -> usize {
    let mut utf16_offset = 0usize;
    for (byte_index, character) in text.char_indices() {
        let next_utf16_offset = utf16_offset + character.len_utf16();
        if utf16_index < next_utf16_offset {
            return byte_index;
        }
        utf16_offset = next_utf16_offset;
    }
    text.len()
}

/// Precomputes an `O(N)` UTF-16 code-unit index to UTF-8 byte offset lookup table for `text`.
///
/// The returned table has length `text.encode_utf16().count() + 1`, with the final entry equal to
/// `text.len()`. Both code units of a surrogate pair map to the starting byte of that scalar value,
/// matching [`utf16_index_to_utf8_byte`].
pub fn utf16_to_utf8_table(text: &str) -> Vec<usize> {
    let mut table = Vec::with_capacity(text.len().saturating_add(1));
    for (byte_index, character) in text.char_indices() {
        table.push(byte_index);
        if character.len_utf16() == 2 {
            table.push(byte_index);
        }
    }
    table.push(text.len());
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycode_table_covers_letters_digits_nav_and_function_keys() {
        assert_eq!(mac_keycode_to_cuju(kvk::ANSI_A), b'A' as u32);
        assert_eq!(mac_keycode_to_cuju(kvk::ANSI_P), b'P' as u32);
        assert_eq!(mac_keycode_to_cuju(kvk::ANSI_Z), b'Z' as u32);
        assert_eq!(mac_keycode_to_cuju(kvk::ANSI_0), b'0' as u32);
        assert_eq!(mac_keycode_to_cuju(kvk::ANSI_9), b'9' as u32);
        assert_eq!(mac_keycode_to_cuju(kvk::RETURN), vk::ENTER);
        assert_eq!(mac_keycode_to_cuju(kvk::DELETE), vk::BACKSPACE);
        assert_eq!(mac_keycode_to_cuju(kvk::FORWARD_DELETE), vk::DELETE);
        assert_eq!(mac_keycode_to_cuju(kvk::ESCAPE), vk::ESCAPE);
        assert_eq!(mac_keycode_to_cuju(kvk::TAB), vk::TAB);
        assert_eq!(mac_keycode_to_cuju(kvk::SPACE), vk::SPACE);
        assert_eq!(mac_keycode_to_cuju(kvk::LEFT_ARROW), vk::ARROW_LEFT);
        assert_eq!(mac_keycode_to_cuju(kvk::UP_ARROW), vk::ARROW_UP);
        assert_eq!(mac_keycode_to_cuju(kvk::RIGHT_ARROW), vk::ARROW_RIGHT);
        assert_eq!(mac_keycode_to_cuju(kvk::DOWN_ARROW), vk::ARROW_DOWN);
        assert_eq!(mac_keycode_to_cuju(kvk::F1), vk::F1);
        assert_eq!(mac_keycode_to_cuju(kvk::F12), vk::F1 + 11);
        assert_eq!(mac_keycode_to_cuju(kvk::COMMAND), vk::META);
        assert_eq!(mac_keycode_to_cuju(0xFFFF), 0);
    }

    #[test]
    fn modifier_flags_and_flags_changed_transitions() {
        let flags = appkit::MOD_FLAG_COMMAND
            | appkit::MOD_FLAG_SHIFT
            | appkit::MOD_FLAG_OPTION
            | appkit::MOD_FLAG_CONTROL
            | appkit::MOD_FLAG_CAPS_LOCK
            | appkit::DEVICE_LEFT_COMMAND;
        let modifiers = translate_modifiers(flags);
        assert!(modifiers.contains(KeyModifiers::META));
        assert!(modifiers.contains(KeyModifiers::SHIFT));
        assert!(modifiers.contains(KeyModifiers::ALT));
        assert!(modifiers.contains(KeyModifiers::CONTROL));
        assert!(modifiers.contains(KeyModifiers::CAPS_LOCK));

        let command_down = translate_flags_changed(kvk::COMMAND, flags).unwrap();
        assert_eq!(command_down.key_code, vk::META);
        assert!(command_down.is_down);
        assert!(!command_down.is_caps_lock);

        let right_command_up = translate_flags_changed(kvk::RIGHT_COMMAND, flags).unwrap();
        assert_eq!(right_command_up.key_code, vk::META);
        assert!(!right_command_up.is_down);

        let caps_lock = translate_flags_changed(kvk::CAPS_LOCK, 0).unwrap();
        assert_eq!(caps_lock.key_code, vk::CAPS_LOCK);
        assert!(caps_lock.is_caps_lock);
        assert!(caps_lock.is_down);

        assert!(translate_flags_changed(kvk::ANSI_A, 0).is_none());
    }

    #[test]
    fn cursor_and_material_mappings_are_complete() {
        assert_eq!(
            map_cursor_shape(CursorShape::Hidden),
            MacCursorRecipe::Hidden
        );
        assert_eq!(cursor_selector_name(CursorShape::Hidden), None);
        assert_eq!(
            cursor_selector_name(CursorShape::Pointer),
            Some("pointingHandCursor")
        );
        assert_eq!(cursor_selector_name(CursorShape::Text), Some("IBeamCursor"));
        assert_eq!(
            cursor_selector_name(CursorShape::Grab),
            Some("openHandCursor")
        );
        assert_eq!(
            cursor_selector_name(CursorShape::Grabbing),
            Some("closedHandCursor")
        );
        assert!(matches!(
            map_cursor_shape(CursorShape::ResizeEw),
            MacCursorRecipe::FrameResize { .. }
        ));

        assert_eq!(
            map_window_material(WindowMaterial::None, false),
            MacMaterialRecipe::None
        );
        assert_eq!(
            map_window_material(WindowMaterial::Vibrancy, true),
            MacMaterialRecipe::Glass {
                style: appkit::GLASS_EFFECT_STYLE_REGULAR
            }
        );
        assert!(matches!(
            map_window_material(WindowMaterial::Vibrancy, false),
            MacMaterialRecipe::VisualEffect {
                material: appkit::VISUAL_EFFECT_MATERIAL_POPOVER,
                ..
            }
        ));
        assert!(matches!(
            map_window_material(WindowMaterial::Mica, false),
            MacMaterialRecipe::VisualEffect {
                material: appkit::VISUAL_EFFECT_MATERIAL_UNDER_WINDOW_BACKGROUND,
                ..
            }
        ));
    }

    #[test]
    fn utf16_to_utf8_conversion_covers_ascii_multibyte_cjk_and_surrogate_pairs() {
        // Empty string
        assert_eq!(utf16_index_to_utf8_byte("", 0), 0);
        assert_eq!(utf16_index_to_utf8_byte("", 5), 0);
        assert_eq!(utf16_to_utf8_table(""), vec![0]);

        // Pure ASCII
        assert_eq!(utf16_index_to_utf8_byte("hello", 0), 0);
        assert_eq!(utf16_index_to_utf8_byte("hello", 3), 3);
        assert_eq!(utf16_index_to_utf8_byte("hello", 5), 5);
        assert_eq!(utf16_index_to_utf8_byte("hello", 99), 5);
        assert_eq!(utf16_to_utf8_table("hello"), vec![0, 1, 2, 3, 4, 5]);

        // Mixed ASCII (1B, 1 u16), Latin-1 2-byte 'é' (2B, 1 u16), CJK 3-byte '中' (3B, 1 u16),
        // Emoji 4-byte '😀' (4B, 2 u16 surrogate pair), and trailing ASCII 'b' (1B, 1 u16).
        let mixed = "aé中😀b";
        assert_eq!(mixed.len(), 1 + 2 + 3 + 4 + 1);
        assert_eq!(mixed.encode_utf16().count(), 6);

        let expected = vec![0, 1, 3, 6, 6, 10, 11];
        let table = utf16_to_utf8_table(mixed);
        assert_eq!(table, expected);

        for (utf16_index, &byte_index) in expected.iter().enumerate() {
            assert_eq!(
                utf16_index_to_utf8_byte(mixed, utf16_index),
                byte_index,
                "mismatch at utf16 index {utf16_index}"
            );
            assert!(mixed.is_char_boundary(byte_index));
        }
        // Out-of-bounds (including NSRange::NOT_FOUND) clamps safely to byte len.
        assert_eq!(utf16_index_to_utf8_byte(mixed, 100), mixed.len());
        assert_eq!(utf16_index_to_utf8_byte(mixed, usize::MAX), mixed.len());

        // Multiple CJK + emoji sequence for IME preedit selection slices
        let ime = "日本語🚀テスト";
        let start = utf16_index_to_utf8_byte(ime, 3); // start of 🚀
        let end = utf16_index_to_utf8_byte(ime, 5); // end of 🚀 (2 UTF-16 code units)
        assert_eq!(&ime[start..end], "🚀");
        let mid_surrogate = utf16_index_to_utf8_byte(ime, 4);
        assert_eq!(mid_surrogate, start);
    }

    #[test]
    fn virtual_key_codes_match_protocol_schema() {
        let schema = include_str!("../../../protocol/schema.toml");
        let extract_table = |header: &str| -> std::collections::BTreeMap<String, u32> {
            let start = schema
                .find(header)
                .unwrap_or_else(|| panic!("schema.toml missing `{header}`"));
            let section = &schema[start + header.len()..];
            let end = section.find("\n[").unwrap_or(section.len());
            let mut entries = std::collections::BTreeMap::new();
            for line in section[..end].lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                if let Some((key, value)) = trimmed.split_once('=') {
                    let parsed: u32 = value
                        .trim()
                        .parse()
                        .unwrap_or_else(|error| panic!("invalid integer in {header}: {error}"));
                    entries.insert(key.trim().to_owned(), parsed);
                }
            }
            entries
        };

        let virtual_codes = extract_table("[keys.virtual_codes]");
        let host_virtual_codes = extract_table("[keys.host_virtual_codes]");

        let core_expected: &[(&str, u32)] = &[
            ("Backspace", vk::BACKSPACE),
            ("Tab", vk::TAB),
            ("Enter", vk::ENTER),
            ("Escape", vk::ESCAPE),
            ("Space", vk::SPACE),
            ("PageUp", vk::PAGE_UP),
            ("PageDown", vk::PAGE_DOWN),
            ("End", vk::END),
            ("Home", vk::HOME),
            ("ArrowLeft", vk::ARROW_LEFT),
            ("ArrowUp", vk::ARROW_UP),
            ("ArrowRight", vk::ARROW_RIGHT),
            ("ArrowDown", vk::ARROW_DOWN),
            ("Delete", vk::DELETE),
            ("A", mac_keycode_to_cuju(kvk::ANSI_A)),
            ("C", mac_keycode_to_cuju(kvk::ANSI_C)),
            ("V", mac_keycode_to_cuju(kvk::ANSI_V)),
            ("X", mac_keycode_to_cuju(kvk::ANSI_X)),
            ("Y", mac_keycode_to_cuju(kvk::ANSI_Y)),
            ("Z", mac_keycode_to_cuju(kvk::ANSI_Z)),
            ("ContextMenu", vk::CONTEXT_MENU),
            ("F4", mac_keycode_to_cuju(kvk::F4)),
            ("F10", mac_keycode_to_cuju(kvk::F10)),
        ];
        assert_eq!(core_expected.len(), virtual_codes.len());
        for &(name, actual) in core_expected {
            assert_eq!(
                actual, virtual_codes[name],
                "macOS key code for `{name}` drifted from protocol/schema.toml"
            );
        }

        let host_expected: &[(&str, u32)] = &[
            ("Shift", vk::SHIFT),
            ("Control", vk::CONTROL),
            ("Alt", vk::ALT),
            ("Pause", vk::PAUSE),
            ("CapsLock", vk::CAPS_LOCK),
            ("PrintScreen", vk::PRINT_SCREEN),
            ("Insert", vk::INSERT),
            ("Meta", vk::META),
            ("F1", vk::F1),
            ("NumLock", vk::NUM_LOCK),
            ("ScrollLock", vk::SCROLL_LOCK),
        ];
        assert_eq!(host_expected.len(), host_virtual_codes.len());
        for &(name, actual) in host_expected {
            assert_eq!(
                actual, host_virtual_codes[name],
                "macOS host virtual key code for `{name}` drifted from protocol/schema.toml"
            );
        }
    }
}

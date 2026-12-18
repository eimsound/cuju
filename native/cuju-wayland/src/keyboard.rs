//! XKB keyboard translation (`xkbcommon`, `wayland` feature only, zero X11) for Wayland seats.

use std::os::fd::{FromRawFd, OwnedFd, RawFd};

use cuju_platform::KeyModifiers;
use xkbcommon::xkb::{self, Keycode};

use crate::clever_ffi;

/// Standard virtual key codes emitted in [`cuju_platform::WindowEvent::KeyDown`] / `KeyUp`.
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

/// Maps an XKB keysym to a Cuju virtual `key_code: u32`.
///
/// Letters normalize to uppercase ASCII (`'A'..='Z'` = `65..=90`), digits to `'0'..='9'` (`48..=57`),
/// navigation/editing/modifier/function keys to standard DOM/VK codes, and unknown keysyms fall
/// back to the raw keysym value.
pub fn keysym_to_keycode(keysym: u32) -> u32 {
    clever_ffi::keysym_to_keycode(keysym)
}

/// Fallback mapping from Linux evdev scan code (`wl_keyboard.key` raw value, before `+ 8`)
/// when no XKB keymap has been loaded yet.
pub fn evdev_to_fallback_keycode(linux_code: u32) -> u32 {
    clever_ffi::evdev_to_fallback_keycode(linux_code)
}

/// Result of translating a single Wayland `wl_keyboard.key` event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslatedKey {
    pub key_code: u32,
    pub keysym: u32,
    pub modifiers: KeyModifiers,
    pub text: Option<String>,
}

/// Owns the `xkbcommon` context, compiled keymap, state, and cached modifier indices.
pub struct XkbKeyboard {
    context: xkb::Context,
    keymap: Option<xkb::Keymap>,
    state: Option<xkb::State>,
    shift_modifier: xkb::ModIndex,
    control_modifier: xkb::ModIndex,
    alt_modifier: xkb::ModIndex,
    meta_modifier: xkb::ModIndex,
    caps_lock_modifier: xkb::ModIndex,
    num_lock_modifier: xkb::ModIndex,
    level3_modifier: xkb::ModIndex,
}

impl XkbKeyboard {
    /// Creates an empty keyboard context awaiting a Wayland `wl_keyboard.keymap` event.
    pub fn new() -> Self {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        Self {
            context,
            keymap: None,
            state: None,
            shift_modifier: xkb::MOD_INVALID,
            control_modifier: xkb::MOD_INVALID,
            alt_modifier: xkb::MOD_INVALID,
            meta_modifier: xkb::MOD_INVALID,
            caps_lock_modifier: xkb::MOD_INVALID,
            num_lock_modifier: xkb::MOD_INVALID,
            level3_modifier: xkb::MOD_INVALID,
        }
    }

    /// Loads a default RMLVO keymap (e.g. US QWERTY when `layout` is `"us"`).
    /// Useful for unit tests and headless key-translation checks.
    pub fn load_from_names(&mut self, layout: &str) -> bool {
        let Some(keymap) = xkb::Keymap::new_from_names(
            &self.context,
            "",
            "",
            layout,
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        ) else {
            return false;
        };
        self.install_keymap(keymap);
        true
    }

    /// Loads an XKB v1 keymap from a Wayland `wl_keyboard.keymap` file descriptor.
    ///
    /// Takes ownership of `fd` and always closes it before returning.
    ///
    /// # Safety
    /// `fd` must be a valid owned file descriptor received from `wl_keyboard.keymap` with at least
    /// `size` readable bytes.
    pub unsafe fn load_from_wayland_fd(&mut self, format: u32, fd: RawFd, size: u32) -> bool {
        if fd < 0 {
            return false;
        }
        // SAFETY: Wayland transfers ownership of the keymap fd to the client.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        if format != crate::sys::op::WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 || size == 0 {
            return false;
        }
        let loaded = unsafe {
            xkb::Keymap::new_from_fd(
                &self.context,
                owned,
                size as usize,
                xkb::KEYMAP_FORMAT_TEXT_V1,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )
        };
        match loaded {
            Ok(Some(keymap)) => {
                self.install_keymap(keymap);
                true
            }
            _ => false,
        }
    }

    fn install_keymap(&mut self, keymap: xkb::Keymap) {
        self.shift_modifier = keymap.mod_get_index(xkb::MOD_NAME_SHIFT);
        self.control_modifier = keymap.mod_get_index(xkb::MOD_NAME_CTRL);
        self.alt_modifier = keymap.mod_get_index(xkb::MOD_NAME_ALT);
        self.meta_modifier = keymap.mod_get_index(xkb::MOD_NAME_LOGO);
        self.caps_lock_modifier = keymap.mod_get_index(xkb::MOD_NAME_CAPS);
        self.num_lock_modifier = keymap.mod_get_index(xkb::MOD_NAME_NUM);
        self.level3_modifier = keymap.mod_get_index(xkb::MOD_NAME_ISO_LEVEL3_SHIFT);
        let state = xkb::State::new(&keymap);
        self.keymap = Some(keymap);
        self.state = Some(state);
    }

    /// Applies modifier and layout masks from `wl_keyboard.modifiers`.
    pub fn update_mask(
        &mut self,
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    ) {
        if let Some(state) = &mut self.state {
            state.update_mask(depressed, latched, locked, 0, 0, group);
        }
    }

    /// Returns the currently active [`KeyModifiers`].
    pub fn modifiers(&self) -> KeyModifiers {
        let Some(state) = &self.state else {
            return KeyModifiers::empty();
        };
        let is_active = |index: xkb::ModIndex| -> bool {
            index != xkb::MOD_INVALID && state.mod_index_is_active(index, xkb::STATE_MODS_EFFECTIVE)
        };
        let mut modifiers = KeyModifiers::empty();
        if is_active(self.shift_modifier) {
            modifiers |= KeyModifiers::SHIFT;
        }
        if is_active(self.control_modifier) {
            modifiers |= KeyModifiers::CONTROL;
        }
        if is_active(self.alt_modifier) {
            modifiers |= KeyModifiers::ALT;
        }
        if is_active(self.meta_modifier) {
            modifiers |= KeyModifiers::META;
        }
        if is_active(self.caps_lock_modifier) {
            modifiers |= KeyModifiers::CAPS_LOCK;
        }
        if is_active(self.num_lock_modifier) {
            modifiers |= KeyModifiers::NUM_LOCK;
        }
        modifiers
    }

    /// Returns `true` if `linux_evdev_code` should auto-repeat according to the active keymap.
    pub fn key_repeats(&self, linux_evdev_code: u32) -> bool {
        let Some(keymap) = &self.keymap else {
            return false;
        };
        keymap.key_repeats(Keycode::new(linux_evdev_code.saturating_add(8)))
    }

    /// Translates a Linux evdev scan code (`wl_keyboard.key` value, before adding `+ 8`) into a
    /// Cuju key code, keysym, modifier set, and optional printable UTF-8 text (for key presses).
    pub fn translate(&self, linux_evdev_code: u32, is_press: bool) -> TranslatedKey {
        let modifiers = self.modifiers();
        let Some(state) = &self.state else {
            return TranslatedKey {
                key_code: evdev_to_fallback_keycode(linux_evdev_code),
                keysym: 0,
                modifiers,
                text: None,
            };
        };

        let xkb_code = Keycode::new(linux_evdev_code.saturating_add(8));
        let keysym = state.key_get_one_sym(xkb_code).raw();
        let key_code = keysym_to_keycode(keysym);

        let text = if is_press {
            let level3 = self.level3_modifier != xkb::MOD_INVALID
                && state.mod_index_is_active(self.level3_modifier, xkb::STATE_MODS_EFFECTIVE);
            let shortcut_modifier =
                modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::META);
            if shortcut_modifier && !level3 {
                None
            } else {
                let utf8_text = state.key_get_utf8(xkb_code);
                if utf8_text.is_empty()
                    || utf8_text
                        .chars()
                        .all(|character| character < ' ' || character == '\x7f')
                {
                    None
                } else {
                    Some(utf8_text)
                }
            }
        } else {
            None
        };

        TranslatedKey {
            key_code,
            keysym,
            modifiers,
            text,
        }
    }
}

impl Default for XkbKeyboard {
    fn default() -> Self {
        Self::new()
    }
}

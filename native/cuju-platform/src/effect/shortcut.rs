//! Cross-platform shortcut modifiers and `Primary` key normalization.

use crate::types::KeyModifiers;

// Abstract shortcut modifier bits (matching `src/app/platform/shortcuts.clvr`)
pub const SHORTCUT_PRIMARY: u32 = 1;
pub const SHORTCUT_SHIFT: u32 = 2;
pub const SHORTCUT_ALT: u32 = 4;
pub const SHORTCUT_CTRL: u32 = 8;
pub const SHORTCUT_META: u32 = 16;

/// Mask of concrete modifier bits compared during shortcut matching (ignores CapsLock/NumLock).
pub const SHORTCUT_MOD_EVENT_MASK: KeyModifiers = KeyModifiers::SHIFT
    .union(KeyModifiers::CONTROL)
    .union(KeyModifiers::ALT)
    .union(KeyModifiers::META);

/// Target platform family used for cross-platform `Primary` shortcut mapping
/// (matching `PLATFORM_*` in `src/app/platform/shortcuts.clvr`).
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShortcutPlatformKind {
    #[default]
    Linux = 0,
    MacOS = 1,
    Windows = 2,
    Web = 3,
}

impl ShortcutPlatformKind {
    /// Returns the compile-time host platform kind.
    pub const fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOS
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self::Web
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_arch = "wasm32")))]
        {
            Self::Linux
        }
    }

    /// Converts a wire `u32` platform identifier.
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Linux),
            1 => Some(Self::MacOS),
            2 => Some(Self::Windows),
            3 => Some(Self::Web),
            _ => None,
        }
    }
}

/// Resolves abstract shortcut modifier bits (`SHORTCUT_PRIMARY`, `SHORTCUT_SHIFT`, `SHORTCUT_ALT`,
/// `SHORTCUT_CTRL`, `SHORTCUT_META`) into concrete [`KeyModifiers`] for `platform`.
///
/// Mirrors `shortcutResolveModMask` in `src/app/platform/shortcuts.clvr`:
/// `SHORTCUT_PRIMARY` maps to `META` (Cmd) on macOS and `CONTROL` (Ctrl) on Linux/Windows/Web.
pub const fn normalize_primary_shortcut(
    abstract_modifiers: u32,
    platform: ShortcutPlatformKind,
) -> KeyModifiers {
    let mut bits = 0u32;
    if (abstract_modifiers & SHORTCUT_PRIMARY) != 0 {
        if matches!(platform, ShortcutPlatformKind::MacOS) {
            bits |= KeyModifiers::META.bits();
        } else {
            bits |= KeyModifiers::CONTROL.bits();
        }
    }
    if (abstract_modifiers & SHORTCUT_SHIFT) != 0 {
        bits |= KeyModifiers::SHIFT.bits();
    }
    if (abstract_modifiers & SHORTCUT_ALT) != 0 {
        bits |= KeyModifiers::ALT.bits();
    }
    if (abstract_modifiers & SHORTCUT_CTRL) != 0 {
        bits |= KeyModifiers::CONTROL.bits();
    }
    if (abstract_modifiers & SHORTCUT_META) != 0 {
        bits |= KeyModifiers::META.bits();
    }
    KeyModifiers::from_bits_truncate(bits)
}

/// Returns `true` when `(event_key_code, event_modifiers)` matches `(chord_key_code, abstract_modifiers)`
/// on `platform`, ignoring CapsLock/NumLock bits (matching `shortcutMatches` in `src/app/platform/shortcuts.clvr`).
pub const fn shortcut_matches(
    chord_key_code: u32,
    abstract_modifiers: u32,
    event_key_code: u32,
    event_modifiers: KeyModifiers,
    platform: ShortcutPlatformKind,
) -> bool {
    chord_key_code != 0
        && event_key_code == chord_key_code
        && (event_modifiers.bits() & SHORTCUT_MOD_EVENT_MASK.bits())
            == normalize_primary_shortcut(abstract_modifiers, platform).bits()
}

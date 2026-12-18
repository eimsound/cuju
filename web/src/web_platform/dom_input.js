// DOM keyboard/pointer values -> Cuju key codes, modifier bits, and button ids.

import {
  KEY_A,
  KEY_ARROW_DOWN,
  KEY_ARROW_LEFT,
  KEY_ARROW_RIGHT,
  KEY_ARROW_UP,
  KEY_BACKSPACE,
  KEY_CONTEXT_MENU,
  KEY_DELETE,
  KEY_END,
  KEY_ENTER,
  KEY_ESCAPE,
  KEY_HOME,
  KEY_MOD_ALT,
  KEY_MOD_CAPS_LOCK,
  KEY_MOD_CONTROL,
  KEY_MOD_META,
  KEY_MOD_NUM_LOCK,
  KEY_MOD_SHIFT,
  KEY_PAGE_DOWN,
  KEY_PAGE_UP,
  KEY_SPACE,
  KEY_TAB,
  KEY_Z,
  POINTER_BTN_MIDDLE,
  POINTER_BTN_NONE,
  POINTER_BTN_PRIMARY,
  POINTER_BTN_SECONDARY,
} from '../protocol.js';

// Host-emitted non-core virtual key codes matching `protocol/schema.toml` `[keys.host_virtual_codes]`
// and `native/cuju-wayland/clever/src/keyboard.clvr`.
const DOM_KEY_UNKNOWN = 0;
const DOM_KEY_SHIFT = 16;
const DOM_KEY_CONTROL = 17;
const DOM_KEY_ALT = 18;
const DOM_KEY_CAPS_LOCK = 20;
const DOM_KEY_INSERT = 45;
const DOM_KEY_META = 91;
const DOM_KEY_F1 = 112;
const DOM_KEY_NUM_LOCK = 144;

const ASCII_DIGIT_ZERO = 48;
const ASCII_DIGIT_NINE = 57;

// Standard DOM MouseEvent.button indices.
const DOM_POINTER_BUTTON_PRIMARY = 0;
const DOM_POINTER_BUTTON_MIDDLE = 1;
const DOM_POINTER_BUTTON_SECONDARY = 2;

/**
 * Maps a DOM `KeyboardEvent` to Cuju's virtual key code (`protocol/schema.toml`, `src/core/protocol/keys.clvr`).
 * @param {KeyboardEvent} event
 * @returns {number}
 */
export function mapDomKeyToCujuKeyCode(event) {
  const key = event.key ?? '';
  switch (key) {
    case 'Backspace':
      return KEY_BACKSPACE;
    case 'Tab':
      return KEY_TAB;
    case 'Enter':
      return KEY_ENTER;
    case 'Escape':
      return KEY_ESCAPE;
    case ' ':
    case 'Spacebar':
      return KEY_SPACE;
    case 'PageUp':
      return KEY_PAGE_UP;
    case 'PageDown':
      return KEY_PAGE_DOWN;
    case 'End':
      return KEY_END;
    case 'Home':
      return KEY_HOME;
    case 'ArrowLeft':
      return KEY_ARROW_LEFT;
    case 'ArrowUp':
      return KEY_ARROW_UP;
    case 'ArrowRight':
      return KEY_ARROW_RIGHT;
    case 'ArrowDown':
      return KEY_ARROW_DOWN;
    case 'Delete':
      return KEY_DELETE;
    case 'Shift':
      return DOM_KEY_SHIFT;
    case 'Control':
      return DOM_KEY_CONTROL;
    case 'Alt':
      return DOM_KEY_ALT;
    case 'CapsLock':
      return DOM_KEY_CAPS_LOCK;
    case 'Insert':
      return DOM_KEY_INSERT;
    case 'ContextMenu':
      return KEY_CONTEXT_MENU;
    case 'Meta':
      return DOM_KEY_META;
    case 'NumLock':
      return DOM_KEY_NUM_LOCK;
    default:
      break;
  }
  if (key.length === 1) {
    const upper = key.toUpperCase();
    const code = upper.charCodeAt(0);
    if ((code >= KEY_A && code <= KEY_Z) || (code >= ASCII_DIGIT_ZERO && code <= ASCII_DIGIT_NINE)) {
      return code;
    }
    return key.charCodeAt(0);
  }
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(key)) {
    return DOM_KEY_F1 + (Number.parseInt(key.slice(1), 10) - 1);
  }
  return DOM_KEY_UNKNOWN;
}

/**
 * Extracts Cuju `KEY_MOD_*` bitmask from a DOM Mouse/Pointer/Wheel/Keyboard event.
 * @param {MouseEvent | PointerEvent | WheelEvent | KeyboardEvent} event
 * @returns {number}
 */
export function extractKeyModifiers(event) {
  let modifiers = 0;
  if (event.shiftKey) modifiers |= KEY_MOD_SHIFT;
  if (event.ctrlKey) modifiers |= KEY_MOD_CONTROL;
  if (event.altKey) modifiers |= KEY_MOD_ALT;
  if (event.metaKey) modifiers |= KEY_MOD_META;
  if (typeof event.getModifierState === 'function') {
    if (event.getModifierState('CapsLock')) modifiers |= KEY_MOD_CAPS_LOCK;
    if (event.getModifierState('NumLock')) modifiers |= KEY_MOD_NUM_LOCK;
  }
  return modifiers;
}

/**
 * Maps DOM pointer button index (`0, 1, 2`) to Cuju `POINTER_BTN_*`.
 * @param {number} domButton
 * @returns {number}
 */
export function mapDomPointerButton(domButton) {
  switch (domButton) {
    case DOM_POINTER_BUTTON_PRIMARY:
      return POINTER_BTN_PRIMARY;
    case DOM_POINTER_BUTTON_SECONDARY:
      return POINTER_BTN_SECONDARY;
    case DOM_POINTER_BUTTON_MIDDLE:
      return POINTER_BTN_MIDDLE;
    default:
      return POINTER_BTN_NONE;
  }
}

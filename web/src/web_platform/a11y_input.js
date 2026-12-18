// What assistive technology does to an element -> `A11yAction`, the event native hosts send too.
//
// Browsers carry out a screen reader's "activate", "focus" and "increase" as DOM events on the
// element itself, wherever it is on screen: a click (preceded in Chromium by an imitated mouse
// press), a focus change, or an arrow key on a slider that does not have focus.

import {
  A11Y_ACTION_CLICK,
  A11Y_ACTION_DECREMENT,
  A11Y_ACTION_FOCUS,
  A11Y_ACTION_INCREMENT,
  KEY_ARROW_DOWN,
  KEY_ARROW_LEFT,
  KEY_ARROW_RIGHT,
  KEY_ARROW_UP,
} from '../protocol.js';
import { mapDomKeyToCujuKeyCode } from './dom_input.js';

const ADJUST_KEYS = new Map([
  [KEY_ARROW_RIGHT, A11Y_ACTION_INCREMENT],
  [KEY_ARROW_UP, A11Y_ACTION_INCREMENT],
  [KEY_ARROW_LEFT, A11Y_ACTION_DECREMENT],
  [KEY_ARROW_DOWN, A11Y_ACTION_DECREMENT],
]);

const PRESS_FOCUS_MILLISECONDS = 1000;

/** A real mouse button press has pressure (0.5 without a sensor) and a real touch has an area. */
function isImitatedPress(event) {
  return (
    event.pointerType === 'mouse' &&
    event.pressure === 0 &&
    event.detail === 0 &&
    event.width === 1 &&
    event.height === 1
  );
}

/** `CujuWebRuntime` methods installed on its prototype by `mixinMethods`. */
export class A11yInputMethods {
  _attachA11yInputListeners() {
    this._imitatedPress = false;
    this._lastPress = { target: null, time: 0 };
    this._focusAtWindowBlur = null;

    this._paintSink._a11yClickHandler = (event) => this._handleA11yClick(event);
    this._cleanups.push(() => {
      this._paintSink._a11yClickHandler = null;
    });

    this._addListener(this._window, 'blur', () => {
      this._focusAtWindowBlur = this._document.activeElement;
    });
    this._addListener(this._container, 'focusin', (event) => {
      // The end of a frame hands focus back. After a touch, focus can move when no frame is due.
      if (event.target === this._container && this._autoSchedule && this._initialized) {
        this.requestFrame();
      }
      // Switching back to the window focuses the same element again.
      const resumed = this._focusAtWindowBlur === event.target;
      this._focusAtWindowBlur = null;
      if (resumed || this._isFocusedByPress(event)) return;
      this._enqueueA11yAction(this._paintSink._a11yFocusTarget?.(event.target), A11Y_ACTION_FOCUS);
    });
  }

  /** Called for every clickable element around the target, innermost first. */
  _handleA11yClick(event) {
    const nodeId = this._paintSink._a11yClickTarget(event.target);
    if (!nodeId || event.currentTarget !== this._paintSink._a11yElementOf(nodeId)) return;
    // The pointer events of a real click have already been sent.
    if (event.detail !== 0 && !this._imitatedPress) return;
    this._imitatedPress = false;
    this._enqueueA11yAction(nodeId, A11Y_ACTION_CLICK);
  }

  /**
   * The browser focuses what was pressed: a mouse's target on the way down, a finger's once it is
   * up. (Listening for `mousedown` would tell, but makes Chromium announce everything in the
   * container as clickable.)
   */
  _isFocusedByPress(event) {
    const { target, time } = this._lastPress;
    return (
      Boolean(target && event.target.contains(target)) &&
      event.timeStamp - time < PRESS_FOCUS_MILLISECONDS
    );
  }

  /** Whether `event` belongs to a press that the following `click` reports as an `A11yAction`. */
  _isA11yPress(event) {
    if (event.type === 'pointerdown') {
      this._imitatedPress =
        isImitatedPress(event) && Boolean(this._paintSink._a11yClickTarget?.(event.target));
    }
    if (!this._imitatedPress) {
      this._lastPress = { target: event.target, time: event.timeStamp };
    }
    return this._imitatedPress;
  }

  /** Real key presses always go to the focused element. */
  _handleA11yAdjustKey(event) {
    if (!event.target || event.target === this._document.activeElement) return false;
    const action = ADJUST_KEYS.get(mapDomKeyToCujuKeyCode(event));
    const nodeId = action && this._paintSink._a11ySliderTarget?.(event.target);
    return this._enqueueA11yAction(nodeId, action);
  }

  _enqueueA11yAction(nodeId, action) {
    if (!nodeId) return false;
    this.enqueueInput({ type: 'A11yAction', nodeId, action, value: '' });
    return true;
  }
}

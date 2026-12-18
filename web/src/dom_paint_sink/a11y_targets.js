// Which accessibility node an event from assistive technology is for.

import {
  A11Y_FLAG_CLICKABLE,
  A11Y_FLAG_DISABLED,
  A11Y_FLAG_HIDDEN,
  A11Y_ROLE_BUTTON,
  A11Y_ROLE_CHECK_BOX,
  A11Y_ROLE_LINK,
  A11Y_ROLE_MENU_ITEM,
  A11Y_ROLE_RADIO_BUTTON,
  A11Y_ROLE_SLIDER,
  A11Y_ROLE_SWITCH,
  A11Y_ROLE_TAB,
} from '../protocol.js';

/** Clickable without `A11Y_FLAG_CLICKABLE`, as in `native/cuju-services/src/accessibility.rs`. */
const CLICKABLE_ROLES = new Set([
  A11Y_ROLE_BUTTON,
  A11Y_ROLE_CHECK_BOX,
  A11Y_ROLE_SWITCH,
  A11Y_ROLE_RADIO_BUTTON,
  A11Y_ROLE_LINK,
  A11Y_ROLE_MENU_ITEM,
  A11Y_ROLE_TAB,
]);

function isEnabled(node) {
  return ((node.flags ?? 0) & (A11Y_FLAG_DISABLED | A11Y_FLAG_HIDDEN)) === 0;
}

function isClickable(node) {
  return ((node.flags ?? 0) & A11Y_FLAG_CLICKABLE) !== 0 || CLICKABLE_ROLES.has(node.role);
}

/** `DomPaintSink` methods installed on its prototype by `mixinMethods`. */
export class A11yTargetMethods {
  /**
   * Chromium lets assistive technology activate only elements with their own click listener, and
   * announces everything inside an element with one as clickable: not for the container.
   */
  _listenForA11yClick(element, node) {
    if (node && isClickable(node) && isEnabled(node)) {
      element.addEventListener('click', this._onA11yClick);
    } else {
      element.removeEventListener('click', this._onA11yClick);
    }
  }

  /** Accessibility node exposed by `element` itself, unless that is a native text field. */
  _a11yNodeAt(element) {
    const id = element.getAttribute?.('data-cuju-a11y-id');
    if (!id || element.getAttribute('data-cuju-text-field') !== null) return null;
    return this._a11yNodes.get(BigInt(id)) ?? null;
  }

  /**
   * Id of the innermost clickable node around `element`, `0n` if there is none or it is disabled.
   * @param {Element} element
   */
  _a11yClickTarget(element) {
    for (let current = element; current && current !== this._rootElement; current = current.parentNode) {
      if (current.getAttribute?.('data-cuju-text-field') != null) return 0n;
      const node = this._a11yNodeAt(current);
      if (node && isClickable(node)) return isEnabled(node) ? BigInt(node.nodeId) : 0n;
    }
    return 0n;
  }

  /**
   * Id of the node `element` exposes if it does not have the accessibility focus yet, else `0n`.
   * @param {Element} element
   */
  _a11yFocusTarget(element) {
    const node = this._a11yNodeAt(element);
    const id = node ? BigInt(node.nodeId) : 0n;
    return id !== this._a11yFocusId ? id : 0n;
  }

  /**
   * Id of the enabled slider `element` exposes, else `0n`.
   * @param {Element} element
   */
  _a11ySliderTarget(element) {
    const node = this._a11yNodeAt(element);
    return node && node.role === A11Y_ROLE_SLIDER && isEnabled(node) ? BigInt(node.nodeId) : 0n;
  }
}

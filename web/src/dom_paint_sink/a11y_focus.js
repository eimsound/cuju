// DOM focus follows the accessibility focus and never falls out of the container.
//
// The container hears the keyboard only while it, or an element inside it, has DOM focus. The
// browser drops focus to `<body>` when the focused element is removed, re-parented or loses its
// `tabindex`, so each frame that started with focus inside the container has to end that way.

/** `DomPaintSink` methods installed on its prototype by `mixinMethods`. */
export class A11yFocusMethods {
  /** Remembers, before anything in the DOM moves, whether this frame has focus to keep. */
  _noteFrameFocus() {
    this._frameOwnsFocus = this._ownsDomFocus();
  }

  _ownsDomFocus() {
    const active = this._document.activeElement;
    return Boolean(active) && this._rootElement.contains(active);
  }

  /** @param {boolean} moved Whether this frame's diff set the accessibility focus. */
  _settleDomFocus(moved) {
    const owned = this._frameOwnsFocus;
    this._frameOwnsFocus = false;
    if (moved) {
      this._focusElement(this._a11yElementOf(this._a11yFocusId));
    }
    // Pressing something that is not an element of its own focuses the container.
    if (owned && (this._isDomFocusLost() || this._document.activeElement === this._rootElement)) {
      this._returnDomFocus();
    }
  }

  /** Focus on an element outside the container was moved there by the user and is left alone. */
  _isDomFocusLost() {
    const active = this._document.activeElement;
    if (!active || active === this._document.body) return true;
    // Browsers may blur an element that lost its `tabindex` only at the next rendering update.
    return this._rootElement.contains(active) && !this._isFocusable(active);
  }

  _returnDomFocus() {
    this._focusElement(this._a11yElementOf(this._a11yFocusId));
    if (this._isDomFocusLost()) {
      this._focusElement(this._rootElement);
    }
  }

  /** Elements without accessibility state are focusable on their own terms (a popup's button). */
  _isFocusable(element) {
    if (element.disabled) return false;
    return (
      element.getAttribute('data-cuju-a11y-id') === null ||
      element.getAttribute('data-cuju-text-field') !== null ||
      element.getAttribute('tabindex') !== null
    );
  }

  _focusElement(target) {
    if (
      !target ||
      this._document.activeElement === target ||
      typeof target.focus !== 'function' ||
      !this._isFocusable(target)
    ) {
      return;
    }
    try {
      target.focus({ preventScroll: true });
    } catch {
      target.focus();
    }
  }
}

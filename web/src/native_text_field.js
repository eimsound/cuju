// Retained browser-native <input> / <textarea> host matching Cuju's
// PaintOp::PlaceTextField and InputEvent::NativeTextFieldEvent contract.

import {
  NATIVE_TEXT_EVENT_BLUR,
  NATIVE_TEXT_EVENT_FOCUS,
  NATIVE_TEXT_EVENT_REPLACE,
  NATIVE_TEXT_EVENT_SELECTION,
  TEXT_FIELD_FLAG_DISABLED,
  TEXT_FIELD_FLAG_FOCUSED,
  TEXT_FIELD_FLAG_MULTILINE,
  TEXT_FIELD_FLAG_PASSWORD,
  TEXT_FIELD_FLAG_READ_ONLY,
  rgba8ToCss,
} from './protocol.js';

/**
 * Converts a JS UTF-16 code-unit index into a UTF-8 byte offset within `text`.
 * Matches Clever's `TextEditState` UTF-8 cursor/anchor offsets.
 * @param {string} text
 * @param {number} utf16Offset
 * @returns {number}
 */
export function utf16OffsetToUtf8ByteOffset(text, utf16Offset) {
  const clamped = Math.max(0, Math.min(text.length, utf16Offset | 0));
  let bytes = 0;
  let i = 0;
  while (i < clamped) {
    const code = text.charCodeAt(i);
    if (code < 0x80) {
      bytes += 1;
      i += 1;
    } else if (code < 0x800) {
      bytes += 2;
      i += 1;
    } else if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        i += 2;
        continue;
      }
      bytes += 3;
      i += 1;
    } else {
      bytes += 3;
      i += 1;
    }
  }
  return bytes;
}

/**
 * Converts a UTF-8 byte offset into a JS UTF-16 code-unit index within `text`.
 * @param {string} text
 * @param {number} utf8ByteOffset
 * @returns {number}
 */
export function utf8ByteOffsetToUtf16Offset(text, utf8ByteOffset) {
  const target = Math.max(0, utf8ByteOffset | 0);
  let bytes = 0;
  let i = 0;
  while (i < text.length && bytes < target) {
    const code = text.charCodeAt(i);
    let stepBytes = 1;
    let stepUnits = 1;
    if (code < 0x80) {
      stepBytes = 1;
    } else if (code < 0x800) {
      stepBytes = 2;
    } else if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        stepBytes = 4;
        stepUnits = 2;
      } else {
        stepBytes = 3;
      }
    } else {
      stepBytes = 3;
    }
    if (bytes + stepBytes > target) {
      break;
    }
    bytes += stepBytes;
    i += stepUnits;
  }
  return i;
}

/** Reads an `<input>` / `<textarea>` value and directed selection (anchor -> cursor) as UTF-8 byte offsets. */
function readUtf8Selection(element) {
  const value = element.value ?? '';
  const rawStart = element.selectionStart ?? value.length;
  const rawEnd = element.selectionEnd ?? rawStart;
  const low = utf16OffsetToUtf8ByteOffset(value, rawStart);
  const high = utf16OffsetToUtf8ByteOffset(value, rawEnd);
  const isBackward = element.selectionDirection === 'backward' && rawStart !== rawEnd;
  return {
    text: value,
    selectionStart: isBackward ? high : low,
    selectionEnd: isBackward ? low : high,
  };
}

const NATIVE_EDIT_SHORTCUT_KEYS = new Set(['a', 'c', 'v', 'x', 'z', 'y']);

/**
 * Default key interception predicate: sends Enter (single-line), Tab, Escape,
 * and non-edit primary shortcuts (Ctrl/Meta+...) to Clever first.
 * @param {KeyboardEvent} event
 * @param {{ multiline: boolean }} record
 * @returns {boolean}
 */
export function defaultShouldInterceptTextFieldKey(event, record) {
  const key = event.key;
  if (key === 'Tab' || key === 'Escape') {
    return true;
  }
  if (key === 'Enter' && !record.multiline) {
    return true;
  }
  const hasPrimary = Boolean(event.ctrlKey || event.metaKey);
  if (hasPrimary && !event.altKey) {
    const lower = typeof key === 'string' ? key.toLowerCase() : '';
    if (lower.length === 1 && !NATIVE_EDIT_SHORTCUT_KEYS.has(lower)) {
      return true;
    }
  }
  return false;
}

const DEFAULT_TEXT_FIELD_FONT_FAMILY =
  'system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif';

/**
 * Manages retained real `<input>` and `<textarea>` elements keyed by `fieldId` (`BigInt`).
 */
export class NativeTextFieldHost {
  /**
   * @param {object} [options]
   * @param {Document} [options.document]
   * @param {string} [options.fontFamily]
   * @param {(event: object) => void} [options.onInputEvent]
   * @param {(event: KeyboardEvent, fieldId: bigint) => boolean} [options.onKeyIntercept]
   * @param {(event: KeyboardEvent, record: object) => boolean} [options.shouldInterceptKey]
   */
  constructor(options = {}) {
    this._document = options.document ?? (typeof document !== 'undefined' ? document : null);
    this._fontFamily = options.fontFamily ?? DEFAULT_TEXT_FIELD_FONT_FAMILY;
    this._onInputEvent = typeof options.onInputEvent === 'function' ? options.onInputEvent : null;
    this._onKeyIntercept =
      typeof options.onKeyIntercept === 'function' ? options.onKeyIntercept : null;
    this._shouldInterceptKey =
      typeof options.shouldInterceptKey === 'function'
        ? options.shouldInterceptKey
        : defaultShouldInterceptTextFieldKey;

    /** @type {Map<bigint, object>} */
    this._fields = new Map();
    /** @type {bigint} */
    this._activeFieldId = 0n;
    /** @type {bigint | null} */
    this._pendingFocusFieldId = null;
    this._disposed = false;
  }

  /**
   * Updates the font family applied to all existing and newly created text fields.
   * @param {string} [fontFamily]
   */
  setFontFamily(fontFamily) {
    const nextFontFamily =
      typeof fontFamily === 'string' && fontFamily.trim().length > 0
        ? fontFamily
        : DEFAULT_TEXT_FIELD_FONT_FAMILY;
    if (nextFontFamily === this._fontFamily) return;
    this._fontFamily = nextFontFamily;
    for (const record of this._fields.values()) {
      this._applyStyleIfChanged(record, 'fontFamily', nextFontFamily);
    }
  }

  /**
   * Sets or replaces the InputEvent sink callback.
   * @param {((event: object) => void) | null} callback
   */
  setInputEventHandler(callback) {
    this._onInputEvent = typeof callback === 'function' ? callback : null;
  }

  /**
   * Sets or replaces the keyboard interception callback.
   * @param {((event: KeyboardEvent, fieldId: bigint) => boolean) | null} callback
   */
  setKeyInterceptHandler(callback) {
    this._onKeyIntercept = typeof callback === 'function' ? callback : null;
  }

  /**
   * Places or updates a retained native `<input>` or `<textarea>` matching `PlaceTextField`.
   * Returns the retained DOM element so `DomPaintSink` can position it in paint order.
   * @param {object} state
   * @param {HTMLElement} [parentElement]
   * @param {number} [originX=0]
   * @param {number} [originY=0]
   * @param {{ deferFocus?: boolean }} [options]
   * @returns {HTMLElement}
   */
  place(state, parentElement = null, originX = 0, originY = 0, options = null) {
    if (!this._document) {
      throw new Error('NativeTextFieldHost requires a Document instance');
    }
    const fieldId = typeof state.fieldId === 'bigint' ? state.fieldId : BigInt(state.fieldId);
    const flags = state.fieldFlags ?? 0;
    const multiline = (flags & TEXT_FIELD_FLAG_MULTILINE) !== 0;
    const password = (flags & TEXT_FIELD_FLAG_PASSWORD) !== 0;
    const readOnly = (flags & TEXT_FIELD_FLAG_READ_ONLY) !== 0;
    const disabled = (flags & TEXT_FIELD_FLAG_DISABLED) !== 0;
    const focused = (flags & TEXT_FIELD_FLAG_FOCUSED) !== 0;

    let record = this._fields.get(fieldId);
    if (record && record.multiline !== multiline) {
      this._detachFieldRecord(record);
      record = undefined;
    }

    if (!record) {
      record = this._createFieldRecord(fieldId, multiline);
      this._fields.set(fieldId, record);
    }

    const element = record.element;
    record.syncing = true;
    try {
      this._syncFieldAttributes(element, state, multiline, password, readOnly, disabled);

      const [boundsX, boundsY, boundsWidth, boundsHeight] = state.bounds;
      const fontSize = state.fontSize > 0 ? state.fontSize : 14;
      this._syncFieldStyle(
        record,
        state,
        multiline,
        fontSize,
        boundsX - originX,
        boundsY - originY,
        boundsWidth,
        boundsHeight
      );

      // Attach into parentElement if provided and not already its child
      if (parentElement && element.parentNode !== parentElement) {
        parentElement.appendChild(element);
      }

      // Synchronize text & selection ONLY when not in active IME composition
      if (!record.isComposing) {
        this._syncFieldTextAndSelection(record, state, focused);
      }

      const deferFocus = Boolean(options && options.deferFocus);
      this._syncFieldFocus(record, fieldId, focused && !disabled, deferFocus);

      record.state = {
        fieldId,
        bounds: [boundsX, boundsY, boundsWidth, boundsHeight],
        fieldFlags: flags,
        selStart: state.selStart ?? 0,
        selEnd: state.selEnd ?? 0,
        fontSize,
        textColorRgba8: state.textColorRgba8 ?? 0xffffffff,
        text: state.text ?? '',
      };
    } finally {
      record.syncing = false;
    }

    return element;
  }

  /** Tag/type attributes. */
  _syncFieldAttributes(element, state, multiline, password, readOnly, disabled) {
    if (!multiline) {
      const desiredType = password ? 'password' : 'text';
      if (element.type !== desiredType) {
        element.type = desiredType;
      }
    }
    if (Boolean(element.readOnly) !== readOnly) {
      element.readOnly = readOnly;
    }
    if (Boolean(element.disabled) !== disabled) {
      element.disabled = disabled;
    }
    if (typeof state.placeholder === 'string' && element.placeholder !== state.placeholder) {
      element.placeholder = state.placeholder;
    }
  }

  /** Geometry relative to the enclosing container origin, then text metrics and colors. */
  _syncFieldStyle(record, state, multiline, fontSize, relativeX, relativeY, boundsWidth, boundsHeight) {
    this._applyStyleIfChanged(record, 'left', `${relativeX}px`);
    this._applyStyleIfChanged(record, 'top', `${relativeY}px`);
    this._applyStyleIfChanged(record, 'width', `${Math.max(0, boundsWidth)}px`);
    this._applyStyleIfChanged(record, 'height', `${Math.max(0, boundsHeight)}px`);

    this._applyStyleIfChanged(record, 'fontFamily', this._fontFamily);
    this._applyStyleIfChanged(record, 'fontSize', `${fontSize}px`);
    this._applyStyleIfChanged(record, 'color', rgba8ToCss(state.textColorRgba8 ?? 0xffffffff));
    this._applyStyleIfChanged(record, 'caretColor', rgba8ToCss(state.textColorRgba8 ?? 0xffffffff));
    this._applyStyleIfChanged(
      record,
      'lineHeight',
      multiline ? '1.35' : `${Math.max(1, boundsHeight)}px`
    );
  }

  _syncFieldTextAndSelection(record, state, focused) {
    const element = record.element;
    const nextText = state.text ?? '';
    const valueChanged = element.value !== nextText;
    if (valueChanged) {
      element.value = nextText;
    }

    const stateSelectionStart = state.selStart ?? 0;
    const stateSelectionEnd = state.selEnd ?? 0;
    const selectionStartUtf16 = utf8ByteOffsetToUtf16Offset(nextText, stateSelectionStart);
    const selectionEndUtf16 = utf8ByteOffsetToUtf16Offset(nextText, stateSelectionEnd);
    const selectionLow = Math.min(selectionStartUtf16, selectionEndUtf16);
    const selectionHigh = Math.max(selectionStartUtf16, selectionEndUtf16);
    const explicitBackward = selectionStartUtf16 > selectionEndUtf16;
    const currentStart = element.selectionStart ?? -1;
    const currentEnd = element.selectionEnd ?? -1;
    const currentDirection = element.selectionDirection ?? 'none';

    const preserveExistingBackward =
      !valueChanged &&
      !explicitBackward &&
      selectionLow < selectionHigh &&
      currentStart === selectionLow &&
      currentEnd === selectionHigh &&
      currentDirection === 'backward';

    const desiredDirection =
      selectionLow === selectionHigh
        ? 'none'
        : explicitBackward || preserveExistingBackward
          ? 'backward'
          : 'forward';

    const isDomFocused = this._document.activeElement === element;
    if ((valueChanged || isDomFocused || focused) && typeof element.setSelectionRange === 'function') {
      const rangeChanged = currentStart !== selectionLow || currentEnd !== selectionHigh;
      const directionChanged =
        selectionLow !== selectionHigh &&
        desiredDirection !== currentDirection &&
        !(desiredDirection === 'forward' && currentDirection === 'none' && !valueChanged && !rangeChanged);
      if (rangeChanged || directionChanged) {
        try {
          element.setSelectionRange(selectionLow, selectionHigh, desiredDirection);
        } catch {
          // Some input types or detached elements may throw on setSelectionRange
        }
      }
    }
    record.lastSentText = nextText;
    if (preserveExistingBackward) {
      record.lastSentSelectionStart = Math.max(stateSelectionStart, stateSelectionEnd);
      record.lastSentSelectionEnd = Math.min(stateSelectionStart, stateSelectionEnd);
    } else {
      record.lastSentSelectionStart = stateSelectionStart;
      record.lastSentSelectionEnd = stateSelectionEnd;
    }
  }

  _syncFieldFocus(record, fieldId, wantsFocus, deferFocus) {
    const element = record.element;
    if (wantsFocus) {
      if (deferFocus) {
        this._pendingFocusFieldId = fieldId;
      } else {
        if (this._pendingFocusFieldId === fieldId) {
          this._pendingFocusFieldId = null;
        }
        this._applyFocus(record);
      }
    } else {
      if (this._pendingFocusFieldId === fieldId) {
        this._pendingFocusFieldId = null;
      }
      if (this._document.activeElement === element) {
        if (typeof element.blur === 'function') {
          element.blur();
        }
        if (this._activeFieldId === fieldId) {
          this._activeFieldId = 0n;
        }
      }
    }
  }

  /**
   * Flushes any deferred focus request queued by `place(..., { deferFocus: true })`
   * after the host DOM tree has finished attaching elements.
   * @returns {boolean}
   */
  flushPendingFocus() {
    const fieldId = this._pendingFocusFieldId;
    this._pendingFocusFieldId = null;
    if (fieldId === null || this._disposed) {
      return false;
    }
    const record = this._fields.get(fieldId);
    if (!record || record.element.disabled) {
      return false;
    }
    return this._applyFocus(record);
  }

  _applyFocus(record) {
    const element = record.element;
    if (element.isConnected === false) {
      return false;
    }
    if (this._document.activeElement === element) {
      this._activeFieldId = record.fieldId;
      return true;
    }
    const previousSyncing = record.syncing;
    record.syncing = true;
    try {
      if (typeof element.focus === 'function') {
        try {
          element.focus({ preventScroll: true });
        } catch {
          element.focus();
        }
      }
      if (this._document.activeElement === element) {
        this._activeFieldId = record.fieldId;
        return true;
      }
      return false;
    } finally {
      record.syncing = previousSyncing;
    }
  }

  _applyStyleIfChanged(record, property, value) {
    if (record.styleCache[property] !== value) {
      record.styleCache[property] = value;
      record.element.style[property] = value;
    }
  }

  _createFieldRecord(fieldId, multiline) {
    const element = this._createFieldElement(fieldId, multiline);
    const record = {
      fieldId,
      multiline,
      element,
      isComposing: false,
      justEndedComposition: false,
      syncing: false,
      lastSentText: '',
      lastSentSelectionStart: 0,
      lastSentSelectionEnd: 0,
      styleCache: Object.create(null),
      state: null,
      listeners: [],
    };
    this._bindTextEntryListeners(record);
    this._bindSelectionAndFocusListeners(record);
    this._bindKeyAndPointerListeners(record);
    return record;
  }

  _createFieldElement(fieldId, multiline) {
    const tag = multiline ? 'textarea' : 'input';
    const element = this._document.createElement(tag);
    element.setAttribute('data-cuju-text-field', String(fieldId));
    if (!multiline) {
      element.type = 'text';
    }
    element.spellcheck = true;
    element.autocomplete = 'off';

    // Base overlay styling: transparent background so Cuju's FillQuad provides theme visuals
    const style = element.style;
    style.position = 'absolute';
    style.boxSizing = 'border-box';
    style.margin = '0';
    style.padding = multiline ? '6px 8px' : '0 8px';
    style.border = 'none';
    style.outline = 'none';
    style.background = 'transparent';
    style.fontFamily = this._fontFamily;
    // The side GPU hosts and painted placeholders start at, whatever the `dir` of the page.
    style.textAlign = 'left';
    style.pointerEvents = 'auto';
    if (multiline) {
      style.resize = 'none';
    }
    return element;
  }

  /** Adds a listener on the field element and records it for `_detachFieldRecord`. */
  _bindFieldListener(record, type, listener) {
    record.element.addEventListener(type, listener);
    record.listeners.push([type, listener]);
  }

  /** IME composition and `input`. */
  _bindTextEntryListeners(record) {
    const onCompositionStart = () => {
      record.isComposing = true;
      record.justEndedComposition = false;
    };

    const onCompositionUpdate = (event) => {
      const preedit = typeof event?.data === 'string' ? event.data : '';
      const byteLength = utf16OffsetToUtf8ByteOffset(preedit, preedit.length);
      this._emit({
        type: 'ImePreedit',
        cursorStart: 0,
        cursorEnd: byteLength,
        text: preedit,
      });
    };

    const onCompositionEnd = () => {
      record.isComposing = false;
      record.justEndedComposition = true;
      this._emit({
        type: 'ImePreedit',
        cursorStart: 0,
        cursorEnd: 0,
        text: '',
      });
      this._emitFieldReplace(record);
    };

    const onInput = (event) => {
      if (record.syncing) return;
      if (record.isComposing || event?.isComposing) {
        return;
      }
      if (record.justEndedComposition) {
        record.justEndedComposition = false;
        const { text, selectionStart, selectionEnd } = readUtf8Selection(record.element);
        if (
          text === record.lastSentText &&
          selectionStart === record.lastSentSelectionStart &&
          selectionEnd === record.lastSentSelectionEnd
        ) {
          return;
        }
      }
      this._emitFieldReplace(record);
    };

    this._bindFieldListener(record, 'compositionstart', onCompositionStart);
    this._bindFieldListener(record, 'compositionupdate', onCompositionUpdate);
    this._bindFieldListener(record, 'compositionend', onCompositionEnd);
    this._bindFieldListener(record, 'input', onInput);
  }

  _bindSelectionAndFocusListeners(record) {
    const fieldId = record.fieldId;
    const onSelect = () => {
      this._emitFieldSelectionIfChanged(record);
    };

    const onFocus = () => {
      this._activeFieldId = fieldId;
      if (record.syncing) return;
      const { selectionStart, selectionEnd } = readUtf8Selection(record.element);
      record.lastSentSelectionStart = selectionStart;
      record.lastSentSelectionEnd = selectionEnd;
      this._emitFieldEvent(fieldId, NATIVE_TEXT_EVENT_FOCUS, selectionStart, selectionEnd, '');
    };

    const onBlur = () => {
      if (this._activeFieldId === fieldId) {
        this._activeFieldId = 0n;
      }
      if (record.isComposing) {
        try {
          this._emit({
            type: 'ImePreedit',
            cursorStart: 0,
            cursorEnd: 0,
            text: '',
          });
        } finally {
          record.isComposing = false;
        }
      }
      if (record.syncing) return;
      const { selectionStart, selectionEnd } = readUtf8Selection(record.element);
      this._emitFieldEvent(fieldId, NATIVE_TEXT_EVENT_BLUR, selectionStart, selectionEnd, '');
    };

    this._bindFieldListener(record, 'select', onSelect);
    this._bindFieldListener(record, 'mouseup', onSelect);
    this._bindFieldListener(record, 'focus', onFocus);
    this._bindFieldListener(record, 'blur', onBlur);
  }

  _bindKeyAndPointerListeners(record) {
    const onKeyDown = (event) => {
      // Never intercept keys while IME is actively composing
      if (record.isComposing || event?.isComposing || event?.keyCode === 229) {
        if (typeof event.stopPropagation === 'function') {
          event.stopPropagation();
        }
        return;
      }
      if (this._shouldInterceptKey(event, record)) {
        const consumed = this._onKeyIntercept ? this._onKeyIntercept(event, record.fieldId) : false;
        if (consumed) {
          if (typeof event.preventDefault === 'function') {
            event.preventDefault();
          }
        }
      }
      // Always stop propagation to container so native text keys aren't double-delivered to Clever
      if (typeof event.stopPropagation === 'function') {
        event.stopPropagation();
      }
    };

    const onKeyUp = (event) => {
      if (typeof event.stopPropagation === 'function') {
        event.stopPropagation();
      }
      this._emitFieldSelectionIfChanged(record);
    };

    const onPointerDown = (event) => {
      // Let native selection/cursor placement work inside the <input> while avoiding duplicate container clicks
      if (typeof event.stopPropagation === 'function') {
        event.stopPropagation();
      }
    };

    this._bindFieldListener(record, 'keydown', onKeyDown);
    this._bindFieldListener(record, 'keyup', onKeyUp);
    this._bindFieldListener(record, 'pointerdown', onPointerDown);
  }

  _emitFieldEvent(fieldId, kind, selectionStart, selectionEnd, text) {
    this._emit({
      type: 'NativeTextFieldEvent',
      fieldId,
      kind,
      selStart: selectionStart,
      selEnd: selectionEnd,
      text,
    });
  }

  _emitFieldReplace(record) {
    if (record.syncing) return;
    const { text, selectionStart, selectionEnd } = readUtf8Selection(record.element);
    record.lastSentText = text;
    record.lastSentSelectionStart = selectionStart;
    record.lastSentSelectionEnd = selectionEnd;
    this._emitFieldEvent(
      record.fieldId,
      NATIVE_TEXT_EVENT_REPLACE,
      selectionStart,
      selectionEnd,
      text
    );
  }

  _emitFieldSelectionIfChanged(record) {
    if (record.syncing || record.isComposing) return;
    const { selectionStart, selectionEnd } = readUtf8Selection(record.element);
    if (
      selectionStart === record.lastSentSelectionStart &&
      selectionEnd === record.lastSentSelectionEnd
    ) {
      return;
    }
    record.lastSentSelectionStart = selectionStart;
    record.lastSentSelectionEnd = selectionEnd;
    this._emitFieldEvent(
      record.fieldId,
      NATIVE_TEXT_EVENT_SELECTION,
      selectionStart,
      selectionEnd,
      ''
    );
  }

  _emit(event) {
    if (this._onInputEvent && !this._disposed) {
      this._onInputEvent(event);
    }
  }

  _detachFieldRecord(record) {
    for (const [type, listener] of record.listeners) {
      record.element.removeEventListener(type, listener);
    }
    record.listeners.length = 0;
    if (record.element.parentNode) {
      record.element.parentNode.removeChild(record.element);
    }
    if (this._activeFieldId === record.fieldId) {
      this._activeFieldId = 0n;
    }
    if (this._pendingFocusFieldId === record.fieldId) {
      this._pendingFocusFieldId = null;
    }
  }

  /**
   * Removes a retained native text field by `fieldId`.
   * @param {bigint | number} fieldId
   */
  remove(fieldId) {
    const id = typeof fieldId === 'bigint' ? fieldId : BigInt(fieldId);
    const record = this._fields.get(id);
    if (!record) return false;
    this._fields.delete(id);
    this._detachFieldRecord(record);
    return true;
  }

  /**
   * Removes all retained fields whose IDs are not in `liveFieldIds`.
   * @param {Set<bigint>} liveFieldIds
   */
  pruneExcept(liveFieldIds) {
    for (const [id, record] of this._fields.entries()) {
      if (!liveFieldIds.has(id)) {
        this._fields.delete(id);
        this._detachFieldRecord(record);
      }
    }
  }

  /** @param {bigint | number} fieldId */
  getField(fieldId) {
    const id = typeof fieldId === 'bigint' ? fieldId : BigInt(fieldId);
    return this._fields.get(id) ?? null;
  }

  /** Returns the currently focused `fieldId`, or `0n`. */
  getActiveFieldId() {
    return this._activeFieldId;
  }

  /** Returns number of active retained text fields. */
  get size() {
    return this._fields.size;
  }

  /** Removes all retained text fields. */
  clear() {
    for (const record of this._fields.values()) {
      this._detachFieldRecord(record);
    }
    this._fields.clear();
    this._activeFieldId = 0n;
    this._pendingFocusFieldId = null;
  }

  /** Disposes the host and removes all DOM elements and listeners. */
  dispose() {
    this._disposed = true;
    this.clear();
  }
}

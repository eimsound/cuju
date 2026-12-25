import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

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
} from '../src/protocol.js';
import {
  NativeTextFieldHost,
  utf16OffsetToUtf8ByteOffset,
  utf8ByteOffsetToUtf16Offset,
} from '../src/native_text_field.js';
import { MockDocument } from './mock_dom.mjs';

function assertImeCompositionIsGuarded(host, parent, element, emitted) {
  // Start IME composition — incoming Clever place() MUST NOT clobber element.value
  emitted.length = 0;
  element.dispatchEvent({ type: 'compositionstart' });
  element.value = 'hiに';
  element.dispatchEvent({ type: 'compositionupdate', data: 'に' });
  assert.equal(emitted[0].type, 'ImePreedit');
  assert.equal(emitted[0].text, 'に');

  // Clever re-places stale text 'hi' while composing -> ignored!
  host.place(
    {
      type: 'PlaceTextField',
      fieldId: 55n,
      bounds: [10, 20, 240, 32],
      fieldFlags: TEXT_FIELD_FLAG_FOCUSED,
      selStart: 2,
      selEnd: 2,
      fontSize: 14,
      textColorRgba8: 0xffffffff,
      text: 'hi',
    },
    parent,
    0,
    0
  );
  assert.equal(element.value, 'hiに');

  // Composition ends -> emits cleared ImePreedit + NativeTextFieldEvent(REPLACE) with UTF-8 offsets
  emitted.length = 0;
  element.value = 'hi日';
  element.selectionStart = 3;
  element.selectionEnd = 3;
  element.dispatchEvent({ type: 'compositionend', data: '日' });
  assert.equal(emitted[0].type, 'ImePreedit');
  assert.equal(emitted[0].text, '');
  assert.equal(emitted[1].type, 'NativeTextFieldEvent');
  assert.equal(emitted[1].kind, NATIVE_TEXT_EVENT_REPLACE);
  assert.equal(emitted[1].text, 'hi日');
  assert.equal(emitted[1].selStart, 5); // 'hi' (2B) + '日' (3B) = 5B
  assert.equal(emitted[1].selEnd, 5);

  // Immediate duplicate `input` event after compositionend with same text/selection is deduplicated
  element.dispatchEvent({ type: 'input', isComposing: false });
  assert.equal(emitted.length, 2, 'duplicate input immediately after compositionend must be suppressed');

  // Subsequent distinct `input` event is delivered normally
  element.value = 'hi日!';
  element.selectionStart = 4;
  element.selectionEnd = 4;
  element.dispatchEvent({ type: 'input', isComposing: false });
  assert.equal(emitted.length, 3);
  assert.equal(emitted[2].text, 'hi日!');
}

function assertSelectionKeysAndFocusEvents(element, emitted, intercepted) {
  // Selection change emits NATIVE_TEXT_EVENT_SELECTION
  emitted.length = 0;
  element.selectionStart = 0;
  element.selectionEnd = 2;
  element.dispatchEvent({ type: 'select' });
  assert.equal(emitted.length, 1);
  assert.equal(emitted[0].kind, NATIVE_TEXT_EVENT_SELECTION);
  assert.equal(emitted[0].selStart, 0);
  assert.equal(emitted[0].selEnd, 2);

  // Keyboard interception: Enter/Tab/Escape/Ctrl+S intercepted; ArrowLeft/Ctrl+C stay native
  element.dispatchEvent({ type: 'keydown', key: 'Enter' });
  element.dispatchEvent({ type: 'keydown', key: 'Tab' });
  element.dispatchEvent({ type: 'keydown', key: 'Escape' });
  element.dispatchEvent({ type: 'keydown', key: 's', ctrlKey: true });
  element.dispatchEvent({ type: 'keydown', key: 'c', ctrlKey: true });
  element.dispatchEvent({ type: 'keydown', key: 'ArrowLeft' });
  assert.deepEqual(
    intercepted.map((entry) => entry.key),
    ['Enter', 'Tab', 'Escape', 's']
  );

  // Focus/blur events
  emitted.length = 0;
  element.blur();
  element.focus();
  assert.deepEqual(
    emitted.map((event) => event.kind),
    [NATIVE_TEXT_EVENT_BLUR, NATIVE_TEXT_EVENT_FOCUS]
  );
}

function assertFieldKindAndFlagSwitching(host, parent) {
  // Switching to multiline swaps to <textarea>; password/readonly/disabled flags applied
  const textarea = host.place(
    {
      type: 'PlaceTextField',
      fieldId: 55n,
      bounds: [10, 20, 240, 80],
      fieldFlags: TEXT_FIELD_FLAG_MULTILINE | TEXT_FIELD_FLAG_READ_ONLY | TEXT_FIELD_FLAG_DISABLED,
      selStart: 0,
      selEnd: 0,
      fontSize: 14,
      textColorRgba8: 0xffffffff,
      text: 'line1\nline2',
    },
    parent,
    0,
    0
  );
  assert.equal(textarea.tagName, 'TEXTAREA');
  assert.equal(textarea.readOnly, true);
  assert.equal(textarea.disabled, true);

  const passwordInput = host.place(
    {
      type: 'PlaceTextField',
      fieldId: 56n,
      bounds: [10, 120, 200, 32],
      fieldFlags: TEXT_FIELD_FLAG_PASSWORD,
      selStart: 0,
      selEnd: 0,
      fontSize: 14,
      textColorRgba8: 0xffffffff,
      text: 'secret',
    },
    parent,
    0,
    0
  );
  assert.equal(passwordInput.type, 'password');
}

describe('NativeTextFieldHost bidirectional sync & IME guard', () => {
  it('converts UTF-16 and UTF-8 offsets accurately for ASCII, CJK, and emoji', () => {
    const sampleText = 'a中😀z';
    // UTF-16: 'a'(0..1), '中'(1..2), '😀'(2..4), 'z'(4..5)
    // UTF-8:  'a'(0..1), '中'(1..4), '😀'(4..8), 'z'(8..9)
    assert.equal(utf16OffsetToUtf8ByteOffset(sampleText, 0), 0);
    assert.equal(utf16OffsetToUtf8ByteOffset(sampleText, 1), 1);
    assert.equal(utf16OffsetToUtf8ByteOffset(sampleText, 2), 4);
    assert.equal(utf16OffsetToUtf8ByteOffset(sampleText, 4), 8);
    assert.equal(utf16OffsetToUtf8ByteOffset(sampleText, 5), 9);

    assert.equal(utf8ByteOffsetToUtf16Offset(sampleText, 0), 0);
    assert.equal(utf8ByteOffsetToUtf16Offset(sampleText, 1), 1);
    assert.equal(utf8ByteOffsetToUtf16Offset(sampleText, 4), 2);
    assert.equal(utf8ByteOffsetToUtf16Offset(sampleText, 8), 4);
    assert.equal(utf8ByteOffsetToUtf16Offset(sampleText, 9), 5);
  });

  it('guards active IME composition and emits NativeTextFieldEvent / intercepts keys cleanly', () => {
    const document = new MockDocument();
    const parent = document.createElement('div');
    const emitted = [];
    const intercepted = [];

    const host = new NativeTextFieldHost({
      document,
      onInputEvent: (event) => emitted.push(event),
      onKeyIntercept: (event, fieldId) => {
        intercepted.push({ key: event.key, fieldId });
        return true;
      },
    });

    const element = host.place(
      {
        type: 'PlaceTextField',
        fieldId: 55n,
        bounds: [10, 20, 240, 32],
        fieldFlags: TEXT_FIELD_FLAG_FOCUSED,
        selStart: 0,
        selEnd: 2,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: 'hi',
      },
      parent,
      0,
      0
    );
    assert.equal(element.tagName, 'INPUT');
    assert.equal(element.type, 'text');
    assert.equal(element.value, 'hi');
    assert.equal(element.selectionStart, 0);
    assert.equal(element.selectionEnd, 2);

    assertImeCompositionIsGuarded(host, parent, element, emitted);
    assertSelectionKeysAndFocusEvents(element, emitted, intercepted);
    assertFieldKindAndFlagSwitching(host, parent);

    host.dispose();
    assert.equal(host.size, 0);
  });

  it('preserves backward selection direction across read/apply and clears IME preedit on blur while composing', () => {
    const document = new MockDocument();
    const parent = document.createElement('div');
    document.body.appendChild(parent);
    const emitted = [];

    const host = new NativeTextFieldHost({
      document,
      onInputEvent: (event) => emitted.push(event),
    });

    const element = host.place(
      {
        type: 'PlaceTextField',
        fieldId: 88n,
        bounds: [0, 0, 200, 32],
        fieldFlags: TEXT_FIELD_FLAG_FOCUSED,
        selStart: 0,
        selEnd: 5,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: 'hello',
      },
      parent,
      0,
      0
    );
    assert.equal(element.selectionStart, 0);
    assert.equal(element.selectionEnd, 5);
    assert.equal(element.selectionDirection, 'forward');

    // 1. User performs Shift+ArrowLeft backward selection in DOM: anchor=5, cursor=2
    emitted.length = 0;
    element.setSelectionRange(2, 5, 'backward');
    element.dispatchEvent({ type: 'select' });
    assert.equal(emitted.length, 1);
    assert.equal(emitted[0].kind, NATIVE_TEXT_EVENT_SELECTION);
    assert.equal(emitted[0].selStart, 5);
    assert.equal(emitted[0].selEnd, 2);

    // 2. Next frame echoes unordered (selStart=2, selEnd=5) on unchanged text -> must preserve 'backward'!
    host.place(
      {
        type: 'PlaceTextField',
        fieldId: 88n,
        bounds: [0, 0, 200, 32],
        fieldFlags: TEXT_FIELD_FLAG_FOCUSED,
        selStart: 2,
        selEnd: 5,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: 'hello',
      },
      parent,
      0,
      0
    );
    assert.equal(element.selectionStart, 2);
    assert.equal(element.selectionEnd, 5);
    assert.equal(element.selectionDirection, 'backward');

    // 3. Explicit backward selection from core (selStart=4, selEnd=1) applies 'backward' direction
    host.place(
      {
        type: 'PlaceTextField',
        fieldId: 88n,
        bounds: [0, 0, 200, 32],
        fieldFlags: TEXT_FIELD_FLAG_FOCUSED,
        selStart: 4,
        selEnd: 1,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: 'hello',
      },
      parent,
      0,
      0
    );
    assert.equal(element.selectionStart, 1);
    assert.equal(element.selectionEnd, 4);
    assert.equal(element.selectionDirection, 'backward');

    // 4. Blur while isComposing is true emits empty ImePreedit clear BEFORE blur and resets isComposing
    emitted.length = 0;
    element.dispatchEvent({ type: 'compositionstart' });
    assert.equal(host.getField(88n).isComposing, true);
    element.dispatchEvent({ type: 'compositionupdate', data: 'に' });
    emitted.length = 0;

    element.blur();
    assert.equal(host.getField(88n).isComposing, false);
    assert.equal(emitted.length, 2);
    assert.deepEqual(emitted[0], {
      type: 'ImePreedit',
      cursorStart: 0,
      cursorEnd: 0,
      text: '',
    });
    assert.equal(emitted[1].type, 'NativeTextFieldEvent');
    assert.equal(emitted[1].kind, NATIVE_TEXT_EVENT_BLUR);

    host.dispose();
  });
});

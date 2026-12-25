// Host-to-core `InputEvent` stream codec (op 1..=24).

import {
  OP_INPUT_POINTER_MOVE,
  OP_INPUT_POINTER_DOWN,
  OP_INPUT_POINTER_UP,
  OP_INPUT_POINTER_LEAVE,
  OP_INPUT_POINTER_CANCEL,
  OP_INPUT_SCROLL,
  OP_INPUT_KEY_DOWN,
  OP_INPUT_KEY_UP,
  OP_INPUT_TEXT_INPUT,
  OP_INPUT_IME_PREEDIT,
  OP_INPUT_RESIZE,
  OP_INPUT_FOCUS,
  OP_INPUT_APPEARANCE,
  OP_INPUT_CLIPBOARD_DATA,
  OP_INPUT_NATIVE_TEXT_FIELD_EVENT,
  OP_INPUT_TICK,
  OP_INPUT_A11Y_ACTION,
  OP_INPUT_CLOSE_REQUESTED,
  OP_INPUT_FILE_DIALOG_RESULT,
  OP_INPUT_IMAGE_DECODED,
  OP_INPUT_FONT_METRICS,
  OP_INPUT_BOLD_ADVANCES,
  OP_INPUT_REGULAR_ADVANCES,
  OP_INPUT_IME_DELETE_SURROUNDING,
  POINTER_BTN_PRIMARY,
} from './constants.js';
import { CodecError, asUint8Array, ByteWriter, StreamReader } from './bytes.js';

const STREAM = 'InputEvent';

/**
 * Encodes an array of host-to-core `InputEvent` objects into a framed byte buffer.
 * Accepts canonical names (`Scroll`, `Focus`, `Appearance`, `ClipboardData`, `TextInput`)
 * as well as web-friendly aliases (`Wheel`, `FocusChanged`, `AppearanceChanged`,
 * `ClipboardPaste`, `ScaleChanged`, `ImeCommit`).
 * @param {readonly object[]} events
 * @returns {Uint8Array}
 */
export function encodeInputEvents(events) {
  const writer = new ByteWriter(Math.max(64, events.length * 24));
  for (const event of events) {
    if (
      !encodePointerEvent(writer, event) &&
      !encodeTextEvent(writer, event) &&
      !encodeWindowEvent(writer, event) &&
      !encodeHostReplyEvent(writer, event)
    ) {
      throw new CodecError('UNKNOWN_OPCODE', `Unknown InputEvent type: ${String(event.type)}`, {
        stream: 'InputEvent',
        type: event.type,
      });
    }
  }
  return writer.finish();
}

/** Pointer and scroll events. Returns `false` for other types. */
function encodePointerEvent(writer, event) {
  switch (event.type) {
    case 'PointerMove':
      writer.writeRecord(OP_INPUT_POINTER_MOVE, 0, (payload) => {
        payload.writeFloat32(event.x);
        payload.writeFloat32(event.y);
        payload.writeUint32(event.mods ?? 0);
      });
      return true;
    case 'PointerDown':
      writer.writeRecord(OP_INPUT_POINTER_DOWN, 0, (payload) => {
        payload.writeFloat32(event.x);
        payload.writeFloat32(event.y);
        payload.writeUint32(event.button ?? POINTER_BTN_PRIMARY);
        payload.writeUint32(event.clickCount ?? 1);
        payload.writeUint32(event.mods ?? 0);
      });
      return true;
    case 'PointerUp':
      writer.writeRecord(OP_INPUT_POINTER_UP, 0, (payload) => {
        payload.writeFloat32(event.x);
        payload.writeFloat32(event.y);
        payload.writeUint32(event.button ?? POINTER_BTN_PRIMARY);
        payload.writeUint32(event.mods ?? 0);
      });
      return true;
    case 'PointerLeave':
      writer.writeRecord(OP_INPUT_POINTER_LEAVE, 0, () => {});
      return true;
    case 'PointerCancel':
      writer.writeRecord(OP_INPUT_POINTER_CANCEL, 0, () => {});
      return true;
    case 'Scroll':
    case 'Wheel':
      writer.writeRecord(OP_INPUT_SCROLL, 0, (payload) => {
        payload.writeFloat32(event.x);
        payload.writeFloat32(event.y);
        payload.writeFloat32(event.dx);
        payload.writeFloat32(event.dy);
        payload.writeUint32(event.mods ?? 0);
      });
      return true;
    default:
      return false;
  }
}

/** Keyboard, IME, clipboard, and native text field events. Returns `false` for other types. */
function encodeTextEvent(writer, event) {
  switch (event.type) {
    case 'KeyDown':
      writer.writeRecord(OP_INPUT_KEY_DOWN, 0, (payload) => {
        payload.writeUint32(event.keyCode);
        payload.writeUint32(event.mods ?? 0);
        payload.writeUint32(event.repeat ? 1 : 0);
      });
      return true;
    case 'KeyUp':
      writer.writeRecord(OP_INPUT_KEY_UP, 0, (payload) => {
        payload.writeUint32(event.keyCode);
        payload.writeUint32(event.mods ?? 0);
      });
      return true;
    case 'TextInput':
    case 'ImeCommit':
      writer.writeRecord(OP_INPUT_TEXT_INPUT, 0, (payload) => {
        payload.writeString(event.text ?? '');
      });
      return true;
    case 'ImePreedit':
      writer.writeRecord(OP_INPUT_IME_PREEDIT, 0, (payload) => {
        payload.writeUint32(event.cursorStart ?? 0);
        payload.writeUint32(event.cursorEnd ?? 0);
        payload.writeString(event.text ?? '');
      });
      return true;
    case 'ImeDeleteSurrounding':
      writer.writeRecord(OP_INPUT_IME_DELETE_SURROUNDING, 0, (payload) => {
        payload.writeUint32((event.beforeBytes ?? 0) >>> 0);
        payload.writeUint32((event.afterBytes ?? 0) >>> 0);
      });
      return true;
    case 'ClipboardData':
    case 'ClipboardPaste':
      writer.writeRecord(OP_INPUT_CLIPBOARD_DATA, 0, (payload) => {
        payload.writeString(event.text ?? '');
      });
      return true;
    case 'NativeTextFieldEvent':
      writer.writeRecord(OP_INPUT_NATIVE_TEXT_FIELD_EVENT, 0, (payload) => {
        payload.writeUint64(event.fieldId);
        payload.writeUint32(event.kind);
        payload.writeUint32(event.selStart ?? 0);
        payload.writeUint32(event.selEnd ?? 0);
        payload.writeString(event.text ?? '');
      });
      return true;
    default:
      return false;
  }
}

/** Window state, clock, and close events. Returns `false` for other types. */
function encodeWindowEvent(writer, event) {
  switch (event.type) {
    case 'Resize':
    case 'ScaleChanged':
      writer.writeRecord(OP_INPUT_RESIZE, 0, (payload) => {
        payload.writeUint32(event.widthPx);
        payload.writeUint32(event.heightPx);
        payload.writeFloat32(event.scale);
      });
      return true;
    case 'Focus':
    case 'FocusChanged':
      writer.writeRecord(OP_INPUT_FOCUS, 0, (payload) => {
        payload.writeUint32(event.focused ? 1 : 0);
      });
      return true;
    case 'Appearance':
    case 'AppearanceChanged':
      writer.writeRecord(OP_INPUT_APPEARANCE, 0, (payload) => {
        payload.writeUint32(event.dark ? 1 : 0);
        payload.writeUint32(event.highContrast ? 1 : 0);
        payload.writeUint32(event.reducedMotion ? 1 : 0);
        payload.writeUint32(event.accentRgba8 ?? 0);
      });
      return true;
    case 'Tick':
      writer.writeRecord(OP_INPUT_TICK, 0, (payload) => {
        payload.writeUint64(event.timestampMs);
      });
      return true;
    case 'CloseRequested':
      writer.writeRecord(OP_INPUT_CLOSE_REQUESTED, 0, () => {});
      return true;
    default:
      return false;
  }
}

/** Accessibility actions and host request results. Returns `false` for other types. */
function encodeHostReplyEvent(writer, event) {
  switch (event.type) {
    case 'A11yAction':
      writer.writeRecord(OP_INPUT_A11Y_ACTION, 0, (payload) => {
        payload.writeUint64(event.nodeId);
        payload.writeUint32(event.action);
        payload.writeString(event.value ?? '');
      });
      return true;
    case 'FileDialogResult':
      writer.writeRecord(OP_INPUT_FILE_DIALOG_RESULT, 0, (payload) => {
        payload.writeUint32(event.reqId);
        payload.writeUint32(event.accepted ? 1 : 0);
        payload.writeString(event.path ?? '');
      });
      return true;
    case 'ImageDecoded':
      writer.writeRecord(OP_INPUT_IMAGE_DECODED, 0, (payload) => {
        payload.writeUint32(event.reqId);
        payload.writeUint32(event.bitmapId);
        payload.writeUint32(event.width);
        payload.writeUint32(event.height);
        payload.writeUint32(event.ok ? 1 : 0);
      });
      return true;
    case 'FontMetrics':
      writer.writeRecord(OP_INPUT_FONT_METRICS, 0, (payload) => {
        payload.writeUint32(event.regular);
        payload.writeUint32(event.regularWide);
        payload.writeUint32(event.bold);
        payload.writeUint32(event.boldWide);
        payload.writeUint32(event.emoji);
      });
      return true;
    case 'BoldAdvances':
      writer.writeRecord(OP_INPUT_BOLD_ADVANCES, 0, (payload) => {
        for (const advanceMilli of event.milli) payload.writeUint32(advanceMilli);
      });
      return true;
    case 'RegularAdvances':
      writer.writeRecord(OP_INPUT_REGULAR_ADVANCES, 0, (payload) => {
        for (const advanceMilli of event.milli) payload.writeUint32(advanceMilli);
      });
      return true;
    default:
      return false;
  }
}

/**
 * Decodes a framed `InputEvent` stream.
 * @param {Uint8Array | ArrayBuffer} input
 */
export function decodeInputEvents(input) {
  const reader = new StreamReader(asUint8Array(input));
  const events = [];
  let record;
  while ((record = reader.nextRecord()) !== null) {
    const { opcode, payload } = record;
    const decoded =
      decodePointerEvent(opcode, payload) ??
      decodeTextEvent(opcode, payload) ??
      decodeWindowEvent(opcode, payload) ??
      decodeHostReplyEvent(opcode, payload);
    if (decoded === null) {
      throw new CodecError('UNKNOWN_OPCODE', `Unknown ${STREAM} opcode: ${opcode}`, {
        stream: STREAM,
        opcode,
      });
    }
    events.push(decoded);
  }
  return events;
}

/** Pointer and scroll events. Returns `null` for other opcodes. */
function decodePointerEvent(opcode, payload) {
  switch (opcode) {
    case OP_INPUT_POINTER_MOVE:
      payload.expectLength(STREAM, opcode, 12);
      return { type: 'PointerMove', x: payload.readFloat32(), y: payload.readFloat32(), mods: payload.readUint32() };
    case OP_INPUT_POINTER_DOWN:
      payload.expectLength(STREAM, opcode, 20);
      return {
        type: 'PointerDown',
        x: payload.readFloat32(),
        y: payload.readFloat32(),
        button: payload.readUint32(),
        clickCount: payload.readUint32(),
        mods: payload.readUint32(),
      };
    case OP_INPUT_POINTER_UP:
      payload.expectLength(STREAM, opcode, 16);
      return {
        type: 'PointerUp',
        x: payload.readFloat32(),
        y: payload.readFloat32(),
        button: payload.readUint32(),
        mods: payload.readUint32(),
      };
    case OP_INPUT_POINTER_LEAVE:
      payload.expectLength(STREAM, opcode, 0);
      return { type: 'PointerLeave' };
    case OP_INPUT_POINTER_CANCEL:
      payload.expectLength(STREAM, opcode, 0);
      return { type: 'PointerCancel' };
    case OP_INPUT_SCROLL:
      payload.expectLength(STREAM, opcode, 20);
      return {
        type: 'Scroll',
        x: payload.readFloat32(),
        y: payload.readFloat32(),
        dx: payload.readFloat32(),
        dy: payload.readFloat32(),
        mods: payload.readUint32(),
      };
    default:
      return null;
  }
}

/** Keyboard, IME, clipboard, and native text field events. Returns `null` for other opcodes. */
function decodeTextEvent(opcode, payload) {
  switch (opcode) {
    case OP_INPUT_KEY_DOWN:
      payload.expectLength(STREAM, opcode, 12);
      return {
        type: 'KeyDown',
        keyCode: payload.readUint32(),
        mods: payload.readUint32(),
        repeat: payload.readUint32() !== 0,
      };
    case OP_INPUT_KEY_UP:
      payload.expectLength(STREAM, opcode, 8);
      return { type: 'KeyUp', keyCode: payload.readUint32(), mods: payload.readUint32() };
    case OP_INPUT_TEXT_INPUT: {
      const text = payload.readString(STREAM, opcode);
      payload.expectEmpty(STREAM, opcode);
      return { type: 'TextInput', text };
    }
    case OP_INPUT_IME_PREEDIT: {
      const cursorStart = payload.readUint32();
      const cursorEnd = payload.readUint32();
      const text = payload.readString(STREAM, opcode);
      payload.expectEmpty(STREAM, opcode);
      return { type: 'ImePreedit', cursorStart, cursorEnd, text };
    }
    case OP_INPUT_IME_DELETE_SURROUNDING:
      payload.expectLength(STREAM, opcode, 8);
      return {
        type: 'ImeDeleteSurrounding',
        beforeBytes: payload.readUint32(),
        afterBytes: payload.readUint32(),
      };
    case OP_INPUT_CLIPBOARD_DATA: {
      const text = payload.readString(STREAM, opcode);
      payload.expectEmpty(STREAM, opcode);
      return { type: 'ClipboardData', text };
    }
    case OP_INPUT_NATIVE_TEXT_FIELD_EVENT: {
      const fieldId = payload.readUint64();
      const kind = payload.readUint32();
      const selectionStart = payload.readUint32();
      const selectionEnd = payload.readUint32();
      const text = payload.readString(STREAM, opcode);
      payload.expectEmpty(STREAM, opcode);
      return {
        type: 'NativeTextFieldEvent',
        fieldId,
        kind,
        selStart: selectionStart,
        selEnd: selectionEnd,
        text,
      };
    }
    default:
      return null;
  }
}

/** Window state, clock, and close events. Returns `null` for other opcodes. */
function decodeWindowEvent(opcode, payload) {
  switch (opcode) {
    case OP_INPUT_RESIZE:
      payload.expectLength(STREAM, opcode, 12);
      return {
        type: 'Resize',
        widthPx: payload.readUint32(),
        heightPx: payload.readUint32(),
        scale: payload.readFloat32(),
      };
    case OP_INPUT_FOCUS:
      payload.expectLength(STREAM, opcode, 4);
      return { type: 'Focus', focused: payload.readUint32() !== 0 };
    case OP_INPUT_APPEARANCE:
      payload.expectLength(STREAM, opcode, 16);
      return {
        type: 'Appearance',
        dark: payload.readUint32() !== 0,
        highContrast: payload.readUint32() !== 0,
        reducedMotion: payload.readUint32() !== 0,
        accentRgba8: payload.readUint32(),
      };
    case OP_INPUT_TICK:
      payload.expectLength(STREAM, opcode, 8);
      return { type: 'Tick', timestampMs: payload.readUint64() };
    case OP_INPUT_CLOSE_REQUESTED:
      payload.expectLength(STREAM, opcode, 0);
      return { type: 'CloseRequested' };
    default:
      return null;
  }
}

/** Accessibility actions and host request results. Returns `null` for other opcodes. */
function decodeHostReplyEvent(opcode, payload) {
  switch (opcode) {
    case OP_INPUT_A11Y_ACTION: {
      const nodeId = payload.readUint64();
      const action = payload.readUint32();
      const value = payload.readString(STREAM, opcode);
      payload.expectEmpty(STREAM, opcode);
      return { type: 'A11yAction', nodeId, action, value };
    }
    case OP_INPUT_FILE_DIALOG_RESULT: {
      const requestId = payload.readUint32();
      const accepted = payload.readUint32() !== 0;
      const path = payload.readString(STREAM, opcode);
      payload.expectEmpty(STREAM, opcode);
      return { type: 'FileDialogResult', reqId: requestId, accepted, path };
    }
    case OP_INPUT_IMAGE_DECODED:
      payload.expectLength(STREAM, opcode, 20);
      return {
        type: 'ImageDecoded',
        reqId: payload.readUint32(),
        bitmapId: payload.readUint32(),
        width: payload.readUint32(),
        height: payload.readUint32(),
        ok: payload.readUint32() !== 0,
      };
    case OP_INPUT_FONT_METRICS:
      payload.expectLength(STREAM, opcode, 20);
      return {
        type: 'FontMetrics',
        regular: payload.readUint32(),
        regularWide: payload.readUint32(),
        bold: payload.readUint32(),
        boldWide: payload.readUint32(),
        emoji: payload.readUint32(),
      };
    case OP_INPUT_BOLD_ADVANCES: {
      const advanceMillis = [];
      while (payload.remaining > 0) advanceMillis.push(payload.readUint32());
      return { type: 'BoldAdvances', milli: advanceMillis };
    }
    case OP_INPUT_REGULAR_ADVANCES: {
      const advanceMillis = [];
      while (payload.remaining > 0) advanceMillis.push(payload.readUint32());
      return { type: 'RegularAdvances', milli: advanceMillis };
    }
    default:
      return null;
  }
}

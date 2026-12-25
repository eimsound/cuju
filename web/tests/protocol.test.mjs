import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import {
  A11Y_ACTION_CLICK,
  A11Y_FLAG_CLICKABLE,
  A11Y_FLAG_FOCUSABLE,
  A11Y_ROLE_BUTTON,
  CUJU_NO_NEXT_FRAME,
  CUJU_PROTOCOL_VERSION,
  CodecError,
  EFFECT_BATCH_CMD,
  EFFECT_WIRE_MAGIC,
  EFFECT_WIRE_VERSION,
  FRAME_FLAG_HAS_A11Y_DIFF,
  FRAME_FLAG_HAS_CHANGES,
  FRAME_HEADER_BYTES,
  IMAGE_DECODE_KIND_RASTER,
  KEY_A,
  KEY_MOD_CONTROL,
  KEY_MOD_SHIFT,
  NATIVE_TEXT_EVENT_REPLACE,
  OP_INPUT_IME_DELETE_SURROUNDING,
  POINTER_BTN_PRIMARY,
  RENDER_FLAG_FORCE_FULL_REBUILD,
  RENDER_MODE_PAINT_SINK,
  TEXT_FIELD_FLAG_FOCUSED,
  TEXT_FIELD_FLAG_MULTILINE,
  bitsToF32,
  colorF32ToCss,
  decodeA11yDiff,
  decodeEffectBatch,
  decodeEffectEventBatch,
  decodeFrameHeader,
  decodeInputEvents,
  decodePaintOps,
  decodePlatformCmds,
  encodeA11yDiff,
  encodeEffectBatch,
  encodeEffectEventBatch,
  encodeFrameHeader,
  encodeInputEvents,
  encodePaintOps,
  encodePlatformCmds,
  f32ToBits,
  rgba8ToCss,
} from '../src/protocol.js';

describe('protocol binary codecs', () => {
  it('round-trips FrameHeader (64 bytes, all 14 fields)', () => {
    const header = {
      frameId: 0x0102030405060708n,
      nextFrameDelayMs: CUJU_NO_NEXT_FRAME,
      protocolVersion: CUJU_PROTOCOL_VERSION,
      renderMode: RENDER_MODE_PAINT_SINK | RENDER_FLAG_FORCE_FULL_REBUILD,
      flags: FRAME_FLAG_HAS_CHANGES | FRAME_FLAG_HAS_A11Y_DIFF,
      clearColorRgba8: 0x202020ff,
      clipCount: 2,
      quadCount: 15,
      shadowCount: 3,
      underlineCount: 1,
      monoSpriteCount: 40,
      polySpriteCount: 4,
      layerCount: 2,
      pathFillCount: 6,
    };
    const bytes = encodeFrameHeader(header);
    assert.equal(bytes.byteLength, FRAME_HEADER_BYTES);
    assert.deepEqual(decodeFrameHeader(bytes), header);

    // Truncated header throws CodecError(UNEXPECTED_EOF)
    assert.throws(
      () => decodeFrameHeader(bytes.subarray(0, 63)),
      (error) => error instanceof CodecError && error.code === 'UNEXPECTED_EOF'
    );
  });

  it('round-trips all 24 InputEvent variants and web aliases', () => {
    const events = [
      { type: 'PointerMove', x: 12.5, y: 34.25, mods: KEY_MOD_SHIFT },
      { type: 'PointerDown', x: 1, y: 2, button: POINTER_BTN_PRIMARY, clickCount: 2, mods: 0 },
      { type: 'PointerUp', x: 1, y: 2, button: POINTER_BTN_PRIMARY, mods: 0 },
      { type: 'PointerLeave' },
      { type: 'PointerCancel' },
      { type: 'Scroll', x: 5, y: 6, dx: -1.5, dy: 2.5, mods: KEY_MOD_CONTROL },
      { type: 'KeyDown', keyCode: KEY_A, mods: KEY_MOD_CONTROL, repeat: true },
      { type: 'KeyUp', keyCode: KEY_A, mods: KEY_MOD_CONTROL },
      { type: 'TextInput', text: 'hello 世界 🌍' },
      { type: 'ImePreedit', cursorStart: 1, cursorEnd: 4, text: 'nihao' },
      { type: 'Resize', widthPx: 1280, heightPx: 720, scale: 1.5 },
      { type: 'Focus', focused: true },
      {
        type: 'Appearance',
        dark: true,
        highContrast: false,
        reducedMotion: true,
        accentRgba8: 0x4cc2ffff,
      },
      { type: 'ClipboardData', text: 'copied text' },
      {
        type: 'NativeTextFieldEvent',
        fieldId: 42n,
        kind: NATIVE_TEXT_EVENT_REPLACE,
        selStart: 0,
        selEnd: 5,
        text: 'hello',
      },
      { type: 'Tick', timestampMs: 999999n },
      { type: 'A11yAction', nodeId: 100n, action: A11Y_ACTION_CLICK, value: 'ok' },
      { type: 'CloseRequested' },
      { type: 'FileDialogResult', reqId: 9, accepted: true, path: '/tmp/a.png' },
      { type: 'ImageDecoded', reqId: 11, bitmapId: 12, width: 64, height: 32, ok: true },
      { type: 'FontMetrics', regular: 500, regularWide: 1000, bold: 510, boldWide: 1010, emoji: 1245 },
      { type: 'BoldAdvances', milli: [260, 591] },
      { type: 'RegularAdvances', milli: [260, 550] },
      { type: 'ImeDeleteSurrounding', beforeBytes: 3, afterBytes: 5 },
    ];
    const encoded = encodeInputEvents(events);
    const decoded = decodeInputEvents(encoded);
    assert.deepEqual(decoded, events);

    // Web aliases encode cleanly into canonical wire opcodes
    const aliasBytes = encodeInputEvents([
      { type: 'Wheel', x: 1, y: 2, dx: 3, dy: 4, mods: 0 },
      { type: 'ImeCommit', text: '漢字' },
      { type: 'ScaleChanged', widthPx: 800, heightPx: 600, scale: 2 },
      { type: 'FocusChanged', focused: false },
      { type: 'AppearanceChanged', dark: false, highContrast: true, reducedMotion: false, accentRgba8: 0xff0000ff },
      { type: 'ClipboardPaste', text: 'pasted' },
    ]);
    const aliasDecoded = decodeInputEvents(aliasBytes);
    assert.deepEqual(
      aliasDecoded.map((event) => event.type),
      ['Scroll', 'TextInput', 'Resize', 'Focus', 'Appearance', 'ClipboardData']
    );
  });

  it('round-trips all 21 PaintOp variants', () => {
    const bounds = [1, 2, 100, 50];
    const color = [1, 0.5, 0.25, 1];
    const radii = [4, 4, 4, 4];
    const operations = [
      { type: 'Reset' },
      { type: 'FrameClear', rgba8: 0x202020ff, scale: 1.5, widthPx: 1200, heightPx: 900 },
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 100, height: 50, testId: 'btn.ok' },
      { type: 'EndNode' },
      { type: 'RetainNode', nodeId: 2n, x: 10, y: 20 },
      { type: 'DropNode', nodeId: 3n },
      { type: 'FillQuad', bounds, background: color, borderColor: color, borderWidths: [1, 2, 3, 4], radii },
      { type: 'DrawShadow', bounds, radii, offset: [0, 2], sigma: 4, spread: 1, color, inset: true },
      { type: 'DrawUnderline', bounds, color, thickness: 1.5, wavy: true },
      { type: 'PushClip', bounds, radii },
      { type: 'PopClip' },
      { type: 'PushLayer', opacity: 0.75, bounds, radii, blurSigma: 8 },
      { type: 'PopLayer' },
      { type: 'PushTransform', scale: 1.5, tx: 10, ty: 20, pivotX: 50, pivotY: 25 },
      { type: 'PopTransform' },
      {
        type: 'DrawGlyphSpan',
        x: 4,
        y: 16,
        fontId: 1,
        size: 14,
        colorRgba8: 0xffffffff,
        spanFlags: 1,
        text: 'hi',
        advances: [8.5, 9.25],
      },
      { type: 'DefinePath', pathId: 7, fillRule: 2, viewbox: [0, 0, 32, 32], svg: 'M0 0L10 10Z' },
      { type: 'DrawPath', pathId: 7, bounds, isStroke: true, strokeWidth: 2, colorRgba8: 0x00ff00ff },
      { type: 'DrawImage', bitmapId: 5, src: bounds, dst: bounds, radii, tintRgba8: 0xffffffff, nearest: true },
      { type: 'ReleaseBitmap', bitmapId: 5 },
      {
        type: 'PlaceTextField',
        fieldId: 99n,
        bounds,
        fieldFlags: TEXT_FIELD_FLAG_MULTILINE | TEXT_FIELD_FLAG_FOCUSED,
        selStart: 0,
        selEnd: 2,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: 'ed',
      },
    ];
    const encoded = encodePaintOps(operations);
    const decoded = decodePaintOps(encoded);
    assert.deepEqual(decoded, operations);
  });

  it('round-trips all 13 PlatformCmd variants and matches exact WindowAction wire bytes', () => {
    const commands = [
      { type: 'SetCursor', shape: 2 },
      { type: 'SetTitle', title: 'Cuju Web' },
      { type: 'SetClipboard', text: 'copy' },
      { type: 'RequestClipboard' },
      { type: 'SetImeEnabled', enabled: true, x: 10, y: 20, width: 200, height: 32 },
      { type: 'OpenPopup', popupId: 77n, anchor: [1, 2, 100, 30], width: 180, height: 240, placement: 1 },
      { type: 'ClosePopup', popupId: 77n },
      { type: 'WindowAction', action: 3, edgeFlags: 5 },
      { type: 'OpenFileDialog', reqId: 4, mode: 1, title: 'Open' },
      { type: 'RequestImageDecode', reqId: 8, kind: IMAGE_DECODE_KIND_RASTER, widthPx: 0, heightPx: 0, data: new Uint8Array([0x89, 0x50, 0x4e, 0x47]) },
      { type: 'SetWindowMaterial', material: 2, blurRadius: 12 },
      { type: 'SetFontConfig', family: 'Inter', monoFamily: 'JetBrains Mono' },
      { type: 'SetFontConfig', family: '', monoFamily: '' },
      { type: 'ReleaseBitmap', bitmapId: 9 },
    ];
    const encoded = encodePlatformCmds(commands);
    const decoded = decodePlatformCmds(encoded);
    assert.deepEqual(decoded, commands);

    // Verify exact wire byte parity with src/core/protocol/smoke.clvr
    const single = encodePlatformCmds([{ type: 'WindowAction', action: 3, edgeFlags: 5 }]);
    assert.deepEqual(
      Array.from(single),
      [0x08, 0x00, 0x05, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x05]
    );
  });

  it('round-trips all 4 A11yDiffOp variants', () => {
    const operations = [
      { type: 'SetRoot', rootId: 1n, focusId: 2n },
      {
        type: 'UpsertNode',
        nodeId: 2n,
        parentId: 1n,
        role: A11Y_ROLE_BUTTON,
        flags: A11Y_FLAG_FOCUSABLE | A11Y_FLAG_CLICKABLE,
        bounds: [10, 20, 80, 32],
        children: [3n, 4n],
        label: 'Increment',
        value: '1',
      },
      { type: 'RemoveNode', nodeId: 3n },
      { type: 'SetFocus', nodeId: 2n },
    ];
    const encoded = encodeA11yDiff(operations);
    const decoded = decodeA11yDiff(encoded);
    assert.deepEqual(decoded, operations);
  });

  it('round-trips all 12 CJEF EffectCmd and all 9 EffectEvent variants', () => {
    const commands = [
      { type: 'Delay', taskId: 1n, delayMs: 250n },
      {
        type: 'HttpRequest',
        taskId: 2n,
        method: 'POST',
        url: 'https://example.invalid/api',
        headers: 'Content-Type: text/plain',
        body: new TextEncoder().encode('hello'),
      },
      { type: 'ReadFile', taskId: 3n, path: '/tmp/demo.txt' },
      { type: 'WriteFile', taskId: 4n, path: '/tmp/out.bin', data: new Uint8Array([0xde, 0xad, 0xbe, 0xef]) },
      { type: 'OpenUrl', taskId: 5n, url: '/settings?tab=theme' },
      { type: 'StorageGet', taskId: 6n, key: 'theme.mode' },
      { type: 'StorageSet', taskId: 7n, key: 'theme.mode', value: new TextEncoder().encode('dark') },
      { type: 'StorageRemove', taskId: 8n, key: 'theme.old' },
      { type: 'CancelTask', taskId: 9n, targetTaskId: 1n },
      {
        type: 'OpenWindow',
        taskId: 10n,
        windowId: 2n,
        parentWindowId: 1n,
        widthPx: 640,
        heightPx: 480,
        modal: true,
        title: 'Settings',
      },
      { type: 'CloseWindow', taskId: 11n, windowId: 2n },
      { type: 'Notification', taskId: 12n, payload: new Uint8Array([0x43, 0x4a, 0x4e, 0x54]) },
    ];
    const commandWire = encodeEffectBatch(commands);
    // Verify CJEF magic LE bytes (46 45 4A 43)
    assert.deepEqual(Array.from(commandWire.subarray(0, 4)), [0x46, 0x45, 0x4a, 0x43]);
    assert.deepEqual(decodeEffectBatch(commandWire), commands);

    const events = [
      { type: 'TimerFired', taskId: 1n },
      { type: 'HttpResponse', taskId: 2n, statusCode: 200, body: new TextEncoder().encode('{"ok":true}') },
      { type: 'FileData', taskId: 3n, data: new Uint8Array([1, 2, 3, 4]) },
      {
        type: 'StorageValue',
        taskId: 6n,
        found: true,
        key: 'theme.mode',
        value: new TextEncoder().encode('dark'),
      },
      { type: 'TaskOk', taskId: 7n },
      { type: 'TaskError', taskId: 4n, errorCode: 403, message: 'denied' },
      { type: 'FilesDropped', taskId: 0n, paths: '/a/one.png\n/b/two.svg' },
      { type: 'UrlNavigated', taskId: 0n, urlPath: '/items/42?tab=info' },
      { type: 'Notification', taskId: 12n, change: 2, interactive: false, actionId: 'reply' },
    ];
    const eventWire = encodeEffectEventBatch(events);
    assert.deepEqual(decodeEffectEventBatch(eventWire), events);
  });

  it('rejects truncated, malformed, OOM-count, trailing, invalid-UTF8, and unknown-opcode streams', () => {
    const validPaint = encodePaintOps([{ type: 'FrameClear', rgba8: 0xffffffff, scale: 1, widthPx: 100, heightPx: 100 }]);
    assert.throws(
      () => decodePaintOps(validPaint.subarray(0, validPaint.length - 2)),
      (error) => error instanceof CodecError && error.code === 'UNEXPECTED_EOF'
    );

    // Unknown opcode
    assert.throws(
      () => decodePaintOps(new Uint8Array([99, 0, 0, 0, 0, 0])),
      (error) => error instanceof CodecError && error.code === 'UNKNOWN_OPCODE'
    );

    // Invalid payload length (Reset must be 0 bytes)
    assert.throws(
      () => decodePaintOps(new Uint8Array([1, 0, 1, 0, 0, 0, 0xaa])),
      (error) => error instanceof CodecError && error.code === 'INVALID_PAYLOAD_LENGTH'
    );

    // Invalid UTF-8 in TextInput
    assert.throws(
      () => decodeInputEvents(new Uint8Array([9, 0, 6, 0, 0, 0, 2, 0, 0, 0, 0xff, 0xfe])),
      (error) => error instanceof CodecError && error.code === 'INVALID_UTF8'
    );

    // Invalid payload length for ImeDeleteSurrounding (must be exact 8 bytes)
    assert.throws(
      () =>
        decodeInputEvents(
          new Uint8Array([OP_INPUT_IME_DELETE_SURROUNDING, 0, 4, 0, 0, 0, 1, 0, 0, 0])
        ),
      (error) => error instanceof CodecError && error.code === 'INVALID_PAYLOAD_LENGTH'
    );
    assert.throws(
      () =>
        decodeInputEvents(
          new Uint8Array([OP_INPUT_IME_DELETE_SURROUNDING, 0, 9, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0])
        ),
      (error) => error instanceof CodecError && error.code === 'INVALID_PAYLOAD_LENGTH'
    );

    // CJEF wrong batch tag
    const eventWire = encodeEffectEventBatch([{ type: 'TaskOk', taskId: 1n }]);
    assert.throws(
      () => decodeEffectBatch(eventWire),
      (error) => error instanceof CodecError && error.code === 'INVALID_BATCH_TAG'
    );

    // CJEF OOM forged count (0xffffffff)
    const forgedBatch = new Uint8Array(16);
    const dataView = new DataView(forgedBatch.buffer);
    dataView.setUint32(0, EFFECT_WIRE_MAGIC, true);
    dataView.setUint32(4, EFFECT_WIRE_VERSION, true);
    dataView.setUint32(8, EFFECT_BATCH_CMD, true);
    dataView.setUint32(12, 0xffffffff, true);
    assert.throws(
      () => decodeEffectBatch(forgedBatch),
      (error) => error instanceof CodecError && error.code === 'BATCH_TOO_LARGE'
    );

    // CJEF trailing byte rejection
    const commandWire = encodeEffectBatch([{ type: 'Delay', taskId: 1n, delayMs: 10n }]);
    const withTrailing = new Uint8Array(commandWire.length + 1);
    withTrailing.set(commandWire);
    withTrailing[commandWire.length] = 0xff;
    assert.throws(
      () => decodeEffectBatch(withTrailing),
      (error) => error instanceof CodecError && error.code === 'TRAILING_BYTES'
    );

    // Color & float bit helpers
    assert.equal(bitsToF32(f32ToBits(1.25)), 1.25);
    assert.equal(rgba8ToCss(0xff8000ff), 'rgb(255, 128, 0)');
    assert.equal(colorF32ToCss([1, 0, 0, 0.5]), 'rgba(255, 0, 0, 0.5)');
  });
});

import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import {
  CUJU_NO_NEXT_FRAME,
  CUJU_PROTOCOL_VERSION,
  IMAGE_DECODE_KIND_AUTO,
  IMAGE_DECODE_KIND_RASTER,
  IMAGE_DECODE_KIND_SVG,
  KEY_TAB,
  POPUP_FLAG_LIGHT_DISMISS,
  POPUP_PLACE_ABOVE,
  POPUP_PLACE_LEFT,
  POPUP_PLACE_RIGHT,
  POPUP_PLACEMENT_ADJUSTMENTS_SHIFT,
  POPUP_PLACEMENT_ALIGN_SHIFT,
  RENDER_MODE_PAINT_SINK,
  decodeInputEvents,
  encodeFrameHeader,
  encodePaintOps,
} from '../src/protocol.js';
import {
  CujuTrapError,
  CujuWasmHost,
  TRAP_SHADOW_STACK_OVERFLOW,
  createDefaultEnvImports,
  describeTrapStatus,
} from '../src/wasm_host.js';
import { NativeTextFieldHost } from '../src/native_text_field.js';
import { CujuWebRuntime, mapDomKeyToCujuKeyCode } from '../src/web_platform.js';
import { MockDocument, queryAllByTag } from './mock_dom.mjs';

/** Linear memory, handle table, and call counters shared by the mock exports. */
function createMockHeap() {
  return {
    memory: new WebAssembly.Memory({ initial: 4 }),
    nextHandle: 1,
    bump: 1024,
    blocks: new Map(),
    trapFlag: 0,
    dropCalls: 0,
    resetCalls: 0,
    receivedInputs: [],
  };
}

function allocateBlock(heap, bytes) {
  const length = bytes.byteLength;
  const pointer = (heap.bump + 7) & ~7;
  heap.bump = pointer + Math.max(8, length);
  const memoryBytes = new Uint8Array(heap.memory.buffer);
  if (length > 0) memoryBytes.set(bytes, pointer);
  const handle = heap.nextHandle++;
  heap.blocks.set(handle, { pointer, length, alive: true });
  return handle;
}

/** `clv_*` runtime exports: byte handles, trap status, and reset. */
function mockRuntimeExports(heap, hooks) {
  return {
    clv_bytes_new(lengthBigInt) {
      if (hooks.onBytesNew) {
        const result = hooks.onBytesNew(lengthBigInt);
        if (result !== undefined) return result;
      }
      const length = Number(lengthBigInt);
      const pointer = (heap.bump + 7) & ~7;
      heap.bump = pointer + Math.max(8, length);
      const handle = heap.nextHandle++;
      heap.blocks.set(handle, { pointer, length, alive: true });
      return handle;
    },
    clv_bytes_data(handle) {
      const block = heap.blocks.get(handle >>> 0);
      if (!block || !block.alive) throw new Error(`Invalid handle ${handle}`);
      return block.pointer;
    },
    clv_bytes_len(handle) {
      const block = heap.blocks.get(handle >>> 0);
      if (!block || !block.alive) throw new Error(`Invalid handle ${handle}`);
      return BigInt(block.length);
    },
    clv_drop(handle) {
      heap.dropCalls++;
      if (hooks.onDrop) hooks.onDrop(handle, heap.trapFlag);
      const block = heap.blocks.get(handle >>> 0);
      if (block) block.alive = false;
    },
    clv_trap_status() {
      return heap.trapFlag;
    },
    clv_reset() {
      heap.resetCalls++;
      heap.trapFlag = 0;
      heap.blocks.clear();
      heap.nextHandle = 1;
      heap.bump = 1024;
      if (hooks.onReset) hooks.onReset(heap.resetCalls);
    },
  };
}

/** `cuju_*` app ABI exports, each with an optional trap-injecting hook. */
function mockAppExports(heap, hooks) {
  return {
    cuju_abi_version(outputPointer) {
      new DataView(heap.memory.buffer).setUint32(outputPointer >>> 0, CUJU_PROTOCOL_VERSION, true);
      return 0;
    },
    cuju_bytes_empty(slotPointer) {
      if (hooks.onBytesEmpty) {
        const trap = hooks.onBytesEmpty(slotPointer);
        if (trap) {
          heap.trapFlag = trap;
          return trap;
        }
      }
      const handle = allocateBlock(heap, new Uint8Array(0));
      new DataView(heap.memory.buffer).setUint32(slotPointer >>> 0, handle, true);
      return 0;
    },
    cuju_init(_width, _height, _scaleBits, _dark, stateSlotPointer, returnValuePointer) {
      if (hooks.onInit) {
        const trap = hooks.onInit();
        if (trap) {
          heap.trapFlag = trap;
          return trap;
        }
      }
      const dataView = new DataView(heap.memory.buffer);
      const handle = allocateBlock(heap, new Uint8Array([1, 2, 3, 4]));
      dataView.setUint32(stateSlotPointer >>> 0, handle, true);
      dataView.setUint32(returnValuePointer >>> 0, 0, true);
      return 0;
    },
    cuju_save_state(_statePointer, _stateLength, outputSlotPointer, returnValuePointer) {
      if (hooks.onSaveState) {
        const trap = hooks.onSaveState();
        if (trap) {
          heap.trapFlag = trap;
          return trap;
        }
      }
      const dataView = new DataView(heap.memory.buffer);
      const handle = allocateBlock(heap, new Uint8Array([9, 8, 7, 6]));
      dataView.setUint32(outputSlotPointer >>> 0, handle, true);
      dataView.setUint32(returnValuePointer >>> 0, 0, true);
      return 0;
    },
    cuju_load_state(_snapshotPointer, _snapshotLength, outputSlotPointer, returnValuePointer) {
      if (hooks.onLoadState) {
        const trap = hooks.onLoadState();
        if (trap) {
          heap.trapFlag = trap;
          return trap;
        }
      }
      const dataView = new DataView(heap.memory.buffer);
      const handle = allocateBlock(heap, new Uint8Array([1, 2, 3, 4]));
      dataView.setUint32(outputSlotPointer >>> 0, handle, true);
      dataView.setUint32(returnValuePointer >>> 0, 0, true);
      return 0;
    },
    cuju_step(
      _statePointer,
      _stateLength,
      inputPointer,
      inputLength,
      renderMode,
      headerPointer,
      stateOutputPointer,
      _sceneOutputPointer,
      paintSinkOutputPointer,
      _platformCommandsOutputPointer,
      _a11yOutputPointer,
      returnValuePointer
    ) {
      const byteLength = Number(inputLength);
      if (byteLength > 0) {
        const bytes = new Uint8Array(heap.memory.buffer).slice(
          inputPointer >>> 0,
          (inputPointer >>> 0) + byteLength
        );
        heap.receivedInputs.push(...decodeInputEvents(bytes));
      }
      if (hooks.onStep) {
        const trap = hooks.onStep(renderMode);
        if (trap) {
          heap.trapFlag = trap;
          return trap;
        }
      }
      const headerBytes = encodeFrameHeader({
        frameId: 1n,
        protocolVersion: CUJU_PROTOCOL_VERSION,
        renderMode: RENDER_MODE_PAINT_SINK,
        flags: 0,
        nextFrameDelayMs: hooks.getNextFrameDelayMilliseconds
          ? hooks.getNextFrameDelayMilliseconds()
          : CUJU_NO_NEXT_FRAME,
      });
      new Uint8Array(heap.memory.buffer).set(headerBytes, headerPointer >>> 0);
      const dataView = new DataView(heap.memory.buffer);
      const previousStateHandle = dataView.getUint32(stateOutputPointer >>> 0, true);
      if (previousStateHandle) heap.blocks.get(previousStateHandle).alive = false;
      dataView.setUint32(stateOutputPointer >>> 0, allocateBlock(heap, new Uint8Array([1, 2, 3, 4])), true);
      if (hooks.getPaintSinkBytes) {
        const paintSinkBytes = hooks.getPaintSinkBytes();
        const previousPaintSinkHandle = dataView.getUint32(paintSinkOutputPointer >>> 0, true);
        if (previousPaintSinkHandle) heap.blocks.get(previousPaintSinkHandle).alive = false;
        dataView.setUint32(paintSinkOutputPointer >>> 0, allocateBlock(heap, paintSinkBytes), true);
      }
      dataView.setUint32(returnValuePointer >>> 0, 0, true);
      return 0;
    },
  };
}

/**
 * Lightweight mock Wasm32 instance implementing the Clever `--trap=return` Cuju ABI
 * for deterministic unit testing of early traps, handle drops, recovery failures, and runtime wiring.
 */
function createMockWasmInstance(hooks = {}) {
  const heap = createMockHeap();
  const exports = {
    memory: heap.memory,
    ...mockRuntimeExports(heap, hooks),
    ...mockAppExports(heap, hooks),
  };

  return {
    instance: { exports },
    getStats: () => ({
      dropCalls: heap.dropCalls,
      resetCalls: heap.resetCalls,
      liveBlocks: Array.from(heap.blocks.values()).filter((block) => block.alive).length,
      receivedInputs: heap.receivedInputs,
    }),
  };
}

describe('Clever Wasm32 host ABI imports & trap status table', () => {
  it('matches exact Clever --caps=host clever_io_* signatures', () => {
    const memory = new WebAssembly.Memory({ initial: 2 });
    const dataView = new DataView(memory.buffer);
    const memoryBytes = new Uint8Array(memory.buffer);
    const stdout = [];
    const stderr = [];

    const environment = createDefaultEnvImports(() => memory, {
      onStdout: (message) => stdout.push(message),
      onStderr: (message) => stderr.push(message),
    });

    // OutLog at offset 64: stream=1 (stdout), bytes=0, lines=0
    const stdoutLogPointer = 64;
    dataView.setBigUint64(stdoutLogPointer, 1n, true);
    dataView.setBigUint64(stdoutLogPointer + 8, 0n, true);
    dataView.setBigUint64(stdoutLogPointer + 16, 0n, true);

    // OutLog at offset 96: stream=2 (stderr), bytes=0, lines=0
    const stderrLogPointer = 96;
    dataView.setBigUint64(stderrLogPointer, 2n, true);
    dataView.setBigUint64(stderrLogPointer + 8, 0n, true);
    dataView.setBigUint64(stderrLogPointer + 16, 0n, true);

    const firstMessage = new TextEncoder().encode('hello');
    const secondMessage = new TextEncoder().encode('oops');
    memoryBytes.set(firstMessage, 200);
    memoryBytes.set(secondMessage, 220);

    // clever_io_write(logPointer, dataPointer, length)
    environment.clever_io_write(stdoutLogPointer, 200, BigInt(firstMessage.length));
    assert.deepEqual(stdout, ['hello']);
    assert.equal(dataView.getBigUint64(stdoutLogPointer + 8, true), 5n);
    assert.equal(dataView.getBigUint64(stdoutLogPointer + 16, true), 0n);

    // clever_io_println(logPointer, dataPointer, length) — 3 params, routes stream=2 to stderr
    environment.clever_io_println(stderrLogPointer, 220, BigInt(secondMessage.length));
    assert.deepEqual(stderr, ['oops']);
    assert.equal(dataView.getBigUint64(stderrLogPointer + 8, true), 5n);
    assert.equal(dataView.getBigUint64(stderrLogPointer + 16, true), 1n);

    // clever_io_print_u64(logPointer, value) — 2 params, unsigned 64-bit decimal
    environment.clever_io_print_u64(stdoutLogPointer, 18446744073709551615n);
    assert.equal(stdout[1], '18446744073709551615');

    // clever_io_random(generatorPointer) -> BigInt U64 (1 param)
    const generatorPointer = 128;
    dataView.setBigUint64(generatorPointer, 0n, true);
    const randomValue = environment.clever_io_random(generatorPointer);
    assert.equal(typeof randomValue, 'bigint');
    assert.ok(randomValue >= 0n && randomValue <= 0xffffffffffffffffn);
    assert.equal(dataView.getBigUint64(generatorPointer, true), 1n);

    // clever_io_random_fill(generatorPointer, bufferPointer, length) -> BigInt (3 params, >65536 chunked)
    const bufferPointer = 1024;
    const fillLength = 70000;
    const filled = environment.clever_io_random_fill(generatorPointer, bufferPointer, BigInt(fillLength));
    assert.equal(filled, BigInt(fillLength));
    let nonZero = 0;
    for (let i = 0; i < 64; i++) {
      if (memoryBytes[bufferPointer + i] !== 0) nonZero++;
      if (memoryBytes[bufferPointer + 65536 + i] !== 0) nonZero++;
    }
    assert.ok(nonZero > 0, 'random_fill must populate across 65536-byte chunk boundary');

    // Defensive bounds checks on readUtf8 (via clever_io_write) and clever_io_random_fill
    const stdoutCountBefore = stdout.length;
    environment.clever_io_write(stdoutLogPointer, 0, 10n);
    environment.clever_io_write(stdoutLogPointer, memory.buffer.byteLength - 4, 16n);
    assert.equal(stdout[stdoutCountBefore], '');
    assert.equal(stdout[stdoutCountBefore + 1], '');
    assert.equal(environment.clever_io_random_fill(generatorPointer, 0, 16n), 0n);
    assert.equal(environment.clever_io_random_fill(generatorPointer, memory.buffer.byteLength - 4, 16n), 0n);
  });

  it('forwards defaultFontFamily option cleanly to DomPaintSink and NativeTextFieldHost', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);
    const mock = createMockWasmInstance();
    const host = new CujuWasmHost(mock.instance, { autoRecover: false });
    const runtime = new CujuWebRuntime(container, host, {
      document,
      window: document.defaultView,
      autoSchedule: false,
      defaultFontFamily: '"Inter Custom", sans-serif',
    });
    assert.equal(runtime.paintSink._defaultFontFamily, '"Inter Custom", sans-serif');
    assert.equal(runtime.textFieldHost._fontFamily, '"Inter Custom", sans-serif');

    // Executing PlatformCmd SetFontConfig updates both DomPaintSink and NativeTextFieldHost
    runtime._executePlatformCommand({ type: 'SetFontConfig', family: 'IBM Plex Sans', monoFamily: 'Fira Code' });
    assert.ok(runtime.paintSink.defaultFontFamily.startsWith('"IBM Plex Sans", '));
    assert.ok(runtime.paintSink.monoFontFamily.startsWith('"Fira Code", ui-monospace'));
    assert.equal(runtime.textFieldHost._fontFamily, runtime.paintSink.defaultFontFamily);

    runtime._executePlatformCommand({ type: 'SetFontConfig', family: '', monoFamily: '' });
    assert.equal(runtime.paintSink.defaultFontFamily, '"Inter Custom", sans-serif');
    assert.equal(runtime.textFieldHost._fontFamily, '"Inter Custom", sans-serif');
    runtime.dispose();
  });

  it('frees a decoded image the app releases', async () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);
    let closed = 0;
    const runtime = new CujuWebRuntime(
      container,
      new CujuWasmHost(createMockWasmInstance().instance, { autoRecover: false }),
      {
        document,
        window: document.defaultView,
        autoSchedule: false,
        onDecodeImage: async () => ({ ok: true, width: 8, height: 8, bitmap: { close: () => closed++ } }),
      }
    );
    const drawn = () => {
      runtime.paintSink.applyOps([
        { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 400, height: 300, testId: '' },
        { type: 'DrawImage', bitmapId: 1, src: [0, 0, 8, 8], dst: [0, 0, 8, 8], radii: [0, 0, 0, 0], tintRgba8: 0xffffffff, nearest: false },
        { type: 'EndNode' },
      ]);
      return queryAllByTag(container, 'canvas').length;
    };
    runtime._executePlatformCommand({ type: 'RequestImageDecode', reqId: 1, kind: 0, widthPx: 0, heightPx: 0, data: new Uint8Array() });
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(drawn(), 1);
    runtime._executePlatformCommand({ type: 'ReleaseBitmap', bitmapId: 1 });
    assert.equal(drawn(), 0);
    assert.equal(closed, 1);
    runtime._executePlatformCommand({ type: 'ReleaseBitmap', bitmapId: 1 });
    assert.equal(closed, 1);
    runtime.dispose();
  });

  it('decodes RequestImageDecode SVG vs Raster kinds with matching MIME types', async () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);
    const runtime = new CujuWebRuntime(
      container,
      new CujuWasmHost(createMockWasmInstance().instance, { autoRecover: false }),
      {
        document,
        window: document.defaultView,
        autoSchedule: false,
      }
    );

    const seenMimeTypes = [];
    const originalCreateImageBitmap = globalThis.createImageBitmap;
    globalThis.createImageBitmap = async (blob) => {
      seenMimeTypes.push(blob.type);
      return { width: 16, height: 12, close() {} };
    };
    try {
      runtime._executePlatformCommand({
        type: 'RequestImageDecode',
        reqId: 10,
        kind: IMAGE_DECODE_KIND_SVG,
        widthPx: 16,
        heightPx: 12,
        data: new TextEncoder().encode('<svg/>'),
      });
      runtime._executePlatformCommand({
        type: 'RequestImageDecode',
        reqId: 11,
        kind: IMAGE_DECODE_KIND_RASTER,
        widthPx: 16,
        heightPx: 12,
        data: new Uint8Array([0x89, 0x50, 0x4e, 0x47]),
      });
      runtime._executePlatformCommand({
        type: 'RequestImageDecode',
        reqId: 12,
        kind: IMAGE_DECODE_KIND_AUTO,
        widthPx: 16,
        heightPx: 12,
        data: new Uint8Array([0x89, 0x50, 0x4e, 0x47]),
      });
      await new Promise((resolve) => setImmediate(resolve));
    } finally {
      if (originalCreateImageBitmap === undefined) {
        delete globalThis.createImageBitmap;
      } else {
        globalThis.createImageBitmap = originalCreateImageBitmap;
      }
    }

    assert.deepEqual(seenMimeTypes, [
      'image/svg+xml',
      'application/octet-stream',
      'application/octet-stream',
    ]);
    runtime.dispose();
  });

  it('masks OpenPopup placement side bits cleanly when alignment/flags/adjustments are non-zero', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);
    const runtime = new CujuWebRuntime(
      container,
      new CujuWasmHost(createMockWasmInstance().instance, { autoRecover: false }),
      {
        document,
        window: document.defaultView,
        autoSchedule: false,
      }
    );
    runtime._viewport = { width: 800, height: 600, scale: 1 };

    // Anchor at (200, 200, 100, 40), popup size 120x50:
    // ABOVE -> top = 200 - 50 = 150px (whereas BELOW fallback would be 200 + 40 = 240px)
    const aboveWithAlignment =
      POPUP_PLACE_ABOVE |
      (1 << POPUP_PLACEMENT_ALIGN_SHIFT) |
      POPUP_FLAG_LIGHT_DISMISS |
      (1 << POPUP_PLACEMENT_ADJUSTMENTS_SHIFT);
    const aboveRecord = runtime.repositionPopup(1n, [200, 200, 100, 40], 120, 50, aboveWithAlignment);
    assert.equal(aboveRecord.element.style.left, '200px');
    assert.equal(aboveRecord.element.style.top, '150px');
    assert.equal(aboveRecord.lightDismiss, true);

    const leftWithAlignment = POPUP_PLACE_LEFT | (2 << POPUP_PLACEMENT_ALIGN_SHIFT);
    const leftRecord = runtime.repositionPopup(2n, [200, 200, 100, 40], 120, 50, leftWithAlignment);
    assert.equal(leftRecord.element.style.left, '80px');
    assert.equal(leftRecord.element.style.top, '200px');

    const rightWithAlignment = POPUP_PLACE_RIGHT | (1 << POPUP_PLACEMENT_ALIGN_SHIFT);
    const rightRecord = runtime.repositionPopup(3n, [200, 200, 100, 40], 120, 50, rightWithAlignment);
    assert.equal(rightRecord.element.style.left, '300px');
    assert.equal(rightRecord.element.style.top, '200px');

    runtime.dispose();
  });

  it('keeps a forced theme when the browser changes its colour scheme, and follows it otherwise', () => {
    for (const [darkMode, expected] of [
      [null, [true, false]],
      [false, [false, false]],
      [true, [true, true]],
    ]) {
      const document = new MockDocument();
      const container = document.createElement('div');
      document.body.appendChild(container);
      const changeSchemeListeners = [];
      document.defaultView.matchMedia = (query) => ({
        matches: query === '(prefers-color-scheme: dark)',
        addEventListener(_type, listener) {
          if (query === '(prefers-color-scheme: dark)') changeSchemeListeners.push(listener);
        },
        removeEventListener() {},
      });
      const host = new CujuWasmHost(createMockWasmInstance().instance, { autoRecover: false });
      const runtime = new CujuWebRuntime(container, host, {
        document,
        window: document.defaultView,
        autoSchedule: false,
        darkMode,
      });
      runtime.init();
      assert.equal(runtime.getStats().appearance.dark, expected[0]);
      for (const onChange of changeSchemeListeners) onChange({ matches: false });
      assert.equal(runtime.getStats().appearance.dark, expected[1]);
      runtime.dispose();
    }
  });

  it('reports the bold advances at the start and again for another font', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);
    const host = new CujuWasmHost(createMockWasmInstance().instance, { autoRecover: false });
    const inputs = [];
    const step = host.step.bind(host);
    host.step = (bytes, ...rest) => {
      inputs.push(...decodeInputEvents(bytes));
      return step(bytes, ...rest);
    };
    const runtime = new CujuWebRuntime(container, host, {
      document,
      window: document.defaultView,
      autoSchedule: false,
      measureText: (text, fontSpecification) =>
        text.length * (fontSpecification.includes('Fira') ? 800 : 700),
    });
    const reportedBold = () =>
      inputs.filter((event) => event.type === 'BoldAdvances').map((event) => event.milli[0]);
    const reportedRegular = () =>
      inputs.filter((event) => event.type === 'RegularAdvances').map((event) => event.milli[0]);
    runtime.init();
    assert.deepEqual(reportedBold(), [700]);
    assert.deepEqual(reportedRegular(), [700]);
    runtime._executePlatformCommand({ type: 'SetFontConfig', family: 'Fira Sans', monoFamily: '' });
    runtime.stepOnce();
    assert.deepEqual(reportedBold(), [700, 800]);
    assert.deepEqual(reportedRegular(), [700, 800]);
    runtime.dispose();
  });

  it('reports the bold advances again when a font has loaded', async (testContext) => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);
    let loaded = false;
    const original = globalThis.FontFace;
    testContext.after(() => {
      globalThis.FontFace = original;
    });
    globalThis.FontFace = class {
      async load() {
        loaded = true;
        return this;
      }
    };
    document.fonts = { add() {} };
    const host = new CujuWasmHost(createMockWasmInstance().instance, { autoRecover: false });
    const inputs = [];
    const step = host.step.bind(host);
    host.step = (bytes, ...rest) => {
      inputs.push(...decodeInputEvents(bytes));
      return step(bytes, ...rest);
    };
    const runtime = new CujuWebRuntime(container, host, {
      document,
      window: document.defaultView,
      autoSchedule: false,
      measureText: (text) => text.length * (loaded ? 800 : 700),
    });
    const reportedBold = () =>
      inputs.filter((event) => event.type === 'BoldAdvances').map((event) => event.milli[0]);
    const reportedRegular = () =>
      inputs.filter((event) => event.type === 'RegularAdvances').map((event) => event.milli[0]);
    runtime.init();
    await runtime.paintSink.registerFontFace(0, { family: 'Inter', source: 'url(inter.woff2)' });
    runtime.stepOnce();
    assert.deepEqual(reportedBold(), [700, 800]);
    assert.deepEqual(reportedRegular(), [700, 800]);
    runtime.dispose();
  });

  it('schedules exactly one settle RAF after interactive input and returns to zero-idle sleep', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);
    const animationFrameQueue = [];
    document.defaultView.requestAnimationFrame = (callback) => {
      animationFrameQueue.push(callback);
      return animationFrameQueue.length;
    };
    document.defaultView.cancelAnimationFrame = () => {};

    const mock = createMockWasmInstance();
    const host = new CujuWasmHost(mock.instance, { autoRecover: false });
    const runtime = new CujuWebRuntime(container, host, {
      document,
      window: document.defaultView,
      autoSchedule: true,
    });
    // Initial init() sends Appearance -> queues 1 settle RAF
    runtime.init();
    assert.equal(animationFrameQueue.length, 1);
    animationFrameQueue.shift()(16);
    // After settle Tick frame -> 0 more RAFs queued (zero idle busy loop!)
    assert.equal(animationFrameQueue.length, 0);

    // Enqueue PointerUp -> schedules input RAF -> processes PointerUp -> schedules 1 settle RAF -> idle
    runtime.enqueueInput({ type: 'PointerUp', x: 10, y: 10, button: 1, mods: 0 });
    assert.equal(animationFrameQueue.length, 1);
    animationFrameQueue.shift()(32);
    assert.equal(animationFrameQueue.length, 1, 'PointerUp must schedule one immediate-mode settle frame');
    animationFrameQueue.shift()(48);
    assert.equal(animationFrameQueue.length, 0, 'Settle frame must return cleanly to zero-idle sleep');
    runtime.dispose();
  });

  it('describes all Clever --trap=return status codes accurately', () => {
    assert.equal(describeTrapStatus(0), 'OK');
    assert.equal(describeTrapStatus(1), 'Integer overflow');
    assert.equal(describeTrapStatus(2), 'Division by zero');
    assert.equal(describeTrapStatus(3), 'Index out of bounds');
    assert.equal(describeTrapStatus(4), 'Shift amount out of range');
    assert.equal(describeTrapStatus(5), 'Unreachable');
    assert.equal(describeTrapStatus(6), 'Precondition failed');
    assert.equal(describeTrapStatus(7), 'Overlapping borrows');
    assert.equal(describeTrapStatus(8), 'Loop measure exceeded');
    assert.equal(describeTrapStatus(9), 'Recursion measure exceeded');
    assert.equal(describeTrapStatus(10), 'Unwrapped an empty value');
    assert.equal(describeTrapStatus(11), 'Out of memory');
    assert.equal(describeTrapStatus(12), 'Deadlock');
    assert.equal(describeTrapStatus(13), 'Invalid value at a boundary');
    assert.equal(describeTrapStatus(TRAP_SHADOW_STACK_OVERFLOW), 'Shadow stack overflow');
    assert.equal(describeTrapStatus(255), 'Trapped, reset required');
    assert.equal(describeTrapStatus(-1), 'WebAssembly RuntimeError');
  });
});

describe('CujuWasmHost early-trap & unrecoverable-trap safety', () => {
  it('avoids clv_drop on trapped instance and resets Wasm when _initializeEmptySlot traps in init/saveState/loadState', () => {
    let failEmptySlot = false;
    let dropsWhileTrapped = 0;
    const mock = createMockWasmInstance({
      onBytesEmpty: () => (failEmptySlot ? 11 : 0),
      onDrop: (_handle, trapFlag) => {
        if (trapFlag !== 0) dropsWhileTrapped++;
      },
    });

    const host = new CujuWasmHost(mock.instance, { autoRecover: false });
    failEmptySlot = true;
    assert.throws(() => host.init(800, 600), CujuTrapError);
    assert.equal(dropsWhileTrapped, 0, 'must not call clv_drop on trapped instance');
    assert.equal(mock.getStats().resetCalls, 1);

    // Succeed init, then trap inside _initializeEmptySlot during saveState and loadState
    failEmptySlot = false;
    host.init(800, 600);
    failEmptySlot = true;
    assert.throws(() => host.saveState(), CujuTrapError);
    assert.equal(dropsWhileTrapped, 0);
    assert.equal(mock.getStats().resetCalls, 2);

    assert.throws(() => host.loadState(new Uint8Array([1, 2])), CujuTrapError);
    assert.equal(dropsWhileTrapped, 0);
    assert.equal(mock.getStats().resetCalls, 3);
    host.dispose();
  });

  it('drops allocated input handle on early error and resets Wasm on RuntimeError during _allocateInputBlock', () => {
    let allocationCalls = 0;
    let mode = 'none';
    const mock = createMockWasmInstance({
      onBytesNew: () => {
        allocationCalls++;
        if (mode === 'runtime' && allocationCalls === 2) {
          throw new WebAssembly.RuntimeError('memory access out of bounds');
        }
        if (mode === 'js' && allocationCalls === 2) {
          throw new RangeError('js error during second allocation');
        }
        return undefined;
      },
    });

    const host = new CujuWasmHost(mock.instance, { autoRecover: false });
    host.init(800, 600);

    // Non-Wasm error on second input block must still drop the first input handle cleanly
    allocationCalls = 0;
    mode = 'js';
    assert.throws(() => host.step(new Uint8Array([1, 2, 3])), RangeError);
    assert.equal(host.getMemoryStats().liveHandles, 0);

    // WebAssembly.RuntimeError on second input block wraps as CujuTrapError and resets Wasm
    allocationCalls = 0;
    mode = 'runtime';
    assert.throws(() => host.step(new Uint8Array([1, 2, 3])), CujuTrapError);
    assert.equal(host.getMemoryStats().resetCount, 1);
    assert.equal(host.getMemoryStats().liveHandles, 0);
    host.dispose();
  });

  it('resets Wasm, notifies onTrap(recovered:false), and renders Dev Error Overlay on unrecoverable trap', () => {
    let alwaysTrapStep = false;
    const mock = createMockWasmInstance({
      onStep: () => (alwaysTrapStep ? 14 : 0),
    });

    const hostTraps = [];
    const runtimeTraps = [];
    const host = new CujuWasmHost(mock.instance, {
      autoRecover: true,
      onTrap: (trapInformation) => hostTraps.push(trapInformation),
    });

    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);
    const runtime = new CujuWebRuntime(container, host, {
      document,
      window: document.defaultView,
      autoSchedule: false,
      onTrap: (trapInformation) => runtimeTraps.push(trapInformation),
    });

    runtime.init();
    const resetsBefore = host.getMemoryStats().resetCount;

    // Make both normal step and recovery step trap
    alwaysTrapStep = true;
    assert.throws(() => runtime.stepOnce(), CujuTrapError);

    assert.ok(host.getMemoryStats().resetCount >= resetsBefore + 2, 'recovery trap must call _hardResetWasm()');
    assert.equal(hostTraps.length, 1);
    assert.equal(hostTraps[0].recovered, false);
    assert.equal(runtimeTraps.length, 1);
    assert.equal(runtimeTraps[0].recovered, false);
    assert.ok(runtime.errorOverlayElement !== null, 'unrecoverable trap must render Dev Error Overlay');
    assert.equal(runtime.lastTrapInfo.recovered, false);

    // Dismissing overlay unpreserves it from DomPaintSink._preservedRootNodes
    const overlayElement = runtime.errorOverlayElement;
    runtime.dismissErrorOverlay();
    assert.equal(runtime.errorOverlayElement, null);
    assert.equal(runtime.paintSink._preservedRootNodes.has(overlayElement), false);

    runtime.dispose();
  });
});

describe('CujuWebRuntime answers that come in a frame that traps', () => {
  const image = (requestId) => ({
    type: 'ImageDecoded',
    reqId: requestId,
    bitmapId: requestId,
    width: 1,
    height: 1,
    ok: true,
  });
  const file = (requestId) => ({ type: 'FileDialogResult', reqId: requestId, accepted: true, path: '/a' });
  const tick = () => ({ type: 'Tick', timestampMs: 1n });
  const nameOf = (event) => (event.reqId === undefined ? event.type : `${event.type} ${event.reqId}`);

  /** A runtime whose app traps in the frames that hold one of the named inputs. */
  function runtimeTrappingOn(trapsOn) {
    let seen = 0;
    const frames = [];
    const mock = createMockWasmInstance({
      onStep: () => {
        const inputs = mock.getStats().receivedInputs;
        const names = inputs.slice(seen).map(nameOf);
        seen = inputs.length;
        frames.push(names);
        return names.some((name) => trapsOn.has(name)) ? 14 : 0;
      },
    });
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);
    const runtime = new CujuWebRuntime(container, new CujuWasmHost(mock.instance), {
      document,
      window: document.defaultView,
      autoSchedule: false,
    });
    runtime.init();
    runtime.stepOnce();
    frames.length = 0;
    return { runtime, frames };
  }

  it('gives the answers again, one by one', () => {
    const { runtime, frames } = runtimeTrappingOn(new Set(['PointerLeave']));
    runtime.stepOnce([{ type: 'PointerLeave' }, image(1), file(2)]);
    for (let i = 0; i < 3; i++) runtime.stepOnce([tick()]);
    assert.deepEqual(frames.slice(2), [['ImageDecoded 1', 'Tick'], ['FileDialogResult 2', 'Tick'], ['Tick']]);
    runtime.dispose();
  });

  it('drops an answer that traps twice and still gives the others', () => {
    const { runtime, frames } = runtimeTrappingOn(new Set(['ImageDecoded 1']));
    runtime.stepOnce([image(1), file(2)]);
    for (let i = 0; i < 3; i++) runtime.stepOnce([tick()]);
    assert.deepEqual(
      frames.filter((names) => names.length > 0),
      [['ImageDecoded 1', 'FileDialogResult 2'], ['ImageDecoded 1', 'Tick'], ['FileDialogResult 2', 'Tick'], ['Tick']]
    );
    runtime.dispose();
  });
});

describe('CujuWebRuntime input fidelity, option forwarding, and lifecycle', () => {
  it('sends positive-down wheel deltas, prevents Tab focus escape, ignores IME keydown, encodes UTF-8 compositionupdate, and maps special keys', () => {
    const mock = createMockWasmInstance();
    const host = new CujuWasmHost(mock.instance);
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const runtime = new CujuWebRuntime(container, host, {
      document,
      window: document.defaultView,
      autoSchedule: false,
    });
    runtime.init();

    // Wheel delta sign (positive-down, no negation!) + deltaMode scaling
    container.dispatchEvent({ type: 'wheel', clientX: 10, clientY: 20, deltaX: 12, deltaY: 48, deltaMode: 0 });
    container.dispatchEvent({ type: 'wheel', clientX: 10, clientY: 20, deltaX: 1, deltaY: 3, deltaMode: 1 });
    runtime.stepOnce();
    const scrollEvents = mock.getStats().receivedInputs.filter((event) => event.type === 'Scroll');
    assert.equal(scrollEvents.length, 2);
    assert.equal(scrollEvents[0].dx, 12);
    assert.equal(scrollEvents[0].dy, 48);
    assert.equal(scrollEvents[1].dx, 16);
    assert.equal(scrollEvents[1].dy, 48);

    // Tab calls preventDefault(); composing keydown (isComposing / keyCode=229) is ignored
    let tabDefaultPrevented = false;
    const tabEvent = { type: 'keydown', key: 'Tab', repeat: false };
    // MockElement.dispatchEvent returns !event.defaultPrevented
    tabDefaultPrevented = !container.dispatchEvent(tabEvent);
    assert.equal(tabDefaultPrevented, true, 'Tab keydown must call preventDefault()');

    const previousCount = mock.getStats().receivedInputs.length;
    container.dispatchEvent({ type: 'keydown', key: 'a', isComposing: true });
    container.dispatchEvent({ type: 'keydown', key: 'Process', keyCode: 229 });
    runtime.stepOnce();
    const keyEventsAfter = mock.getStats().receivedInputs.slice(previousCount);
    assert.equal(keyEventsAfter.length, 1); // Only Tab KeyDown!
    assert.equal(keyEventsAfter[0].keyCode, KEY_TAB);

    // compositionupdate sends UTF-8 byte length (not UTF-16 length)
    container.dispatchEvent({ type: 'compositionupdate', data: '中😀' });
    runtime.stepOnce();
    const preedit = mock.getStats().receivedInputs.find((event) => event.type === 'ImePreedit');
    assert.ok(preedit);
    assert.equal(preedit.text, '中😀');
    assert.equal(preedit.cursorEnd, 7); // 3 bytes + 4 bytes

    // mapDomKeyToCujuKeyCode explicit mappings without relying on deprecated event.keyCode
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'Shift' }), 16);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'Control' }), 17);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'Alt' }), 18);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'CapsLock' }), 20);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'Insert' }), 45);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'Meta' }), 91);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'ContextMenu' }), 93);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'F10' }), 121);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'NumLock' }), 144);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'F13' }), 124);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'F24' }), 135);
    assert.equal(mapDomKeyToCujuKeyCode({ key: 'UnknownKey', keyCode: 99 }), 0);

    runtime.dispose();
  });

  it('prevents browser page zoom on Ctrl/Meta + =/+/-/0 without blocking Ctrl+Alt+= or ordinary keys', () => {
    const mock = createMockWasmInstance();
    const host = new CujuWasmHost(mock.instance);
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const runtime = new CujuWebRuntime(container, host, {
      document,
      window: document.defaultView,
      autoSchedule: false,
    });
    runtime.init();

    const prevented = (event) => !container.dispatchEvent({ type: 'keydown', repeat: false, ...event });

    // Primary-modifier zoom shortcuts must call preventDefault() so the browser doesn't double-zoom
    assert.equal(prevented({ key: '=', code: 'Equal', ctrlKey: true }), true);
    assert.equal(prevented({ key: '+', code: 'Equal', ctrlKey: true, shiftKey: true }), true);
    assert.equal(prevented({ key: '+', code: 'NumpadAdd', ctrlKey: true }), true);
    assert.equal(prevented({ key: '-', code: 'Minus', ctrlKey: true }), true);
    assert.equal(prevented({ key: '-', code: 'NumpadSubtract', ctrlKey: true }), true);
    assert.equal(prevented({ key: '0', code: 'Digit0', ctrlKey: true }), true);
    assert.equal(prevented({ key: '0', code: 'Numpad0', ctrlKey: true }), true);
    assert.equal(prevented({ key: '=', code: 'Equal', metaKey: true }), true);
    assert.equal(prevented({ key: '¡', code: 'Equal', ctrlKey: true }), true);

    // Ctrl+Alt+=, Ctrl+`, and ordinary keys must NOT call preventDefault()
    assert.equal(prevented({ key: '=', code: 'Equal', ctrlKey: true, altKey: true }), false);
    assert.equal(prevented({ key: '+', code: 'NumpadAdd', metaKey: true, altKey: true }), false);
    assert.equal(prevented({ key: '`', code: 'Backquote', ctrlKey: true }), false);
    assert.equal(prevented({ key: 'a', code: 'KeyA' }), false);
    assert.equal(prevented({ key: '=', code: 'Equal' }), false);
    assert.equal(prevented({ key: '-', code: 'Minus' }), false);
    assert.equal(prevented({ key: '0', code: 'Digit0' }), false);
    assert.equal(prevented({ key: 'c', code: 'KeyC', ctrlKey: true }), false);

    // Zoom shortcuts are still forwarded to Cuju as KeyDown events
    const previousCount = mock.getStats().receivedInputs.length;
    runtime.stepOnce();
    const keyCodes = mock
      .getStats()
      .receivedInputs.slice(previousCount)
      .filter((event) => event.type === 'KeyDown')
      .map((event) => event.keyCode);
    assert.ok(keyCodes.includes(61), 'Ctrl+= must still forward KeyDown(61) to Cuju');
    assert.ok(keyCodes.includes(43), 'Ctrl++ must still forward KeyDown(43) to Cuju');
    assert.ok(keyCodes.includes(45), 'Ctrl+- must still forward KeyDown(45) to Cuju');
    assert.ok(keyCodes.includes(48), 'Ctrl+0 must still forward KeyDown(48) to Cuju');

    runtime.dispose();
  });

  it('reports the leave of a lifted finger one frame after the release', () => {
    const mock = createMockWasmInstance();
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);
    const runtime = new CujuWebRuntime(container, new CujuWasmHost(mock.instance), {
      document,
      window: document.defaultView,
      autoSchedule: false,
    });
    runtime.init();
    const step = () => {
      const seen = mock.getStats().receivedInputs.length;
      runtime.stepOnce();
      return mock.getStats().receivedInputs.slice(seen).map((event) => event.type);
    };

    const tap = () => {
      for (const type of ['pointermove', 'pointerdown', 'pointerup', 'pointerleave']) {
        container.dispatchEvent({ type, clientX: 10, clientY: 10, button: 0, pointerType: 'touch' });
      }
    };
    const pressed = ['PointerMove', 'PointerDown', 'PointerUp'];
    tap();
    assert.deepEqual(step(), pressed);
    assert.deepEqual(step(), ['PointerLeave']);

    // The second tap of a slow frame must not share a frame with the leave of the first one.
    tap();
    tap();
    assert.deepEqual([step(), step(), step(), step()], [
      pressed,
      ['PointerLeave'],
      pressed,
      ['PointerLeave'],
    ]);

    container.dispatchEvent({ type: 'pointermove', clientX: 1, clientY: 1 });
    container.dispatchEvent({ type: 'pointerleave' });
    assert.deepEqual(step(), ['PointerMove', 'PointerLeave']);
    runtime.dispose();
  });

  it('forwards WebEffectExecutor & WebIntlBridge options and disposes owned NativeTextFieldHost', () => {
    const mock = createMockWasmInstance();
    const host = new CujuWasmHost(mock.instance);
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const pushedRoutes = [];
    const customHistory = { pushState: (_state, _title, url) => pushedRoutes.push(url) };
    const customLocation = { origin: 'https://custom.local', pathname: '/init', search: '', hash: '' };
    const externalOpened = [];
    let readCalled = false;
    let writeCalled = false;
    let openWindowCalled = false;
    let closeWindowCalled = false;

    const runtime = new CujuWebRuntime(container, host, {
      document,
      window: document.defaultView,
      autoSchedule: false,
      history: customHistory,
      location: customLocation,
      cacheCapacity: 3,
      onOpenExternalUrl: (url) => externalOpened.push(url),
      onReadFile: () => {
        readCalled = true;
        return new Uint8Array([42]);
      },
      onWriteFile: () => {
        writeCalled = true;
      },
      onOpenWindow: () => {
        openWindowCalled = true;
      },
      onCloseWindow: () => {
        closeWindowCalled = true;
      },
    });

    // Verify forwarded effect options
    runtime.effects.submit({ type: 'OpenUrl', taskId: 1n, url: '/custom-route' });
    runtime.effects.submit({ type: 'OpenUrl', taskId: 2n, url: 'https://external.example/a' });
    runtime.effects.submit({ type: 'ReadFile', taskId: 3n, path: 'a.txt' });
    runtime.effects.submit({ type: 'WriteFile', taskId: 4n, path: 'a.txt', data: new Uint8Array([1]) });
    runtime.effects.submit({ type: 'OpenWindow', taskId: 5n, windowId: 1n, parentWindowId: 0n, widthPx: 100, heightPx: 100, modal: false, title: 'Sub' });
    runtime.effects.submit({ type: 'CloseWindow', taskId: 6n, windowId: 1n });
    assert.deepEqual(pushedRoutes, ['/custom-route']);
    assert.deepEqual(externalOpened, ['https://external.example/a']);
    assert.equal(readCalled, true);
    assert.equal(writeCalled, true);
    assert.equal(openWindowCalled, true);
    assert.equal(closeWindowCalled, true);

    // Verify forwarded intl cacheCapacity=3
    runtime.intl.formatNumber(1, { minimumFractionDigits: 0 });
    runtime.intl.formatNumber(2, { minimumFractionDigits: 1 });
    runtime.intl.formatNumber(3, { minimumFractionDigits: 2 });
    runtime.intl.formatNumber(4, { minimumFractionDigits: 3 });
    assert.equal(runtime.intl.getCacheStats().number.size, 3);

    // Verify owned textFieldHost is disposed on runtime.dispose()
    const ownedTextFieldHost = runtime.textFieldHost;
    ownedTextFieldHost.place(
      {
        type: 'PlaceTextField',
        fieldId: 7n,
        bounds: [0, 0, 100, 30],
        fieldFlags: 0,
        selStart: 0,
        selEnd: 0,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: 'hello',
      },
      container
    );
    assert.equal(ownedTextFieldHost.size, 1);
    runtime.dispose();
    assert.equal(ownedTextFieldHost.size, 0);
    assert.equal(ownedTextFieldHost._disposed, true);

    // Verify externally supplied textFieldHost is NOT disposed by runtime.dispose()
    const secondMock = createMockWasmInstance();
    const secondHost = new CujuWasmHost(secondMock.instance);
    const sharedTextFieldHost = new NativeTextFieldHost({ document });
    const secondRuntime = new CujuWebRuntime(container, secondHost, {
      document,
      window: document.defaultView,
      autoSchedule: false,
      textFieldHost: sharedTextFieldHost,
    });
    secondRuntime.dispose();
    assert.equal(sharedTextFieldHost._disposed, false);
    sharedTextFieldHost.dispose();
  });

  it('clears pending delay timer before scheduling immediate-mode settle RAF on interactive input', () => {
    let delayMilliseconds = 5000n;
    const mock = createMockWasmInstance({
      getNextFrameDelayMilliseconds: () => delayMilliseconds,
    });
    const host = new CujuWasmHost(mock.instance);
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const animationFrameCallbacks = [];
    const customWindow = {
      ...document.defaultView,
      requestAnimationFrame: (callback) => {
        animationFrameCallbacks.push(callback);
        return animationFrameCallbacks.length;
      },
      cancelAnimationFrame: () => {},
      addEventListener: document.defaultView.addEventListener.bind(document.defaultView),
      removeEventListener: document.defaultView.removeEventListener.bind(document.defaultView),
    };

    const runtime = new CujuWebRuntime(container, host, {
      document,
      window: customWindow,
      autoSchedule: true,
    });
    runtime.init();
    // Initial frame returned delay=5000ms -> _delayTimerId is armed
    assert.notEqual(runtime._delayTimerId, null);

    // Next frame has interactive input and returns CUJU_NO_NEXT_FRAME:
    // must clear pending _delayTimerId before scheduling single settle RAF
    delayMilliseconds = CUJU_NO_NEXT_FRAME;
    const callbacksBefore = animationFrameCallbacks.length;
    runtime.stepOnce([{ type: 'PointerDown', x: 10, y: 10, button: 0, modifiers: 0 }]);
    assert.equal(runtime._delayTimerId, null);
    assert.equal(animationFrameCallbacks.length, callbacksBefore + 1);

    runtime.dispose();
  });

  it('zooms inner surfaceElement while keeping container host-sized, popupOverlayRoot unscaled, and ResizeObserver working cleanly', () => {
    let emittedScale = 3; // displayScale=2 * userScale=1.5
    let emittedWidthPixels = 1600;
    let emittedHeightPixels = 1200;
    const mock = createMockWasmInstance({
      getPaintSinkBytes: () =>
        encodePaintOps([
          {
            type: 'FrameClear',
            rgba8: 0xf3f3f3ff,
            scale: emittedScale,
            widthPx: emittedWidthPixels,
            heightPx: emittedHeightPixels,
          },
        ]),
    });
    const host = new CujuWasmHost(mock.instance);
    const document = new MockDocument();
    const container = document.createElement('div');
    container._bounds = { left: 10, top: 20, width: 800, height: 600, right: 810, bottom: 620 };
    document.body.appendChild(container);

    let resizeObserverCallback = null;
    class FakeResizeObserver {
      constructor(callback) {
        resizeObserverCallback = callback;
      }
      observe() {}
      disconnect() {}
    }

    const customWindow = {
      ...document.defaultView,
      devicePixelRatio: 2,
      ResizeObserver: FakeResizeObserver,
      addEventListener: document.defaultView.addEventListener.bind(document.defaultView),
      removeEventListener: document.defaultView.removeEventListener.bind(document.defaultView),
    };

    const runtime = new CujuWebRuntime(container, host, {
      document,
      window: customWindow,
      width: 800,
      height: 600,
      scale: 2,
      autoSchedule: false,
    });
    runtime.init();

    const surface = runtime.paintSink.surfaceElement;
    assert.equal(runtime.paintSink.displayScale, 2);
    assert.equal(runtime.paintSink.cssZoom, 1.5);

    // Host container inline width/height/transform MUST NOT be overwritten
    assert.equal(container.style.width, undefined);
    assert.equal(container.style.height, undefined);
    assert.equal(container.style.transform, undefined);
    assert.equal(container.style.transformOrigin, undefined);

    // Zoom applies ONLY on inner surfaceElement
    assert.equal(surface.style.transform, 'scale(1.5)');
    assert.equal(surface.style.transformOrigin, '0 0');
    assert.equal(surface.style.width, `${1600 / 3}px`);
    assert.equal(surface.style.height, '400px');

    // Popup overlay root is a sibling of surfaceElement and stays completely unscaled at OS-logical coords
    assert.strictEqual(runtime.popupOverlayRoot.parentNode, container);
    assert.equal(runtime.popupOverlayRoot.style.transform, undefined);
    assert.equal(runtime.popupOverlayRoot.style.width, '100%');
    assert.equal(runtime.popupOverlayRoot.style.height, '100%');

    // Pointer coordinates remain accurate relative to container's bounding rect
    container.dispatchEvent({ type: 'pointermove', clientX: 110, clientY: 120 });
    const moveEvent = runtime._pendingInputs.pop();
    assert.equal(moveEvent.type, 'PointerMove');
    assert.equal(moveEvent.x, 100);
    assert.equal(moveEvent.y, 100);

    // ResizeObserver reporting unchanged container OS-logical size (800x600) queues no Resize
    const pendingBeforeNoop = runtime._pendingInputs.length;
    resizeObserverCallback([{ contentRect: { width: 800, height: 600 } }]);
    assert.equal(runtime._pendingInputs.length, pendingBeforeNoop);

    // Resizing the container while zoomed (cssZoom = 1.5) emits Resize with new OS-logical dimensions
    // and re-renders surfaceElement cleanly at the new size
    container._bounds = { left: 10, top: 20, width: 1200, height: 900, right: 1210, bottom: 920 };
    resizeObserverCallback([{ contentRect: { width: 1200, height: 900 } }]);
    assert.equal(runtime._pendingInputs.length, pendingBeforeNoop + 1);
    const resizeEvent = runtime._pendingInputs[runtime._pendingInputs.length - 1];
    assert.equal(resizeEvent.type, 'Resize');
    assert.equal(resizeEvent.widthPx, 2400);
    assert.equal(resizeEvent.heightPx, 1800);
    assert.equal(resizeEvent.scale, 2);

    emittedWidthPixels = 2400;
    emittedHeightPixels = 1800;
    runtime.stepOnce();
    assert.equal(runtime.paintSink.cssZoom, 1.5);
    assert.equal(surface.style.transform, 'scale(1.5)');
    assert.equal(surface.style.width, '800px');
    assert.equal(surface.style.height, '600px');
    assert.equal(container.style.width, undefined);
    assert.equal(container.style.height, undefined);

    // DPR change (2 -> 1) while zoomed updates displayScale WITHOUT flashing a stale transform
    customWindow.devicePixelRatio = 1;
    resizeObserverCallback([{ contentRect: { width: 1200, height: 900 } }]);
    assert.equal(runtime.paintSink.displayScale, 1);
    assert.equal(runtime.paintSink.cssZoom, 1.5);
    assert.equal(surface.style.transform, 'scale(1.5)');

    // Next FrameClear with matching scale=1.5 & 1200x900 px settles smoothly
    emittedScale = 1.5;
    emittedWidthPixels = 1200;
    emittedHeightPixels = 900;
    runtime.stepOnce();
    assert.equal(runtime.paintSink.cssZoom, 1.5);
    assert.equal(surface.style.transform, 'scale(1.5)');
    assert.equal(surface.style.width, '800px');
    assert.equal(surface.style.height, '600px');

    // Returning to userScale=1.0 (FrameClear.scale === displayScale === 1) clears surface transform
    emittedScale = 1;
    runtime.stepOnce();
    assert.equal(runtime.paintSink.cssZoom, 1);
    assert.equal(surface.style.transform, '');
    assert.equal(surface.style.transformOrigin, '');
    assert.equal(surface.style.width, '100%');
    assert.equal(surface.style.height, '100%');
    assert.equal(runtime.popupOverlayRoot.style.transform, undefined);
    assert.equal(runtime.popupOverlayRoot.style.width, '100%');
    assert.equal(runtime.popupOverlayRoot.style.height, '100%');

    runtime.dispose();
  });
});

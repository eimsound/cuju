import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import {
  CUJU_NO_NEXT_FRAME,
  CUJU_PROTOCOL_VERSION,
  FILE_DIALOG_MODE_OPEN_DIRECTORY,
  FILE_DIALOG_MODE_OPEN_FILE,
  FILE_DIALOG_MODE_OPEN_MULTIPLE,
  FILE_DIALOG_MODE_SAVE_FILE,
  IMAGE_DECODE_KIND_RASTER,
  IMAGE_DECODE_KIND_SVG,
  RENDER_FLAG_FORCE_FULL_REBUILD,
  RENDER_MODE_PAINT_SINK,
  decodeInputEvents,
  encodeFrameHeader,
  encodePaintOps,
  encodePlatformCmds,
} from '../src/protocol.js';
import { CujuWasmHost } from '../src/wasm_host.js';
import { CujuWebRuntime } from '../src/web_platform.js';
import { MockDocument, queryAllByTag } from './mock_dom.mjs';

const sleep = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));

function createMinimalMockWasmInstance() {
  const memory = new WebAssembly.Memory({ initial: 4 });
  let nextHandle = 1;
  let bump = 1024;
  const blocks = new Map();
  const receivedInputs = [];
  const receivedRenderModes = [];
  const state = {
    nextPlatformCommands: [],
    nextPaintSinkBytes: null,
    nextA11yBytes: null,
    nextFrameDelayMs: CUJU_NO_NEXT_FRAME,
  };

  const allocate = (bytes) => {
    const length = bytes.byteLength;
    const pointer = (bump + 7) & ~7;
    bump = pointer + Math.max(8, length);
    if (length > 0) new Uint8Array(memory.buffer).set(bytes, pointer);
    const handle = nextHandle++;
    blocks.set(handle, { pointer, length, alive: true });
    return handle;
  };

  return {
    instance: {
      exports: {
        memory,
        clv_bytes_new(lengthBigInt) {
          return allocate(new Uint8Array(Number(lengthBigInt)));
        },
        clv_bytes_data(handle) {
          return blocks.get(handle >>> 0).pointer;
        },
        clv_bytes_len(handle) {
          return BigInt(blocks.get(handle >>> 0).length);
        },
        clv_drop(handle) {
          const block = blocks.get(handle >>> 0);
          if (block) block.alive = false;
        },
        clv_trap_status() {
          return 0;
        },
        clv_reset() {},
        cuju_abi_version(outputPointer) {
          new DataView(memory.buffer).setUint32(outputPointer >>> 0, CUJU_PROTOCOL_VERSION, true);
          return 0;
        },
        cuju_bytes_empty(slotPointer) {
          new DataView(memory.buffer).setUint32(slotPointer >>> 0, allocate(new Uint8Array(0)), true);
          return 0;
        },
        cuju_init(_width, _height, _scaleBits, _dark, stateSlotPointer, returnValuePointer) {
          const dataView = new DataView(memory.buffer);
          dataView.setUint32(stateSlotPointer >>> 0, allocate(new Uint8Array([1, 2, 3, 4])), true);
          dataView.setUint32(returnValuePointer >>> 0, 0, true);
          return 0;
        },
        cuju_save_state(_statePointer, _stateLength, outputSlotPointer, returnValuePointer) {
          const dataView = new DataView(memory.buffer);
          dataView.setUint32(outputSlotPointer >>> 0, allocate(new Uint8Array([1, 2, 3, 4])), true);
          dataView.setUint32(returnValuePointer >>> 0, 0, true);
          return 0;
        },
        cuju_load_state(_snapshotPointer, _snapshotLength, outputSlotPointer, returnValuePointer) {
          const dataView = new DataView(memory.buffer);
          dataView.setUint32(outputSlotPointer >>> 0, allocate(new Uint8Array([1, 2, 3, 4])), true);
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
          platformCommandsOutputPointer,
          a11yOutputPointer,
          returnValuePointer
        ) {
          receivedRenderModes.push(renderMode >>> 0);
          const byteLength = Number(inputLength);
          if (byteLength > 0) {
            const bytes = new Uint8Array(memory.buffer).slice(
              inputPointer >>> 0,
              (inputPointer >>> 0) + byteLength
            );
            receivedInputs.push(...decodeInputEvents(bytes));
          }
          const headerBytes = encodeFrameHeader({
            frameId: 1n,
            protocolVersion: CUJU_PROTOCOL_VERSION,
            renderMode: RENDER_MODE_PAINT_SINK,
            flags: 0,
            nextFrameDelayMs: state.nextFrameDelayMs,
          });
          new Uint8Array(memory.buffer).set(headerBytes, headerPointer >>> 0);
          const dataView = new DataView(memory.buffer);
          dataView.setUint32(stateOutputPointer >>> 0, allocate(new Uint8Array([1, 2, 3, 4])), true);
          if (state.nextPaintSinkBytes !== null) {
            const paintBytes = state.nextPaintSinkBytes;
            state.nextPaintSinkBytes = null;
            dataView.setUint32(paintSinkOutputPointer >>> 0, allocate(paintBytes), true);
          }
          if (state.nextA11yBytes !== null) {
            const a11yBytes = state.nextA11yBytes;
            state.nextA11yBytes = null;
            dataView.setUint32(a11yOutputPointer >>> 0, allocate(a11yBytes), true);
          }
          if (state.nextPlatformCommands.length > 0) {
            const commandBytes = encodePlatformCmds(state.nextPlatformCommands);
            state.nextPlatformCommands = [];
            dataView.setUint32(platformCommandsOutputPointer >>> 0, allocate(commandBytes), true);
          }
          dataView.setUint32(returnValuePointer >>> 0, 0, true);
          return 0;
        },
      },
    },
    receivedInputs,
    receivedRenderModes,
    setNextPlatformCommands(commands) {
      state.nextPlatformCommands = commands;
    },
    setNextPaintSinkBytes(bytes) {
      state.nextPaintSinkBytes = bytes;
    },
    setNextA11yBytes(bytes) {
      state.nextA11yBytes = bytes;
    },
    setNextFrameDelayMs(delayMs) {
      state.nextFrameDelayMs = delayMs;
    },
  };
}

function createRuntime(options = {}) {
  const document = options.document ?? new MockDocument();
  const container = options.container ?? document.createElement('div');
  if (!container.parentNode) {
    document.body.appendChild(container);
  }
  const mock = createMinimalMockWasmInstance();
  const host = new CujuWasmHost(mock.instance, { autoRecover: false });
  const runtime = new CujuWebRuntime(container, host, {
    document,
    window: options.window ?? document.defaultView,
    autoSchedule: false,
    ...options,
  });
  return { document, container, runtime, mock };
}

describe('Platform commands hardening: file dialog, SVG fallback, and clipboard fallback', () => {
  it('respects FileDialogMode wire values, handles cancel and focus fallback, and cleans up DOM/listeners', async () => {
    const { document, runtime } = createRuntime({ fileDialogFocusFallbackDelayMs: 15 });
    const createdInputs = [];
    const originalCreateElement = document.createElement.bind(document);
    document.createElement = (tag) => {
      const element = originalCreateElement(tag);
      if (tag.toLowerCase() === 'input') {
        element.click = () => {
          element._clicked = true;
        };
        createdInputs.push(element);
      }
      return element;
    };

    // 1. OpenFile (single)
    runtime._executePlatformCommand({
      type: 'OpenFileDialog',
      reqId: 1,
      mode: FILE_DIALOG_MODE_OPEN_FILE,
      title: 'Pick one',
    });
    assert.equal(createdInputs.length, 1);
    const singleInput = createdInputs[0];
    assert.equal(singleInput.type, 'file');
    assert.equal(singleInput.multiple, false);
    assert.equal(singleInput.webkitdirectory, undefined);
    assert.equal(singleInput._clicked, true);
    assert.equal(singleInput.parentNode, document.body);
    singleInput.files = [{ name: 'notes.md' }];
    singleInput.dispatchEvent({ type: 'change' });
    assert.equal(singleInput.parentNode, null, 'input must be removed after selection');
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'FileDialogResult',
      reqId: 1,
      accepted: true,
      path: 'notes.md',
    });

    // 2. OpenMultiple matches native portal.rs parity (returns first selected file path, no '\n' delimiter)
    runtime._executePlatformCommand({
      type: 'OpenFileDialog',
      reqId: 2,
      mode: FILE_DIALOG_MODE_OPEN_MULTIPLE,
      title: 'Pick many',
    });
    const multipleInput = createdInputs[1];
    assert.equal(multipleInput.multiple, true);
    multipleInput.files = [{ name: 'a.txt' }, { name: 'b.txt' }];
    multipleInput.dispatchEvent({ type: 'change' });
    assert.equal(multipleInput.parentNode, null);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'FileDialogResult',
      reqId: 2,
      accepted: true,
      path: 'a.txt',
    });

    // 3. OpenDirectory never attaches window focus fallback (avoids falsely cancelling slow enumeration)
    const windowFocusCountBeforeDirectory = document.defaultView._listeners.get('focus')?.size ?? 0;
    runtime._executePlatformCommand({
      type: 'OpenFileDialog',
      reqId: 3,
      mode: FILE_DIALOG_MODE_OPEN_DIRECTORY,
      title: 'Pick folder',
    });
    const directoryInput = createdInputs[2];
    assert.equal(directoryInput.webkitdirectory, true);
    assert.equal(directoryInput.getAttribute('webkitdirectory'), '');
    assert.equal(directoryInput.multiple, false);
    assert.equal(
      document.defaultView._listeners.get('focus')?.size ?? 0,
      windowFocusCountBeforeDirectory,
      'OpenDirectory must not attach window focus fallback listener'
    );
    directoryInput.files = [{ name: 'index.js', webkitRelativePath: 'my-project/src/index.js' }];
    directoryInput.dispatchEvent({ type: 'change' });
    assert.equal(directoryInput.parentNode, null);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'FileDialogResult',
      reqId: 3,
      accepted: true,
      path: 'my-project',
    });

    // 4. Native cancel event (`'oncancel' in input`): skips window focus fallback and settles once on cancel
    const originalCreateInput = document.createElement;
    document.createElement = (tag) => {
      const element = originalCreateInput(tag);
      if (tag.toLowerCase() === 'input') {
        element.oncancel = null;
      }
      return element;
    };
    const windowFocusCountBeforeNativeCancel = document.defaultView._listeners.get('focus')?.size ?? 0;
    runtime._executePlatformCommand({
      type: 'OpenFileDialog',
      reqId: 4,
      mode: FILE_DIALOG_MODE_OPEN_FILE,
      title: 'Cancel me',
    });
    document.createElement = originalCreateInput;
    const cancelInput = createdInputs[3];
    assert.equal('oncancel' in cancelInput, true);
    assert.equal(
      document.defaultView._listeners.get('focus')?.size ?? 0,
      windowFocusCountBeforeNativeCancel,
      'browsers supporting native input.oncancel must not attach window focus fallback'
    );
    cancelInput.dispatchEvent({ type: 'cancel' });
    // Dispatching cancel again must not double-emit
    cancelInput.dispatchEvent({ type: 'cancel' });
    assert.equal(cancelInput.parentNode, null);
    assert.equal(cancelInput._listeners.get('change')?.size ?? 0, 0);
    assert.equal(cancelInput._listeners.get('cancel')?.size ?? 0, 0);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'FileDialogResult',
      reqId: 4,
      accepted: false,
      path: '',
    });

    // 5. Legacy window focus fallback attaches and cancels when `'oncancel'` is absent
    const windowFocusCountBeforeLegacy = document.defaultView._listeners.get('focus')?.size ?? 0;
    runtime._executePlatformCommand({
      type: 'OpenFileDialog',
      reqId: 5,
      mode: FILE_DIALOG_MODE_OPEN_FILE,
      title: 'Older browser cancel',
    });
    const focusFallbackInput = createdInputs[4];
    assert.equal('oncancel' in focusFallbackInput, false);
    assert.equal(
      document.defaultView._listeners.get('focus')?.size ?? 0,
      windowFocusCountBeforeLegacy + 1,
      'legacy browsers without oncancel must attach window focus fallback'
    );
    document.defaultView.dispatchEvent({ type: 'focus' });
    await sleep(30);
    assert.equal(focusFallbackInput.parentNode, null);
    assert.equal(
      document.defaultView._listeners.get('focus')?.size ?? 0,
      windowFocusCountBeforeLegacy,
      'legacy window focus fallback listener must be removed after settling'
    );
    const focusFallbackResult = runtime._pendingInputs.find(
      (event) => event.type === 'FileDialogResult' && event.reqId === 5
    );
    assert.deepEqual(focusFallbackResult, {
      type: 'FileDialogResult',
      reqId: 5,
      accepted: false,
      path: '',
    });

    // 6. SaveFile gracefully degrades when showSaveFilePicker is absent (no ghost file, WriteFile fails 403)
    runtime._executePlatformCommand({
      type: 'OpenFileDialog',
      reqId: 6,
      mode: FILE_DIALOG_MODE_SAVE_FILE,
      title: 'Save Report',
    });
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'FileDialogResult',
      reqId: 6,
      accepted: false,
      path: '',
    });
    runtime.effects.submit({
      type: 'WriteFile',
      taskId: 60n,
      path: 'ungranted.txt',
      data: new TextEncoder().encode('nope'),
    });
    await sleep(5);
    const ungrantedWriteEvents = runtime.effects.pollEvents();
    assert.equal(ungrantedWriteEvents.length, 1);
    assert.equal(ungrantedWriteEvents[0].type, 'TaskError');
    assert.equal(ungrantedWriteEvents[0].errorCode, 403);

    // 7. SaveFile -> WriteFile lifecycle: does NOT pass dialog title as suggestedName,
    // retains FileSystemFileHandle, and writes bytes through createWritable -> write -> close
    const writtenChunks = [];
    let writableClosed = false;
    document.defaultView.showSaveFilePicker = async (pickerOptions) => {
      assert.equal(
        pickerOptions?.suggestedName,
        undefined,
        'dialog title must not be passed as suggestedName'
      );
      return {
        name: 'export.json',
        async createWritable() {
          return {
            async write(bytes) {
              writtenChunks.push(new Uint8Array(bytes));
            },
            async close() {
              writableClosed = true;
            },
          };
        },
      };
    };
    runtime._executePlatformCommand({
      type: 'OpenFileDialog',
      reqId: 7,
      mode: FILE_DIALOG_MODE_SAVE_FILE,
      title: 'Save Document As...',
    });
    await sleep(5);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'FileDialogResult',
      reqId: 7,
      accepted: true,
      path: 'export.json',
    });

    const saveBytes = new TextEncoder().encode('{"saved":true}');
    runtime.effects.submit({
      type: 'WriteFile',
      taskId: 70n,
      path: 'export.json',
      data: saveBytes,
    });
    await sleep(5);
    assert.equal(writableClosed, true);
    assert.equal(writtenChunks.length, 1);
    assert.deepEqual(Array.from(writtenChunks[0]), Array.from(saveBytes));
    assert.deepEqual(runtime.effects.pollEvents(), [{ type: 'TaskOk', taskId: 70n }]);

    // 7b. SaveFile rejects handle when createWritable is missing
    document.defaultView.showSaveFilePicker = async () => ({ name: 'read-only.txt' });
    runtime._executePlatformCommand({
      type: 'OpenFileDialog',
      reqId: 71,
      mode: FILE_DIALOG_MODE_SAVE_FILE,
      title: 'Unwritable',
    });
    await sleep(5);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'FileDialogResult',
      reqId: 71,
      accepted: false,
      path: '',
    });

    // 8. Active dialog is cleaned up without leaking DOM node on dispose()
    runtime._executePlatformCommand({
      type: 'OpenFileDialog',
      reqId: 8,
      mode: FILE_DIALOG_MODE_OPEN_FILE,
      title: 'Aborted by dispose',
    });
    const disposedInput = createdInputs[5];
    assert.equal(disposedInput.parentNode, document.body);
    runtime.dispose();
    assert.equal(disposedInput.parentNode, null);
  });

  it('activates built-in showSaveFilePicker only for default writer and coordinates custom onWriteFile / effectExecutor cleanly', async () => {
    // (a) Default runtime: showSaveFilePicker + built-in writer works end-to-end
    {
      const document = new MockDocument();
      const container = document.createElement('div');
      document.body.appendChild(container);
      let pickerCalls = 0;
      const writtenPayloads = [];
      let streamClosed = false;
      document.defaultView.showSaveFilePicker = async () => {
        pickerCalls++;
        return {
          name: 'default-save.txt',
          async createWritable() {
            return {
              async write(bytes) {
                writtenPayloads.push(new Uint8Array(bytes));
              },
              async close() {
                streamClosed = true;
              },
            };
          },
        };
      };

      const { runtime } = createRuntime({ document, container });
      runtime._executePlatformCommand({
        type: 'OpenFileDialog',
        reqId: 10,
        mode: FILE_DIALOG_MODE_SAVE_FILE,
        title: 'Save Default',
      });
      await sleep(5);
      assert.equal(pickerCalls, 1);
      assert.deepEqual(runtime._pendingInputs.pop(), {
        type: 'FileDialogResult',
        reqId: 10,
        accepted: true,
        path: 'default-save.txt',
      });

      const payloadBytes = new TextEncoder().encode('hello default');
      runtime.effects.submit({
        type: 'WriteFile',
        taskId: 100n,
        path: 'default-save.txt',
        data: payloadBytes,
      });
      await sleep(5);
      assert.equal(streamClosed, true);
      assert.equal(writtenPayloads.length, 1);
      assert.deepEqual(Array.from(writtenPayloads[0]), Array.from(payloadBytes));
      assert.deepEqual(runtime.effects.pollEvents(), [{ type: 'TaskOk', taskId: 100n }]);
      runtime.dispose();
    }

    // (b) Custom onWriteFile WITHOUT onOpenFileDialog: does NOT invoke showSaveFilePicker
    {
      const document = new MockDocument();
      const container = document.createElement('div');
      document.body.appendChild(container);
      let pickerCalls = 0;
      document.defaultView.showSaveFilePicker = async () => {
        pickerCalls++;
        return {
          name: 'ghost.txt',
          async createWritable() {
            return { async write() {}, async close() {} };
          },
        };
      };

      const { runtime } = createRuntime({
        document,
        container,
        onWriteFile: async () => {},
      });
      runtime._executePlatformCommand({
        type: 'OpenFileDialog',
        reqId: 11,
        mode: FILE_DIALOG_MODE_SAVE_FILE,
        title: 'Save With Custom Writer Only',
      });
      await sleep(5);
      assert.equal(
        pickerCalls,
        0,
        'showSaveFilePicker must not be called when host supplies custom onWriteFile without onOpenFileDialog'
      );
      assert.deepEqual(runtime._pendingInputs.pop(), {
        type: 'FileDialogResult',
        reqId: 11,
        accepted: false,
        path: '',
      });
      runtime.dispose();
    }

    // (c) Custom onWriteFile WITH onOpenFileDialog: onOpenFileDialog takes precedence and coordinates writes
    {
      const document = new MockDocument();
      const container = document.createElement('div');
      document.body.appendChild(container);
      let pickerCalls = 0;
      document.defaultView.showSaveFilePicker = async () => {
        pickerCalls++;
        throw new Error('browser picker must not be invoked when onOpenFileDialog is provided');
      };

      const dialogRequests = [];
      const customWrites = [];
      const { runtime } = createRuntime({
        document,
        container,
        onOpenFileDialog: async (request) => {
          dialogRequests.push(request);
          return { accepted: true, path: 'virtual://host-doc.md' };
        },
        onWriteFile: async (command) => {
          customWrites.push({ path: command.path, bytes: Array.from(command.data) });
        },
      });
      runtime._executePlatformCommand({
        type: 'OpenFileDialog',
        reqId: 12,
        mode: FILE_DIALOG_MODE_SAVE_FILE,
        title: 'Save Coordinated',
      });
      await sleep(5);
      assert.equal(pickerCalls, 0);
      assert.deepEqual(dialogRequests, [
        { reqId: 12, mode: FILE_DIALOG_MODE_SAVE_FILE, title: 'Save Coordinated' },
      ]);
      assert.deepEqual(runtime._pendingInputs.pop(), {
        type: 'FileDialogResult',
        reqId: 12,
        accepted: true,
        path: 'virtual://host-doc.md',
      });

      const hostBytes = new TextEncoder().encode('# Coordinated');
      runtime.effects.submit({
        type: 'WriteFile',
        taskId: 120n,
        path: 'virtual://host-doc.md',
        data: hostBytes,
      });
      await sleep(5);
      assert.deepEqual(customWrites, [
        { path: 'virtual://host-doc.md', bytes: Array.from(hostBytes) },
      ]);
      assert.deepEqual(runtime.effects.pollEvents(), [{ type: 'TaskOk', taskId: 120n }]);
      runtime.dispose();
    }

    // (d) Custom effectExecutor WITHOUT onOpenFileDialog: does NOT invoke showSaveFilePicker
    {
      const document = new MockDocument();
      const container = document.createElement('div');
      document.body.appendChild(container);
      let pickerCalls = 0;
      document.defaultView.showSaveFilePicker = async () => {
        pickerCalls++;
        return {
          name: 'unused.txt',
          async createWritable() {
            return { async write() {}, async close() {} };
          },
        };
      };

      const stubEffectExecutor = {
        submit() {},
        cancel() {},
        pollEvents() {
          return [];
        },
        dispose() {},
      };
      const { runtime } = createRuntime({
        document,
        container,
        effectExecutor: stubEffectExecutor,
      });
      runtime._executePlatformCommand({
        type: 'OpenFileDialog',
        reqId: 13,
        mode: FILE_DIALOG_MODE_SAVE_FILE,
        title: 'Save With Custom Executor',
      });
      await sleep(5);
      assert.equal(
        pickerCalls,
        0,
        'showSaveFilePicker must not be called when host supplies custom effectExecutor without onOpenFileDialog'
      );
      assert.deepEqual(runtime._pendingInputs.pop(), {
        type: 'FileDialogResult',
        reqId: 13,
        accepted: false,
        path: '',
      });
      runtime.dispose();
    }
  });

  it('falls back to Image + canvas rasterization for SVG when createImageBitmap rejects and always revokes ObjectURL', async (testContext) => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const revokedUrls = [];
    let nextUrlId = 1;
    let shouldImageFail = false;
    let fakeImageNaturalWidth = 24;
    let fakeImageNaturalHeight = 18;
    let canvasDrawCalls = 0;

    class FakeImage {
      constructor() {
        this.naturalWidth = fakeImageNaturalWidth;
        this.naturalHeight = fakeImageNaturalHeight;
        this.width = fakeImageNaturalWidth;
        this.height = fakeImageNaturalHeight;
        this.onload = null;
        this.onerror = null;
      }
      set src(value) {
        this._src = value;
        queueMicrotask(() => {
          if (shouldImageFail) {
            this.onerror?.(new Error('SVG load error'));
          } else {
            this.onload?.();
          }
        });
      }
    }

    class FakeOffscreenCanvas {
      constructor(width, height) {
        this.width = width;
        this.height = height;
      }
      getContext(kind) {
        assert.equal(kind, '2d');
        return {
          drawImage: (_image, _x, _y, width, height) => {
            canvasDrawCalls++;
            this._drawnWidth = width;
            this._drawnHeight = height;
          },
          getImageData: (_x, _y, width, height) => ({
            width,
            height,
            data: new Uint8ClampedArray(width * height * 4),
          }),
        };
      }
    }

    const customWindow = {
      ...document.defaultView,
      URL: {
        createObjectURL: () => `blob:cuju-svg-${nextUrlId++}`,
        revokeObjectURL: (url) => revokedUrls.push(url),
      },
      Image: FakeImage,
      OffscreenCanvas: FakeOffscreenCanvas,
      addEventListener: document.defaultView.addEventListener.bind(document.defaultView),
      removeEventListener: document.defaultView.removeEventListener.bind(document.defaultView),
    };

    const originalCreateImageBitmap = globalThis.createImageBitmap;
    testContext.after(() => {
      if (originalCreateImageBitmap === undefined) {
        delete globalThis.createImageBitmap;
      } else {
        globalThis.createImageBitmap = originalCreateImageBitmap;
      }
    });

    // Case A0: Primary createImageBitmap receives resizeWidth/resizeHeight ONLY for SVG;
    // raster decode ignores requested dimensions to match native decode_image_with parity
    const receivedBitmapCalls = [];
    globalThis.createImageBitmap = async (source, bitmapOptions) => {
      receivedBitmapCalls.push({
        argumentCount: bitmapOptions === undefined ? 1 : 2,
        options: bitmapOptions ?? null,
      });
      return {
        width: bitmapOptions?.resizeWidth ?? 64,
        height: bitmapOptions?.resizeHeight ?? 48,
        close() {},
      };
    };

    const { runtime } = createRuntime({ document, container, window: customWindow });

    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 99,
      kind: IMAGE_DECODE_KIND_SVG,
      widthPx: 48,
      heightPx: 36,
      data: new TextEncoder().encode('<svg viewBox="0 0 24 18"/>'),
    });
    await sleep(10);
    assert.deepEqual(receivedBitmapCalls, [
      { argumentCount: 2, options: { resizeWidth: 48, resizeHeight: 36 } },
    ]);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 99,
      bitmapId: 1,
      width: 48,
      height: 36,
      ok: true,
    });

    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 98,
      kind: IMAGE_DECODE_KIND_RASTER,
      widthPx: 16,
      heightPx: 12,
      data: new Uint8Array([0x89, 0x50, 0x4e, 0x47]),
    });
    await sleep(10);
    assert.deepEqual(receivedBitmapCalls[1], { argumentCount: 1, options: null });
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 98,
      bitmapId: 2,
      width: 64,
      height: 48,
      ok: true,
    });

    // Case A: createImageBitmap(blob) rejects (Safari/older Firefox), createImageBitmap(canvas) succeeds
    globalThis.createImageBitmap = async (source) => {
      if (source instanceof Blob) {
        throw new DOMException('SVG blob unsupported in createImageBitmap');
      }
      return { width: source.width, height: source.height, close() {} };
    };

    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 100,
      kind: IMAGE_DECODE_KIND_SVG,
      widthPx: 32,
      heightPx: 20,
      data: new TextEncoder().encode('<svg viewBox="0 0 32 20"/>'),
    });
    await sleep(10);

    assert.equal(canvasDrawCalls, 1);
    assert.deepEqual(revokedUrls, ['blob:cuju-svg-1']);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 100,
      bitmapId: 3,
      width: 32,
      height: 20,
      ok: true,
    });

    // Case B: Both createImageBitmap(blob) and createImageBitmap(canvas) reject -> ImageData pixels fallback
    globalThis.createImageBitmap = async () => {
      throw new Error('createImageBitmap unavailable');
    };
    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 101,
      kind: IMAGE_DECODE_KIND_SVG,
      widthPx: 0,
      heightPx: 0,
      data: new TextEncoder().encode('<svg/>'),
    });
    await sleep(10);

    assert.deepEqual(revokedUrls, ['blob:cuju-svg-1', 'blob:cuju-svg-2']);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 101,
      bitmapId: 4,
      width: 24,
      height: 18,
      ok: true,
    });

    // Registered pixels render via DomPaintSink bounded canvas
    runtime.paintSink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 100, height: 100, testId: '' },
      {
        type: 'DrawImage',
        bitmapId: 4,
        src: [0, 0, 24, 18],
        dst: [0, 0, 24, 18],
        radii: [0, 0, 0, 0],
        tintRgba8: 0xffffffff,
        nearest: false,
      },
      { type: 'EndNode' },
    ]);
    assert.equal(queryAllByTag(container, 'canvas').length, 1);

    // Case B2: ViewBox-only SVG with naturalWidth=0 (Firefox behavior) parses viewBox,
    // and dimensionless SVG falls back to default 300x150
    fakeImageNaturalWidth = 0;
    fakeImageNaturalHeight = 0;
    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 104,
      kind: IMAGE_DECODE_KIND_SVG,
      widthPx: 0,
      heightPx: 0,
      data: new TextEncoder().encode('<svg viewBox="0 0 64 48"></svg>'),
    });
    await sleep(10);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 104,
      bitmapId: 5,
      width: 64,
      height: 48,
      ok: true,
    });

    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 105,
      kind: IMAGE_DECODE_KIND_SVG,
      widthPx: 0,
      heightPx: 0,
      data: new TextEncoder().encode('<svg></svg>'),
    });
    await sleep(10);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 105,
      bitmapId: 6,
      width: 300,
      height: 150,
      ok: true,
    });

    // Case C: Image load fails -> revokes URL in finally and reports ok: false
    shouldImageFail = true;
    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 102,
      kind: IMAGE_DECODE_KIND_SVG,
      widthPx: 16,
      heightPx: 16,
      data: new TextEncoder().encode('<broken/>'),
    });
    await sleep(10);

    assert.deepEqual(revokedUrls, [
      'blob:cuju-svg-1',
      'blob:cuju-svg-2',
      'blob:cuju-svg-3',
      'blob:cuju-svg-4',
      'blob:cuju-svg-5',
    ]);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 102,
      bitmapId: 0,
      width: 0,
      height: 0,
      ok: false,
    });

    // Case D: Raster failure does NOT invoke SVG fallback
    const revokedBeforeRaster = revokedUrls.length;
    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 103,
      kind: IMAGE_DECODE_KIND_RASTER,
      widthPx: 16,
      heightPx: 16,
      data: new Uint8Array([0, 1, 2, 3]),
    });
    await sleep(10);
    assert.equal(revokedUrls.length, revokedBeforeRaster);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 103,
      bitmapId: 0,
      width: 0,
      height: 0,
      ok: false,
    });

    runtime.dispose();
  });

  it('gracefully falls back when navigator.clipboard is denied or unavailable without unhandled rejections', async () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    let legacyCopyCommands = 0;
    document.execCommand = (command) => {
      if (command === 'copy') legacyCopyCommands++;
      return true;
    };

    const customWindow = {
      ...document.defaultView,
      navigator: {
        clipboard: {
          writeText: async () => {
            throw new DOMException('NotAllowedError');
          },
          readText: async () => {
            throw new DOMException('NotAllowedError');
          },
        },
      },
      addEventListener: document.defaultView.addEventListener.bind(document.defaultView),
      removeEventListener: document.defaultView.removeEventListener.bind(document.defaultView),
    };

    const { runtime } = createRuntime({ document, container, window: customWindow });

    runtime._executePlatformCommand({ type: 'SetClipboard', text: 'fallback text' });
    await sleep(10);
    assert.equal(legacyCopyCommands, 1);

    runtime._executePlatformCommand({ type: 'RequestClipboard' });
    await sleep(10);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ClipboardData',
      text: 'fallback text',
    });

    runtime.dispose();
  });

  it('rejects SVG decode dimensions exceeding maxImageSize or 64M total pixels cleanly', async (testContext) => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const revokedUrls = [];
    let nextUrlId = 1;
    let canvasCreated = 0;
    let createImageBitmapCalls = 0;
    let fakeNaturalWidth = 20000;
    let fakeNaturalHeight = 100;

    class FakeImage {
      constructor() {
        this.naturalWidth = fakeNaturalWidth;
        this.naturalHeight = fakeNaturalHeight;
        this.width = fakeNaturalWidth;
        this.height = fakeNaturalHeight;
        this.onload = null;
        this.onerror = null;
      }
      set src(_value) {
        queueMicrotask(() => this.onload?.());
      }
    }

    class FakeOffscreenCanvas {
      constructor(width, height) {
        canvasCreated++;
        this.width = width;
        this.height = height;
      }
      getContext() {
        return {
          drawImage() {},
          getImageData: (_x, _y, width, height) => ({
            width,
            height,
            data: new Uint8ClampedArray(width * height * 4),
          }),
        };
      }
    }

    const customWindow = {
      ...document.defaultView,
      URL: {
        createObjectURL: () => `blob:cuju-svg-limit-${nextUrlId++}`,
        revokeObjectURL: (url) => revokedUrls.push(url),
      },
      Image: FakeImage,
      OffscreenCanvas: FakeOffscreenCanvas,
      addEventListener: document.defaultView.addEventListener.bind(document.defaultView),
      removeEventListener: document.defaultView.removeEventListener.bind(document.defaultView),
    };

    const originalCreateImageBitmap = globalThis.createImageBitmap;
    testContext.after(() => {
      if (originalCreateImageBitmap === undefined) {
        delete globalThis.createImageBitmap;
      } else {
        globalThis.createImageBitmap = originalCreateImageBitmap;
      }
    });

    globalThis.createImageBitmap = async () => {
      createImageBitmapCalls++;
      throw new Error('SVG blob unsupported');
    };

    const { runtime } = createRuntime({ document, container, window: customWindow });

    // 1. Requested width exceeds default 16384 -> rejected immediately without calling createImageBitmap
    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 201,
      kind: IMAGE_DECODE_KIND_SVG,
      widthPx: 20000,
      heightPx: 100,
      data: new TextEncoder().encode('<svg/>'),
    });
    await sleep(10);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 201,
      bitmapId: 0,
      width: 0,
      height: 0,
      ok: false,
    });

    // 2. Requested 10000x10000 (each <= 16384, but 100M > 64M total pixels) -> rejected immediately
    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 202,
      kind: IMAGE_DECODE_KIND_SVG,
      widthPx: 10000,
      heightPx: 10000,
      data: new TextEncoder().encode('<svg/>'),
    });
    await sleep(10);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 202,
      bitmapId: 0,
      width: 0,
      height: 0,
      ok: false,
    });
    assert.equal(createImageBitmapCalls, 0);
    assert.equal(canvasCreated, 0);

    // 3. Fallback intrinsic size (20000x100) exceeds default 16384 -> revokes URL, never allocates canvas
    runtime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 203,
      kind: IMAGE_DECODE_KIND_SVG,
      widthPx: 0,
      heightPx: 0,
      data: new TextEncoder().encode('<svg viewBox="0 0 20000 100"/>'),
    });
    await sleep(10);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 203,
      bitmapId: 0,
      width: 0,
      height: 0,
      ok: false,
    });
    assert.equal(revokedUrls.length, 1);
    assert.equal(canvasCreated, 0);

    // 4. Custom maxImageSize option (512) rejects 600x100 cleanly
    const { runtime: boundedRuntime } = createRuntime({
      document,
      container,
      window: customWindow,
      maxImageSize: 512,
    });
    boundedRuntime._executePlatformCommand({
      type: 'RequestImageDecode',
      reqId: 204,
      kind: IMAGE_DECODE_KIND_SVG,
      widthPx: 600,
      heightPx: 100,
      data: new TextEncoder().encode('<svg/>'),
    });
    await sleep(10);
    assert.deepEqual(boundedRuntime._pendingInputs.pop(), {
      type: 'ImageDecoded',
      reqId: 204,
      bitmapId: 0,
      width: 0,
      height: 0,
      ok: false,
    });

    boundedRuntime.dispose();
    runtime.dispose();
  });

  it('self-heals on paint and A11y batch errors by resetting sink, executing PlatformCmds, and forcing full rebuild on next frame', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const animationFrameQueue = [];
    const customWindow = {
      ...document.defaultView,
      requestAnimationFrame: (callback) => {
        animationFrameQueue.push(callback);
        return animationFrameQueue.length;
      },
      cancelAnimationFrame: () => {},
      addEventListener: document.defaultView.addEventListener.bind(document.defaultView),
      removeEventListener: document.defaultView.removeEventListener.bind(document.defaultView),
    };

    const reportedErrors = [];
    const { runtime, mock } = createRuntime({
      document,
      container,
      window: customWindow,
      autoSchedule: true,
      devMode: true,
      onPaintError: (error) => reportedErrors.push(error),
    });

    // Frame 1: healthy initial render with node #1
    mock.setNextPaintSinkBytes(
      encodePaintOps([
        { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 100, height: 40, testId: 'initial' },
        { type: 'EndNode' },
      ])
    );
    runtime.init();
    assert.equal(runtime.paintSink.holdsNode(1n), true);
    // Drain init's settle RAF so _animationFrameId is cleared before testing recovery scheduling
    assert.equal(animationFrameQueue.length, 1);
    animationFrameQueue.shift()(0);
    assert.equal(animationFrameQueue.length, 0);

    // Frame 2: malformed PaintOp stream + PlatformCmd(SetTitle) + slow delay (5000ms)
    mock.setNextPaintSinkBytes(new Uint8Array([99, 0, 0, 0, 0, 0])); // unknown opcode -> CodecError
    mock.setNextPlatformCommands([{ type: 'SetTitle', title: 'Survived Paint Error' }]);
    mock.setNextFrameDelayMs(5000n);
    const errorResult = runtime.stepOnce();

    assert.ok(errorResult.paintError instanceof Error);
    assert.equal(reportedErrors.length, 1);
    assert.equal(runtime.paintSink.holdsNode(1n), false, 'paintSink.reset() must clear stale retained DOM');
    assert.equal(runtime.title, 'Survived Paint Error', 'remaining PlatformCmds must still run');
    assert.ok(runtime.errorOverlayElement !== null, 'devMode should surface error overlay');
    assert.equal(animationFrameQueue.length, 1, 'must immediately schedule a recovery frame');

    // Frame 3: recovery RAF runs with RENDER_FLAG_FORCE_FULL_REBUILD and rebuilds cleanly
    mock.setNextFrameDelayMs(CUJU_NO_NEXT_FRAME);
    mock.setNextPaintSinkBytes(
      encodePaintOps([
        { type: 'BeginNode', nodeId: 2n, x: 0, y: 0, width: 100, height: 40, testId: 'rebuilt' },
        { type: 'EndNode' },
      ])
    );
    const recoveryCallback = animationFrameQueue.shift();
    recoveryCallback(16);

    const recoveryRenderMode = mock.receivedRenderModes[mock.receivedRenderModes.length - 1];
    assert.notEqual(
      recoveryRenderMode & RENDER_FLAG_FORCE_FULL_REBUILD,
      0,
      'recovery frame must force full rebuild'
    );
    assert.equal(runtime.paintSink.holdsNode(2n), true);

    // Frame 4: subsequent normal frame clears RENDER_FLAG_FORCE_FULL_REBUILD
    runtime.stepOnce();
    const normalRenderMode = mock.receivedRenderModes[mock.receivedRenderModes.length - 1];
    assert.equal(normalRenderMode & RENDER_FLAG_FORCE_FULL_REBUILD, 0);

    // Frame 5: malformed A11y stream also triggers self-healing without throwing
    animationFrameQueue.length = 0;
    mock.setNextA11yBytes(new Uint8Array([99, 0, 0, 0, 0, 0]));
    mock.setNextPlatformCommands([{ type: 'SetTitle', title: 'Survived A11y Error' }]);
    const a11yErrorResult = runtime.stepOnce();

    assert.ok(a11yErrorResult.paintError instanceof Error);
    assert.equal(reportedErrors.length, 2);
    assert.equal(runtime.paintSink.holdsNode(2n), false);
    assert.equal(runtime.title, 'Survived A11y Error');
    assert.equal(animationFrameQueue.length, 1);

    runtime.dispose();
  });
});

describe('Mobile & cross-browser input hardening in listeners.js and web_platform.js', () => {
  it('supports configurable touchAction (default "none", custom string, or null/false opt-out) and restores on dispose()', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    container.style.touchAction = 'pan-y';
    document.body.appendChild(container);

    // Default sets 'none' and restores 'pan-y' on dispose
    const { runtime } = createRuntime({ document, container });
    assert.equal(container.style.touchAction, 'none');
    runtime.dispose();
    assert.equal(container.style.touchAction, 'pan-y');

    // touchAction: null skips overriding container touch-action for embedded containers
    const { runtime: nullTouchActionRuntime } = createRuntime({
      document,
      container,
      touchAction: null,
    });
    assert.equal(container.style.touchAction, 'pan-y');
    nullTouchActionRuntime.dispose();
    assert.equal(container.style.touchAction, 'pan-y');

    // touchAction: false also skips overriding container touch-action
    const { runtime: falseTouchActionRuntime } = createRuntime({
      document,
      container,
      touchAction: false,
    });
    assert.equal(container.style.touchAction, 'pan-y');
    falseTouchActionRuntime.dispose();
    assert.equal(container.style.touchAction, 'pan-y');

    // Custom touchAction string applies and restores on dispose
    const { runtime: customTouchActionRuntime } = createRuntime({
      document,
      container,
      touchAction: 'manipulation',
    });
    assert.equal(container.style.touchAction, 'manipulation');
    customTouchActionRuntime.dispose();
    assert.equal(container.style.touchAction, 'pan-y');
  });

  it('captures pointer on pointerdown and releases on pointerup/pointercancel without capturing a11y presses', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const captured = [];
    const released = [];
    container.setPointerCapture = (pointerId) => {
      if (pointerId === 99) throw new Error('InvalidPointerId');
      captured.push(pointerId);
    };
    container.releasePointerCapture = (pointerId) => {
      if (pointerId === 99) throw new Error('NotCaptured');
      released.push(pointerId);
    };

    const { runtime } = createRuntime({ document, container });
    runtime.init();

    // Real pointer down -> captured; pointer up -> released
    container.dispatchEvent({
      type: 'pointerdown',
      pointerId: 7,
      pointerType: 'touch',
      clientX: 10,
      clientY: 20,
      button: 0,
    });
    assert.deepEqual(captured, [7]);
    container.dispatchEvent({
      type: 'pointerup',
      pointerId: 7,
      pointerType: 'touch',
      clientX: 10,
      clientY: 20,
      button: 0,
    });
    assert.deepEqual(released, [7]);

    // pointercancel also releases capture
    container.dispatchEvent({
      type: 'pointerdown',
      pointerId: 8,
      pointerType: 'touch',
      clientX: 10,
      clientY: 20,
      button: 0,
    });
    container.dispatchEvent({ type: 'pointercancel', pointerId: 8 });
    assert.deepEqual(captured, [7, 8]);
    assert.deepEqual(released, [7, 8]);

    // Throwing setPointerCapture / releasePointerCapture never crashes event handling
    container.dispatchEvent({
      type: 'pointerdown',
      pointerId: 99,
      pointerType: 'mouse',
      clientX: 15,
      clientY: 25,
      button: 0,
    });
    container.dispatchEvent({
      type: 'pointerup',
      pointerId: 99,
      pointerType: 'mouse',
      clientX: 15,
      clientY: 25,
      button: 0,
    });
    assert.equal(runtime._pendingInputs.some((event) => event.type === 'PointerDown'), true);
    assert.equal(runtime._pendingInputs.some((event) => event.type === 'PointerUp'), true);

    // Imitated a11y press must NOT call setPointerCapture
    runtime.paintSink._a11yClickTarget = () => 123n;
    const capturedCountBeforeA11y = captured.length;
    container.dispatchEvent({
      type: 'pointerdown',
      pointerId: 12,
      pointerType: 'mouse',
      pressure: 0,
      detail: 0,
      width: 1,
      height: 1,
      clientX: 10,
      clientY: 10,
      button: 0,
    });
    assert.equal(captured.length, capturedCountBeforeA11y);

    // Native HTML button (such as Dev Error Overlay Dismiss) must NOT be pointer-captured by container
    const nativeButton = document.createElement('button');
    container.dispatchEvent({
      type: 'pointerdown',
      target: nativeButton,
      pointerId: 13,
      pointerType: 'mouse',
      pressure: 0.5,
      clientX: 10,
      clientY: 10,
      button: 0,
    });
    assert.equal(captured.length, capturedCountBeforeA11y);

    runtime.dispose();
  });

  it('unifies ResizeObserver and visualViewport measurement, clips only for active text fields or opt-in, and ignores idle/pinch-zoom jitter', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    container._bounds = { left: 0, top: 0, width: 390, height: 844, right: 390, bottom: 844 };
    document.body.appendChild(container);

    const resizeObserverCallbacks = [];
    class FakeResizeObserver {
      constructor(callback) {
        this._callback = callback;
        resizeObserverCallbacks.push(callback);
      }
      observe() {}
      disconnect() {}
    }

    const visualViewportListeners = new Set();
    const visualViewport = {
      width: 390,
      height: 844,
      scale: 1,
      addEventListener(type, listener) {
        if (type === 'resize') visualViewportListeners.add(listener);
      },
      removeEventListener(type, listener) {
        if (type === 'resize') visualViewportListeners.delete(listener);
      },
      dispatchResize() {
        for (const listener of Array.from(visualViewportListeners)) {
          listener({ type: 'resize' });
        }
      },
    };

    const customWindow = {
      ...document.defaultView,
      devicePixelRatio: 2,
      ResizeObserver: FakeResizeObserver,
      visualViewport,
      addEventListener: document.defaultView.addEventListener.bind(document.defaultView),
      removeEventListener: document.defaultView.removeEventListener.bind(document.defaultView),
    };

    const { runtime } = createRuntime({
      document,
      container,
      window: customWindow,
      width: 390,
      height: 844,
      scale: 2,
    });
    runtime.init();
    assert.equal(visualViewportListeners.size, 1);
    assert.equal(resizeObserverCallbacks.length, 1);

    // 1. Idle (no active native text field, default clipToVisualViewport=false):
    // Android address bar hide/show changes visualViewport.height -> no spurious Resize jitter
    const pendingBeforeIdleResize = runtime._pendingInputs.length;
    visualViewport.height = 760;
    visualViewport.dispatchResize();
    assert.equal(
      runtime._pendingInputs.length,
      pendingBeforeIdleResize,
      'idle visualViewport resize must not jitter layout'
    );

    // 2. Focus a native text field -> virtual keyboard shrinks visualViewport to 500 -> clips height
    const fieldElement = runtime.textFieldHost.place(
      {
        type: 'PlaceTextField',
        fieldId: 77n,
        bounds: [0, 0, 200, 32],
        fieldFlags: 16,
        selStart: 0,
        selEnd: 0,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: '',
      },
      container
    );
    fieldElement.focus();
    assert.equal(runtime.textFieldHost.getActiveFieldId(), 77n);

    visualViewport.height = 500;
    visualViewport.dispatchResize();
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'Resize',
      widthPx: 780,
      heightPx: 1000,
      scale: 2,
    });

    // 3. ResizeObserver fires with full container box (390x844) while keyboard is still open ->
    // unified _measureViewportSize agrees (390x500) so it does NOT overwrite clipped height!
    const pendingBeforeObserver = runtime._pendingInputs.length;
    resizeObserverCallbacks[0]([{ contentRect: { width: 390, height: 844 } }]);
    assert.equal(
      runtime._pendingInputs.length,
      pendingBeforeObserver,
      'ResizeObserver must agree with visualViewport clipped height'
    );

    // 4. iOS Safari focus auto-zoom (scale > 1.01 while native text field is focused) STILL clips height
    // for virtual keyboard avoidance, accounting for visualViewport.offsetTop + height vs container bounds
    visualViewport.scale = 1.15;
    visualViewport.offsetTop = 40;
    visualViewport.height = 420;
    visualViewport.dispatchResize();
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'Resize',
      widthPx: 780,
      heightPx: 920,
      scale: 2,
    });

    // Reset scale/offsetTop and close keyboard -> returns to full 844
    visualViewport.scale = 1;
    visualViewport.offsetTop = 0;
    visualViewport.height = 844;
    visualViewport.dispatchResize();
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'Resize',
      widthPx: 780,
      heightPx: 1688,
      scale: 2,
    });

    runtime.dispose();
    assert.equal(visualViewportListeners.size, 0, 'visualViewport listener must be removed on dispose');

    // 5. Explicit opt-in clipToVisualViewport: true clips when unfocused at scale=1,
    // and skips clipping under unfocused user pinch-zoom (scale > 1.01)
    visualViewport.height = 844;
    visualViewport.offsetTop = 0;
    visualViewport.scale = 1;
    const { runtime: optInRuntime } = createRuntime({
      document,
      container,
      window: customWindow,
      width: 390,
      height: 844,
      scale: 2,
      clipToVisualViewport: true,
    });
    optInRuntime.init();
    visualViewport.height = 600;
    visualViewport.dispatchResize();
    assert.deepEqual(optInRuntime._pendingInputs.pop(), {
      type: 'Resize',
      widthPx: 780,
      heightPx: 1200,
      scale: 2,
    });

    // Unfocused user pinch-zoom (scale > 1.01) skips clipping and restores full container height (844)
    visualViewport.scale = 1.5;
    visualViewport.height = 330;
    visualViewport.dispatchResize();
    assert.deepEqual(optInRuntime._pendingInputs.pop(), {
      type: 'Resize',
      widthPx: 780,
      heightPx: 1688,
      scale: 2,
    });
    optInRuntime.dispose();
  });

  it('keeps ResizeObserver and visualViewport dimensions consistent when contentRect differs from getBoundingClientRect', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    // Simulate a container with 20px padding/border: border-box is 420x860 while contentRect is 380x820
    container._bounds = { left: 0, top: 0, width: 420, height: 860, right: 420, bottom: 860 };
    document.body.appendChild(container);

    const resizeObserverCallbacks = [];
    class FakeResizeObserver {
      constructor(callback) {
        resizeObserverCallbacks.push(callback);
      }
      observe() {}
      disconnect() {}
    }

    const visualViewportListeners = new Set();
    const visualViewport = {
      width: 420,
      height: 860,
      offsetTop: 0,
      scale: 1,
      addEventListener(type, listener) {
        if (type === 'resize') visualViewportListeners.add(listener);
      },
      removeEventListener(type, listener) {
        if (type === 'resize') visualViewportListeners.delete(listener);
      },
      dispatchResize() {
        for (const listener of Array.from(visualViewportListeners)) {
          listener({ type: 'resize' });
        }
      },
    };

    const customWindow = {
      ...document.defaultView,
      devicePixelRatio: 1,
      ResizeObserver: FakeResizeObserver,
      visualViewport,
      addEventListener: document.defaultView.addEventListener.bind(document.defaultView),
      removeEventListener: document.defaultView.removeEventListener.bind(document.defaultView),
    };

    const { runtime } = createRuntime({
      document,
      container,
      window: customWindow,
      width: 420,
      height: 860,
      scale: 1,
      clipToVisualViewport: true,
    });
    runtime.init();

    // ResizeObserver delivers smaller contentRect (380x820) while getBoundingClientRect is still 420x860 ->
    // must NOT oscillate to 380x820
    const pendingBeforeObserver = runtime._pendingInputs.length;
    resizeObserverCallbacks[0]([{ contentRect: { width: 380, height: 820 } }]);
    assert.equal(
      runtime._pendingInputs.length,
      pendingBeforeObserver,
      'ResizeObserver must measure border-box consistently with init() and visualViewport'
    );

    // visualViewport resize also uses the same border-box width (420) and clips height cleanly
    visualViewport.height = 500;
    visualViewport.dispatchResize();
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'Resize',
      widthPx: 420,
      heightPx: 500,
      scale: 1,
    });

    // Subsequent ResizeObserver firing with contentRect (380x820) agrees with clipped border-box (420x500)
    const pendingBeforeSecondObserver = runtime._pendingInputs.length;
    resizeObserverCallbacks[0]([{ contentRect: { width: 380, height: 820 } }]);
    assert.equal(runtime._pendingInputs.length, pendingBeforeSecondObserver);

    // Fallback when getBoundingClientRect returns 0x0: falls back to observedSize
    container._bounds = { left: 0, top: 0, width: 0, height: 0, right: 0, bottom: 0 };
    visualViewport.height = 900;
    resizeObserverCallbacks[0]([{ contentRect: { width: 360, height: 640 } }]);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'Resize',
      widthPx: 360,
      heightPx: 640,
      scale: 1,
    });

    // Fallback to clientWidth/clientHeight when getBoundingClientRect is absent
    container.getBoundingClientRect = undefined;
    container.clientWidth = 500;
    container.clientHeight = 700;
    visualViewport.dispatchResize();
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'Resize',
      widthPx: 500,
      heightPx: 700,
      scale: 1,
    });

    runtime.dispose();
  });

  it('suppresses contextmenu on Cuju surfaces, preserves it on native text fields, and respects suppressContextMenu=false', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const { runtime } = createRuntime({ document, container });

    // Right-click on container -> defaultPrevented
    const containerEventAllowed = container.dispatchEvent({ type: 'contextmenu', target: container });
    assert.equal(containerEventAllowed, false, 'contextmenu on container must be suppressed');

    // Right-click on native <input> or <textarea> -> allowed
    const nativeInput = document.createElement('input');
    const nativeTextarea = document.createElement('textarea');
    assert.equal(container.dispatchEvent({ type: 'contextmenu', target: nativeInput }), true);
    assert.equal(container.dispatchEvent({ type: 'contextmenu', target: nativeTextarea }), true);

    runtime.dispose();

    // Configurable opt-out: suppressContextMenu: false
    const { runtime: optOutRuntime } = createRuntime({
      document,
      container,
      suppressContextMenu: false,
    });
    assert.equal(container.dispatchEvent({ type: 'contextmenu', target: container }), true);
    optOutRuntime.dispose();
  });

  it('deterministically deduplicates container paste against same-frame RequestClipboard even under autoSchedule=false and delayed execution', async (testContext) => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    let clipboardReadCalls = 0;
    const { runtime, mock } = createRuntime({
      document,
      container,
      autoSchedule: false,
      clipboard: {
        readText: async () => {
          clipboardReadCalls++;
          return 'pasted once';
        },
      },
    });
    runtime.init();

    // 1. Browser paste event with no active native text field -> prevents default and enqueues ClipboardData
    const pasteAllowed = container.dispatchEvent({
      type: 'paste',
      target: container,
      clipboardData: {
        getData: (mime) => (mime === 'text/plain' ? 'pasted once' : ''),
      },
    });
    assert.equal(pasteAllowed, false, 'paste on Cuju surface must call preventDefault()');

    // Simulate arbitrary latency (e.g., 10 seconds passing while autoSchedule: false) to prove
    // frame-bound correlation has zero Date.now() race conditions
    const originalDateNow = Date.now;
    let fakeNow = originalDateNow() + 10000;
    Date.now = () => fakeNow;
    testContext.after(() => {
      Date.now = originalDateNow;
    });
    await sleep(15);

    // Frame step consumes the pasted ClipboardData and emits RequestClipboard (e.g. from Ctrl+V KeyDown)
    mock.setNextPlatformCommands([{ type: 'RequestClipboard' }]);
    runtime.stepOnce();
    await sleep(10);
    assert.equal(
      mock.receivedInputs.some((event) => event.type === 'ClipboardData' && event.text === 'pasted once'),
      true,
      'pasted ClipboardData must be delivered to Wasm in that frame'
    );
    assert.equal(
      clipboardReadCalls,
      0,
      'RequestClipboard emitted in the same frame that delivered container paste must be suppressed'
    );

    // 2. Subsequent explicit RequestClipboard in a LATER frame is NOT suppressed
    mock.setNextPlatformCommands([{ type: 'RequestClipboard' }]);
    runtime.stepOnce();
    await sleep(10);
    assert.equal(clipboardReadCalls, 1);
    assert.deepEqual(runtime._pendingInputs.pop(), {
      type: 'ClipboardData',
      text: 'pasted once',
    });

    // 3. A paste frame that does NOT emit RequestClipboard must still clear suppression before the next frame
    container.dispatchEvent({
      type: 'paste',
      target: container,
      clipboardData: {
        getData: (mime) => (mime === 'text/plain' ? 'second paste' : ''),
      },
    });
    runtime.stepOnce(); // no RequestClipboard emitted in this frame
    mock.setNextPlatformCommands([{ type: 'RequestClipboard' }]);
    runtime.stepOnce(); // later frame's RequestClipboard must NOT be suppressed
    await sleep(10);
    assert.equal(clipboardReadCalls, 2);
    runtime._pendingInputs.pop();

    // 4. When a native text field is active, container paste listener does not interfere
    const fieldElement = runtime.textFieldHost.place(
      {
        type: 'PlaceTextField',
        fieldId: 42n,
        bounds: [0, 0, 120, 30],
        fieldFlags: 16,
        selStart: 0,
        selEnd: 0,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: '',
      },
      container
    );
    fieldElement.focus();
    assert.equal(runtime.textFieldHost.getActiveFieldId(), 42n);
    const pendingBeforeNativePaste = runtime._pendingInputs.length;
    const nativePasteAllowed = container.dispatchEvent({
      type: 'paste',
      target: fieldElement,
      clipboardData: {
        getData: () => 'native field paste',
      },
    });
    assert.equal(nativePasteAllowed, true);
    assert.equal(runtime._pendingInputs.length, pendingBeforeNativePaste);

    runtime.dispose();
  });

  it('reads CSS safe-area insets cleanly without mutating DOM', () => {
    const document = new MockDocument();
    const container = document.createElement('div');
    document.body.appendChild(container);

    const customWindow = {
      ...document.defaultView,
      getComputedStyle: (element) => ({
        getPropertyValue: (propertyName) => {
          if (element === container && propertyName === '--cuju-safe-area-inset-top') return '44px';
          if (element === document.documentElement && propertyName === '--safe-area-inset-bottom') {
            return '34px';
          }
          return '';
        },
      }),
      addEventListener: document.defaultView.addEventListener.bind(document.defaultView),
      removeEventListener: document.defaultView.removeEventListener.bind(document.defaultView),
    };

    const { runtime } = createRuntime({ document, container, window: customWindow });
    assert.deepEqual(runtime.getSafeAreaInsets(), { top: 44, right: 0, bottom: 34, left: 0 });
    runtime.dispose();
  });
});

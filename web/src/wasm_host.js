// Clever Wasm32 (--caps=host --trap=return) Host Bridge & Trap Recovery Manager.
//
// Critical Wasm linear memory & handle invariants:
// 1. NEVER cache Uint8Array or DataView over memory.buffer across Wasm calls.
// 2. Always initialize &mut Buf<U8> slots via cuju_bytes_empty, copy returned bytes
//    into JS Uint8Arrays, and call clv_drop(handle) on every output and temporary input
//    handle so linear memory does not leak across frames.
// 3. On ANY nonzero trap status (including shadow-stack overflow status 14) or JS
//    WebAssembly.RuntimeError, call clv_reset(), discard all pre-reset handles/scratch
//    addresses, reallocate fresh scratch slots, restore lastGoodState via cuju_load_state
//    (falling back to cuju_init), and re-step with RENDER_MODE_PAINT_SINK |
//    RENDER_FLAG_FORCE_FULL_REBUILD.

import { CUJU_PROTOCOL_VERSION, f32ToBits } from './protocol.js';
import { CujuTrapError } from './wasm_host/trap.js';
import { createDefaultEnvImports } from './wasm_host/env_imports.js';
import { OFFSET_RETURN, OFFSET_SLOT_0, MemoryMethods } from './wasm_host/memory.js';
import { StepMethods } from './wasm_host/step.js';
import { mixinMethods } from './mixin.js';

export { CujuTrapError, TRAP_SHADOW_STACK_OVERFLOW, describeTrapStatus } from './wasm_host/trap.js';
export { createDefaultEnvImports } from './wasm_host/env_imports.js';

function isResponseLike(source) {
  return (
    source !== null &&
    typeof source === 'object' &&
    typeof source.arrayBuffer === 'function' &&
    typeof source.clone === 'function'
  );
}

/**
 * Manages a compiled Cuju Wasm32 instance, its linear-memory handles, state snapshots,
 * and deterministic trap recovery.
 */
export class CujuWasmHost {
  /**
   * @param {WebAssembly.Instance} instance
   * @param {object} [options]
   */
  constructor(instance, options = {}) {
    this._instance = instance;
    this._exports = instance.exports;
    this._validateExports();

    this._autoRecover = options.autoRecover !== false;
    this._snapshotOnChange = options.snapshotOnChange !== false;
    this._onTrap = typeof options.onTrap === 'function' ? options.onTrap : null;
    this._disposed = false;

    this._scratchHandle = 0;
    this._scratchBase = 0;

    /** @type {Uint8Array | null} */
    this._stateBytes = null;
    /** @type {Uint8Array | null} */
    this._lastGoodState = null;
    this._lastInitializeParameters = { widthPixels: 800, heightPixels: 600, scale: 1.0, darkMode: false };

    // Handle & telemetry counters for leak checks
    this._statistics = {
      allocatedHandles: 0,
      droppedHandles: 0,
      stepCount: 0,
      trapCount: 0,
      recoveryCount: 0,
      resetCount: 0,
    };

    this._allocateScratch();
  }

  /**
   * Loads and instantiates a Cuju Wasm module from bytes, Module, Response, URL, or URL string.
   * Uses `WebAssembly.instantiateStreaming` for Responses/URLs with fallback to `instantiate`.
   * @param {ArrayBuffer | ArrayBufferView | WebAssembly.Module | Response | URL | string} source
   * @param {object} [options]
   * @returns {Promise<CujuWasmHost>}
   */
  static async load(source, options = {}) {
    /** @type {WebAssembly.Memory | null} */
    let boundMemory = null;
    const environmentProxy = createDefaultEnvImports(() => boundMemory, options);
    const importObject = {
      ...(options.imports ?? {}),
      env: environmentProxy,
    };

    let instance;

    if (source instanceof WebAssembly.Module) {
      instance = await WebAssembly.instantiate(source, importObject);
    } else if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) {
      const bytes =
        source instanceof ArrayBuffer
          ? source
          : new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
      const instantiationResult = await WebAssembly.instantiate(bytes, importObject);
      instance = instantiationResult.instance;
    } else if (isResponseLike(source) || typeof source === 'string' || source instanceof URL) {
      const fetchFunction = options.fetch ?? globalThis.fetch;
      let response;
      if (isResponseLike(source)) {
        response = source;
      } else {
        if (typeof fetchFunction !== 'function') {
          throw new Error('fetch is not available to load Wasm from URL');
        }
        response = await fetchFunction(source);
        if (!response.ok) {
          throw new Error(`Failed to fetch Wasm module (${response.status} ${response.statusText})`);
        }
      }

      let instantiated = false;
      if (typeof WebAssembly.instantiateStreaming === 'function') {
        try {
          const instantiationResult = await WebAssembly.instantiateStreaming(
            response.clone(),
            importObject
          );
          instance = instantiationResult.instance;
          instantiated = true;
        } catch {
          // Fallback when MIME type is not application/wasm or stream unsupported
        }
      }
      if (!instantiated) {
        const bytes = await response.arrayBuffer();
        const instantiationResult = await WebAssembly.instantiate(bytes, importObject);
        instance = instantiationResult.instance;
      }
    } else {
      throw new TypeError(
        'CujuWasmHost.load expects ArrayBuffer, TypedArray, WebAssembly.Module, Response, URL, or URL string'
      );
    }

    boundMemory = /** @type {WebAssembly.Memory} */ (instance.exports.memory ?? null);
    return new CujuWasmHost(instance, options);
  }

  _validateExports() {
    const required = [
      'memory',
      'clv_bytes_new',
      'clv_bytes_data',
      'clv_bytes_len',
      'clv_drop',
      'cuju_abi_version',
      'cuju_bytes_empty',
      'cuju_init',
      'cuju_step',
      'cuju_save_state',
      'cuju_load_state',
      'clv_trap_status',
      'clv_reset',
    ];
    for (const name of required) {
      if (!(name in this._exports)) {
        throw new Error(`Cuju Wasm module missing required export: ${name}`);
      }
    }
  }

  _assertNotDisposed() {
    if (this._disposed) {
      throw new Error('CujuWasmHost has been disposed');
    }
  }

  /**
   * Queries `cuju_abi_version()`.
   * @returns {number}
   */
  abiVersion() {
    this._assertNotDisposed();
    const outputPointer = this._scratchBase + OFFSET_RETURN;
    const trap = this._exports.cuju_abi_version(outputPointer) | 0;
    if (trap !== 0) {
      throw new CujuTrapError(trap, 'cuju_abi_version');
    }
    return this._dataView().getUint32(outputPointer, true);
  }

  /**
   * Initializes core application state via `cuju_init(...)`.
   * @param {number} widthPixels
   * @param {number} heightPixels
   * @param {number} [scale=1.0]
   * @param {boolean} [darkMode=false]
   * @returns {{ status: number, stateBytes: Uint8Array, abiVersion: number }}
   */
  init(widthPixels, heightPixels, scale = 1.0, darkMode = false) {
    this._assertNotDisposed();
    const clampedWidth = Math.max(1, Math.round(widthPixels)) >>> 0;
    const clampedHeight = Math.max(1, Math.round(heightPixels)) >>> 0;
    const normalizedScale = Number.isFinite(scale) && scale > 0 ? scale : 1.0;
    const darkFlag = darkMode ? 1 : 0;
    this._lastInitializeParameters = {
      widthPixels: clampedWidth,
      heightPixels: clampedHeight,
      scale: normalizedScale,
      darkMode: Boolean(darkMode),
    };

    const version = this.abiVersion();
    if (version !== CUJU_PROTOCOL_VERSION) {
      throw new Error(
        `Incompatible Cuju ABI version: expected ${CUJU_PROTOCOL_VERSION}, got ${version}`
      );
    }

    let slotInitialized = false;
    let trapped = false;
    try {
      const slotAddress = this._initializeEmptySlot(OFFSET_SLOT_0);
      slotInitialized = true;
      const returnValueAddress = this._scratchBase + OFFSET_RETURN;
      const trap =
        this._exports.cuju_init(
          clampedWidth,
          clampedHeight,
          f32ToBits(normalizedScale),
          darkFlag,
          slotAddress,
          returnValueAddress
        ) | 0;
      if (trap !== 0) {
        trapped = true;
        this._hardResetWasm();
        throw new CujuTrapError(trap, 'cuju_init');
      }
      const status = this._dataView().getUint32(returnValueAddress, true);
      const stateBytes = this._takeSlotBytes(OFFSET_SLOT_0);
      slotInitialized = false;
      if (status !== 0) {
        throw new Error(`cuju_init returned nonzero status ${status}`);
      }
      this._stateBytes = stateBytes;
      this._lastGoodState = stateBytes.slice();
      return { status, stateBytes, abiVersion: version };
    } catch (error) {
      if (error instanceof CujuTrapError) {
        if (!trapped) {
          trapped = true;
          this._hardResetWasm();
        }
        throw error;
      }
      if (error instanceof WebAssembly.RuntimeError) {
        trapped = true;
        const statusFromWasm = this._safeTrapStatus();
        const code = statusFromWasm !== 0 ? statusFromWasm : -1;
        this._hardResetWasm();
        throw new CujuTrapError(code, 'cuju_init', error.message, error);
      }
      throw error;
    } finally {
      if (!trapped && slotInitialized) {
        this._dropSlotIfOccupied(OFFSET_SLOT_0);
      }
    }
  }

  /**
   * Saves a portable state snapshot via `cuju_save_state(...)`.
   * @returns {Uint8Array}
   */
  saveState() {
    this._assertNotDisposed();
    if (!this._stateBytes) {
      throw new Error('Cannot saveState before init()');
    }
    let stateBlock = null;
    let slotInitialized = false;
    let trapped = false;
    try {
      stateBlock = this._allocateInputBlock(this._stateBytes);
      const slotAddress = this._initializeEmptySlot(OFFSET_SLOT_0);
      slotInitialized = true;
      const returnValueAddress = this._scratchBase + OFFSET_RETURN;
      const trap =
        this._exports.cuju_save_state(
          stateBlock.pointer,
          stateBlock.length,
          slotAddress,
          returnValueAddress
        ) | 0;
      if (trap !== 0) {
        trapped = true;
        this._hardResetWasm();
        throw new CujuTrapError(trap, 'cuju_save_state');
      }
      const status = this._dataView().getUint32(returnValueAddress, true);
      const snapshot = this._takeSlotBytes(OFFSET_SLOT_0);
      slotInitialized = false;
      if (status !== 0) {
        throw new Error(`cuju_save_state returned nonzero status ${status}`);
      }
      this._lastGoodState = snapshot.slice();
      return snapshot;
    } catch (error) {
      if (error instanceof CujuTrapError) {
        if (!trapped) {
          trapped = true;
          this._hardResetWasm();
        }
        throw error;
      }
      if (error instanceof WebAssembly.RuntimeError) {
        trapped = true;
        const statusFromWasm = this._safeTrapStatus();
        const code = statusFromWasm !== 0 ? statusFromWasm : -1;
        this._hardResetWasm();
        throw new CujuTrapError(code, 'cuju_save_state', error.message, error);
      }
      throw error;
    } finally {
      if (!trapped) {
        if (slotInitialized) {
          this._dropSlotIfOccupied(OFFSET_SLOT_0);
        }
        if (stateBlock) {
          this._dropHandle(stateBlock.handle);
        }
      }
    }
  }

  /**
   * Loads a state snapshot via `cuju_load_state(...)`.
   * @param {Uint8Array} snapshotBytes
   * @returns {Uint8Array}
   */
  loadState(snapshotBytes) {
    this._assertNotDisposed();
    let snapshotBlock = null;
    let slotInitialized = false;
    let trapped = false;
    try {
      snapshotBlock = this._allocateInputBlock(snapshotBytes);
      const slotAddress = this._initializeEmptySlot(OFFSET_SLOT_0);
      slotInitialized = true;
      const returnValueAddress = this._scratchBase + OFFSET_RETURN;
      const trap =
        this._exports.cuju_load_state(
          snapshotBlock.pointer,
          snapshotBlock.length,
          slotAddress,
          returnValueAddress
        ) | 0;
      if (trap !== 0) {
        trapped = true;
        this._hardResetWasm();
        throw new CujuTrapError(trap, 'cuju_load_state');
      }
      const status = this._dataView().getUint32(returnValueAddress, true);
      const loaded = this._takeSlotBytes(OFFSET_SLOT_0);
      slotInitialized = false;
      if (status !== 0) {
        throw new Error(`cuju_load_state returned nonzero status ${status}`);
      }
      this._stateBytes = loaded;
      this._lastGoodState = snapshotBytes.slice();
      return loaded;
    } catch (error) {
      if (error instanceof CujuTrapError) {
        if (!trapped) {
          trapped = true;
          this._hardResetWasm();
        }
        throw error;
      }
      if (error instanceof WebAssembly.RuntimeError) {
        trapped = true;
        const statusFromWasm = this._safeTrapStatus();
        const code = statusFromWasm !== 0 ? statusFromWasm : -1;
        this._hardResetWasm();
        throw new CujuTrapError(code, 'cuju_load_state', error.message, error);
      }
      throw error;
    } finally {
      if (!trapped) {
        if (slotInitialized) {
          this._dropSlotIfOccupied(OFFSET_SLOT_0);
        }
        if (snapshotBlock) {
          this._dropHandle(snapshotBlock.handle);
        }
      }
    }
  }

  /**
   * Returns current Wasm linear memory size and handle allocation/drop counters.
   */
  getMemoryStats() {
    return {
      memoryByteLength: this._exports.memory.buffer.byteLength,
      allocatedHandles: this._statistics.allocatedHandles,
      droppedHandles: this._statistics.droppedHandles,
      liveHandles: this._statistics.allocatedHandles - this._statistics.droppedHandles,
      stepCount: this._statistics.stepCount,
      trapCount: this._statistics.trapCount,
      recoveryCount: this._statistics.recoveryCount,
      resetCount: this._statistics.resetCount,
      hasLastGoodState: this._lastGoodState !== null,
      lastGoodStateBytes: this._lastGoodState ? this._lastGoodState.byteLength : 0,
    };
  }

  /**
   * Returns a copy of the latest cached last-good snapshot bytes (if any).
   */
  getLastGoodState() {
    return this._lastGoodState ? this._lastGoodState.slice() : null;
  }

  /**
   * Releases Wasm scratch resources and marks host disposed.
   */
  dispose() {
    if (this._disposed) {
      return;
    }
    this._disposed = true;
    if (this._scratchHandle !== 0) {
      try {
        this._exports.clv_drop(this._scratchHandle);
      } catch {
        // Ignore errors during teardown
      }
      this._scratchHandle = 0;
    }
    this._stateBytes = null;
    this._lastGoodState = null;
  }
}

mixinMethods(CujuWasmHost, MemoryMethods, StepMethods);

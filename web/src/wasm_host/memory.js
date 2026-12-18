// Linear-memory scratch layout, input blocks, `&mut Buf<U8>` output slots, and heap reset.
// Never cache views over `memory.buffer` across Wasm calls; drop every handle.

import { CujuTrapError } from './trap.js';

const SCRATCH_ALLOCATION_BYTES = 256;
// Aligned offsets inside the 8-byte-aligned scratch region (16B stride per Buf<U8> slot
// so 64-bit stores to &mut Buf<U8> slots never overlap adjacent slots on wasm32):
// [0..64)    FrameHeader (64B, 8-byte aligned)
// [64..72)   outRet (u32, 8-byte aligned)
// [72..88)   slot0 (stateOut)
// [88..104)  slot1 (outScene)
// [104..120) slot2 (outPaintSink)
// [120..136) slot3 (outPlatformCmds)
// [136..152) slot4 (outA11y)
// [152..160) emptySliceAnchor (valid aligned pointer for zero-length slices)
export const OFFSET_HEADER = 0;
export const OFFSET_RETURN = 64;
export const OFFSET_SLOT_0 = 72;
export const OFFSET_SLOT_1 = 88;
export const OFFSET_SLOT_2 = 104;
export const OFFSET_SLOT_3 = 120;
export const OFFSET_SLOT_4 = 136;
const OFFSET_EMPTY_ANCHOR = 152;

/** `CujuWasmHost` methods installed on its prototype by `mixinMethods`. */
export class MemoryMethods {
  /** Fresh DataView over current linear memory (never cached across calls). */
  _dataView() {
    return new DataView(this._exports.memory.buffer);
  }

  /** Fresh Uint8Array over current linear memory (never cached across calls). */
  _memoryBytes() {
    return new Uint8Array(this._exports.memory.buffer);
  }

  _allocateScratch() {
    const handle = this._exports.clv_bytes_new(BigInt(SCRATCH_ALLOCATION_BYTES)) >>> 0;
    const rawPointer = this._exports.clv_bytes_data(handle) >>> 0;
    const aligned = (rawPointer + 7) & ~7;
    this._scratchHandle = handle;
    this._scratchBase = aligned;
    // Zero-initialize scratch region
    this._memoryBytes().fill(0, aligned, aligned + 192);
  }

  _allocateInputBlock(bytes) {
    if (!bytes || bytes.byteLength === 0) {
      return { handle: 0, pointer: this._scratchBase + OFFSET_EMPTY_ANCHOR, length: 0n };
    }
    const byteArray =
      bytes instanceof Uint8Array
        ? bytes
        : new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const length = BigInt(byteArray.byteLength);
    const handle = this._exports.clv_bytes_new(length) >>> 0;
    this._statistics.allocatedHandles++;
    try {
      const pointer = this._exports.clv_bytes_data(handle) >>> 0;
      // Always acquire a fresh view AFTER clv_bytes_new in case memory grew
      this._memoryBytes().set(byteArray, pointer);
      return { handle, pointer, length };
    } catch (error) {
      if (!(error instanceof WebAssembly.RuntimeError)) {
        this._dropHandle(handle);
      }
      throw error;
    }
  }

  _dropHandle(handle) {
    if (handle !== 0) {
      this._exports.clv_drop(handle);
      this._statistics.droppedHandles++;
    }
  }

  _initializeEmptySlot(slotOffset) {
    const slotAddress = this._scratchBase + slotOffset;
    const dataView = this._dataView();
    dataView.setUint32(slotAddress, 0, true);
    dataView.setUint32(slotAddress + 4, 0, true);
    const trap = this._exports.cuju_bytes_empty(slotAddress) | 0;
    if (trap !== 0) {
      throw new CujuTrapError(trap, 'cuju_bytes_empty');
    }
    return slotAddress;
  }

  /**
   * Copies bytes out of a `&mut Buf<U8>` slot into a standalone JS `Uint8Array`,
   * then drops the Wasm handle and clears the slot.
   */
  _takeSlotBytes(slotOffset) {
    const slotAddress = this._scratchBase + slotOffset;
    const handle = this._dataView().getUint32(slotAddress, true) >>> 0;
    this._dataView().setUint32(slotAddress, 0, true);
    if (handle === 0) {
      return new Uint8Array(0);
    }
    this._statistics.allocatedHandles++;
    try {
      const lengthBigInt = this._exports.clv_bytes_len(handle);
      const length = Number(lengthBigInt);
      if (length === 0) {
        return new Uint8Array(0);
      }
      const dataPointer = this._exports.clv_bytes_data(handle) >>> 0;
      return this._memoryBytes().slice(dataPointer, dataPointer + length);
    } finally {
      this._dropHandle(handle);
    }
  }

  /** Drops any live handle currently stored in a scratch slot without copying. */
  _dropSlotIfOccupied(slotOffset) {
    const slotAddress = this._scratchBase + slotOffset;
    const handle = this._dataView().getUint32(slotAddress, true) >>> 0;
    if (handle !== 0) {
      this._dataView().setUint32(slotAddress, 0, true);
      this._statistics.allocatedHandles++;
      this._dropHandle(handle);
    }
  }

  /**
   * Resets the Wasm heap via `clv_reset()`, discards all old handles/scratch pointers,
   * and allocates a fresh scratch block.
   */
  _hardResetWasm() {
    this._exports.clv_reset();
    this._statistics.resetCount++;
    // All previous handles were invalidated by clv_heap_reset inside clv_reset().
    this._statistics.droppedHandles = this._statistics.allocatedHandles;
    this._scratchHandle = 0;
    this._scratchBase = 0;
    this._allocateScratch();
  }
}

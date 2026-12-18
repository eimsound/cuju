// Frame stepping via `cuju_step` and the deterministic trap recovery protocol.

import {
  FRAME_FLAG_HAS_CHANGES,
  FRAME_HEADER_BYTES,
  RENDER_FLAG_FORCE_FULL_REBUILD,
  RENDER_MODE_PAINT_SINK,
  decodeFrameHeader,
} from '../protocol.js';
import { describeTrapStatus, CujuTrapError } from './trap.js';
import {
  OFFSET_HEADER,
  OFFSET_RETURN,
  OFFSET_SLOT_0,
  OFFSET_SLOT_1,
  OFFSET_SLOT_2,
  OFFSET_SLOT_3,
  OFFSET_SLOT_4,
} from './memory.js';

/** `CujuWasmHost` methods installed on its prototype by `mixinMethods`. */
export class StepMethods {
  /**
   * Raw single step without recovery wrapper.
   */
  _stepRaw(inputBytes, renderMode) {
    if (!this._stateBytes) {
      throw new Error('Cannot step before init()');
    }
    let stateBlock = null;
    let inputBlock = null;

    let stateSlotInitialized = false;
    let sceneSlotInitialized = false;
    let paintSinkSlotInitialized = false;
    let platformCommandsSlotInitialized = false;
    let a11ySlotInitialized = false;
    let trapped = false;

    try {
      stateBlock = this._allocateInputBlock(this._stateBytes);
      inputBlock = this._allocateInputBlock(inputBytes);

      const stateOutputAddress = this._initializeEmptySlot(OFFSET_SLOT_0);
      stateSlotInitialized = true;
      const sceneOutputAddress = this._initializeEmptySlot(OFFSET_SLOT_1);
      sceneSlotInitialized = true;
      const paintSinkOutputAddress = this._initializeEmptySlot(OFFSET_SLOT_2);
      paintSinkSlotInitialized = true;
      const platformCommandsOutputAddress = this._initializeEmptySlot(OFFSET_SLOT_3);
      platformCommandsSlotInitialized = true;
      const a11yOutputAddress = this._initializeEmptySlot(OFFSET_SLOT_4);
      a11ySlotInitialized = true;

      const headerAddress = this._scratchBase + OFFSET_HEADER;
      const returnValueAddress = this._scratchBase + OFFSET_RETURN;

      const trap = this._invokeCujuStep(
        stateBlock,
        inputBlock,
        renderMode,
        headerAddress,
        stateOutputAddress,
        sceneOutputAddress,
        paintSinkOutputAddress,
        platformCommandsOutputAddress,
        a11yOutputAddress,
        returnValueAddress
      );

      if (trap !== 0) {
        trapped = true;
        throw new CujuTrapError(trap, 'cuju_step');
      }

      const status = this._dataView().getUint32(returnValueAddress, true);
      const headerBytes = this._memoryBytes().slice(headerAddress, headerAddress + FRAME_HEADER_BYTES);
      const header = decodeFrameHeader(headerBytes, 0);

      const nextState = this._takeSlotBytes(OFFSET_SLOT_0);
      stateSlotInitialized = false;
      const sceneBytes = this._takeSlotBytes(OFFSET_SLOT_1);
      sceneSlotInitialized = false;
      const paintSinkBytes = this._takeSlotBytes(OFFSET_SLOT_2);
      paintSinkSlotInitialized = false;
      const platformCommandBytes = this._takeSlotBytes(OFFSET_SLOT_3);
      platformCommandsSlotInitialized = false;
      const a11yBytes = this._takeSlotBytes(OFFSET_SLOT_4);
      a11ySlotInitialized = false;

      if (status !== 0) {
        throw new Error(`cuju_step returned nonzero status ${status}`);
      }

      this._stateBytes = nextState;
      this._statistics.stepCount++;

      return {
        status,
        header,
        sceneBytes,
        paintSinkBytes,
        platformCmdBytes: platformCommandBytes,
        a11yBytes,
        recovered: false,
        trapInfo: null,
      };
    } catch (error) {
      if (error instanceof CujuTrapError) {
        trapped = true;
        throw error;
      }
      if (error instanceof WebAssembly.RuntimeError) {
        trapped = true;
        throw this._trapErrorFromRuntimeError(error);
      }
      throw error;
    } finally {
      if (!trapped) {
        this._releaseStepResources(
          stateSlotInitialized,
          sceneSlotInitialized,
          paintSinkSlotInitialized,
          platformCommandsSlotInitialized,
          a11ySlotInitialized,
          inputBlock,
          stateBlock
        );
      }
    }
  }

  /** Drops output slots still owned by the host, then both input blocks (never after a trap). */
  _releaseStepResources(
    stateSlotInitialized,
    sceneSlotInitialized,
    paintSinkSlotInitialized,
    platformCommandsSlotInitialized,
    a11ySlotInitialized,
    inputBlock,
    stateBlock
  ) {
    if (stateSlotInitialized) this._dropSlotIfOccupied(OFFSET_SLOT_0);
    if (sceneSlotInitialized) this._dropSlotIfOccupied(OFFSET_SLOT_1);
    if (paintSinkSlotInitialized) this._dropSlotIfOccupied(OFFSET_SLOT_2);
    if (platformCommandsSlotInitialized) this._dropSlotIfOccupied(OFFSET_SLOT_3);
    if (a11ySlotInitialized) this._dropSlotIfOccupied(OFFSET_SLOT_4);
    if (inputBlock) this._dropHandle(inputBlock.handle);
    if (stateBlock) this._dropHandle(stateBlock.handle);
  }

  _invokeCujuStep(
    stateBlock,
    inputBlock,
    renderMode,
    headerAddress,
    stateOutputAddress,
    sceneOutputAddress,
    paintSinkOutputAddress,
    platformCommandsOutputAddress,
    a11yOutputAddress,
    returnValueAddress
  ) {
    return (
      this._exports.cuju_step(
        stateBlock.pointer,
        stateBlock.length,
        inputBlock.pointer,
        inputBlock.length,
        renderMode >>> 0,
        headerAddress,
        stateOutputAddress,
        sceneOutputAddress,
        paintSinkOutputAddress,
        platformCommandsOutputAddress,
        a11yOutputAddress,
        returnValueAddress
      ) | 0
    );
  }

  _trapErrorFromRuntimeError(error) {
    const statusFromWasm = this._safeTrapStatus();
    const code = statusFromWasm !== 0 ? statusFromWasm : -1;
    return new CujuTrapError(code, 'cuju_step', error.message, error);
  }

  _safeTrapStatus() {
    try {
      return this._exports.clv_trap_status() | 0;
    } catch {
      return -1;
    }
  }

  /**
   * Executes one Cuju UI frame step with automatic trap detection & recovery.
   * @param {Uint8Array | null} [inputBytes]
   * @param {number} [renderMode=RENDER_MODE_PAINT_SINK]
   */
  step(inputBytes = null, renderMode = RENDER_MODE_PAINT_SINK) {
    this._assertNotDisposed();
    const input = inputBytes ?? new Uint8Array(0);
    try {
      const result = this._stepRaw(input, renderMode);
      if (
        this._snapshotOnChange &&
        ((result.header.flags & FRAME_FLAG_HAS_CHANGES) !== 0 || this._lastGoodState === null)
      ) {
        try {
          this.saveState();
        } catch {
          // Non-fatal: keep previous lastGoodState if snapshot serialization fails
        }
      }
      return result;
    } catch (error) {
      if (!(error instanceof CujuTrapError)) {
        throw error;
      }
      this._statistics.trapCount++;
      if (!this._autoRecover) {
        this._hardResetWasm();
        const trapInformation = {
          trapStatus: error.trapStatus,
          operation: error.operation,
          message: error.message,
          description: describeTrapStatus(error.trapStatus),
          restoredFromSnapshot: false,
          recoveryCount: this._statistics.recoveryCount,
          recovered: false,
        };
        error.trapInfo = trapInformation;
        if (this._onTrap) {
          try {
            this._onTrap(trapInformation);
          } catch {
            // Telemetry callback must never mask trap error
          }
        }
        throw error;
      }
      return this._recoverFromTrap(error);
    }
  }

  /**
   * Deterministic trap recovery protocol:
   * 1. clv_reset() + discard all pre-reset handles & scratch slots
   * 2. Reallocate fresh scratch slots
   * 3. Restore lastGoodState via cuju_load_state (fallback to cuju_init)
   * 4. Re-step with RENDER_MODE_PAINT_SINK | RENDER_FLAG_FORCE_FULL_REBUILD
   */
  _recoverFromTrap(trapError) {
    this._hardResetWasm();

    let restoredFromSnapshot = false;
    if (this._lastGoodState && this._lastGoodState.byteLength > 0) {
      try {
        this.loadState(this._lastGoodState);
        restoredFromSnapshot = true;
      } catch {
        this._hardResetWasm();
      }
    }

    const notifyFailedRecovery = (error, fallbackOperation) => {
      this._hardResetWasm();
      const finalError =
        error instanceof CujuTrapError
          ? error
          : new CujuTrapError(
              trapError.trapStatus,
              fallbackOperation,
              String(error?.message ?? error),
              error
            );
      finalError.recovered = false;
      const trapInformation = {
        trapStatus: finalError.trapStatus,
        operation: finalError.operation,
        message: finalError.message,
        description: describeTrapStatus(finalError.trapStatus),
        restoredFromSnapshot,
        recoveryCount: this._statistics.recoveryCount,
        recovered: false,
      };
      finalError.trapInfo = trapInformation;
      if (this._onTrap) {
        try {
          this._onTrap(trapInformation);
        } catch {
          // Telemetry callback must never mask trap error
        }
      }
      throw finalError;
    };

    if (!restoredFromSnapshot) {
      const { widthPixels, heightPixels, scale, darkMode } = this._lastInitializeParameters;
      try {
        this.init(widthPixels, heightPixels, scale, darkMode);
      } catch (initializeError) {
        notifyFailedRecovery(initializeError, 'recovery:cuju_init');
      }
    }

    let recoveredResult;
    try {
      recoveredResult = this._stepRaw(
        new Uint8Array(0),
        RENDER_MODE_PAINT_SINK | RENDER_FLAG_FORCE_FULL_REBUILD
      );
    } catch (recoveryError) {
      notifyFailedRecovery(recoveryError, 'recovery:cuju_step');
    }

    this._statistics.recoveryCount++;
    trapError.recovered = true;

    const trapInformation = {
      trapStatus: trapError.trapStatus,
      operation: trapError.operation,
      message: trapError.message,
      description: describeTrapStatus(trapError.trapStatus),
      restoredFromSnapshot,
      recoveryCount: this._statistics.recoveryCount,
      recovered: true,
    };

    if (this._onTrap) {
      try {
        this._onTrap(trapInformation);
      } catch {
        // Telemetry callback must never break recovery
      }
    }

    return {
      ...recoveredResult,
      recovered: true,
      trapInfo: trapInformation,
    };
  }
}

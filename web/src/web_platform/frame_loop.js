// Input queueing, frame stepping, and demand-driven frame scheduling.

import {
  CUJU_NO_NEXT_FRAME,
  FRAME_FLAG_QUIT_REQUESTED,
  RENDER_MODE_PAINT_SINK,
  decodePlatformCmds,
  encodeInputEvents,
} from '../protocol.js';
import { CujuTrapError, describeTrapStatus } from '../wasm_host.js';

const INTERACTIVE_INPUT_TYPES = new Set([
  'PointerDown',
  'PointerUp',
  'Scroll',
  'KeyDown',
  'KeyUp',
  'TextInput',
  'ImePreedit',
  'NativeTextFieldEvent',
  'ClipboardData',
  'FileDialogResult',
  'ImageDecoded',
  'A11yAction',
  'Appearance',
  'Resize',
  'Focus',
]);

const POINTER_INPUT_TYPES = new Set(['PointerMove', 'PointerDown', 'PointerUp', 'PointerLeave']);

/**
 * A finger leaves the moment it is lifted. The core ends a frame with a `PointerLeave` with the
 * pointer nowhere, so a release in the same frame would hit nothing: the leave has to wait for the
 * next frame, and a tap that follows it for the one after that.
 */
function countFrameInputs(events) {
  const leave = events.findIndex((event) => event?.type === 'PointerLeave');
  if (leave < 0) return events.length;
  if (events.slice(0, leave).some((event) => event?.type === 'PointerUp')) return leave;
  const returns = events.some((event, i) => i > leave && POINTER_INPUT_TYPES.has(event?.type));
  return returns ? leave + 1 : events.length;
}

/** `CujuWebRuntime` methods installed on its prototype by `mixinMethods`. */
export class FrameLoopMethods {
  /**
   * Queues an `InputEvent` for the next frame and schedules rendering if autoSchedule is enabled.
   * @param {object} event
   */
  enqueueInput(event) {
    if (this._disposed || this._quitting) return;
    this._pendingInputs.push(event);
    if (this._autoSchedule && this._initialized) {
      this.requestFrame();
    }
  }

  /** Tells the core the bold and regular advances of the current font, where they can be measured. */
  _queueProportionalAdvances() {
    this._queueBoldAdvances();
    this._queueRegularAdvances();
  }

  /** Tells the core the bold advances of the current font, where they can be measured. */
  _queueBoldAdvances() {
    const advanceMillis = this._paintSink.boldAdvances?.();
    if (advanceMillis) {
      this.enqueueInput({ type: 'BoldAdvances', milli: advanceMillis });
    }
  }

  /** Tells the core the regular advances of the current font, where they can be measured. */
  _queueRegularAdvances() {
    const advanceMillis = this._paintSink.regularAdvances?.();
    if (advanceMillis) {
      this.enqueueInput({ type: 'RegularAdvances', milli: advanceMillis });
    }
  }

  /**
   * Schedules a single frame on the next `requestAnimationFrame` (zero idle busy loop).
   */
  requestFrame() {
    if (this._disposed || this._quitting || this._animationFrameId !== null) {
      return;
    }
    const scheduleAnimationFrame =
      this._window && typeof this._window.requestAnimationFrame === 'function'
        ? this._window.requestAnimationFrame.bind(this._window)
        : typeof globalThis.requestAnimationFrame === 'function'
          ? globalThis.requestAnimationFrame.bind(globalThis)
          : (callback) => setTimeout(() => callback(Date.now()), 16);

    this._animationFrameId = scheduleAnimationFrame((timestamp) => {
      this._animationFrameId = null;
      if (this._disposed || this._quitting) return;
      if (this._pendingInputs.length === 0) {
        this._pendingInputs.push({
          type: 'Tick',
          timestampMs: BigInt(Math.max(0, Math.round(timestamp))),
        });
      }
      this.stepOnce();
    });
  }

  _cancelScheduledFrame() {
    if (this._animationFrameId !== null) {
      const cancelScheduledAnimationFrame =
        this._window && typeof this._window.cancelAnimationFrame === 'function'
          ? this._window.cancelAnimationFrame.bind(this._window)
          : typeof globalThis.cancelAnimationFrame === 'function'
            ? globalThis.cancelAnimationFrame.bind(globalThis)
            : clearTimeout;
      cancelScheduledAnimationFrame(this._animationFrameId);
      this._animationFrameId = null;
    }
    if (this._delayTimerId !== null) {
      clearTimeout(this._delayTimerId);
      this._delayTimerId = null;
    }
  }

  /**
   * Synchronously drains queued inputs (plus any `extraEvents`), steps the Wasm core,
   * reconciles the Native DOM PaintSink, applies A11y ARIA diffs, executes PlatformCmds,
   * and schedules the next frame only if requested by `header.nextFrameDelayMs`.
   * @param {readonly object[]} [extraEvents=[]]
   * @param {number} [renderMode]
   */
  stepOnce(extraEvents = [], renderMode = RENDER_MODE_PAINT_SINK | this._renderFlags) {
    if (this._disposed) {
      throw new Error('CujuWebRuntime has been disposed');
    }
    if (!this._initialized) {
      throw new Error('CujuWebRuntime.init() must be called before stepOnce()');
    }

    const events = this._drainFrameInputs(extraEvents);
    let deliveredContainerPasteInFrame = false;
    for (let i = 0; i < events.length; i++) {
      if (this._pendingPasteClipboardEvents?.delete(events[i])) {
        deliveredContainerPasteInFrame = true;
      }
    }
    const hadInteractiveInput = events.some((event) => INTERACTIVE_INPUT_TYPES.has(event?.type));

    const inputBytes = events.length > 0 ? encodeInputEvents(events) : new Uint8Array(0);
    const stepResult = this._stepWasmReportingTraps(inputBytes, renderMode);
    if (stepResult.recovered && stepResult.trapInfo) {
      if (stepResult.trapInfo.restoredFromSnapshot) {
        this._trappedAnswers.afterTrap(events);
      }
      this._handleRecoveredTrap(stepResult.trapInfo);
    }
    const answer = this._trappedAnswers.afterGoodFrame();
    if (answer) {
      this._pendingInputs.unshift(answer);
      if (this._autoSchedule) {
        this.requestFrame();
      }
    }

    // Decode PlatformCmds early so SetFontConfig takes effect before painting this frame's spans
    const platformCommands =
      stepResult.platformCmdBytes.byteLength > 0
        ? decodePlatformCmds(stepResult.platformCmdBytes)
        : [];
    for (let i = 0; i < platformCommands.length; i++) {
      if (platformCommands[i].type === 'SetFontConfig') {
        this._executePlatformCommand(platformCommands[i]);
      }
    }

    // 1. Apply retained DOM PaintOps
    const paintStatistics = this._paintSink.applyBytes(stepResult.paintSinkBytes);

    // 2. Apply incremental ARIA A11y diffs
    const a11yApplied = this._paintSink.applyA11yBytes(stepResult.a11yBytes);

    // 3. Execute remaining PlatformCmds
    this._suppressNextRequestClipboardInCurrentFrame = deliveredContainerPasteInFrame;
    try {
      for (let i = 0; i < platformCommands.length; i++) {
        if (platformCommands[i].type !== 'SetFontConfig') {
          this._executePlatformCommand(platformCommands[i]);
        }
      }
    } finally {
      this._suppressNextRequestClipboardInCurrentFrame = false;
    }

    this._lastHeader = stepResult.header;
    this._frameCount++;

    // 4. Smart frame scheduling (ZERO idle busy loop)
    this._scheduleAfterFrame(stepResult.header, hadInteractiveInput);

    const frameResult = {
      header: stepResult.header,
      paintStats: paintStatistics,
      a11yApplied,
      platformCmds: platformCommands,
      recovered: stepResult.recovered,
      trapInfo: stepResult.trapInfo,
    };

    if (this._onFrame) {
      this._onFrame(frameResult);
    }

    return frameResult;
  }

  _drainFrameInputs(extraEvents) {
    const events = this._pendingInputs.splice(0, countFrameInputs(this._pendingInputs));
    if (this._autoSchedule && this._pendingInputs.length > 0) {
      this.requestFrame();
    }
    if (extraEvents && extraEvents.length > 0) {
      for (let i = 0; i < extraEvents.length; i++) {
        events.push(extraEvents[i]);
      }
    }
    return events;
  }

  /** Steps the Wasm core; an unrecovered trap is reported (overlay, `onTrap`) and rethrown. */
  _stepWasmReportingTraps(inputBytes, renderMode) {
    try {
      return this._wasm.step(inputBytes, renderMode);
    } catch (error) {
      if (error instanceof CujuTrapError) {
        const trapInformation = error.trapInfo ?? {
          trapStatus: error.trapStatus,
          operation: error.operation,
          message: error.message,
          description: describeTrapStatus(error.trapStatus),
          restoredFromSnapshot: false,
          recoveryCount: this._wasm.getMemoryStats().recoveryCount,
          recovered: false,
        };
        this._lastTrapInformation = trapInformation;
        this._showDevelopmentErrorOverlay(trapInformation);
        if (this._onTrap) {
          this._onTrap(trapInformation);
        }
      }
      throw error;
    }
  }

  _handleRecoveredTrap(trapInformation) {
    this._lastTrapInformation = trapInformation;
    // Full rebuild requires clean retained DOM before applying rebuilt ops
    this._paintSink.reset();
    this._queueProportionalAdvances();
    this._showDevelopmentErrorOverlay(trapInformation);
    if (this._onTrap) {
      this._onTrap(trapInformation);
    }
  }

  _scheduleAfterFrame(header, hadInteractiveInput) {
    if ((header.flags & FRAME_FLAG_QUIT_REQUESTED) !== 0) {
      this._quitting = true;
      this._cancelScheduledFrame();
      if (this._onCloseRequested) {
        this._onCloseRequested();
      }
    } else if (this._autoSchedule) {
      if (header.nextFrameDelayMs === CUJU_NO_NEXT_FRAME && hadInteractiveInput) {
        // Immediate-mode widgets can mutate app state after earlier siblings painted;
        // clear any stale delayed timer before scheduling a single settle frame on the next vsync.
        if (this._delayTimerId !== null) {
          clearTimeout(this._delayTimerId);
          this._delayTimerId = null;
        }
        this.requestFrame();
      } else {
        this._scheduleNextFromDelay(header.nextFrameDelayMs);
      }
    }
  }

  _scheduleNextFromDelay(delayMilliseconds) {
    if (this._delayTimerId !== null) {
      clearTimeout(this._delayTimerId);
      this._delayTimerId = null;
    }
    if (delayMilliseconds === CUJU_NO_NEXT_FRAME) {
      // Idle: schedule nothing!
      return;
    }
    if (delayMilliseconds === 0n) {
      this.requestFrame();
      return;
    }
    const milliseconds = Number(delayMilliseconds);
    const clamped = Number.isFinite(milliseconds)
      ? Math.max(1, Math.min(2147483647, milliseconds))
      : 16;
    this._delayTimerId = setTimeout(() => {
      this._delayTimerId = null;
      if (!this._disposed && !this._quitting) {
        this.requestFrame();
      }
    }, clamped);
  }
}

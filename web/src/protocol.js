// Binary wire codecs for Cuju cross-boundary streams:
// FrameHeader, InputEvent, PaintOp, PlatformCmd, A11yDiffOp, and CJEF EffectCmd/EffectEvent.
// Ground truth: src/core/protocol/, src/core/ui/input.clvr, src/app/effect/,
// native/cuju-platform/src/protocol/, native/cuju-platform/src/effect/.

export * from './protocol/constants.js';

export { CodecError } from './protocol/bytes.js';
export { bitsToF32, colorF32ToCss, f32ToBits, rgba8ToCss } from './protocol/convert.js';
export { decodeFrameHeader, encodeFrameHeader } from './protocol/frame.js';
export { decodeInputEvents, encodeInputEvents } from './protocol/input.js';
export { decodePaintOps, encodePaintOps } from './protocol/paint.js';
export { decodePlatformCmds, encodePlatformCmds } from './protocol/platform.js';
export { decodeA11yDiff, encodeA11yDiff } from './protocol/a11y.js';
export {
  decodeEffectBatch,
  decodeEffectEventBatch,
  decodeNotificationCmd,
  encodeEffectBatch,
  encodeEffectEventBatch,
  encodeNotificationCmd,
} from './protocol/effect.js';

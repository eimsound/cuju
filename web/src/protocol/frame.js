// `FrameHeader` codec (64 bytes, 14 fields).

import {
  CUJU_PROTOCOL_VERSION,
  CUJU_NO_NEXT_FRAME,
  RENDER_MODE_PAINT_SINK,
  FRAME_HEADER_BYTES,
} from './constants.js';
import { CodecError, asUint8Array, ByteWriter } from './bytes.js';

/**
 * Decodes a 64-byte Cuju `FrameHeader`.
 * @param {Uint8Array | ArrayBuffer} input
 * @param {number} [offset=0]
 */
export function decodeFrameHeader(input, offset = 0) {
  const bytes = asUint8Array(input);
  if (offset < 0 || bytes.byteLength - offset < FRAME_HEADER_BYTES) {
    throw new CodecError(
      'UNEXPECTED_EOF',
      `FrameHeader requires ${FRAME_HEADER_BYTES} bytes, had ${Math.max(0, bytes.byteLength - offset)}`,
      { needed: FRAME_HEADER_BYTES, remaining: Math.max(0, bytes.byteLength - offset) }
    );
  }
  const dataView = new DataView(bytes.buffer, bytes.byteOffset + offset, FRAME_HEADER_BYTES);
  return {
    frameId: dataView.getBigUint64(0, true),
    nextFrameDelayMs: dataView.getBigUint64(8, true),
    protocolVersion: dataView.getUint32(16, true),
    renderMode: dataView.getUint32(20, true),
    flags: dataView.getUint32(24, true),
    clearColorRgba8: dataView.getUint32(28, true),
    clipCount: dataView.getUint32(32, true),
    quadCount: dataView.getUint32(36, true),
    shadowCount: dataView.getUint32(40, true),
    underlineCount: dataView.getUint32(44, true),
    monoSpriteCount: dataView.getUint32(48, true),
    polySpriteCount: dataView.getUint32(52, true),
    layerCount: dataView.getUint32(56, true),
    pathFillCount: dataView.getUint32(60, true),
  };
}

/**
 * Encodes a 64-byte Cuju `FrameHeader`.
 * @param {object} header
 * @returns {Uint8Array}
 */
export function encodeFrameHeader(header) {
  const writer = new ByteWriter(FRAME_HEADER_BYTES);
  writer.writeUint64(header.frameId ?? 0n);
  writer.writeUint64(header.nextFrameDelayMs ?? CUJU_NO_NEXT_FRAME);
  writer.writeUint32(header.protocolVersion ?? CUJU_PROTOCOL_VERSION);
  writer.writeUint32(header.renderMode ?? RENDER_MODE_PAINT_SINK);
  writer.writeUint32(header.flags ?? 0);
  writer.writeUint32(header.clearColorRgba8 ?? 0);
  writer.writeUint32(header.clipCount ?? 0);
  writer.writeUint32(header.quadCount ?? 0);
  writer.writeUint32(header.shadowCount ?? 0);
  writer.writeUint32(header.underlineCount ?? 0);
  writer.writeUint32(header.monoSpriteCount ?? 0);
  writer.writeUint32(header.polySpriteCount ?? 0);
  writer.writeUint32(header.layerCount ?? 0);
  writer.writeUint32(header.pathFillCount ?? 0);
  return writer.finish();
}

// Core-to-host `PaintOp` stream codec (op 1..=21).

import {
  OP_PAINT_RESET,
  OP_PAINT_FRAME_CLEAR,
  OP_PAINT_BEGIN_NODE,
  OP_PAINT_END_NODE,
  OP_PAINT_RETAIN_NODE,
  OP_PAINT_DROP_NODE,
  OP_PAINT_FILL_QUAD,
  OP_PAINT_DRAW_SHADOW,
  OP_PAINT_DRAW_UNDERLINE,
  OP_PAINT_PUSH_CLIP,
  OP_PAINT_POP_CLIP,
  OP_PAINT_PUSH_LAYER,
  OP_PAINT_POP_LAYER,
  OP_PAINT_PUSH_TRANSFORM,
  OP_PAINT_POP_TRANSFORM,
  OP_PAINT_DRAW_GLYPH_SPAN,
  OP_PAINT_DEFINE_PATH,
  OP_PAINT_DRAW_PATH,
  OP_PAINT_DRAW_IMAGE,
  OP_PAINT_RELEASE_BITMAP,
  OP_PAINT_PLACE_TEXT_FIELD,
} from './constants.js';
import { CodecError, asUint8Array, ByteWriter, StreamReader } from './bytes.js';

const STREAM = 'PaintOp';

/**
 * Encodes an array of `PaintOp` objects into a framed byte buffer.
 * @param {readonly object[]} operations
 * @returns {Uint8Array}
 */
export function encodePaintOps(operations) {
  const writer = new ByteWriter(Math.max(128, operations.length * 48));
  for (const operation of operations) {
    if (
      !encodePaintNodeOperation(writer, operation) &&
      !encodePaintDecorationOperation(writer, operation) &&
      !encodePaintScopeOperation(writer, operation) &&
      !encodePaintTextOperation(writer, operation) &&
      !encodePaintAssetOperation(writer, operation)
    ) {
      throw new CodecError('UNKNOWN_OPCODE', `Unknown PaintOp type: ${String(operation.type)}`, {
        stream: 'PaintOp',
        type: operation.type,
      });
    }
  }
  return writer.finish();
}

/** Frame and retained-node lifecycle ops. Returns `false` for other types. */
function encodePaintNodeOperation(writer, operation) {
  switch (operation.type) {
    case 'Reset':
      writer.writeRecord(OP_PAINT_RESET, 0, () => {});
      return true;
    case 'FrameClear':
      writer.writeRecord(OP_PAINT_FRAME_CLEAR, 0, (payload) => {
        payload.writeUint32(operation.rgba8);
        payload.writeFloat32(operation.scale);
        payload.writeUint32(operation.widthPx);
        payload.writeUint32(operation.heightPx);
      });
      return true;
    case 'BeginNode':
      writer.writeRecord(OP_PAINT_BEGIN_NODE, 0, (payload) => {
        payload.writeUint64(operation.nodeId);
        payload.writeFloat32(operation.x);
        payload.writeFloat32(operation.y);
        payload.writeFloat32(operation.width);
        payload.writeFloat32(operation.height);
        payload.writeString(operation.testId ?? '');
      });
      return true;
    case 'EndNode':
      writer.writeRecord(OP_PAINT_END_NODE, 0, () => {});
      return true;
    case 'RetainNode':
      writer.writeRecord(OP_PAINT_RETAIN_NODE, 0, (payload) => {
        payload.writeUint64(operation.nodeId);
        payload.writeFloat32(operation.x);
        payload.writeFloat32(operation.y);
      });
      return true;
    case 'DropNode':
      writer.writeRecord(OP_PAINT_DROP_NODE, 0, (payload) => {
        payload.writeUint64(operation.nodeId);
      });
      return true;
    default:
      return false;
  }
}

/** Quad, shadow, and underline primitives. Returns `false` for other types. */
function encodePaintDecorationOperation(writer, operation) {
  switch (operation.type) {
    case 'FillQuad':
      writer.writeRecord(OP_PAINT_FILL_QUAD, 0, (payload) => {
        payload.writeFloat32Array(operation.bounds, 4);
        payload.writeFloat32Array(operation.background, 4);
        payload.writeFloat32Array(operation.borderColor, 4);
        payload.writeFloat32Array(operation.borderWidths, 4);
        payload.writeFloat32Array(operation.radii, 4);
      });
      return true;
    case 'DrawShadow':
      writer.writeRecord(OP_PAINT_DRAW_SHADOW, 0, (payload) => {
        payload.writeFloat32Array(operation.bounds, 4);
        payload.writeFloat32Array(operation.radii, 4);
        payload.writeFloat32Array(operation.offset, 2);
        payload.writeFloat32(operation.sigma);
        payload.writeFloat32(operation.spread);
        payload.writeFloat32Array(operation.color, 4);
        payload.writeUint32(operation.inset ? 1 : 0);
      });
      return true;
    case 'DrawUnderline':
      writer.writeRecord(OP_PAINT_DRAW_UNDERLINE, 0, (payload) => {
        payload.writeFloat32Array(operation.bounds, 4);
        payload.writeFloat32Array(operation.color, 4);
        payload.writeFloat32(operation.thickness);
        payload.writeUint32(operation.wavy ? 1 : 0);
      });
      return true;
    default:
      return false;
  }
}

/** Clip, layer, and transform scopes. Returns `false` for other types. */
function encodePaintScopeOperation(writer, operation) {
  switch (operation.type) {
    case 'PushClip':
      writer.writeRecord(OP_PAINT_PUSH_CLIP, 0, (payload) => {
        payload.writeFloat32Array(operation.bounds, 4);
        payload.writeFloat32Array(operation.radii, 4);
      });
      return true;
    case 'PopClip':
      writer.writeRecord(OP_PAINT_POP_CLIP, 0, () => {});
      return true;
    case 'PushLayer':
      writer.writeRecord(OP_PAINT_PUSH_LAYER, 0, (payload) => {
        payload.writeFloat32(operation.opacity);
        payload.writeFloat32Array(operation.bounds, 4);
        payload.writeFloat32Array(operation.radii, 4);
        payload.writeFloat32(operation.blurSigma);
      });
      return true;
    case 'PopLayer':
      writer.writeRecord(OP_PAINT_POP_LAYER, 0, () => {});
      return true;
    case 'PushTransform':
      writer.writeRecord(OP_PAINT_PUSH_TRANSFORM, 0, (payload) => {
        payload.writeFloat32(operation.scale);
        payload.writeFloat32(operation.tx);
        payload.writeFloat32(operation.ty);
        payload.writeFloat32(operation.pivotX);
        payload.writeFloat32(operation.pivotY);
      });
      return true;
    case 'PopTransform':
      writer.writeRecord(OP_PAINT_POP_TRANSFORM, 0, () => {});
      return true;
    default:
      return false;
  }
}

/** Glyph spans and native text fields. Returns `false` for other types. */
function encodePaintTextOperation(writer, operation) {
  switch (operation.type) {
    case 'DrawGlyphSpan':
      writer.writeRecord(OP_PAINT_DRAW_GLYPH_SPAN, 0, (payload) => {
        payload.writeFloat32(operation.x);
        payload.writeFloat32(operation.y);
        payload.writeUint32(operation.fontId ?? 0);
        payload.writeFloat32(operation.size);
        payload.writeUint32(operation.colorRgba8);
        payload.writeUint32(operation.spanFlags ?? 0);
        payload.writeString(operation.text ?? '');
        const advances = operation.advances ?? [];
        payload.writeUint32(advances.length);
        for (let i = 0; i < advances.length; i++) {
          payload.writeFloat32(advances[i]);
        }
      });
      return true;
    case 'PlaceTextField':
      writer.writeRecord(OP_PAINT_PLACE_TEXT_FIELD, 0, (payload) => {
        payload.writeUint64(operation.fieldId);
        payload.writeFloat32Array(operation.bounds, 4);
        payload.writeUint32(operation.fieldFlags ?? 0);
        payload.writeUint32(operation.selStart ?? 0);
        payload.writeUint32(operation.selEnd ?? 0);
        payload.writeFloat32(operation.fontSize);
        payload.writeUint32(operation.textColorRgba8);
        payload.writeString(operation.text ?? '');
      });
      return true;
    default:
      return false;
  }
}

/** Vector paths and bitmaps. Returns `false` for other types. */
function encodePaintAssetOperation(writer, operation) {
  switch (operation.type) {
    case 'DefinePath':
      writer.writeRecord(OP_PAINT_DEFINE_PATH, 0, (payload) => {
        payload.writeUint32(operation.pathId);
        payload.writeUint32(operation.fillRule ?? 0);
        payload.writeFloat32Array(operation.viewbox, 4);
        payload.writeString(operation.svg ?? '');
      });
      return true;
    case 'DrawPath':
      writer.writeRecord(OP_PAINT_DRAW_PATH, 0, (payload) => {
        payload.writeUint32(operation.pathId);
        payload.writeFloat32Array(operation.bounds, 4);
        payload.writeUint32(operation.isStroke ? 1 : 0);
        payload.writeFloat32(operation.strokeWidth);
        payload.writeUint32(operation.colorRgba8);
      });
      return true;
    case 'DrawImage':
      writer.writeRecord(OP_PAINT_DRAW_IMAGE, 0, (payload) => {
        payload.writeUint32(operation.bitmapId);
        payload.writeFloat32Array(operation.src, 4);
        payload.writeFloat32Array(operation.dst, 4);
        payload.writeFloat32Array(operation.radii, 4);
        payload.writeUint32(operation.tintRgba8 ?? 0xffffffff);
        payload.writeUint32(operation.nearest ? 1 : 0);
      });
      return true;
    case 'ReleaseBitmap':
      writer.writeRecord(OP_PAINT_RELEASE_BITMAP, 0, (payload) => {
        payload.writeUint32(operation.bitmapId);
      });
      return true;
    default:
      return false;
  }
}

/**
 * Decodes a framed `PaintOp` stream.
 * @param {Uint8Array | ArrayBuffer} input
 */
export function decodePaintOps(input) {
  const reader = new StreamReader(asUint8Array(input));
  const operations = [];
  let record;
  while ((record = reader.nextRecord()) !== null) {
    const { opcode, payload } = record;
    const decoded =
      decodePaintNodeOperation(opcode, payload) ??
      decodePaintDecorationOperation(opcode, payload) ??
      decodePaintScopeOperation(opcode, payload) ??
      decodePaintTextOperation(opcode, payload) ??
      decodePaintAssetOperation(opcode, payload);
    if (decoded === null) {
      throw new CodecError('UNKNOWN_OPCODE', `Unknown ${STREAM} opcode: ${opcode}`, {
        stream: STREAM,
        opcode,
      });
    }
    operations.push(decoded);
  }
  return operations;
}

/** Frame and retained-node lifecycle ops. Returns `null` for other opcodes. */
function decodePaintNodeOperation(opcode, payload) {
  switch (opcode) {
    case OP_PAINT_RESET:
      payload.expectLength(STREAM, opcode, 0);
      return { type: 'Reset' };
    case OP_PAINT_FRAME_CLEAR:
      payload.expectLength(STREAM, opcode, 16);
      return {
        type: 'FrameClear',
        rgba8: payload.readUint32(),
        scale: payload.readFloat32(),
        widthPx: payload.readUint32(),
        heightPx: payload.readUint32(),
      };
    case OP_PAINT_BEGIN_NODE: {
      const nodeId = payload.readUint64();
      const x = payload.readFloat32();
      const y = payload.readFloat32();
      const width = payload.readFloat32();
      const height = payload.readFloat32();
      const testId = payload.readString(STREAM, opcode);
      payload.expectEmpty(STREAM, opcode);
      return { type: 'BeginNode', nodeId, x, y, width, height, testId };
    }
    case OP_PAINT_END_NODE:
      payload.expectLength(STREAM, opcode, 0);
      return { type: 'EndNode' };
    case OP_PAINT_RETAIN_NODE:
      payload.expectLength(STREAM, opcode, 16);
      return {
        type: 'RetainNode',
        nodeId: payload.readUint64(),
        x: payload.readFloat32(),
        y: payload.readFloat32(),
      };
    case OP_PAINT_DROP_NODE:
      payload.expectLength(STREAM, opcode, 8);
      return { type: 'DropNode', nodeId: payload.readUint64() };
    default:
      return null;
  }
}

/** Quad, shadow, and underline primitives. Returns `null` for other opcodes. */
function decodePaintDecorationOperation(opcode, payload) {
  switch (opcode) {
    case OP_PAINT_FILL_QUAD:
      payload.expectLength(STREAM, opcode, 80);
      return {
        type: 'FillQuad',
        bounds: payload.readFloat32Array(4),
        background: payload.readFloat32Array(4),
        borderColor: payload.readFloat32Array(4),
        borderWidths: payload.readFloat32Array(4),
        radii: payload.readFloat32Array(4),
      };
    case OP_PAINT_DRAW_SHADOW:
      payload.expectLength(STREAM, opcode, 68);
      return {
        type: 'DrawShadow',
        bounds: payload.readFloat32Array(4),
        radii: payload.readFloat32Array(4),
        offset: payload.readFloat32Array(2),
        sigma: payload.readFloat32(),
        spread: payload.readFloat32(),
        color: payload.readFloat32Array(4),
        inset: payload.readUint32() !== 0,
      };
    case OP_PAINT_DRAW_UNDERLINE:
      payload.expectLength(STREAM, opcode, 40);
      return {
        type: 'DrawUnderline',
        bounds: payload.readFloat32Array(4),
        color: payload.readFloat32Array(4),
        thickness: payload.readFloat32(),
        wavy: payload.readUint32() !== 0,
      };
    default:
      return null;
  }
}

/** Clip, layer, and transform scopes. Returns `null` for other opcodes. */
function decodePaintScopeOperation(opcode, payload) {
  switch (opcode) {
    case OP_PAINT_PUSH_CLIP:
      payload.expectLength(STREAM, opcode, 32);
      return {
        type: 'PushClip',
        bounds: payload.readFloat32Array(4),
        radii: payload.readFloat32Array(4),
      };
    case OP_PAINT_POP_CLIP:
      payload.expectLength(STREAM, opcode, 0);
      return { type: 'PopClip' };
    case OP_PAINT_PUSH_LAYER:
      payload.expectLength(STREAM, opcode, 40);
      return {
        type: 'PushLayer',
        opacity: payload.readFloat32(),
        bounds: payload.readFloat32Array(4),
        radii: payload.readFloat32Array(4),
        blurSigma: payload.readFloat32(),
      };
    case OP_PAINT_POP_LAYER:
      payload.expectLength(STREAM, opcode, 0);
      return { type: 'PopLayer' };
    case OP_PAINT_PUSH_TRANSFORM:
      payload.expectLength(STREAM, opcode, 20);
      return {
        type: 'PushTransform',
        scale: payload.readFloat32(),
        tx: payload.readFloat32(),
        ty: payload.readFloat32(),
        pivotX: payload.readFloat32(),
        pivotY: payload.readFloat32(),
      };
    case OP_PAINT_POP_TRANSFORM:
      payload.expectLength(STREAM, opcode, 0);
      return { type: 'PopTransform' };
    default:
      return null;
  }
}

/** Glyph spans and native text fields. Returns `null` for other opcodes. */
function decodePaintTextOperation(opcode, payload) {
  switch (opcode) {
    case OP_PAINT_DRAW_GLYPH_SPAN: {
      const x = payload.readFloat32();
      const y = payload.readFloat32();
      const fontId = payload.readUint32();
      const size = payload.readFloat32();
      const colorRgba8 = payload.readUint32();
      const spanFlags = payload.readUint32();
      const text = payload.readString(STREAM, opcode);
      const advanceCount = payload.readUint32();
      if (advanceCount > Math.floor(payload.remaining / 4)) {
        throw new CodecError(
          'UNEXPECTED_EOF',
          `DrawGlyphSpan advance count ${advanceCount} exceeds remaining ${payload.remaining} bytes`,
          { needed: advanceCount * 4, remaining: payload.remaining }
        );
      }
      const advances = payload.readFloat32Array(advanceCount);
      payload.expectEmpty(STREAM, opcode);
      return {
        type: 'DrawGlyphSpan',
        x,
        y,
        fontId,
        size,
        colorRgba8,
        spanFlags,
        text,
        advances,
      };
    }
    case OP_PAINT_PLACE_TEXT_FIELD: {
      const fieldId = payload.readUint64();
      const bounds = payload.readFloat32Array(4);
      const fieldFlags = payload.readUint32();
      const selectionStart = payload.readUint32();
      const selectionEnd = payload.readUint32();
      const fontSize = payload.readFloat32();
      const textColorRgba8 = payload.readUint32();
      const text = payload.readString(STREAM, opcode);
      payload.expectEmpty(STREAM, opcode);
      return {
        type: 'PlaceTextField',
        fieldId,
        bounds,
        fieldFlags,
        selStart: selectionStart,
        selEnd: selectionEnd,
        fontSize,
        textColorRgba8,
        text,
      };
    }
    default:
      return null;
  }
}

/** Vector paths and bitmaps. Returns `null` for other opcodes. */
function decodePaintAssetOperation(opcode, payload) {
  switch (opcode) {
    case OP_PAINT_DEFINE_PATH: {
      const pathId = payload.readUint32();
      const fillRule = payload.readUint32();
      const viewbox = payload.readFloat32Array(4);
      const svg = payload.readString(STREAM, opcode);
      payload.expectEmpty(STREAM, opcode);
      return { type: 'DefinePath', pathId, fillRule, viewbox, svg };
    }
    case OP_PAINT_DRAW_PATH:
      payload.expectLength(STREAM, opcode, 32);
      return {
        type: 'DrawPath',
        pathId: payload.readUint32(),
        bounds: payload.readFloat32Array(4),
        isStroke: payload.readUint32() !== 0,
        strokeWidth: payload.readFloat32(),
        colorRgba8: payload.readUint32(),
      };
    case OP_PAINT_DRAW_IMAGE:
      payload.expectLength(STREAM, opcode, 60);
      return {
        type: 'DrawImage',
        bitmapId: payload.readUint32(),
        src: payload.readFloat32Array(4),
        dst: payload.readFloat32Array(4),
        radii: payload.readFloat32Array(4),
        tintRgba8: payload.readUint32(),
        nearest: payload.readUint32() !== 0,
      };
    case OP_PAINT_RELEASE_BITMAP:
      payload.expectLength(STREAM, opcode, 4);
      return { type: 'ReleaseBitmap', bitmapId: payload.readUint32() };
    default:
      return null;
  }
}

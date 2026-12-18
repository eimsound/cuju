// `A11yDiffOp` stream codec.

import {
  OP_A11Y_SET_ROOT,
  OP_A11Y_UPSERT_NODE,
  OP_A11Y_REMOVE_NODE,
  OP_A11Y_SET_FOCUS,
} from './constants.js';
import { CodecError, asUint8Array, ByteWriter, StreamReader } from './bytes.js';

/**
 * Encodes an array of `A11yDiffOp` objects into a framed byte buffer.
 * @param {readonly object[]} operations
 * @returns {Uint8Array}
 */
export function encodeA11yDiff(operations) {
  const writer = new ByteWriter(Math.max(64, operations.length * 48));
  for (const operation of operations) {
    switch (operation.type) {
      case 'SetRoot':
        writer.writeRecord(OP_A11Y_SET_ROOT, 0, (payload) => {
          payload.writeUint64(operation.rootId);
          payload.writeUint64(operation.focusId ?? 0n);
        });
        break;
      case 'UpsertNode':
        writer.writeRecord(OP_A11Y_UPSERT_NODE, 0, (payload) => {
          payload.writeUint64(operation.nodeId);
          payload.writeUint64(operation.parentId ?? 0n);
          payload.writeUint32(operation.role ?? 0);
          payload.writeUint32(operation.flags ?? 0);
          payload.writeFloat32Array(operation.bounds, 4);
          const children = operation.children ?? [];
          payload.writeUint32(children.length);
          for (let i = 0; i < children.length; i++) {
            payload.writeUint64(children[i]);
          }
          payload.writeString(operation.label ?? '');
          payload.writeString(operation.value ?? '');
        });
        break;
      case 'RemoveNode':
        writer.writeRecord(OP_A11Y_REMOVE_NODE, 0, (payload) => payload.writeUint64(operation.nodeId));
        break;
      case 'SetFocus':
        writer.writeRecord(OP_A11Y_SET_FOCUS, 0, (payload) => payload.writeUint64(operation.nodeId));
        break;
      default:
        throw new CodecError('UNKNOWN_OPCODE', `Unknown A11yDiffOp type: ${String(operation.type)}`, {
          stream: 'A11yDiffOp',
          type: operation.type,
        });
    }
  }
  return writer.finish();
}

/**
 * Decodes a framed `A11yDiffOp` stream.
 * @param {Uint8Array | ArrayBuffer} input
 */
export function decodeA11yDiff(input) {
  const STREAM = 'A11yDiffOp';
  const reader = new StreamReader(asUint8Array(input));
  const operations = [];
  let record;
  while ((record = reader.nextRecord()) !== null) {
    const { opcode, payload } = record;
    switch (opcode) {
      case OP_A11Y_SET_ROOT:
        payload.expectLength(STREAM, opcode, 16);
        operations.push({
          type: 'SetRoot',
          rootId: payload.readUint64(),
          focusId: payload.readUint64(),
        });
        break;
      case OP_A11Y_UPSERT_NODE: {
        const nodeId = payload.readUint64();
        const parentId = payload.readUint64();
        const role = payload.readUint32();
        const flags = payload.readUint32();
        const bounds = payload.readFloat32Array(4);
        const childCount = payload.readUint32();
        if (childCount > Math.floor(payload.remaining / 8)) {
          throw new CodecError(
            'UNEXPECTED_EOF',
            `A11y UpsertNode childCount ${childCount} exceeds remaining ${payload.remaining} bytes`,
            { needed: childCount * 8, remaining: payload.remaining }
          );
        }
        const children = new Array(childCount);
        for (let i = 0; i < childCount; i++) {
          children[i] = payload.readUint64();
        }
        const label = payload.readString(STREAM, opcode);
        const value = payload.readString(STREAM, opcode);
        payload.expectEmpty(STREAM, opcode);
        operations.push({
          type: 'UpsertNode',
          nodeId,
          parentId,
          role,
          flags,
          bounds,
          children,
          label,
          value,
        });
        break;
      }
      case OP_A11Y_REMOVE_NODE:
        payload.expectLength(STREAM, opcode, 8);
        operations.push({ type: 'RemoveNode', nodeId: payload.readUint64() });
        break;
      case OP_A11Y_SET_FOCUS:
        payload.expectLength(STREAM, opcode, 8);
        operations.push({ type: 'SetFocus', nodeId: payload.readUint64() });
        break;
      default:
        throw new CodecError('UNKNOWN_OPCODE', `Unknown ${STREAM} opcode: ${opcode}`, {
          stream: STREAM,
          opcode,
        });
    }
  }
  return operations;
}

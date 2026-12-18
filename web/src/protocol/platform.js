// `PlatformCmd` stream codec (op 1..=13).

import {
  OP_PLAT_SET_CURSOR,
  OP_PLAT_SET_TITLE,
  OP_PLAT_SET_CLIPBOARD,
  OP_PLAT_REQUEST_CLIPBOARD,
  OP_PLAT_SET_IME_ENABLED,
  OP_PLAT_OPEN_POPUP,
  OP_PLAT_CLOSE_POPUP,
  OP_PLAT_WINDOW_ACTION,
  OP_PLAT_OPEN_FILE_DIALOG,
  OP_PLAT_REQUEST_IMAGE_DECODE,
  OP_PLAT_SET_WINDOW_MATERIAL,
  OP_PLAT_SET_FONT_CONFIG,
  OP_PLAT_RELEASE_BITMAP,
} from './constants.js';
import { CodecError, asUint8Array, ByteWriter, StreamReader } from './bytes.js';

/**
 * Encodes an array of `PlatformCmd` objects into a framed byte buffer.
 * @param {readonly object[]} commands
 * @returns {Uint8Array}
 */
export function encodePlatformCmds(commands) {
  const writer = new ByteWriter(Math.max(64, commands.length * 24));
  for (const command of commands) {
    switch (command.type) {
      case 'SetCursor':
        writer.writeRecord(OP_PLAT_SET_CURSOR, 0, (payload) => payload.writeUint32(command.shape));
        break;
      case 'SetTitle':
        writer.writeRecord(OP_PLAT_SET_TITLE, 0, (payload) => payload.writeString(command.title ?? ''));
        break;
      case 'SetClipboard':
        writer.writeRecord(OP_PLAT_SET_CLIPBOARD, 0, (payload) => payload.writeString(command.text ?? ''));
        break;
      case 'RequestClipboard':
        writer.writeRecord(OP_PLAT_REQUEST_CLIPBOARD, 0, () => {});
        break;
      case 'SetImeEnabled':
        writer.writeRecord(OP_PLAT_SET_IME_ENABLED, 0, (payload) => {
          payload.writeUint32(command.enabled ? 1 : 0);
          payload.writeFloat32(command.x ?? 0);
          payload.writeFloat32(command.y ?? 0);
          payload.writeFloat32(command.width ?? 0);
          payload.writeFloat32(command.height ?? 0);
        });
        break;
      case 'OpenPopup':
        writer.writeRecord(OP_PLAT_OPEN_POPUP, 0, (payload) => {
          payload.writeUint64(command.popupId);
          payload.writeFloat32Array(command.anchor, 4);
          payload.writeFloat32(command.width);
          payload.writeFloat32(command.height);
          payload.writeUint32(command.placement ?? 0);
        });
        break;
      case 'ClosePopup':
        writer.writeRecord(OP_PLAT_CLOSE_POPUP, 0, (payload) => payload.writeUint64(command.popupId));
        break;
      case 'WindowAction':
        writer.writeRecord(OP_PLAT_WINDOW_ACTION, 0, (payload) => {
          payload.writeUint32(command.action);
          payload.writeUint8(command.edgeFlags ?? 0);
        });
        break;
      case 'OpenFileDialog':
        writer.writeRecord(OP_PLAT_OPEN_FILE_DIALOG, 0, (payload) => {
          payload.writeUint32(command.reqId);
          payload.writeUint32(command.mode);
          payload.writeString(command.title ?? '');
        });
        break;
      case 'RequestImageDecode':
        writer.writeRecord(OP_PLAT_REQUEST_IMAGE_DECODE, 0, (payload) => {
          payload.writeUint32(command.reqId);
          payload.writeUint32(command.kind);
          payload.writeUint32(command.widthPx);
          payload.writeUint32(command.heightPx);
          payload.writePrefixedBytes(command.data);
        });
        break;
      case 'SetWindowMaterial':
        writer.writeRecord(OP_PLAT_SET_WINDOW_MATERIAL, 0, (payload) => {
          payload.writeUint32(command.material);
          payload.writeFloat32(command.blurRadius);
        });
        break;
      case 'SetFontConfig':
        writer.writeRecord(OP_PLAT_SET_FONT_CONFIG, 0, (payload) => {
          payload.writeString(command.family ?? '');
          payload.writeString(command.monoFamily ?? '');
        });
        break;
      case 'ReleaseBitmap':
        writer.writeRecord(OP_PLAT_RELEASE_BITMAP, 0, (payload) => payload.writeUint32(command.bitmapId));
        break;
      default:
        throw new CodecError('UNKNOWN_OPCODE', `Unknown PlatformCmd type: ${String(command.type)}`, {
          stream: 'PlatformCmd',
          type: command.type,
        });
    }
  }
  return writer.finish();
}

/**
 * Decodes a framed `PlatformCmd` stream.
 * @param {Uint8Array | ArrayBuffer} input
 */
export function decodePlatformCmds(input) {
  const STREAM = 'PlatformCmd';
  const reader = new StreamReader(asUint8Array(input));
  const commands = [];
  let record;
  while ((record = reader.nextRecord()) !== null) {
    const { opcode, payload } = record;
    switch (opcode) {
      case OP_PLAT_SET_CURSOR:
        payload.expectLength(STREAM, opcode, 4);
        commands.push({ type: 'SetCursor', shape: payload.readUint32() });
        break;
      case OP_PLAT_SET_TITLE: {
        const title = payload.readString(STREAM, opcode);
        payload.expectEmpty(STREAM, opcode);
        commands.push({ type: 'SetTitle', title });
        break;
      }
      case OP_PLAT_SET_CLIPBOARD: {
        const text = payload.readString(STREAM, opcode);
        payload.expectEmpty(STREAM, opcode);
        commands.push({ type: 'SetClipboard', text });
        break;
      }
      case OP_PLAT_REQUEST_CLIPBOARD:
        payload.expectLength(STREAM, opcode, 0);
        commands.push({ type: 'RequestClipboard' });
        break;
      case OP_PLAT_SET_IME_ENABLED:
        payload.expectLength(STREAM, opcode, 20);
        commands.push({
          type: 'SetImeEnabled',
          enabled: payload.readUint32() !== 0,
          x: payload.readFloat32(),
          y: payload.readFloat32(),
          width: payload.readFloat32(),
          height: payload.readFloat32(),
        });
        break;
      case OP_PLAT_OPEN_POPUP:
        payload.expectLength(STREAM, opcode, 36);
        commands.push({
          type: 'OpenPopup',
          popupId: payload.readUint64(),
          anchor: payload.readFloat32Array(4),
          width: payload.readFloat32(),
          height: payload.readFloat32(),
          placement: payload.readUint32(),
        });
        break;
      case OP_PLAT_CLOSE_POPUP:
        payload.expectLength(STREAM, opcode, 8);
        commands.push({ type: 'ClosePopup', popupId: payload.readUint64() });
        break;
      case OP_PLAT_WINDOW_ACTION:
        payload.expectLength(STREAM, opcode, 5);
        commands.push({
          type: 'WindowAction',
          action: payload.readUint32(),
          edgeFlags: payload.readUint8(),
        });
        break;
      case OP_PLAT_OPEN_FILE_DIALOG: {
        const requestId = payload.readUint32();
        const mode = payload.readUint32();
        const title = payload.readString(STREAM, opcode);
        payload.expectEmpty(STREAM, opcode);
        commands.push({ type: 'OpenFileDialog', reqId: requestId, mode, title });
        break;
      }
      case OP_PLAT_REQUEST_IMAGE_DECODE: {
        const requestId = payload.readUint32();
        const kind = payload.readUint32();
        const widthPixels = payload.readUint32();
        const heightPixels = payload.readUint32();
        const data = payload.readPrefixedBytes();
        payload.expectEmpty(STREAM, opcode);
        commands.push({
          type: 'RequestImageDecode',
          reqId: requestId,
          kind,
          widthPx: widthPixels,
          heightPx: heightPixels,
          data,
        });
        break;
      }
      case OP_PLAT_SET_WINDOW_MATERIAL:
        payload.expectLength(STREAM, opcode, 8);
        commands.push({
          type: 'SetWindowMaterial',
          material: payload.readUint32(),
          blurRadius: payload.readFloat32(),
        });
        break;
      case OP_PLAT_SET_FONT_CONFIG: {
        const family = payload.readString(STREAM, opcode);
        const monospaceFamily = payload.readString(STREAM, opcode);
        payload.expectEmpty(STREAM, opcode);
        commands.push({ type: 'SetFontConfig', family, monoFamily: monospaceFamily });
        break;
      }
      case OP_PLAT_RELEASE_BITMAP:
        payload.expectLength(STREAM, opcode, 4);
        commands.push({ type: 'ReleaseBitmap', bitmapId: payload.readUint32() });
        break;
      default:
        throw new CodecError('UNKNOWN_OPCODE', `Unknown ${STREAM} opcode: ${opcode}`, {
          stream: STREAM,
          opcode,
        });
    }
  }
  return commands;
}

// CJEF `EffectCmd` & `EffectEvent` batch codecs (16B header + framed records).

import {
  EFFECT_WIRE_MAGIC,
  EFFECT_WIRE_VERSION,
  EFFECT_BATCH_CMD,
  EFFECT_BATCH_EVENT,
  EFFECT_WIRE_HEADER_BYTES,
  EFFECT_MIN_RECORD_BYTES,
  EFFECT_MAX_BATCH_ITEMS,
  EFFECT_OP_DELAY,
  EFFECT_OP_HTTP_REQUEST,
  EFFECT_OP_READ_FILE,
  EFFECT_OP_WRITE_FILE,
  EFFECT_OP_OPEN_URL,
  EFFECT_OP_STORAGE_GET,
  EFFECT_OP_STORAGE_SET,
  EFFECT_OP_STORAGE_REMOVE,
  EFFECT_OP_CANCEL_TASK,
  EFFECT_OP_OPEN_WINDOW,
  EFFECT_OP_CLOSE_WINDOW,
  EFFECT_OP_NOTIFICATION,
  EFFECT_EVT_OP_TIMER_FIRED,
  EFFECT_EVT_OP_HTTP_RESPONSE,
  EFFECT_EVT_OP_FILE_DATA,
  EFFECT_EVT_OP_STORAGE_VALUE,
  EFFECT_EVT_OP_TASK_OK,
  EFFECT_EVT_OP_TASK_ERROR,
  EFFECT_EVT_OP_FILES_DROPPED,
  EFFECT_EVT_OP_URL_NAVIGATED,
  EFFECT_EVT_OP_NOTIFICATION,
  NOTIFICATION_WIRE_MAGIC,
  NOTIFICATION_WIRE_VERSION,
  NOTIFICATION_MAX_ACTIONS,
  NOTIFICATION_CMD_POST,
  NOTIFICATION_CMD_WITHDRAW,
  NOTIFICATION_URGENCY_LOW,
  NOTIFICATION_URGENCY_NORMAL,
  NOTIFICATION_URGENCY_CRITICAL,
} from './constants.js';
import { CodecError, asUint8Array, ByteWriter, PayloadReader, StreamReader } from './bytes.js';

function readEffectBatchHeader(bytes, expectedBatchTag, stream) {
  if (bytes.byteLength < EFFECT_WIRE_HEADER_BYTES) {
    throw new CodecError(
      'UNEXPECTED_EOF',
      `${stream} header requires ${EFFECT_WIRE_HEADER_BYTES} bytes, had ${bytes.byteLength}`,
      { needed: EFFECT_WIRE_HEADER_BYTES, remaining: bytes.byteLength }
    );
  }
  const dataView = new DataView(bytes.buffer, bytes.byteOffset, EFFECT_WIRE_HEADER_BYTES);
  const magic = dataView.getUint32(0, true);
  const version = dataView.getUint32(4, true);
  const batchTag = dataView.getUint32(8, true);
  const count = dataView.getUint32(12, true);

  if (magic !== EFFECT_WIRE_MAGIC) {
    throw new CodecError(
      'INVALID_MAGIC',
      `Invalid ${stream} magic: expected 0x${EFFECT_WIRE_MAGIC.toString(16)}, got 0x${magic.toString(16)}`,
      { expected: EFFECT_WIRE_MAGIC, actual: magic }
    );
  }
  if (version !== EFFECT_WIRE_VERSION) {
    throw new CodecError(
      'UNSUPPORTED_VERSION',
      `Unsupported ${stream} version: expected ${EFFECT_WIRE_VERSION}, got ${version}`,
      { expected: EFFECT_WIRE_VERSION, actual: version }
    );
  }
  if (batchTag !== expectedBatchTag) {
    throw new CodecError(
      'INVALID_BATCH_TAG',
      `Invalid ${stream} batch tag: expected ${expectedBatchTag}, got ${batchTag}`,
      { expected: expectedBatchTag, actual: batchTag }
    );
  }
  if (count > EFFECT_MAX_BATCH_ITEMS) {
    throw new CodecError(
      'BATCH_TOO_LARGE',
      `${stream} batch count ${count} exceeds max ${EFFECT_MAX_BATCH_ITEMS}`,
      { count, max: EFFECT_MAX_BATCH_ITEMS }
    );
  }
  const remaining = bytes.byteLength - EFFECT_WIRE_HEADER_BYTES;
  if (count > Math.floor(remaining / EFFECT_MIN_RECORD_BYTES)) {
    throw new CodecError(
      'UNEXPECTED_EOF',
      `${stream} declared ${count} items requiring at least ${count * EFFECT_MIN_RECORD_BYTES} bytes, had ${remaining}`,
      { needed: count * EFFECT_MIN_RECORD_BYTES, remaining }
    );
  }
  return { count, reader: new StreamReader(bytes, EFFECT_WIRE_HEADER_BYTES) };
}

/**
 * Encodes an array of `EffectCmd` objects into a `CJEF` binary batch.
 * @param {readonly object[]} commands
 * @returns {Uint8Array}
 */
export function encodeEffectBatch(commands) {
  const writer = new ByteWriter(EFFECT_WIRE_HEADER_BYTES + commands.length * 32);
  writer.writeUint32(EFFECT_WIRE_MAGIC);
  writer.writeUint32(EFFECT_WIRE_VERSION);
  writer.writeUint32(EFFECT_BATCH_CMD);
  writer.writeUint32(commands.length);

  for (const command of commands) {
    switch (command.type) {
      case 'Delay':
        writer.writeRecord(EFFECT_OP_DELAY, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeUint64(command.delayMs);
        });
        break;
      case 'HttpRequest':
        writer.writeRecord(EFFECT_OP_HTTP_REQUEST, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeString(command.method ?? 'GET');
          payload.writeString(command.url ?? '');
          payload.writeString(command.headers ?? '');
          payload.writePrefixedBytes(command.body ?? new Uint8Array(0));
        });
        break;
      case 'ReadFile':
        writer.writeRecord(EFFECT_OP_READ_FILE, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeString(command.path ?? '');
        });
        break;
      case 'WriteFile':
        writer.writeRecord(EFFECT_OP_WRITE_FILE, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeString(command.path ?? '');
          payload.writePrefixedBytes(command.data ?? new Uint8Array(0));
        });
        break;
      case 'OpenUrl':
        writer.writeRecord(EFFECT_OP_OPEN_URL, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeString(command.url ?? '');
        });
        break;
      case 'StorageGet':
        writer.writeRecord(EFFECT_OP_STORAGE_GET, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeString(command.key ?? '');
        });
        break;
      case 'StorageSet':
        writer.writeRecord(EFFECT_OP_STORAGE_SET, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeString(command.key ?? '');
          payload.writePrefixedBytes(command.value ?? new Uint8Array(0));
        });
        break;
      case 'StorageRemove':
        writer.writeRecord(EFFECT_OP_STORAGE_REMOVE, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeString(command.key ?? '');
        });
        break;
      case 'CancelTask':
        writer.writeRecord(EFFECT_OP_CANCEL_TASK, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeUint64(command.targetTaskId);
        });
        break;
      case 'OpenWindow':
        writer.writeRecord(EFFECT_OP_OPEN_WINDOW, command.modal ? 1 : 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeUint64(command.windowId);
          payload.writeUint64(command.parentWindowId ?? 0n);
          payload.writeUint32(command.widthPx);
          payload.writeUint32(command.heightPx);
          payload.writeString(command.title ?? '');
        });
        break;
      case 'CloseWindow':
        writer.writeRecord(EFFECT_OP_CLOSE_WINDOW, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writeUint64(command.windowId);
        });
        break;
      case 'Notification':
        writer.writeRecord(EFFECT_OP_NOTIFICATION, 0, (payload) => {
          payload.writeUint64(command.taskId);
          payload.writePrefixedBytes(command.payload ?? new Uint8Array(0));
        });
        break;
      default:
        throw new CodecError('UNKNOWN_OPCODE', `Unknown EffectCmd type: ${String(command.type)}`, {
          stream: 'EffectCmd',
          type: command.type,
        });
    }
  }
  return writer.finish();
}

/** Decodes the opcode-specific fields of one `EffectCmd` record (`taskId` already consumed). */
function decodeEffectCommand(opcode, flags, taskId, payload, stream) {
  switch (opcode) {
    case EFFECT_OP_DELAY:
      return { type: 'Delay', taskId, delayMs: payload.readUint64() };
    case EFFECT_OP_HTTP_REQUEST:
      return {
        type: 'HttpRequest',
        taskId,
        method: payload.readString(stream, opcode),
        url: payload.readString(stream, opcode),
        headers: payload.readString(stream, opcode),
        body: payload.readPrefixedBytes(),
      };
    case EFFECT_OP_READ_FILE:
      return { type: 'ReadFile', taskId, path: payload.readString(stream, opcode) };
    case EFFECT_OP_WRITE_FILE:
      return {
        type: 'WriteFile',
        taskId,
        path: payload.readString(stream, opcode),
        data: payload.readPrefixedBytes(),
      };
    case EFFECT_OP_OPEN_URL:
      return { type: 'OpenUrl', taskId, url: payload.readString(stream, opcode) };
    case EFFECT_OP_STORAGE_GET:
      return { type: 'StorageGet', taskId, key: payload.readString(stream, opcode) };
    case EFFECT_OP_STORAGE_SET:
      return {
        type: 'StorageSet',
        taskId,
        key: payload.readString(stream, opcode),
        value: payload.readPrefixedBytes(),
      };
    case EFFECT_OP_STORAGE_REMOVE:
      return { type: 'StorageRemove', taskId, key: payload.readString(stream, opcode) };
    case EFFECT_OP_CANCEL_TASK:
      return { type: 'CancelTask', taskId, targetTaskId: payload.readUint64() };
    case EFFECT_OP_OPEN_WINDOW:
      return {
        type: 'OpenWindow',
        taskId,
        windowId: payload.readUint64(),
        parentWindowId: payload.readUint64(),
        widthPx: payload.readUint32(),
        heightPx: payload.readUint32(),
        modal: (flags & 1) !== 0,
        title: payload.readString(stream, opcode),
      };
    case EFFECT_OP_CLOSE_WINDOW:
      return { type: 'CloseWindow', taskId, windowId: payload.readUint64() };
    case EFFECT_OP_NOTIFICATION:
      return { type: 'Notification', taskId, payload: payload.readPrefixedBytes() };
    default:
      throw new CodecError('UNKNOWN_OPCODE', `Unknown ${stream} opcode: ${opcode}`, {
        stream,
        opcode,
      });
  }
}

/**
 * Decodes a `CJEF` binary `EffectCmd` batch.
 * @param {Uint8Array | ArrayBuffer} input
 */
export function decodeEffectBatch(input) {
  const STREAM = 'EffectCmd';
  const bytes = asUint8Array(input);
  const { count, reader } = readEffectBatchHeader(bytes, EFFECT_BATCH_CMD, STREAM);
  const commands = new Array(count);

  for (let i = 0; i < count; i++) {
    const record = reader.nextRecord();
    if (record === null) {
      throw new CodecError(
        'UNEXPECTED_EOF',
        `${STREAM} ended after ${i} of ${count} records`,
        { needed: 1, remaining: 0 }
      );
    }
    const { opcode, flags, payload } = record;
    if (opcode < EFFECT_OP_DELAY || opcode > EFFECT_OP_NOTIFICATION) {
      throw new CodecError('UNKNOWN_OPCODE', `Unknown ${STREAM} opcode: ${opcode}`, {
        stream: STREAM,
        opcode,
      });
    }
    const taskId = payload.readUint64();
    const command = decodeEffectCommand(opcode, flags, taskId, payload, STREAM);
    payload.expectEmpty(STREAM, opcode);
    commands[i] = command;
  }

  if (reader.remaining !== 0) {
    throw new CodecError(
      'TRAILING_BYTES',
      `Unexpected ${reader.remaining} trailing bytes at end of ${STREAM} batch`,
      { count: reader.remaining }
    );
  }
  return commands;
}

/**
 * Encodes an array of `EffectEvent` objects into a `CJEF` binary batch.
 * @param {readonly object[]} events
 * @returns {Uint8Array}
 */
export function encodeEffectEventBatch(events) {
  const writer = new ByteWriter(EFFECT_WIRE_HEADER_BYTES + events.length * 32);
  writer.writeUint32(EFFECT_WIRE_MAGIC);
  writer.writeUint32(EFFECT_WIRE_VERSION);
  writer.writeUint32(EFFECT_BATCH_EVENT);
  writer.writeUint32(events.length);

  for (const event of events) {
    switch (event.type) {
      case 'TimerFired':
        writer.writeRecord(EFFECT_EVT_OP_TIMER_FIRED, 0, (payload) => {
          payload.writeUint64(event.taskId);
        });
        break;
      case 'HttpResponse':
        writer.writeRecord(EFFECT_EVT_OP_HTTP_RESPONSE, 0, (payload) => {
          payload.writeUint64(event.taskId);
          payload.writeUint32(event.statusCode);
          payload.writePrefixedBytes(event.body ?? new Uint8Array(0));
        });
        break;
      case 'FileData':
        writer.writeRecord(EFFECT_EVT_OP_FILE_DATA, 0, (payload) => {
          payload.writeUint64(event.taskId);
          payload.writePrefixedBytes(event.data ?? new Uint8Array(0));
        });
        break;
      case 'StorageValue':
        writer.writeRecord(EFFECT_EVT_OP_STORAGE_VALUE, event.found ? 1 : 0, (payload) => {
          payload.writeUint64(event.taskId);
          payload.writeString(event.key ?? '');
          payload.writePrefixedBytes(event.value ?? new Uint8Array(0));
        });
        break;
      case 'TaskOk':
        writer.writeRecord(EFFECT_EVT_OP_TASK_OK, 0, (payload) => {
          payload.writeUint64(event.taskId);
        });
        break;
      case 'TaskError':
        writer.writeRecord(EFFECT_EVT_OP_TASK_ERROR, 0, (payload) => {
          payload.writeUint64(event.taskId);
          payload.writeUint32(event.errorCode ?? 0);
          payload.writeString(event.message ?? '');
        });
        break;
      case 'FilesDropped':
        writer.writeRecord(EFFECT_EVT_OP_FILES_DROPPED, 0, (payload) => {
          payload.writeUint64(event.taskId ?? 0n);
          payload.writeString(event.paths ?? '');
        });
        break;
      case 'UrlNavigated':
        writer.writeRecord(EFFECT_EVT_OP_URL_NAVIGATED, 0, (payload) => {
          payload.writeUint64(event.taskId ?? 0n);
          payload.writeString(event.urlPath ?? '');
        });
        break;
      case 'Notification':
        writer.writeRecord(EFFECT_EVT_OP_NOTIFICATION, event.interactive ? 1 : 0, (payload) => {
          payload.writeUint64(event.taskId);
          payload.writeUint32(event.change);
          payload.writeString(event.actionId ?? '');
        });
        break;
      default:
        throw new CodecError('UNKNOWN_OPCODE', `Unknown EffectEvent type: ${String(event.type)}`, {
          stream: 'EffectEvent',
          type: event.type,
        });
    }
  }
  return writer.finish();
}

/**
 * Decodes a `CJEF` binary `EffectEvent` batch.
 * @param {Uint8Array | ArrayBuffer} input
 */
export function decodeEffectEventBatch(input) {
  const STREAM = 'EffectEvent';
  const bytes = asUint8Array(input);
  const { count, reader } = readEffectBatchHeader(bytes, EFFECT_BATCH_EVENT, STREAM);
  const events = new Array(count);

  for (let i = 0; i < count; i++) {
    const record = reader.nextRecord();
    if (record === null) {
      throw new CodecError(
        'UNEXPECTED_EOF',
        `${STREAM} ended after ${i} of ${count} records`,
        { needed: 1, remaining: 0 }
      );
    }
    const { opcode, flags, payload } = record;
    if (opcode < EFFECT_EVT_OP_TIMER_FIRED || opcode > EFFECT_EVT_OP_NOTIFICATION) {
      throw new CodecError('UNKNOWN_OPCODE', `Unknown ${STREAM} opcode: ${opcode}`, {
        stream: STREAM,
        opcode,
      });
    }
    const taskId = payload.readUint64();
    let event;
    switch (opcode) {
      case EFFECT_EVT_OP_TIMER_FIRED:
        event = { type: 'TimerFired', taskId };
        break;
      case EFFECT_EVT_OP_HTTP_RESPONSE:
        event = {
          type: 'HttpResponse',
          taskId,
          statusCode: payload.readUint32(),
          body: payload.readPrefixedBytes(),
        };
        break;
      case EFFECT_EVT_OP_FILE_DATA:
        event = { type: 'FileData', taskId, data: payload.readPrefixedBytes() };
        break;
      case EFFECT_EVT_OP_STORAGE_VALUE:
        event = {
          type: 'StorageValue',
          taskId,
          found: (flags & 1) !== 0,
          key: payload.readString(STREAM, opcode),
          value: payload.readPrefixedBytes(),
        };
        break;
      case EFFECT_EVT_OP_TASK_OK:
        event = { type: 'TaskOk', taskId };
        break;
      case EFFECT_EVT_OP_TASK_ERROR:
        event = {
          type: 'TaskError',
          taskId,
          errorCode: payload.readUint32(),
          message: payload.readString(STREAM, opcode),
        };
        break;
      case EFFECT_EVT_OP_FILES_DROPPED:
        event = { type: 'FilesDropped', taskId, paths: payload.readString(STREAM, opcode) };
        break;
      case EFFECT_EVT_OP_URL_NAVIGATED:
        event = { type: 'UrlNavigated', taskId, urlPath: payload.readString(STREAM, opcode) };
        break;
      case EFFECT_EVT_OP_NOTIFICATION:
        event = {
          type: 'Notification',
          taskId,
          change: payload.readUint32(),
          interactive: (flags & 1) !== 0,
          actionId: payload.readString(STREAM, opcode),
        };
        break;
      default:
        throw new CodecError('UNKNOWN_OPCODE', `Unknown ${STREAM} opcode: ${opcode}`, {
          stream: STREAM,
          opcode,
        });
    }
    payload.expectEmpty(STREAM, opcode);
    events[i] = event;
  }

  if (reader.remaining !== 0) {
    throw new CodecError(
      'TRAILING_BYTES',
      `Unexpected ${reader.remaining} trailing bytes at end of ${STREAM} batch`,
      { count: reader.remaining }
    );
  }
  return events;
}

/**
 * Encodes a `CJNT` system notification command payload for `EffectCmd::Notification`.
 * @param {object} command
 * @returns {Uint8Array}
 */
export function encodeNotificationCmd(command) {
  const writer = new ByteWriter(64);
  writer.writeUint32(NOTIFICATION_WIRE_MAGIC);
  writer.writeUint32(NOTIFICATION_WIRE_VERSION);
  const notificationId =
    typeof command.notificationId === 'bigint'
      ? command.notificationId
      : BigInt(command.notificationId ?? 0);

  if (command.type === 'Show') {
    const urgency = command.urgency ?? NOTIFICATION_URGENCY_NORMAL;
    if (
      urgency !== NOTIFICATION_URGENCY_LOW &&
      urgency !== NOTIFICATION_URGENCY_NORMAL &&
      urgency !== NOTIFICATION_URGENCY_CRITICAL
    ) {
      throw new CodecError('UNKNOWN_OPCODE', `Unknown SystemNotificationCmd urgency: ${urgency}`, {
        stream: 'SystemNotificationCmd',
        urgency,
      });
    }
    const actions = Array.isArray(command.actions) ? command.actions : [];
    if (actions.length > NOTIFICATION_MAX_ACTIONS) {
      throw new CodecError(
        'LENGTH_OVERFLOW',
        `SystemNotificationCmd action count ${actions.length} exceeds max ${NOTIFICATION_MAX_ACTIONS}`,
        { stream: 'SystemNotificationCmd', count: actions.length, max: NOTIFICATION_MAX_ACTIONS }
      );
    }
    writer.writeUint8(NOTIFICATION_CMD_POST);
    writer.writeUint64(notificationId);
    writer.writeUint8(urgency);
    writer.writeString(command.title ?? '');
    writer.writeString(command.body ?? '');
    writer.writeString(command.subtitle ?? '');
    writer.writeString(command.tag ?? '');
    writer.writeUint32(actions.length);
    for (let index = 0; index < actions.length; index++) {
      const action = actions[index];
      writer.writeString(action?.actionId ?? '');
      writer.writeString(action?.label ?? '');
    }
  } else if (command.type === 'Withdraw') {
    writer.writeUint8(NOTIFICATION_CMD_WITHDRAW);
    writer.writeUint64(notificationId);
  } else {
    throw new CodecError(
      'UNKNOWN_OPCODE',
      `Unknown SystemNotificationCmd type: ${String(command.type)}`,
      { stream: 'SystemNotificationCmd', type: command.type }
    );
  }
  return writer.finish();
}

/**
 * Decodes a `CJNT` system notification command payload from `EffectCmd::Notification`.
 * @param {Uint8Array | ArrayBuffer} input
 */
export function decodeNotificationCmd(input) {
  const STREAM = 'SystemNotificationCmd';
  const bytes = asUint8Array(input);
  const reader = new PayloadReader(bytes, 0, bytes.byteLength);

  const magic = reader.readUint32();
  if (magic !== NOTIFICATION_WIRE_MAGIC) {
    throw new CodecError(
      'INVALID_MAGIC',
      `Invalid ${STREAM} magic: expected 0x${NOTIFICATION_WIRE_MAGIC.toString(16)}, got 0x${magic.toString(16)}`,
      { expected: NOTIFICATION_WIRE_MAGIC, actual: magic }
    );
  }
  const version = reader.readUint32();
  if (version !== NOTIFICATION_WIRE_VERSION) {
    throw new CodecError(
      'UNSUPPORTED_VERSION',
      `Unsupported ${STREAM} version: expected ${NOTIFICATION_WIRE_VERSION}, got ${version}`,
      { expected: NOTIFICATION_WIRE_VERSION, actual: version }
    );
  }

  const kind = reader.readUint8();
  const notificationId = reader.readUint64();

  if (kind === NOTIFICATION_CMD_POST) {
    const urgency = reader.readUint8();
    if (
      urgency !== NOTIFICATION_URGENCY_LOW &&
      urgency !== NOTIFICATION_URGENCY_NORMAL &&
      urgency !== NOTIFICATION_URGENCY_CRITICAL
    ) {
      throw new CodecError('UNKNOWN_OPCODE', `Unknown ${STREAM} urgency: ${urgency}`, {
        stream: STREAM,
        opcode: kind,
        urgency,
      });
    }
    const title = reader.readString(STREAM, kind);
    const body = reader.readString(STREAM, kind);
    const subtitle = reader.readString(STREAM, kind);
    const tag = reader.readString(STREAM, kind);
    const actionCount = reader.readUint32();
    if (actionCount > NOTIFICATION_MAX_ACTIONS) {
      throw new CodecError(
        'LENGTH_OVERFLOW',
        `${STREAM} action count ${actionCount} exceeds max ${NOTIFICATION_MAX_ACTIONS}`,
        { stream: STREAM, count: actionCount, max: NOTIFICATION_MAX_ACTIONS }
      );
    }
    if (actionCount > Math.floor(reader.remaining / 8)) {
      throw new CodecError(
        'UNEXPECTED_EOF',
        `${STREAM} declared ${actionCount} actions requiring at least ${actionCount * 8} bytes, had ${reader.remaining}`,
        { needed: actionCount * 8, remaining: reader.remaining }
      );
    }
    const actions = new Array(actionCount);
    for (let index = 0; index < actionCount; index++) {
      actions[index] = {
        actionId: reader.readString(STREAM, kind),
        label: reader.readString(STREAM, kind),
      };
    }
    reader.expectEmpty(STREAM, kind);
    return {
      type: 'Show',
      notificationId,
      title,
      body,
      subtitle,
      tag,
      urgency,
      actions,
    };
  }

  if (kind === NOTIFICATION_CMD_WITHDRAW) {
    reader.expectEmpty(STREAM, kind);
    return {
      type: 'Withdraw',
      notificationId,
    };
  }

  throw new CodecError('UNKNOWN_OPCODE', `Unknown ${STREAM} opcode: ${kind}`, {
    stream: STREAM,
    opcode: kind,
  });
}

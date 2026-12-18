// Little-endian byte writer, bounds-checked payload/record readers, and the `CodecError` they throw.

import { RECORD_HEADER_BYTES } from './constants.js';

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder('utf-8', { fatal: true });

export class CodecError extends Error {
  /**
   * @param {string} code
   * @param {string} message
   * @param {Record<string, unknown>} [details]
   */
  constructor(code, message, details = {}) {
    super(message);
    this.name = 'CodecError';
    this.code = code;
    this.details = details;
  }
}

/**
 * Normalizes `Uint8Array` / `ArrayBuffer` inputs to a `Uint8Array` view.
 * @param {Uint8Array | ArrayBuffer} input
 * @returns {Uint8Array}
 */
export function asUint8Array(input) {
  if (input instanceof Uint8Array) {
    return input;
  }
  if (input instanceof ArrayBuffer) {
    return new Uint8Array(input);
  }
  if (ArrayBuffer.isView(input)) {
    return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
  }
  throw new CodecError('INVALID_INPUT', 'Expected Uint8Array or ArrayBuffer');
}

/** @param {number | bigint} value @returns {bigint} */
function toUnsigned64BigInt(value) {
  const bigIntValue = typeof value === 'bigint' ? value : BigInt(Math.trunc(value || 0));
  return BigInt.asUintN(64, bigIntValue);
}

export class ByteWriter {
  constructor(initialCapacity = 128) {
    this._buffer = new Uint8Array(initialCapacity);
    this._view = new DataView(this._buffer.buffer);
    this._length = 0;
  }

  _ensure(extraBytes) {
    const needed = this._length + extraBytes;
    if (needed <= this._buffer.length) {
      return;
    }
    let nextCapacity = this._buffer.length || 64;
    while (nextCapacity < needed) {
      nextCapacity *= 2;
    }
    const nextBuffer = new Uint8Array(nextCapacity);
    nextBuffer.set(this._buffer.subarray(0, this._length));
    this._buffer = nextBuffer;
    this._view = new DataView(this._buffer.buffer);
  }

  writeUint8(value) {
    this._ensure(1);
    this._buffer[this._length++] = value & 0xff;
  }

  writeUint32(value) {
    this._ensure(4);
    this._view.setUint32(this._length, value >>> 0, true);
    this._length += 4;
  }

  writeUint64(value) {
    this._ensure(8);
    this._view.setBigUint64(this._length, toUnsigned64BigInt(value), true);
    this._length += 8;
  }

  writeFloat32(value) {
    this._ensure(4);
    this._view.setFloat32(this._length, value, true);
    this._length += 4;
  }

  writeFloat32Array(values, expectedLength) {
    if (!values || values.length !== expectedLength) {
      throw new CodecError(
        'INVALID_PAYLOAD_LENGTH',
        `Expected float array of length ${expectedLength}, got ${values ? values.length : 0}`
      );
    }
    this._ensure(expectedLength * 4);
    for (let i = 0; i < expectedLength; i++) {
      this._view.setFloat32(this._length, values[i], true);
      this._length += 4;
    }
  }

  writePrefixedBytes(bytes) {
    const byteArray = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes || 0);
    this.writeUint32(byteArray.byteLength);
    this._ensure(byteArray.byteLength);
    this._buffer.set(byteArray, this._length);
    this._length += byteArray.byteLength;
  }

  writeString(text) {
    const encoded = utf8Encoder.encode(text ?? '');
    this.writePrefixedBytes(encoded);
  }

  writeRecord(opcode, flags, writePayload) {
    this._ensure(RECORD_HEADER_BYTES);
    const headerStart = this._length;
    this._buffer[headerStart] = opcode & 0xff;
    this._buffer[headerStart + 1] = flags & 0xff;
    this._length += RECORD_HEADER_BYTES;
    const payloadStart = this._length;
    writePayload(this);
    const payloadLength = this._length - payloadStart;
    this._view.setUint32(headerStart + 2, payloadLength >>> 0, true);
  }

  finish() {
    return this._buffer.slice(0, this._length);
  }
}

export class PayloadReader {
  /**
   * @param {Uint8Array} bytes
   * @param {number} start
   * @param {number} end
   */
  constructor(bytes, start, end) {
    this._bytes = bytes;
    this._view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    this._start = start;
    this._offset = start;
    this._end = end;
  }

  get length() {
    return this._end - this._start;
  }

  get remaining() {
    return this._end - this._offset;
  }

  expectLength(stream, opcode, expected) {
    if (this.length !== expected) {
      throw new CodecError(
        'INVALID_PAYLOAD_LENGTH',
        `Invalid payload length for ${stream} opcode ${opcode}: expected ${expected}, got ${this.length}`,
        { stream, opcode, expected, actual: this.length }
      );
    }
  }

  expectEmpty(stream, opcode) {
    if (this.remaining !== 0) {
      throw new CodecError(
        'INVALID_PAYLOAD_LENGTH',
        `Trailing payload bytes for ${stream} opcode ${opcode}: expected ${this._offset - this._start}, got ${this.length}`,
        { stream, opcode, expected: this._offset - this._start, actual: this.length }
      );
    }
  }

  _require(byteCount) {
    if (this.remaining < byteCount) {
      throw new CodecError(
        'UNEXPECTED_EOF',
        `Unexpected end of stream: needed ${byteCount} bytes, had ${this.remaining}`,
        { needed: byteCount, remaining: this.remaining }
      );
    }
  }

  readUint8() {
    this._require(1);
    return this._bytes[this._offset++];
  }

  readUint32() {
    this._require(4);
    const value = this._view.getUint32(this._offset, true);
    this._offset += 4;
    return value;
  }

  readUint64() {
    this._require(8);
    const value = this._view.getBigUint64(this._offset, true);
    this._offset += 8;
    return value;
  }

  readFloat32() {
    this._require(4);
    const value = this._view.getFloat32(this._offset, true);
    this._offset += 4;
    return value;
  }

  readFloat32Array(count) {
    this._require(count * 4);
    const values = new Array(count);
    for (let i = 0; i < count; i++) {
      values[i] = this._view.getFloat32(this._offset, true);
      this._offset += 4;
    }
    return values;
  }

  readPrefixedBytes() {
    const byteLength = this.readUint32();
    this._require(byteLength);
    const slice = this._bytes.slice(this._offset, this._offset + byteLength);
    this._offset += byteLength;
    return slice;
  }

  readString(stream, opcode) {
    const byteLength = this.readUint32();
    this._require(byteLength);
    const slice = this._bytes.subarray(this._offset, this._offset + byteLength);
    this._offset += byteLength;
    try {
      return utf8Decoder.decode(slice);
    } catch {
      throw new CodecError('INVALID_UTF8', `Invalid UTF-8 string in ${stream} opcode ${opcode}`, {
        stream,
        opcode,
      });
    }
  }
}

export class StreamReader {
  /** @param {Uint8Array} bytes @param {number} [offset=0] */
  constructor(bytes, offset = 0) {
    this._bytes = bytes;
    this._view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    this._offset = offset;
  }

  get remaining() {
    return this._bytes.byteLength - this._offset;
  }

  nextRecord() {
    const remainingBytes = this.remaining;
    if (remainingBytes === 0) {
      return null;
    }
    if (remainingBytes < RECORD_HEADER_BYTES) {
      throw new CodecError(
        'UNEXPECTED_EOF',
        `Unexpected end of record header: needed ${RECORD_HEADER_BYTES} bytes, had ${remainingBytes}`,
        { needed: RECORD_HEADER_BYTES, remaining: remainingBytes }
      );
    }
    const opcode = this._bytes[this._offset];
    const flags = this._bytes[this._offset + 1];
    const payloadLength = this._view.getUint32(this._offset + 2, true);
    this._offset += RECORD_HEADER_BYTES;

    const payloadRemaining = this.remaining;
    if (payloadRemaining < payloadLength) {
      throw new CodecError(
        'UNEXPECTED_EOF',
        `Unexpected end of record payload: needed ${payloadLength} bytes, had ${payloadRemaining}`,
        { needed: payloadLength, remaining: payloadRemaining }
      );
    }
    const payloadStart = this._offset;
    const payloadEnd = payloadStart + payloadLength;
    this._offset = payloadEnd;
    return { opcode, flags, payload: new PayloadReader(this._bytes, payloadStart, payloadEnd) };
  }
}

// Default `env.*` capability import stubs (io, clock, random) for `--caps=host` modules.

const textDecoder = new TextDecoder('utf-8');

function readUtf8(getMemory, pointer, length) {
  const memory = getMemory();
  if (!memory) return '';
  const byteCount = typeof length === 'bigint' ? Number(length) : length >>> 0;
  const address = pointer >>> 0;
  if (!Number.isFinite(byteCount) || byteCount <= 0 || address === 0 || address + byteCount > memory.buffer.byteLength) {
    return '';
  }
  const view = new Uint8Array(memory.buffer, address, byteCount);
  return textDecoder.decode(view);
}

function bumpCounterAt(getMemory, pointer, delta = 1n) {
  const memory = getMemory();
  if (!memory) return;
  const address = pointer >>> 0;
  if (address + 8 > memory.buffer.byteLength) return;
  const dataView = new DataView(memory.buffer);
  dataView.setBigUint64(address, BigInt.asUintN(64, dataView.getBigUint64(address, true) + delta), true);
}

function randomUnsigned64() {
  if (typeof globalThis.crypto !== 'undefined' && typeof globalThis.crypto.getRandomValues === 'function') {
    const buffer = new BigUint64Array(1);
    globalThis.crypto.getRandomValues(buffer);
    return buffer[0];
  }
  const highWord = BigInt((Math.random() * 0x100000000) >>> 0);
  const lowWord = BigInt((Math.random() * 0x100000000) >>> 0);
  return (highWord << 32n) | lowWord;
}

/** `clever_io_write` / `println` / `print_u64`, accounting into the module's output log. */
function createStandardIoImports(getMemory, onStdout, onStderr) {
  const readOutputStream = (logPointer) => {
    const memory = getMemory();
    if (!memory) return 1n;
    const address = logPointer >>> 0;
    if (address + 8 > memory.buffer.byteLength) return 1n;
    const dataView = new DataView(memory.buffer);
    return dataView.getBigUint64(address, true);
  };

  const updateOutputLog = (logPointer, bytesAdded, linesAdded) => {
    const memory = getMemory();
    if (!memory) return;
    const address = logPointer >>> 0;
    if (address + 24 > memory.buffer.byteLength) return;
    const dataView = new DataView(memory.buffer);
    dataView.setBigUint64(
      address + 8,
      BigInt.asUintN(64, dataView.getBigUint64(address + 8, true) + BigInt(bytesAdded)),
      true
    );
    if (linesAdded > 0) {
      dataView.setBigUint64(
        address + 16,
        BigInt.asUintN(64, dataView.getBigUint64(address + 16, true) + BigInt(linesAdded)),
        true
      );
    }
  };

  const emitOutput = (logPointer, text, byteCount, newline) => {
    const stream = readOutputStream(logPointer);
    if (stream === 2n) {
      onStderr(text);
    } else {
      onStdout(text);
    }
    updateOutputLog(logPointer, byteCount + (newline ? 1 : 0), newline ? 1 : 0);
  };

  return {
    clever_io_write(logPointer, dataPointer, length) {
      const byteCount = typeof length === 'bigint' ? Number(length) : length >>> 0;
      const text = readUtf8(getMemory, dataPointer, byteCount);
      emitOutput(logPointer, text, Math.max(0, byteCount), false);
    },
    clever_io_println(logPointer, dataPointer, length) {
      const byteCount = typeof length === 'bigint' ? Number(length) : length >>> 0;
      const text = readUtf8(getMemory, dataPointer, byteCount);
      emitOutput(logPointer, text, Math.max(0, byteCount), true);
    },
    clever_io_print_u64(logPointer, value) {
      const unsignedValue = BigInt.asUintN(64, typeof value === 'bigint' ? value : BigInt(value >>> 0));
      const text = unsignedValue.toString(10);
      emitOutput(logPointer, text, text.length, true);
    },
  };
}

/** Monotonic and wall clocks, each bumping the capability's call counter. */
function createClockImports(getMemory) {
  return {
    clever_io_clock_now(clockPointer) {
      if (clockPointer !== undefined) {
        bumpCounterAt(getMemory, clockPointer, 1n);
      }
      const milliseconds =
        typeof performance !== 'undefined' && typeof performance.now === 'function'
          ? performance.now()
          : Date.now();
      return BigInt(Math.round(milliseconds * 1_000_000));
    },
    clever_io_wall_now(clockPointer) {
      if (clockPointer !== undefined) {
        bumpCounterAt(getMemory, clockPointer, 1n);
      }
      return BigInt(Date.now()) * 1_000_000n;
    },
  };
}

/** Random capability: one `u64`, or a byte buffer fill. */
function createRandomImports(getMemory) {
  return {
    clever_io_random(generatorPointer) {
      if (generatorPointer !== undefined) {
        bumpCounterAt(getMemory, generatorPointer, 1n);
      }
      return randomUnsigned64();
    },
    clever_io_random_fill(generatorPointer, bufferPointer, length) {
      const memory = getMemory();
      if (!memory) return 0n;
      const byteCount = typeof length === 'bigint' ? Number(length) : length >>> 0;
      const address = bufferPointer >>> 0;
      if (!Number.isFinite(byteCount) || byteCount <= 0 || address === 0 || address + byteCount > memory.buffer.byteLength) {
        return 0n;
      }
      const words = BigInt(Math.floor((byteCount - 1) / 8) + 1);
      if (generatorPointer !== undefined && words > 0n) {
        bumpCounterAt(getMemory, generatorPointer, words);
      }
      const destination = new Uint8Array(memory.buffer, address, byteCount);
      if (typeof globalThis.crypto !== 'undefined' && typeof globalThis.crypto.getRandomValues === 'function') {
        // crypto.getRandomValues caps at 65536 bytes per call.
        for (let offset = 0; offset < byteCount; offset += 65536) {
          globalThis.crypto.getRandomValues(destination.subarray(offset, Math.min(byteCount, offset + 65536)));
        }
      } else {
        for (let i = 0; i < byteCount; i++) {
          destination[i] = (Math.random() * 256) | 0;
        }
      }
      return BigInt(byteCount);
    },
  };
}

/**
 * Creates safe default `env.*` capability import stubs for Clever `--caps=host` modules.
 * @param {() => WebAssembly.Memory | null} getMemory
 * @param {object} [options]
 */
export function createDefaultEnvImports(getMemory, options = {}) {
  const onStdout = options.onStdout ?? ((message) => console.log(message));
  const onStderr = options.onStderr ?? ((message) => console.error(message));

  const base = {
    ...createStandardIoImports(getMemory, onStdout, onStderr),
    ...createClockImports(getMemory),
    ...createRandomImports(getMemory),
  };

  const userEnvironment = options.imports?.env ?? {};
  const merged = { ...base, ...userEnvironment };

  return new Proxy(merged, {
    get(target, property, receiver) {
      if (Reflect.has(target, property)) {
        return Reflect.get(target, property, receiver);
      }
      if (typeof property === 'symbol') {
        return undefined;
      }
      return () => 0n;
    },
  });
}

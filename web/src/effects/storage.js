// Byte KV storage adapters (memory / localStorage / IndexedDB) and default selection.

function bytesToBase64(bytes) {
  if (typeof Buffer !== 'undefined') {
    return Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength).toString('base64');
  }
  let binaryString = '';
  for (let i = 0; i < bytes.byteLength; i++) {
    binaryString += String.fromCharCode(bytes[i]);
  }
  return btoa(binaryString);
}

function base64ToBytes(base64) {
  if (typeof Buffer !== 'undefined') {
    const buffer = Buffer.from(base64, 'base64');
    return new Uint8Array(buffer.buffer, buffer.byteOffset, buffer.byteLength);
  }
  const binaryString = atob(base64);
  const bytes = new Uint8Array(binaryString.length);
  for (let i = 0; i < binaryString.length; i++) {
    bytes[i] = binaryString.charCodeAt(i);
  }
  return bytes;
}

/**
 * In-memory byte KV storage adapter (used in headless/Node tests or private-mode fallback).
 */
export class MemoryStorageAdapter {
  constructor() {
    /** @type {Map<string, Uint8Array>} */
    this._map = new Map();
  }

  get(key) {
    const value = this._map.get(key);
    return value ? value.slice() : null;
  }

  set(key, value) {
    this._map.set(key, value instanceof Uint8Array ? value.slice() : new Uint8Array(value));
  }

  remove(key) {
    return this._map.delete(key);
  }

  keys() {
    return Array.from(this._map.keys());
  }
}

/**
 * Browser `localStorage` byte KV adapter using base64 encoding with a key namespace prefix.
 */
export class LocalStorageAdapter {
  /**
   * @param {Storage} storage
   * @param {string} [prefix='cuju:kv:']
   */
  constructor(storage, prefix = 'cuju:kv:') {
    this._storage = storage;
    this._prefix = prefix;
  }

  get(key) {
    const raw = this._storage.getItem(this._prefix + key);
    if (raw === null || raw === undefined) {
      return null;
    }
    return base64ToBytes(raw);
  }

  set(key, value) {
    const byteArray = value instanceof Uint8Array ? value : new Uint8Array(value);
    this._storage.setItem(this._prefix + key, bytesToBase64(byteArray));
  }

  remove(key) {
    const fullKey = this._prefix + key;
    const existed = this._storage.getItem(fullKey) !== null;
    this._storage.removeItem(fullKey);
    return existed;
  }

  keys() {
    const resultKeys = [];
    for (let i = 0; i < this._storage.length; i++) {
      const storageKey = this._storage.key(i);
      if (storageKey && storageKey.startsWith(this._prefix)) {
        resultKeys.push(storageKey.slice(this._prefix.length));
      }
    }
    return resultKeys;
  }
}

/**
 * Async IndexedDB binary KV storage adapter for large or binary persistence in browsers.
 */
export class IndexedDbStorageAdapter {
  /**
   * @param {string} [databaseName='cuju-kv']
   * @param {string} [storeName='kv']
   * @param {IDBFactory} [indexedDbFactory]
   */
  constructor(databaseName = 'cuju-kv', storeName = 'kv', indexedDbFactory = globalThis.indexedDB) {
    this._databaseName = databaseName;
    this._storeName = storeName;
    this._indexedDb = indexedDbFactory;
    /** @type {Promise<IDBDatabase> | null} */
    this._databasePromise = null;
  }

  _open() {
    if (!this._indexedDb) {
      return Promise.reject(new Error('IndexedDB is not available in this environment'));
    }
    if (!this._databasePromise) {
      let failedSynchronously = false;
      let promise = null;
      promise = new Promise((resolve, reject) => {
        const fail = (error) => {
          failedSynchronously = true;
          if (promise && this._databasePromise === promise) {
            this._databasePromise = null;
          }
          reject(error);
        };
        let request;
        try {
          request = this._indexedDb.open(this._databaseName, 1);
        } catch (error) {
          fail(error);
          return;
        }
        request.onupgradeneeded = () => {
          const database = request.result;
          if (!database.objectStoreNames.contains(this._storeName)) {
            database.createObjectStore(this._storeName);
          }
        };
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => fail(request.error ?? new Error('Failed to open IndexedDB'));
        request.onblocked = () => fail(new Error('IndexedDB open blocked'));
      });
      if (!failedSynchronously) {
        this._databasePromise = promise;
      }
      return promise;
    }
    return this._databasePromise;
  }

  async get(key) {
    const database = await this._open();
    return new Promise((resolve, reject) => {
      let settled = false;
      const done = (callback, argument) => {
        if (settled) return;
        settled = true;
        callback(argument);
      };
      const transaction = database.transaction(this._storeName, 'readonly');
      transaction.onerror = () =>
        done(reject, transaction.error ?? new Error('IndexedDB get transaction failed'));
      transaction.onabort = () =>
        done(reject, transaction.error ?? new Error('IndexedDB get transaction aborted'));
      const request = transaction.objectStore(this._storeName).get(key);
      request.onsuccess = () => {
        const result = request.result;
        if (result === undefined || result === null) {
          done(resolve, null);
        } else if (result instanceof Uint8Array) {
          done(resolve, result.slice());
        } else if (result instanceof ArrayBuffer) {
          done(resolve, new Uint8Array(result));
        } else {
          done(resolve, new Uint8Array(result));
        }
      };
      request.onerror = () => done(reject, request.error ?? new Error('IndexedDB get failed'));
    });
  }

  async set(key, value) {
    const database = await this._open();
    const byteArray = value instanceof Uint8Array ? value.slice() : new Uint8Array(value);
    return new Promise((resolve, reject) => {
      let settled = false;
      const done = (callback, argument) => {
        if (settled) return;
        settled = true;
        callback(argument);
      };
      const transaction = database.transaction(this._storeName, 'readwrite');
      transaction.oncomplete = () => done(resolve);
      transaction.onerror = () =>
        done(reject, transaction.error ?? new Error('IndexedDB set transaction failed'));
      transaction.onabort = () =>
        done(reject, transaction.error ?? new Error('IndexedDB set transaction aborted'));
      const request = transaction.objectStore(this._storeName).put(byteArray, key);
      request.onerror = () => done(reject, request.error ?? new Error('IndexedDB set failed'));
    });
  }

  async remove(key) {
    const database = await this._open();
    return new Promise((resolve, reject) => {
      let settled = false;
      const done = (callback, argument) => {
        if (settled) return;
        settled = true;
        callback(argument);
      };
      const transaction = database.transaction(this._storeName, 'readwrite');
      transaction.oncomplete = () => done(resolve, true);
      transaction.onerror = () =>
        done(reject, transaction.error ?? new Error('IndexedDB delete transaction failed'));
      transaction.onabort = () =>
        done(reject, transaction.error ?? new Error('IndexedDB delete transaction aborted'));
      const request = transaction.objectStore(this._storeName).delete(key);
      request.onerror = () => done(reject, request.error ?? new Error('IndexedDB delete failed'));
    });
  }
}

export function createDefaultStorage(options) {
  if (options.storage) {
    return options.storage;
  }
  if (options.useIndexedDb && typeof globalThis.indexedDB !== 'undefined') {
    return new IndexedDbStorageAdapter(options.indexedDbName ?? 'cuju-kv');
  }
  const windowObject =
    options.window ?? (typeof globalThis.window !== 'undefined' ? globalThis.window : null);
  try {
    if (windowObject && windowObject.localStorage) {
      return new LocalStorageAdapter(windowObject.localStorage, options.storagePrefix ?? 'cuju:kv:');
    }
  } catch {
    // Fallback to memory when localStorage is blocked by sandbox/privacy policy
  }
  return new MemoryStorageAdapter();
}

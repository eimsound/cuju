// Declarative Async Effect Executor (`CJEF`) for the Cuju Web runtime.
// Supports timers + cancellation, KV storage (localStorage / IndexedDB / memory),
// History / URL routing, permission-gated fetch, and capability-gated file/window commands.

import {
  NOTIFICATION_EVENT_ACTIVATED,
  NOTIFICATION_EVENT_DISMISSED,
  NOTIFICATION_EVENT_LOST,
  NOTIFICATION_EVENT_SHOWN,
  NOTIFICATION_EVENT_WITHDRAWN,
  NOTIFICATION_URGENCY_CRITICAL,
  NOTIFICATION_URGENCY_LOW,
  decodeEffectBatch,
  decodeNotificationCmd,
  encodeEffectEventBatch,
} from './protocol.js';
import { createDefaultStorage } from './effects/storage.js';
import { NetworkMethods } from './effects/network.js';
import { mixinMethods } from './mixin.js';

export {
  IndexedDbStorageAdapter,
  LocalStorageAdapter,
  MemoryStorageAdapter,
} from './effects/storage.js';

/** Matches native `MAX_ON_SCREEN` in `native/cuju-services/src/effects/notifications/on_screen.rs`. */
const MAX_ACTIVE_NOTIFICATIONS = 256;

/**
 * Invokes `Notification.requestPermission` across both Promise-returning browsers
 * and legacy callback-based Safari implementations.
 * @param {typeof Notification} NotificationConstructor
 * @returns {Promise<string>}
 */
function requestNotificationPermission(NotificationConstructor) {
  return new Promise((resolve, reject) => {
    let settled = false;
    const finish = (permission) => {
      if (!settled) {
        settled = true;
        resolve(permission);
      }
    };
    const fail = (error) => {
      if (!settled) {
        settled = true;
        reject(error);
      }
    };
    try {
      const maybePromise = NotificationConstructor.requestPermission(finish);
      if (maybePromise && typeof maybePromise.then === 'function') {
        maybePromise.then(finish, fail);
      } else if (typeof maybePromise === 'string') {
        finish(maybePromise);
      }
    } catch (error) {
      fail(error);
    }
  });
}

/**
 * Executes Cuju `CJEF` `EffectCmd`s in the browser (or headless test env) and queues `EffectEvent`s.
 */
export class WebEffectExecutor {
  /**
   * @param {object} [options]
   * @param {object} [options.storage]
   * @param {boolean} [options.useIndexedDb=false]
   * @param {string} [options.indexedDbName='cuju-kv']
   * @param {string} [options.storagePrefix='cuju:kv:']
   * @param {boolean} [options.allowNetwork=false]
   * @param {string[] | null} [options.allowedOrigins=null]
   * @param {boolean} [options.routeInternalUrls=true]
   * @param {Window} [options.window]
   * @param {History} [options.history]
   * @param {Location} [options.location]
   * @param {typeof fetch} [options.fetch]
   * @param {(event: object) => void} [options.onEvent]
   * @param {(url: string, taskId: bigint) => void} [options.onOpenExternalUrl]
   * @param {(command: object) => Promise<Uint8Array> | Uint8Array} [options.onReadFile]
   * @param {(command: object) => Promise<void> | void} [options.onWriteFile]
   * @param {(command: object) => Promise<void> | void} [options.onOpenWindow]
   * @param {(command: object) => Promise<void> | void} [options.onCloseWindow]
   * @param {(notificationCommand: object, rawCommand: object) => Promise<object | void> | object | void} [options.onNotification]
   */
  constructor(options = {}) {
    this._window =
      options.window ?? (typeof globalThis.window !== 'undefined' ? globalThis.window : null);
    this._history = options.history ?? this._window?.history ?? null;
    this._location = options.location ?? this._window?.location ?? null;
    this._fetch =
      options.fetch ??
      (typeof globalThis.fetch === 'function' ? globalThis.fetch.bind(globalThis) : null);

    this._storage = createDefaultStorage(options);
    this._allowNetwork = Boolean(options.allowNetwork);
    this._allowedOrigins = Array.isArray(options.allowedOrigins) ? options.allowedOrigins : null;
    this._routeInternalUrls = options.routeInternalUrls !== false;

    this._onEvent = typeof options.onEvent === 'function' ? options.onEvent : null;
    this._onOpenExternalUrl =
      typeof options.onOpenExternalUrl === 'function' ? options.onOpenExternalUrl : null;
    this._onReadFile = typeof options.onReadFile === 'function' ? options.onReadFile : null;
    this._onWriteFile = typeof options.onWriteFile === 'function' ? options.onWriteFile : null;
    this._onOpenWindow = typeof options.onOpenWindow === 'function' ? options.onOpenWindow : null;
    this._onCloseWindow = typeof options.onCloseWindow === 'function' ? options.onCloseWindow : null;
    this._onNotification =
      typeof options.onNotification === 'function' ? options.onNotification : null;

    /** @type {object[]} */
    this._eventQueue = [];
    /** @type {Map<bigint, { kind: string, timerId?: any, abort?: AbortController, cancelled: boolean }>} */
    this._pending = new Map();
    /** @type {Map<bigint, { notification: object, tag: string }>} */
    this._activeNotifications = new Map();
    this._disposed = false;

    this._onPopState = () => {
      if (this._disposed) return;
      const location = this._location;
      const urlPath = location
        ? `${location.pathname ?? '/'}${location.search ?? ''}${location.hash ?? ''}`
        : '/';
      this.pushEvent({
        type: 'UrlNavigated',
        taskId: 0n,
        urlPath,
      });
    };

    if (this._window && typeof this._window.addEventListener === 'function') {
      this._window.addEventListener('popstate', this._onPopState);
    }
  }

  get storage() {
    return this._storage;
  }

  get pendingCount() {
    let count = 0;
    for (const entry of this._pending.values()) {
      if (!entry.cancelled) count++;
    }
    return count;
  }

  /**
   * Decodes a `CJEF` binary `EffectCmd` batch and submits each command.
   * @param {Uint8Array | ArrayBuffer} bytes
   */
  executeBatch(bytes) {
    if (!bytes || bytes.byteLength === 0) {
      return [];
    }
    const commands = decodeEffectBatch(bytes);
    for (let i = 0; i < commands.length; i++) {
      this.submit(commands[i]);
    }
    return commands;
  }

  /**
   * Enqueues an `EffectEvent` for delivery to Clever and notifies `onEvent`.
   * @param {object} event
   */
  pushEvent(event) {
    if (this._disposed) return;
    this._eventQueue.push(event);
    if (this._onEvent) {
      this._onEvent(event);
    }
  }

  /**
   * Drains all queued `EffectEvent` objects.
   * @returns {object[]}
   */
  pollEvents() {
    if (this._eventQueue.length === 0) {
      return [];
    }
    const queuedEvents = this._eventQueue;
    this._eventQueue = [];
    return queuedEvents;
  }

  /**
   * Drains all queued `EffectEvent`s encoded as a `CJEF` binary batch, or `null` if empty.
   * @returns {Uint8Array | null}
   */
  pollEncodedEventBatch() {
    const events = this.pollEvents();
    if (events.length === 0) {
      return null;
    }
    return encodeEffectEventBatch(events);
  }

  /**
   * Cancels an in-flight task by `taskId`.
   * @param {bigint | number} taskId
   * @returns {boolean}
   */
  cancel(taskId) {
    const id = typeof taskId === 'bigint' ? taskId : BigInt(taskId);
    const entry = this._pending.get(id);
    if (!entry || entry.cancelled) {
      return false;
    }
    entry.cancelled = true;
    if (entry.timerId !== undefined) {
      clearTimeout(entry.timerId);
    }
    if (entry.abort) {
      try {
        entry.abort.abort();
      } catch {
        // Ignore abort errors
      }
    }
    this._pending.delete(id);
    return true;
  }

  /**
   * Submits one decoded `EffectCmd` for execution.
   * @param {object} command
   */
  submit(command) {
    if (this._disposed) return;
    const taskId = typeof command.taskId === 'bigint' ? command.taskId : BigInt(command.taskId ?? 0);

    switch (command.type) {
      case 'Delay':
        this._submitDelay(taskId, command);
        break;
      case 'CancelTask':
        this._submitCancelTask(taskId, command);
        break;
      case 'StorageGet':
      case 'StorageSet':
      case 'StorageRemove':
        this._submitStorageCommand(taskId, command);
        break;
      case 'OpenUrl':
        this._handleOpenUrl(taskId, command.url ?? '');
        break;
      case 'HttpRequest':
        this._handleHttpRequest(taskId, command);
        break;
      case 'ReadFile':
      case 'WriteFile':
        this._submitFileCommand(taskId, command);
        break;
      case 'OpenWindow':
      case 'CloseWindow':
        this._submitWindowCommand(taskId, command);
        break;
      case 'Notification':
        this._submitNotificationCommand(taskId, command);
        break;
      default:
        this._pushTaskError(taskId, 400, `Unsupported EffectCmd type: ${String(command.type)}`);
    }
  }

  _pushTaskError(taskId, errorCode, message) {
    this.pushEvent({ type: 'TaskError', taskId, errorCode, message });
  }

  _submitDelay(taskId, command) {
    const delayMilliseconds = Number(command.delayMs ?? 0n);
    const clampedMilliseconds = Number.isFinite(delayMilliseconds)
      ? Math.max(0, Math.min(2147483647, delayMilliseconds))
      : 0;
    const entry = { kind: 'Delay', timerId: undefined, cancelled: false };
    this._pending.set(taskId, entry);
    entry.timerId = setTimeout(() => {
      this._pending.delete(taskId);
      if (!entry.cancelled && !this._disposed) {
        this.pushEvent({ type: 'TimerFired', taskId });
      }
    }, clampedMilliseconds);
  }

  _submitCancelTask(taskId, command) {
    const targetId =
      typeof command.targetTaskId === 'bigint'
        ? command.targetTaskId
        : BigInt(command.targetTaskId ?? 0);
    this.cancel(targetId);
    this.pushEvent({ type: 'TaskOk', taskId });
  }

  _submitStorageCommand(taskId, command) {
    if (command.type === 'StorageGet') {
      this._runStorageTask(taskId, () => this._storage.get(command.key), (value) => {
        const found = value !== null && value !== undefined;
        this.pushEvent({
          type: 'StorageValue',
          taskId,
          found,
          key: command.key,
          value: found
            ? value instanceof Uint8Array
              ? value
              : new Uint8Array(value)
            : new Uint8Array(0),
        });
      });
    } else if (command.type === 'StorageSet') {
      this._runStorageTask(taskId, () => this._storage.set(command.key, command.value), () => {
        this.pushEvent({ type: 'TaskOk', taskId });
      });
    } else {
      this._runStorageTask(taskId, () => this._storage.remove(command.key), () => {
        this.pushEvent({ type: 'TaskOk', taskId });
      });
    }
  }

  /** `ReadFile` / `WriteFile` run only through a host-provided adapter. */
  _submitFileCommand(taskId, command) {
    if (command.type === 'ReadFile') {
      if (!this._onReadFile) {
        this._pushTaskError(taskId, 403, 'Filesystem read is unavailable in the Web sandbox');
        return;
      }
      this._runAsyncHandler(taskId, () => this._onReadFile(command), (data) => {
        this.pushEvent({
          type: 'FileData',
          taskId,
          data: data instanceof Uint8Array ? data : new Uint8Array(data ?? 0),
        });
      });
      return;
    }
    if (!this._onWriteFile) {
      this._pushTaskError(taskId, 403, 'Filesystem write is unavailable in the Web sandbox');
      return;
    }
    this._runAsyncHandler(taskId, () => this._onWriteFile(command), () => {
      this.pushEvent({ type: 'TaskOk', taskId });
    });
  }

  _submitWindowCommand(taskId, command) {
    const opening = command.type === 'OpenWindow';
    if (opening ? this._onOpenWindow : this._onCloseWindow) {
      this._runAsyncHandler(
        taskId,
        () => (opening ? this._onOpenWindow(command) : this._onCloseWindow(command)),
        () => {
          this.pushEvent({ type: 'TaskOk', taskId });
        }
      );
    } else {
      this._pushTaskError(
        taskId,
        501,
        `Multi-window ${command.type} requires a host window adapter on Web`
      );
    }
  }

  _getNotificationConstructor() {
    if (this._window && typeof this._window.Notification === 'function') {
      return this._window.Notification;
    }
    if (typeof globalThis.Notification === 'function') {
      return globalThis.Notification;
    }
    return null;
  }

  _decodeNotificationCommandPayload(taskId, command) {
    const payload = command.payload;
    if (!payload || payload.byteLength === 0) {
      this._pushTaskError(taskId, 400, 'Notification payload is empty');
      return null;
    }
    try {
      return decodeNotificationCmd(payload);
    } catch (error) {
      this._pushTaskError(taskId, 400, String(error?.message ?? error));
      return null;
    }
  }

  _submitNotificationCommand(taskId, command) {
    const NotificationConstructor = this._getNotificationConstructor();
    if (!this._onNotification && !NotificationConstructor) {
      this._pushTaskError(taskId, 501, 'Notifications are unavailable on the Web');
      return;
    }

    const decodedCommand = this._decodeNotificationCommandPayload(taskId, command);
    if (!decodedCommand) {
      return;
    }

    if (this._onNotification) {
      this._runAsyncHandler(
        taskId,
        () => this._onNotification(decodedCommand, command),
        (result) => {
          const eventNotificationId =
            decodedCommand.notificationId !== 0n ? decodedCommand.notificationId : taskId;
          if (decodedCommand.type === 'Withdraw') {
            this.pushEvent({ type: 'TaskOk', taskId });
            if (result?.emitWithdrawn !== false) {
              this.pushEvent({
                type: 'Notification',
                taskId: eventNotificationId,
                change: NOTIFICATION_EVENT_WITHDRAWN,
                interactive: false,
                actionId: '',
              });
            }
          } else {
            this.pushEvent({
              type: 'Notification',
              taskId: eventNotificationId,
              change: NOTIFICATION_EVENT_SHOWN,
              interactive: Boolean(result?.interactive ?? false),
              actionId: '',
            });
          }
        }
      );
      return;
    }

    if (decodedCommand.type === 'Withdraw') {
      this._withdrawWebNotification(taskId, decodedCommand.notificationId);
      return;
    }

    const permission = NotificationConstructor.permission;
    if (permission === 'granted') {
      this._showWebNotification(NotificationConstructor, taskId, decodedCommand);
      return;
    }

    if (
      permission === 'default' &&
      typeof NotificationConstructor.requestPermission === 'function'
    ) {
      const pendingEntry = { kind: 'Notification', cancelled: false };
      this._pending.set(taskId, pendingEntry);
      requestNotificationPermission(NotificationConstructor).then(
        (resolvedPermission) => {
          this._pending.delete(taskId);
          if (pendingEntry.cancelled || this._disposed) {
            return;
          }
          if (resolvedPermission === 'granted') {
            this._showWebNotification(NotificationConstructor, taskId, decodedCommand);
          } else {
            this._pushTaskError(taskId, 403, 'Notification permission denied');
          }
        },
        (error) => {
          this._pending.delete(taskId);
          if (!pendingEntry.cancelled && !this._disposed) {
            this._pushTaskError(taskId, 500, String(error?.message ?? error));
          }
        }
      );
      return;
    }

    this._pushTaskError(taskId, 403, 'Notification permission denied');
  }

  _showWebNotification(NotificationConstructor, taskId, decodedCommand) {
    const notificationId =
      decodedCommand.notificationId !== 0n ? decodedCommand.notificationId : taskId;
    const bodyText =
      decodedCommand.subtitle && decodedCommand.body
        ? `${decodedCommand.subtitle}\n${decodedCommand.body}`
        : decodedCommand.body || decodedCommand.subtitle || '';

    const notificationOptions = { body: bodyText };
    if (decodedCommand.tag) {
      notificationOptions.tag = decodedCommand.tag;
    }
    if (decodedCommand.urgency === NOTIFICATION_URGENCY_CRITICAL) {
      notificationOptions.requireInteraction = true;
    } else if (decodedCommand.urgency === NOTIFICATION_URGENCY_LOW) {
      notificationOptions.silent = true;
    }

    let notificationInstance;
    try {
      notificationInstance = new NotificationConstructor(decodedCommand.title, notificationOptions);
    } catch (error) {
      // Android Chrome forbids `new Notification()` outside ServiceWorker with TypeError.
      const errorCode = error instanceof TypeError || error?.name === 'TypeError' ? 501 : 500;
      this._pushTaskError(taskId, errorCode, String(error?.message ?? error));
      return;
    }

    const previousSameIdEntry = this._activeNotifications.get(notificationId);
    if (decodedCommand.tag) {
      for (const [existingId, existingEntry] of Array.from(this._activeNotifications.entries())) {
        if (existingEntry.tag === decodedCommand.tag) {
          this._activeNotifications.delete(existingId);
          if (existingEntry.notification && typeof existingEntry.notification === 'object') {
            existingEntry.notification.onclick = null;
            existingEntry.notification.onclose = null;
          }
        }
      }
    }
    if (previousSameIdEntry) {
      this._activeNotifications.delete(notificationId);
      if (
        previousSameIdEntry.notification &&
        typeof previousSameIdEntry.notification === 'object'
      ) {
        previousSameIdEntry.notification.onclick = null;
        previousSameIdEntry.notification.onclose = null;
      }
      if (!decodedCommand.tag || previousSameIdEntry.tag !== decodedCommand.tag) {
        try {
          previousSameIdEntry.notification?.close?.();
        } catch {
          // Ignore browser close errors when replacing an existing notification
        }
      }
    }

    const activeEntry = {
      notification: notificationInstance,
      tag: decodedCommand.tag || '',
    };
    this._activeNotifications.set(notificationId, activeEntry);

    if (notificationInstance && typeof notificationInstance === 'object') {
      notificationInstance.onclick = () => {
        if (this._disposed || this._activeNotifications.get(notificationId) !== activeEntry) {
          return;
        }
        try {
          this._window?.focus?.();
        } catch {
          // Ignore focus errors in restricted browsing contexts
        }
        this.pushEvent({
          type: 'Notification',
          taskId: notificationId,
          change: NOTIFICATION_EVENT_ACTIVATED,
          interactive: false,
          actionId: '',
        });
      };
      notificationInstance.onclose = () => {
        if (this._disposed || this._activeNotifications.get(notificationId) !== activeEntry) {
          return;
        }
        this._activeNotifications.delete(notificationId);
        this.pushEvent({
          type: 'Notification',
          taskId: notificationId,
          change: NOTIFICATION_EVENT_DISMISSED,
          interactive: false,
          actionId: '',
        });
      };
    }

    // Browser `new Notification()` does not support action buttons; match native `interactive = can("actions")`.
    this.pushEvent({
      type: 'Notification',
      taskId: notificationId,
      change: NOTIFICATION_EVENT_SHOWN,
      interactive: false,
      actionId: '',
    });

    while (this._activeNotifications.size > MAX_ACTIVE_NOTIFICATIONS) {
      const oldestEntry = this._activeNotifications.entries().next();
      if (oldestEntry.done) break;
      const [evictedNotificationId, evictedRecord] = oldestEntry.value;
      this._activeNotifications.delete(evictedNotificationId);
      if (evictedRecord.notification && typeof evictedRecord.notification === 'object') {
        evictedRecord.notification.onclick = null;
        evictedRecord.notification.onclose = null;
      }
      this.pushEvent({
        type: 'Notification',
        taskId: evictedNotificationId,
        change: NOTIFICATION_EVENT_LOST,
        interactive: false,
        actionId: '',
      });
    }
  }

  _withdrawWebNotification(taskId, notificationId) {
    const activeEntry = this._activeNotifications.get(notificationId);
    if (!activeEntry) {
      this._pushTaskError(taskId, 404, 'The notification is not on the screen any more');
      return;
    }
    this._activeNotifications.delete(notificationId);
    try {
      activeEntry.notification?.close?.();
    } catch {
      // Ignore browser close errors
    }
    this.pushEvent({ type: 'TaskOk', taskId });
    this.pushEvent({
      type: 'Notification',
      taskId: notificationId,
      change: NOTIFICATION_EVENT_WITHDRAWN,
      interactive: false,
      actionId: '',
    });
  }

  _runStorageTask(taskId, operation, onSuccess) {
    try {
      const result = operation();
      if (result && typeof result.then === 'function') {
        const entry = { kind: 'Storage', cancelled: false };
        this._pending.set(taskId, entry);
        result.then(
          (value) => {
            this._pending.delete(taskId);
            if (!entry.cancelled && !this._disposed) {
              onSuccess(value);
            }
          },
          (error) => {
            this._pending.delete(taskId);
            if (!entry.cancelled && !this._disposed) {
              this.pushEvent({
                type: 'TaskError',
                taskId,
                errorCode: 500,
                message: String(error?.message ?? error),
              });
            }
          }
        );
      } else {
        onSuccess(result);
      }
    } catch (error) {
      this.pushEvent({
        type: 'TaskError',
        taskId,
        errorCode: 500,
        message: String(error?.message ?? error),
      });
    }
  }

  _runAsyncHandler(taskId, operation, onSuccess) {
    try {
      const result = operation();
      if (result && typeof result.then === 'function') {
        const entry = { kind: 'Custom', cancelled: false };
        this._pending.set(taskId, entry);
        result.then(
          (value) => {
            this._pending.delete(taskId);
            if (!entry.cancelled && !this._disposed) {
              onSuccess(value);
            }
          },
          (error) => {
            this._pending.delete(taskId);
            if (!entry.cancelled && !this._disposed) {
              this.pushEvent({
                type: 'TaskError',
                taskId,
                errorCode: typeof error?.errorCode === 'number' ? error.errorCode : 500,
                message: String(error?.message ?? error),
              });
            }
          }
        );
      } else {
        onSuccess(result);
      }
    } catch (error) {
      this.pushEvent({
        type: 'TaskError',
        taskId,
        errorCode: typeof error?.errorCode === 'number' ? error.errorCode : 500,
        message: String(error?.message ?? error),
      });
    }
  }

  /** Cancels all pending tasks and detaches window listeners. */
  dispose() {
    this._disposed = true;
    for (const id of Array.from(this._pending.keys())) {
      this.cancel(id);
    }
    this._pending.clear();
    for (const activeEntry of this._activeNotifications.values()) {
      try {
        activeEntry.notification?.close?.();
      } catch {
        // Ignore close errors during disposal
      }
    }
    this._activeNotifications.clear();
    if (this._window && typeof this._window.removeEventListener === 'function') {
      this._window.removeEventListener('popstate', this._onPopState);
    }
    this._eventQueue.length = 0;
  }
}

mixinMethods(WebEffectExecutor, NetworkMethods);

import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import {
  NOTIFICATION_EVENT_ACTIVATED,
  NOTIFICATION_EVENT_DISMISSED,
  NOTIFICATION_EVENT_LOST,
  NOTIFICATION_EVENT_SHOWN,
  NOTIFICATION_EVENT_WITHDRAWN,
  NOTIFICATION_URGENCY_CRITICAL,
  NOTIFICATION_URGENCY_LOW,
  decodeEffectEventBatch,
  decodeNotificationCmd,
  encodeEffectBatch,
  encodeNotificationCmd,
} from '../src/protocol.js';
import {
  IndexedDbStorageAdapter,
  LocalStorageAdapter,
  MemoryStorageAdapter,
  WebEffectExecutor,
} from '../src/effects.js';
import { WebIntlBridge, isRtlLocale } from '../src/intl_bridge.js';
import { MockDocument } from './mock_dom.mjs';

const sleep = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));

describe('WebEffectExecutor (CJEF)', () => {
  it('executes Delay and respects CancelTask before firing', async () => {
    const executor = new WebEffectExecutor({ storage: new MemoryStorageAdapter() });
    const batch = encodeEffectBatch([
      { type: 'Delay', taskId: 1n, delayMs: 20n },
      { type: 'Delay', taskId: 2n, delayMs: 40n },
      { type: 'CancelTask', taskId: 3n, targetTaskId: 2n },
    ]);
    executor.executeBatch(batch);

    // CancelTask emits immediate TaskOk(3n); task 2n is cancelled
    let events = executor.pollEvents();
    assert.deepEqual(events, [{ type: 'TaskOk', taskId: 3n }]);
    assert.equal(executor.pendingCount, 1);

    await sleep(60);
    const wire = executor.pollEncodedEventBatch();
    assert.ok(wire !== null);
    const decoded = decodeEffectEventBatch(wire);
    // Task 1 fired; cancelled task 2 NEVER fired
    assert.deepEqual(decoded, [{ type: 'TimerFired', taskId: 1n }]);
    assert.equal(executor.pendingCount, 0);
    executor.dispose();
  });

  it('persists binary values via LocalStorageAdapter and MemoryStorageAdapter', () => {
    const document = new MockDocument();
    const windowObject = document.defaultView;
    const executor = new WebEffectExecutor({
      window: windowObject,
      storage: new LocalStorageAdapter(windowObject.localStorage, 'test:'),
    });

    const payload = new Uint8Array([0, 1, 2, 254, 255]);
    executor.submit({ type: 'StorageSet', taskId: 1n, key: 'bin.key', value: payload });
    executor.submit({ type: 'StorageGet', taskId: 2n, key: 'bin.key' });
    executor.submit({ type: 'StorageRemove', taskId: 3n, key: 'bin.key' });
    executor.submit({ type: 'StorageGet', taskId: 4n, key: 'bin.key' });

    const events = executor.pollEvents();
    assert.equal(events.length, 4);
    assert.deepEqual(events[0], { type: 'TaskOk', taskId: 1n });
    assert.equal(events[1].type, 'StorageValue');
    assert.equal(events[1].found, true);
    assert.equal(events[1].key, 'bin.key');
    assert.deepEqual(Array.from(events[1].value), [0, 1, 2, 254, 255]);
    assert.deepEqual(events[2], { type: 'TaskOk', taskId: 3n });
    assert.equal(events[3].type, 'StorageValue');
    assert.equal(events[3].found, false);
    executor.dispose();
  });

  it('bridges OpenUrl to History pushState, popstate -> UrlNavigated, external URLs, and blocks javascript:', () => {
    const document = new MockDocument();
    const windowObject = document.defaultView;
    const executor = new WebEffectExecutor({ window: windowObject });

    // Internal app route -> pushState + UrlNavigated + TaskOk
    executor.submit({ type: 'OpenUrl', taskId: 10n, url: '/settings?tab=audio' });
    assert.deepEqual(windowObject.historyEntries, ['/settings?tab=audio']);
    let events = executor.pollEvents();
    assert.deepEqual(events, [
      { type: 'UrlNavigated', taskId: 10n, urlPath: '/settings?tab=audio' },
      { type: 'TaskOk', taskId: 10n },
    ]);

    // Browser back/forward popstate -> unsolicited UrlNavigated(taskId=0n)
    windowObject.location.pathname = '/home';
    windowObject.location.search = '';
    windowObject.location.hash = '#top';
    windowObject.dispatchEvent({ type: 'popstate' });
    events = executor.pollEvents();
    assert.deepEqual(events, [{ type: 'UrlNavigated', taskId: 0n, urlPath: '/home#top' }]);

    // External HTTPS URL -> window.open with noopener,noreferrer
    executor.submit({ type: 'OpenUrl', taskId: 11n, url: 'https://cleverlang.org' });
    assert.equal(windowObject.openedUrls.length, 1);
    assert.equal(windowObject.openedUrls[0].url, 'https://cleverlang.org');
    assert.deepEqual(executor.pollEvents(), [{ type: 'TaskOk', taskId: 11n }]);

    // Dangerous javascript: scheme rejected
    executor.submit({ type: 'OpenUrl', taskId: 12n, url: 'javascript:alert(1)' });
    events = executor.pollEvents();
    assert.equal(events[0].type, 'TaskError');
    assert.equal(events[0].errorCode, 400);
    executor.dispose();
  });

  it('enforces HttpRequest allowNetwork permission gate and sandboxed file/window commands', async () => {
    // 1. Denied by default (allowNetwork: false)
    const deniedExecutor = new WebEffectExecutor({ storage: new MemoryStorageAdapter() });
    deniedExecutor.submit({
      type: 'HttpRequest',
      taskId: 1n,
      method: 'GET',
      url: 'https://api.example.com/data',
      headers: '',
      body: new Uint8Array(0),
    });
    deniedExecutor.submit({ type: 'ReadFile', taskId: 2n, path: '/etc/passwd' });
    deniedExecutor.submit({ type: 'WriteFile', taskId: 3n, path: '/tmp/x', data: new Uint8Array([1]) });
    deniedExecutor.submit({ type: 'Notification', taskId: 4n, payload: new Uint8Array(0) });
    const deniedEvents = deniedExecutor.pollEvents();
    assert.equal(deniedEvents.length, 4);
    assert.equal(deniedEvents[0].type, 'TaskError');
    assert.equal(deniedEvents[0].errorCode, 403);
    assert.equal(deniedEvents[1].type, 'TaskError');
    assert.equal(deniedEvents[1].errorCode, 403);
    assert.equal(deniedEvents[2].type, 'TaskError');
    assert.equal(deniedEvents[2].errorCode, 403);
    assert.equal(deniedEvents[3].type, 'TaskError');
    assert.equal(deniedEvents[3].errorCode, 501);
    deniedExecutor.dispose();

    // 2. Allowed with explicit allowNetwork: true and custom fetch mock
    const mockFetch = async (url, requestOptions) => {
      assert.equal(url, 'https://api.example.com/items');
      assert.equal(requestOptions.method, 'POST');
      assert.equal(requestOptions.headers['X-Token'], 'abc');
      return {
        status: 201,
        async arrayBuffer() {
          return new TextEncoder().encode('created').buffer;
        },
      };
    };
    const allowedExecutor = new WebEffectExecutor({
      storage: new MemoryStorageAdapter(),
      allowNetwork: true,
      allowedOrigins: ['https://api.example.com'],
      fetch: mockFetch,
    });
    allowedExecutor.submit({
      type: 'HttpRequest',
      taskId: 20n,
      method: 'POST',
      url: 'https://api.example.com/items',
      headers: 'X-Token: abc\nContent-Type: text/plain',
      body: new TextEncoder().encode('payload'),
    });
    // Disallowed origin still blocked
    allowedExecutor.submit({
      type: 'HttpRequest',
      taskId: 21n,
      method: 'GET',
      url: 'https://evil.example.net/steal',
      headers: '',
      body: new Uint8Array(0),
    });

    await sleep(10);
    const events = allowedExecutor.pollEvents();
    const successEvent = events.find((event) => event.taskId === 20n);
    const blockedEvent = events.find((event) => event.taskId === 21n);
    assert.equal(successEvent.type, 'HttpResponse');
    assert.equal(successEvent.statusCode, 201);
    assert.equal(new TextDecoder().decode(successEvent.body), 'created');
    assert.equal(blockedEvent.type, 'TaskError');
    assert.equal(blockedEvent.errorCode, 403);
    allowedExecutor.dispose();

    // 3. HTTP redirect to disallowed origin is blocked with 403 before reading body
    let disallowedBodyRead = false;
    let disallowedBodyCancelled = false;
    const redirectExecutor = new WebEffectExecutor({
      storage: new MemoryStorageAdapter(),
      allowNetwork: true,
      allowedOrigins: ['https://api.example.com'],
      fetch: async (url) => {
        if (url === 'https://api.example.com/evil-redirect') {
          return {
            status: 200,
            url: 'https://evil.example.net/exfil',
            body: {
              cancel() {
                disallowedBodyCancelled = true;
              },
            },
            async arrayBuffer() {
              disallowedBodyRead = true;
              return new TextEncoder().encode('secret').buffer;
            },
          };
        }
        return {
          status: 200,
          url: 'https://api.example.com/v2/items',
          async arrayBuffer() {
            return new TextEncoder().encode('ok-redirect').buffer;
          },
        };
      },
    });
    redirectExecutor.submit({
      type: 'HttpRequest',
      taskId: 30n,
      method: 'GET',
      url: 'https://api.example.com/evil-redirect',
      headers: '',
      body: new Uint8Array(0),
    });
    redirectExecutor.submit({
      type: 'HttpRequest',
      taskId: 31n,
      method: 'GET',
      url: 'https://api.example.com/safe-redirect',
      headers: '',
      body: new Uint8Array(0),
    });
    await sleep(10);
    const redirectEvents = redirectExecutor.pollEvents();
    const evilRedirectEvent = redirectEvents.find((event) => event.taskId === 30n);
    const safeRedirectEvent = redirectEvents.find((event) => event.taskId === 31n);
    assert.equal(evilRedirectEvent.type, 'TaskError');
    assert.equal(evilRedirectEvent.errorCode, 403);
    assert.equal(disallowedBodyRead, false, 'redirected disallowed response body must not be read');
    assert.equal(disallowedBodyCancelled, true);
    assert.equal(safeRedirectEvent.type, 'HttpResponse');
    assert.equal(safeRedirectEvent.statusCode, 200);
    assert.equal(new TextDecoder().decode(safeRedirectEvent.body), 'ok-redirect');
    redirectExecutor.dispose();
  });

  it('strictly enforces URL control-char rejection, protocol-relative blocking, and scheme allowlists on OpenUrl & HttpRequest', async () => {
    const document = new MockDocument();
    const windowObject = document.defaultView;
    const fetchedUrls = [];
    const executor = new WebEffectExecutor({
      window: windowObject,
      storage: new MemoryStorageAdapter(),
      allowNetwork: true,
      allowedOrigins: null,
      fetch: async (url) => {
        fetchedUrls.push(url);
        return {
          status: 200,
          async arrayBuffer() {
            return new Uint8Array([1]).buffer;
          },
        };
      },
    });

    const badOpenUrls = [
      'java\tscript:alert(1)',
      'j\navascript:alert(1)',
      '\x01javascript:alert(1)',
      'https://example.com/\r\nbad',
      'https://example.com/\x7f',
      '//evil.example/x',
      '/\\evil.example/x',
      'vbscript:msgbox(1)',
      'data:text/html,<script>alert(1)</script>',
      'blob:https://example.com/1234',
      'file:///etc/passwd',
      'about:blank',
      'ftp://example.com/file',
    ];
    let nextTaskId = 100n;
    for (const url of badOpenUrls) {
      executor.submit({ type: 'OpenUrl', taskId: nextTaskId++, url });
    }
    const openErrors = executor.pollEvents();
    assert.equal(openErrors.length, badOpenUrls.length);
    for (let i = 0; i < openErrors.length; i++) {
      assert.equal(openErrors[i].type, 'TaskError', `Expected TaskError for OpenUrl ${JSON.stringify(badOpenUrls[i])}`);
      assert.equal(openErrors[i].errorCode, 400);
    }
    assert.equal(windowObject.historyEntries.length, 0);
    assert.equal(windowObject.openedUrls.length, 0);

    // Allowed OpenUrl schemes: relative (/x, #h, ?q), http:, https:, mailto:, tel:
    executor.submit({ type: 'OpenUrl', taskId: 200n, url: '/ok' });
    executor.submit({ type: 'OpenUrl', taskId: 201n, url: '#sec' });
    executor.submit({ type: 'OpenUrl', taskId: 202n, url: '?q=1' });
    executor.submit({ type: 'OpenUrl', taskId: 203n, url: 'mailto:hi@example.com' });
    executor.submit({ type: 'OpenUrl', taskId: 204n, url: 'tel:+15551234' });
    executor.submit({ type: 'OpenUrl', taskId: 205n, url: 'http://example.com/page' });
    assert.deepEqual(windowObject.historyEntries, ['/ok', '#sec', '?q=1']);
    assert.deepEqual(
      windowObject.openedUrls.map((entry) => entry.url),
      ['mailto:hi@example.com', 'tel:+15551234', 'http://example.com/page']
    );
    executor.pollEvents();

    // HttpRequest with allowNetwork: true and allowedOrigins: null still blocks non-HTTP(S) & control chars
    const badHttpUrls = [
      'file:///etc/passwd',
      'data:text/plain,hello',
      'blob:https://example.com/1234',
      'javascript:alert(1)',
      'ftp://example.com/file',
      '//evil.example/steal',
      '/\\evil.example/steal',
      'https://api.example.com/a\nb',
      '\x00https://api.example.com/',
    ];
    for (const url of badHttpUrls) {
      executor.submit({
        type: 'HttpRequest',
        taskId: nextTaskId++,
        method: 'GET',
        url,
        headers: '',
        body: new Uint8Array(0),
      });
    }
    const httpErrors = executor.pollEvents();
    assert.equal(httpErrors.length, badHttpUrls.length);
    for (let i = 0; i < httpErrors.length; i++) {
      assert.equal(httpErrors[i].type, 'TaskError', `Expected TaskError for HttpRequest ${JSON.stringify(badHttpUrls[i])}`);
      assert.equal(httpErrors[i].errorCode, 400);
    }
    assert.equal(fetchedUrls.length, 0);

    // Allowed http: and https: pass
    executor.submit({
      type: 'HttpRequest',
      taskId: 300n,
      method: 'GET',
      url: 'http://example.com/ping',
      headers: '',
      body: new Uint8Array(0),
    });
    await sleep(10);
    assert.deepEqual(fetchedUrls, ['http://example.com/ping']);
    executor.dispose();
  });

  it('IndexedDbStorageAdapter retries after open failures/blocked and waits for tx.oncomplete / tx.onabort', async () => {
    const storeMap = new Map();
    let openAttempt = 0;
    let nextTransactionBehavior = 'complete';

    const fakeDatabase = {
      objectStoreNames: { contains: () => true },
      createObjectStore() {},
      transaction(_store, mode) {
        const transaction = {
          error: null,
          oncomplete: null,
          onerror: null,
          onabort: null,
          objectStore() {
            return {
              get(key) {
                const request = { result: undefined, error: null, onsuccess: null, onerror: null };
                queueMicrotask(() => {
                  request.result = storeMap.get(key);
                  request.onsuccess?.();
                });
                return request;
              },
              put(value, key) {
                const request = { error: null, onsuccess: null, onerror: null };
                const behavior = nextTransactionBehavior;
                queueMicrotask(() => {
                  if (behavior === 'complete') {
                    storeMap.set(key, value);
                    request.onsuccess?.();
                    setTimeout(() => transaction.oncomplete?.(), 10);
                  } else if (behavior === 'abort') {
                    request.onsuccess?.();
                    transaction.error = new Error('quota exceeded abort');
                    setTimeout(() => transaction.onabort?.(), 5);
                  } else if (behavior === 'txerror') {
                    transaction.error = new Error('tx failure');
                    setTimeout(() => transaction.onerror?.(), 5);
                  }
                });
                return request;
              },
              delete(key) {
                const request = { error: null, onsuccess: null, onerror: null };
                const behavior = nextTransactionBehavior;
                queueMicrotask(() => {
                  if (behavior === 'complete') {
                    storeMap.delete(key);
                    request.onsuccess?.();
                    setTimeout(() => transaction.oncomplete?.(), 10);
                  } else {
                    transaction.error = new Error('delete abort');
                    setTimeout(() => transaction.onabort?.(), 5);
                  }
                });
                return request;
              },
            };
          },
        };
        assert.ok(mode === 'readonly' || mode === 'readwrite');
        return transaction;
      },
    };

    const fakeIndexedDb = {
      open() {
        openAttempt++;
        if (openAttempt === 1) {
          throw new Error('sync open error');
        }
        const request = {
          result: fakeDatabase,
          error: null,
          onupgradeneeded: null,
          onsuccess: null,
          onerror: null,
          onblocked: null,
        };
        queueMicrotask(() => {
          if (openAttempt === 2) {
            request.error = new Error('async open error');
            request.onerror?.();
          } else if (openAttempt === 3) {
            request.onblocked?.();
          } else {
            request.onsuccess?.();
          }
        });
        return request;
      },
    };

    const adapter = new IndexedDbStorageAdapter('test-db', 'kv', fakeIndexedDb);

    // Attempts 1 (throw), 2 (onerror), 3 (onblocked) must reject AND reset _databasePromise
    await assert.rejects(() => adapter.get('k'), /sync open error/);
    await assert.rejects(() => adapter.get('k'), /async open error/);
    await assert.rejects(() => adapter.get('k'), /blocked/);

    // Attempt 4 succeeds!
    assert.equal(await adapter.get('k'), null);
    assert.equal(openAttempt, 4);

    // set() resolves ONLY after transaction.oncomplete (not request.onsuccess)
    let setResolved = false;
    nextTransactionBehavior = 'complete';
    const setPromise = adapter.set('k', new Uint8Array([7, 8])).then(() => {
      setResolved = true;
    });
    await sleep(2);
    assert.equal(setResolved, false, 'set() must wait for tx.oncomplete rather than resolving on req.onsuccess');
    await setPromise;
    assert.equal(setResolved, true);
    assert.deepEqual(Array.from(await adapter.get('k')), [7, 8]);

    // transaction.onabort rejects set() even after request.onsuccess fired
    nextTransactionBehavior = 'abort';
    await assert.rejects(() => adapter.set('k2', new Uint8Array([9])), /quota exceeded abort/);

    // transaction.onerror rejects set()
    nextTransactionBehavior = 'txerror';
    await assert.rejects(() => adapter.set('k3', new Uint8Array([10])), /tx failure/);

    // remove() rejects on transaction.onabort and resolves on transaction.oncomplete
    nextTransactionBehavior = 'abort';
    await assert.rejects(() => adapter.remove('k'), /delete abort/);
    nextTransactionBehavior = 'complete';
    assert.equal(await adapter.remove('k'), true);
    assert.equal(await adapter.get('k'), null);
  });

  it('executes Web Notifications across granted, default, denied, unsupported, throwing, and onNotification paths', async () => {
    // 0. CJNT notification payload round-trip
    const showPayload = encodeNotificationCmd({
      type: 'Show',
      notificationId: 7n,
      title: 'Build Complete',
      body: 'All checks passed',
      subtitle: 'CI',
      tag: 'build-status',
      urgency: NOTIFICATION_URGENCY_CRITICAL,
      actions: [{ actionId: 'open', label: 'Open Log' }],
    });
    const decodedShow = decodeNotificationCmd(showPayload);
    assert.equal(decodedShow.type, 'Show');
    assert.equal('kind' in decodedShow, false, 'NotificationCmd must use single discriminant field `type`');
    assert.equal(decodedShow.notificationId, 7n);
    assert.equal(decodedShow.title, 'Build Complete');
    assert.equal(decodedShow.body, 'All checks passed');
    assert.equal(decodedShow.subtitle, 'CI');
    assert.equal(decodedShow.tag, 'build-status');
    assert.equal(decodedShow.urgency, NOTIFICATION_URGENCY_CRITICAL);
    assert.deepEqual(decodedShow.actions, [{ actionId: 'open', label: 'Open Log' }]);

    const withdrawPayload = encodeNotificationCmd({ type: 'Withdraw', notificationId: 7n });
    const decodedWithdraw = decodeNotificationCmd(withdrawPayload);
    assert.equal(decodedWithdraw.type, 'Withdraw');
    assert.equal('kind' in decodedWithdraw, false);
    assert.equal(decodedWithdraw.notificationId, 7n);

    // Non-type discriminant (`kind` alone) must be rejected by encodeNotificationCmd (SSOT)
    assert.throws(
      () => encodeNotificationCmd({ kind: 1, notificationId: 7n, title: 'Legacy' }),
      (error) => error.code === 'UNKNOWN_OPCODE'
    );

    // 1. Granted permission: constructs Notification, emits Shown (interactive: false), handles onclick/onclose/Withdraw
    const constructed = [];
    let focusCount = 0;
    class GrantedNotification {
      static permission = 'granted';
      constructor(title, options) {
        this.title = title;
        this.options = options;
        this.closed = false;
        this.onclick = null;
        this.onclose = null;
        constructed.push(this);
      }
      close() {
        this.closed = true;
      }
    }
    const grantedWindow = {
      Notification: GrantedNotification,
      focus() {
        focusCount++;
      },
    };
    const grantedExecutor = new WebEffectExecutor({
      window: grantedWindow,
      storage: new MemoryStorageAdapter(),
    });
    grantedExecutor.submit({ type: 'Notification', taskId: 7n, payload: showPayload });
    assert.equal(constructed.length, 1);
    assert.equal(constructed[0].title, 'Build Complete');
    assert.equal(constructed[0].options.body, 'CI\nAll checks passed');
    assert.equal(constructed[0].options.tag, 'build-status');
    assert.equal(constructed[0].options.requireInteraction, true);

    let events = grantedExecutor.pollEvents();
    assert.deepEqual(events, [
      {
        type: 'Notification',
        taskId: 7n,
        change: NOTIFICATION_EVENT_SHOWN,
        interactive: false,
        actionId: '',
      },
    ]);

    // Non-wire dual object form (`command.title` without CJNT payload) is rejected cleanly with 400
    grantedExecutor.submit({ type: 'Notification', taskId: 99n, title: 'Not wire format' });
    events = grantedExecutor.pollEvents();
    assert.equal(events.length, 1);
    assert.equal(events[0].type, 'TaskError');
    assert.equal(events[0].errorCode, 400);

    // Click -> raises window and emits Activated
    constructed[0].onclick();
    assert.equal(focusCount, 1);
    assert.deepEqual(grantedExecutor.pollEvents(), [
      {
        type: 'Notification',
        taskId: 7n,
        change: NOTIFICATION_EVENT_ACTIVATED,
        interactive: false,
        actionId: '',
      },
    ]);

    // Withdraw -> closes notification and emits TaskOk + Withdrawn
    grantedExecutor.submit({ type: 'Notification', taskId: 8n, payload: withdrawPayload });
    assert.equal(constructed[0].closed, true);
    assert.deepEqual(grantedExecutor.pollEvents(), [
      { type: 'TaskOk', taskId: 8n },
      {
        type: 'Notification',
        taskId: 7n,
        change: NOTIFICATION_EVENT_WITHDRAWN,
        interactive: false,
        actionId: '',
      },
    ]);

    // Withdrawing an already-gone notification returns 404 TaskError
    grantedExecutor.submit({ type: 'Notification', taskId: 9n, payload: withdrawPayload });
    events = grantedExecutor.pollEvents();
    assert.equal(events.length, 1);
    assert.equal(events[0].type, 'TaskError');
    assert.equal(events[0].errorCode, 404);

    // Low-urgency notification -> silent: true and onclose -> Dismissed
    const lowPayload = encodeNotificationCmd({
      type: 'Show',
      notificationId: 10n,
      title: 'Quiet',
      body: 'Background sync',
      urgency: NOTIFICATION_URGENCY_LOW,
    });
    grantedExecutor.submit({ type: 'Notification', taskId: 10n, payload: lowPayload });
    assert.equal(constructed[1].options.silent, true);
    assert.equal(constructed[1].options.body, 'Background sync');
    grantedExecutor.pollEvents();
    constructed[1].onclose();
    assert.deepEqual(grantedExecutor.pollEvents(), [
      {
        type: 'Notification',
        taskId: 10n,
        change: NOTIFICATION_EVENT_DISMISSED,
        interactive: false,
        actionId: '',
      },
    ]);
    grantedExecutor.dispose();

    // 2. Default permission -> requestPermission resolves 'granted' or 'denied'
    let permissionResult = 'granted';
    let requestPermissionCalls = 0;
    const defaultConstructed = [];
    class DefaultNotification {
      static permission = 'default';
      static async requestPermission() {
        requestPermissionCalls++;
        return permissionResult;
      }
      constructor(title, options) {
        this.title = title;
        this.options = options;
        defaultConstructed.push(this);
      }
      close() {}
    }
    const defaultExecutor = new WebEffectExecutor({
      window: { Notification: DefaultNotification },
      storage: new MemoryStorageAdapter(),
    });
    const simpleShowPayload = encodeNotificationCmd({
      type: 'Show',
      notificationId: 20n,
      title: 'Hello',
      body: 'World',
    });
    defaultExecutor.submit({ type: 'Notification', taskId: 20n, payload: simpleShowPayload });
    assert.equal(defaultExecutor.pendingCount, 1);
    await sleep(5);
    assert.equal(requestPermissionCalls, 1);
    assert.equal(defaultConstructed.length, 1);
    assert.equal(defaultConstructed[0].title, 'Hello');
    assert.deepEqual(defaultExecutor.pollEvents(), [
      {
        type: 'Notification',
        taskId: 20n,
        change: NOTIFICATION_EVENT_SHOWN,
        interactive: false,
        actionId: '',
      },
    ]);

    // Legacy callback-based Notification.requestPermission(callback) (older Safari)
    const legacyConstructed = [];
    class LegacySafariNotification {
      static permission = 'default';
      static requestPermission(callback) {
        queueMicrotask(() => callback('granted'));
      }
      constructor(title, options) {
        this.title = title;
        this.options = options;
        legacyConstructed.push(this);
      }
      close() {}
    }
    const legacySafariExecutor = new WebEffectExecutor({
      window: { Notification: LegacySafariNotification },
      storage: new MemoryStorageAdapter(),
    });
    const legacyShowPayload = encodeNotificationCmd({
      type: 'Show',
      notificationId: 25n,
      title: 'Safari',
      body: 'Callback permission',
    });
    legacySafariExecutor.submit({ type: 'Notification', taskId: 25n, payload: legacyShowPayload });
    await sleep(5);
    assert.equal(legacyConstructed.length, 1);
    assert.deepEqual(legacySafariExecutor.pollEvents(), [
      {
        type: 'Notification',
        taskId: 25n,
        change: NOTIFICATION_EVENT_SHOWN,
        interactive: false,
        actionId: '',
      },
    ]);
    legacySafariExecutor.dispose();

    // Default -> denied returns 403 TaskError
    permissionResult = 'denied';
    const deniedRequestPayload = encodeNotificationCmd({
      type: 'Show',
      notificationId: 21n,
      title: 'Blocked',
      body: 'No permission',
    });
    defaultExecutor.submit({ type: 'Notification', taskId: 21n, payload: deniedRequestPayload });
    await sleep(5);
    events = defaultExecutor.pollEvents();
    assert.equal(events.length, 1);
    assert.equal(events[0].type, 'TaskError');
    assert.equal(events[0].taskId, 21n);
    assert.equal(events[0].errorCode, 403);

    // Cancellation while requestPermission is in flight suppresses event
    let resolveDeferredPermission;
    DefaultNotification.requestPermission = () =>
      new Promise((resolve) => {
        resolveDeferredPermission = resolve;
      });
    const cancelledPayload = encodeNotificationCmd({
      type: 'Show',
      notificationId: 22n,
      title: 'Cancelled',
      body: 'Should not show',
    });
    defaultExecutor.submit({ type: 'Notification', taskId: 22n, payload: cancelledPayload });
    assert.equal(defaultExecutor.cancel(22n), true);
    resolveDeferredPermission('granted');
    await sleep(5);
    assert.deepEqual(defaultExecutor.pollEvents(), []);
    assert.equal(defaultConstructed.length, 1);
    defaultExecutor.dispose();

    // 3. Already denied permission -> immediate 403 TaskError
    class DeniedNotification {
      static permission = 'denied';
    }
    const deniedPermissionExecutor = new WebEffectExecutor({
      window: { Notification: DeniedNotification },
      storage: new MemoryStorageAdapter(),
    });
    deniedPermissionExecutor.submit({
      type: 'Notification',
      taskId: 30n,
      payload: simpleShowPayload,
    });
    events = deniedPermissionExecutor.pollEvents();
    assert.equal(events.length, 1);
    assert.equal(events[0].type, 'TaskError');
    assert.equal(events[0].errorCode, 403);
    deniedPermissionExecutor.dispose();

    // 4. Throwing Notification constructor:
    // TypeError (Android Chrome Illegal constructor outside ServiceWorker) -> 501; other errors -> 500
    class ThrowingTypeErrorNotification {
      static permission = 'granted';
      constructor() {
        throw new TypeError('Illegal constructor');
      }
    }
    const throwingTypeErrorExecutor = new WebEffectExecutor({
      window: { Notification: ThrowingTypeErrorNotification },
      storage: new MemoryStorageAdapter(),
    });
    throwingTypeErrorExecutor.submit({
      type: 'Notification',
      taskId: 31n,
      payload: simpleShowPayload,
    });
    events = throwingTypeErrorExecutor.pollEvents();
    assert.equal(events.length, 1);
    assert.equal(events[0].type, 'TaskError');
    assert.equal(events[0].errorCode, 501);
    assert.match(events[0].message, /Illegal constructor/);
    throwingTypeErrorExecutor.dispose();

    class ThrowingGenericErrorNotification {
      static permission = 'granted';
      constructor() {
        throw new Error('Unexpected notification failure');
      }
    }
    const throwingGenericExecutor = new WebEffectExecutor({
      window: { Notification: ThrowingGenericErrorNotification },
      storage: new MemoryStorageAdapter(),
    });
    throwingGenericExecutor.submit({
      type: 'Notification',
      taskId: 32n,
      payload: simpleShowPayload,
    });
    events = throwingGenericExecutor.pollEvents();
    assert.equal(events.length, 1);
    assert.equal(events[0].type, 'TaskError');
    assert.equal(events[0].errorCode, 500);
    throwingGenericExecutor.dispose();

    // 4a. Preserves existing same-ID notification if re-show constructor throws,
    // and replaces/closes the old notification once a subsequent re-show succeeds
    let shouldThrowOnConstruct = false;
    const reShowInstances = [];
    class FlakyReShowNotification {
      static permission = 'granted';
      constructor(title, options) {
        if (shouldThrowOnConstruct) {
          throw new Error('Transient notification constructor error');
        }
        this.title = title;
        this.options = options;
        this.closed = false;
        this.onclick = null;
        this.onclose = null;
        reShowInstances.push(this);
      }
      close() {
        this.closed = true;
      }
    }
    const reShowExecutor = new WebEffectExecutor({
      window: { Notification: FlakyReShowNotification },
      storage: new MemoryStorageAdapter(),
    });
    const initialSameIdPayload = encodeNotificationCmd({
      type: 'Show',
      notificationId: 55n,
      title: 'Original Toast',
      body: 'Still visible',
    });
    const updatedSameIdPayload = encodeNotificationCmd({
      type: 'Show',
      notificationId: 55n,
      title: 'Updated Toast',
      body: 'New content',
    });
    const withdrawSameIdPayload = encodeNotificationCmd({
      type: 'Withdraw',
      notificationId: 55n,
    });

    reShowExecutor.submit({ type: 'Notification', taskId: 55n, payload: initialSameIdPayload });
    assert.equal(reShowInstances.length, 1);
    reShowExecutor.pollEvents();

    // Re-show with same ID throws -> emits TaskError but preserves tracking of original notification
    shouldThrowOnConstruct = true;
    reShowExecutor.submit({ type: 'Notification', taskId: 56n, payload: updatedSameIdPayload });
    events = reShowExecutor.pollEvents();
    assert.equal(events.length, 1);
    assert.equal(events[0].type, 'TaskError');
    assert.equal(events[0].taskId, 56n);
    assert.equal(events[0].errorCode, 500);
    assert.equal(reShowInstances[0].closed, false);

    // Original notification is still tracked: clicking it still emits Activated
    reShowInstances[0].onclick();
    assert.deepEqual(reShowExecutor.pollEvents(), [
      {
        type: 'Notification',
        taskId: 55n,
        change: NOTIFICATION_EVENT_ACTIVATED,
        interactive: false,
        actionId: '',
      },
    ]);

    // Subsequent re-show succeeds -> closes and detaches old notification, activates new one
    shouldThrowOnConstruct = false;
    reShowExecutor.submit({ type: 'Notification', taskId: 57n, payload: updatedSameIdPayload });
    assert.equal(reShowInstances.length, 2);
    assert.equal(reShowInstances[0].closed, true);
    assert.equal(reShowInstances[0].onclick, null);
    assert.equal(reShowInstances[0].onclose, null);
    assert.deepEqual(reShowExecutor.pollEvents(), [
      {
        type: 'Notification',
        taskId: 55n,
        change: NOTIFICATION_EVENT_SHOWN,
        interactive: false,
        actionId: '',
      },
    ]);

    // Withdraw closes the replacement notification cleanly
    reShowExecutor.submit({ type: 'Notification', taskId: 58n, payload: withdrawSameIdPayload });
    assert.equal(reShowInstances[1].closed, true);
    assert.deepEqual(reShowExecutor.pollEvents(), [
      { type: 'TaskOk', taskId: 58n },
      {
        type: 'Notification',
        taskId: 55n,
        change: NOTIFICATION_EVENT_WITHDRAWN,
        interactive: false,
        actionId: '',
      },
    ]);
    reShowExecutor.dispose();

    // 4b. Bounded _activeNotifications cap (MAX_ON_SCREEN = 256) evicts oldest with Lost
    const cappedInstances = [];
    class CappedNotification {
      static permission = 'granted';
      constructor(title, options) {
        this.title = title;
        this.options = options;
        this.onclick = null;
        this.onclose = null;
        cappedInstances.push(this);
      }
      close() {}
    }
    const cappedExecutor = new WebEffectExecutor({
      window: { Notification: CappedNotification },
      storage: new MemoryStorageAdapter(),
    });
    for (let index = 1; index <= 256; index++) {
      const payload = encodeNotificationCmd({
        type: 'Show',
        notificationId: BigInt(index),
        title: `Item ${index}`,
      });
      cappedExecutor.submit({ type: 'Notification', taskId: BigInt(index), payload });
    }
    cappedExecutor.pollEvents();
    const overflowPayload = encodeNotificationCmd({
      type: 'Show',
      notificationId: 257n,
      title: 'Item 257',
    });
    cappedExecutor.submit({ type: 'Notification', taskId: 257n, payload: overflowPayload });
    assert.deepEqual(cappedExecutor.pollEvents(), [
      {
        type: 'Notification',
        taskId: 257n,
        change: NOTIFICATION_EVENT_SHOWN,
        interactive: false,
        actionId: '',
      },
      {
        type: 'Notification',
        taskId: 1n,
        change: NOTIFICATION_EVENT_LOST,
        interactive: false,
        actionId: '',
      },
    ]);
    assert.equal(cappedInstances[0].onclick, null, 'evicted notification handlers must be detached');
    assert.equal(cappedInstances[0].onclose, null);
    cappedExecutor.dispose();

    // 5. Custom onNotification hook (headless / custom integration)
    const hookReceived = [];
    const customHookExecutor = new WebEffectExecutor({
      storage: new MemoryStorageAdapter(),
      onNotification: async (notificationCommand) => {
        hookReceived.push(notificationCommand);
        return { interactive: true };
      },
    });
    customHookExecutor.submit({ type: 'Notification', taskId: 40n, payload: showPayload });
    customHookExecutor.submit({ type: 'Notification', taskId: 41n, payload: withdrawPayload });
    await sleep(5);
    assert.equal(hookReceived.length, 2);
    assert.equal(hookReceived[0].type, 'Show');
    assert.equal(hookReceived[0].title, 'Build Complete');
    assert.equal(hookReceived[1].type, 'Withdraw');
    assert.equal(hookReceived[1].notificationId, 7n);
    assert.deepEqual(customHookExecutor.pollEvents(), [
      {
        type: 'Notification',
        taskId: 7n,
        change: NOTIFICATION_EVENT_SHOWN,
        interactive: true,
        actionId: '',
      },
      { type: 'TaskOk', taskId: 41n },
      {
        type: 'Notification',
        taskId: 7n,
        change: NOTIFICATION_EVENT_WITHDRAWN,
        interactive: false,
        actionId: '',
      },
    ]);
    customHookExecutor.dispose();
  });
});

describe('WebIntlBridge', () => {
  it('detects RTL locales/scripts and syncs <html lang> and dir attributes', () => {
    assert.equal(isRtlLocale('en'), false);
    assert.equal(isRtlLocale('en-US'), false);
    assert.equal(isRtlLocale('ar'), true);
    assert.equal(isRtlLocale('ar-SA'), true);
    assert.equal(isRtlLocale('he'), true);
    assert.equal(isRtlLocale('he-IL'), true);
    assert.equal(isRtlLocale('fa'), true);
    assert.equal(isRtlLocale('fa-IR'), true);
    assert.equal(isRtlLocale('ur-PK'), true);
    assert.equal(isRtlLocale('ku-Latn'), false);
    assert.equal(isRtlLocale('uz-Arab'), true);

    // Regression checks for previously drifted locales aligned with protocol/schema.toml & clever-i18n
    assert.equal(isRtlLocale('ku'), false);
    assert.equal(isRtlLocale('ha'), false);
    assert.equal(isRtlLocale('khw'), false);
    assert.equal(isRtlLocale('ks'), false);
    assert.equal(isRtlLocale('pbt'), false);
    assert.equal(isRtlLocale('ku-Arab'), true);
    assert.equal(isRtlLocale('ha-Arab'), true);
    assert.equal(isRtlLocale('ar-Latn'), false);
    assert.equal(isRtlLocale('azb'), true);
    assert.equal(isRtlLocale('glk'), true);
    assert.equal(isRtlLocale('mzn'), true);
    assert.equal(isRtlLocale('pnb'), true);
    assert.equal(isRtlLocale('ji'), true);
    assert.equal(isRtlLocale('syr'), true);
    assert.equal(isRtlLocale('zh-Yezi'), true);
    assert.equal(isRtlLocale('ber-Tfng'), true);
    assert.equal(isRtlLocale('zgh-Tfng'), true);
    assert.equal(isRtlLocale('tfng'), false);

    // BCP-47 strict script position: never match 4-letter subtags after regions or singletons (-u-/-x-)
    assert.equal(isRtlLocale('ar-EG-x-unix'), true);
    assert.equal(isRtlLocale('ar-u-ca-copt'), true);
    assert.equal(isRtlLocale('ar-x-test'), true);
    assert.equal(isRtlLocale('ar-419-x-latn'), true);
    assert.equal(isRtlLocale('en-x-arab'), false);
    assert.equal(isRtlLocale('en-US-x-hebr'), false);
    assert.equal(isRtlLocale('x-arab'), false);
    assert.equal(isRtlLocale('zh-yue-Hant'), false);
    assert.equal(isRtlLocale('ar-afb-Latn'), false);
    assert.equal(isRtlLocale('ar-aao-Arab-DZ'), true);

    const document = new MockDocument();
    const container = document.createElement('div');
    const intlBridge = new WebIntlBridge({ document, container, locale: 'en-US' });

    assert.equal(document.documentElement.getAttribute('lang'), 'en-US');
    assert.equal(document.documentElement.getAttribute('dir'), 'ltr');
    assert.equal(container.getAttribute('dir'), 'ltr');

    intlBridge.setLocale('ar-EG');
    assert.equal(intlBridge.isRtl, true);
    assert.equal(document.documentElement.getAttribute('lang'), 'ar-EG');
    assert.equal(document.documentElement.getAttribute('dir'), 'rtl');
    assert.equal(container.getAttribute('dir'), 'rtl');

    // Explicit direction override
    intlBridge.setDirection('ltr');
    assert.equal(intlBridge.isRtl, false);
    assert.equal(document.documentElement.getAttribute('dir'), 'ltr');
  });

  it('formats numbers, currencies, dates, and plural rules with LRU caching', () => {
    const document = new MockDocument();
    const intlBridge = new WebIntlBridge({ document, locale: 'en-US' });

    assert.equal(intlBridge.formatNumber(12345.6), '12,345.6');
    assert.equal(intlBridge.formatNumber(9876.5), '9,876.5');
    assert.equal(intlBridge.formatPercent(0.42), '42%');
    assert.ok(intlBridge.formatCurrency(19.99, 'USD').includes('19.99'));

    const formattedDate = intlBridge.formatDate(Date.UTC(2026, 0, 15), {
      timeZone: 'UTC',
      year: 'numeric',
      month: 'short',
      day: 'numeric',
    });
    assert.ok(formattedDate.includes('2026'));

    assert.equal(intlBridge.selectPlural(1), 'one');
    assert.equal(intlBridge.selectPlural(2), 'other');
    assert.equal(intlBridge.selectPlural(2, undefined, 'ar'), 'two');

    const statistics = intlBridge.getCacheStats();
    assert.ok(statistics.number.hits >= 1, 'NumberFormat cache should hit on repeated options');
    assert.ok(statistics.plural.hits >= 1, 'PluralRules cache should hit on repeated locale');
    intlBridge.clearCache();
    assert.equal(intlBridge.getCacheStats().number.size, 0);
  });
});

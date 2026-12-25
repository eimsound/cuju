// Permission-gated `OpenUrl` (History routing) and `HttpRequest` effects with URL validation.

function parseHeaderLines(rawHeaders) {
  const headers = {};
  if (!rawHeaders) return headers;
  const lines = rawHeaders.split(/\r?\n/);
  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const colonIndex = trimmed.indexOf(':');
    if (colonIndex <= 0) continue;
    const name = trimmed.slice(0, colonIndex).trim();
    const value = trimmed.slice(colonIndex + 1).trim();
    if (name) {
      headers[name] = value;
    }
  }
  return headers;
}

const ASCII_CONTROL_CHARACTER_PATTERN = /[\u0000-\u001f\u007f]/;
const OPEN_URL_ALLOWED_SCHEMES = new Set(['http:', 'https:', 'mailto:', 'tel:']);
const HTTP_ALLOWED_SCHEMES = new Set(['http:', 'https:']);

function isSafeRelativeRoute(trimmed) {
  return (
    (trimmed.startsWith('/') && !trimmed.startsWith('//') && !trimmed.startsWith('/\\')) ||
    trimmed.startsWith('#') ||
    trimmed.startsWith('?')
  );
}

function validateOpenUrl(rawUrl) {
  if (typeof rawUrl !== 'string' || ASCII_CONTROL_CHARACTER_PATTERN.test(rawUrl)) {
    return null;
  }
  const trimmed = rawUrl.trim();
  if (!trimmed) {
    return null;
  }
  if (isSafeRelativeRoute(trimmed)) {
    return { url: trimmed, isRelative: true, parsed: null };
  }
  let parsed;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (!OPEN_URL_ALLOWED_SCHEMES.has(parsed.protocol)) {
    return null;
  }
  return { url: trimmed, isRelative: false, parsed };
}

function validateHttpUrl(rawUrl, baseOrigin) {
  if (typeof rawUrl !== 'string' || ASCII_CONTROL_CHARACTER_PATTERN.test(rawUrl)) {
    return null;
  }
  const trimmed = rawUrl.trim();
  if (!trimmed) {
    return null;
  }
  let parsed;
  try {
    if (isSafeRelativeRoute(trimmed)) {
      if (!baseOrigin) {
        return null;
      }
      parsed = new URL(trimmed, baseOrigin);
    } else {
      parsed = new URL(trimmed);
    }
  } catch {
    return null;
  }
  if (!HTTP_ALLOWED_SCHEMES.has(parsed.protocol)) {
    return null;
  }
  return { url: trimmed, parsed };
}

/** `WebEffectExecutor` methods installed on its prototype by `mixinMethods`. */
export class NetworkMethods {
  _handleOpenUrl(taskId, url) {
    const validated = validateOpenUrl(url);
    if (!validated) {
      this.pushEvent({
        type: 'TaskError',
        taskId,
        errorCode: 400,
        message: `Rejected unsafe or invalid URL: ${String(url)}`,
      });
      return;
    }

    const { url: safeUrl, isRelative, parsed } = validated;
    let isSameOriginRoute = false;
    let routePath = safeUrl;
    if (
      !isRelative &&
      parsed &&
      this._routeInternalUrls &&
      this._location?.origin &&
      (parsed.protocol === 'http:' || parsed.protocol === 'https:') &&
      parsed.origin === this._location.origin
    ) {
      isSameOriginRoute = true;
      routePath = `${parsed.pathname}${parsed.search}${parsed.hash}`;
    }

    if (this._routeInternalUrls && (isRelative || isSameOriginRoute)) {
      if (this._history && typeof this._history.pushState === 'function') {
        this._history.pushState(null, '', routePath);
      }
      this.pushEvent({ type: 'UrlNavigated', taskId, urlPath: routePath });
      this.pushEvent({ type: 'TaskOk', taskId });
      return;
    }

    if (this._onOpenExternalUrl) {
      this._onOpenExternalUrl(safeUrl, taskId);
      this.pushEvent({ type: 'TaskOk', taskId });
      return;
    }

    if (this._window && typeof this._window.open === 'function') {
      this._window.open(safeUrl, '_blank', 'noopener,noreferrer');
      this.pushEvent({ type: 'TaskOk', taskId });
      return;
    }

    this.pushEvent({
      type: 'TaskError',
      taskId,
      errorCode: 501,
      message: 'No external URL handler available',
    });
  }

  _handleHttpRequest(taskId, command) {
    if (!this._allowNetwork) {
      this.pushEvent({
        type: 'TaskError',
        taskId,
        errorCode: 403,
        message: 'Network access denied by host policy (set allowNetwork: true)',
      });
      return;
    }

    const validated = validateHttpUrl(command.url, this._location?.origin ?? null);
    if (!validated) {
      this.pushEvent({
        type: 'TaskError',
        taskId,
        errorCode: 400,
        message: `Rejected unsafe or non-HTTP(S) URL: ${String(command.url)}`,
      });
      return;
    }

    if (this._allowedOrigins) {
      if (!this._allowedOrigins.includes(validated.parsed.origin)) {
        this.pushEvent({
          type: 'TaskError',
          taskId,
          errorCode: 403,
          message: `Origin not permitted by allowedOrigins policy: ${validated.url}`,
        });
        return;
      }
    }

    if (!this._fetch) {
      this.pushEvent({
        type: 'TaskError',
        taskId,
        errorCode: 501,
        message: 'fetch API is unavailable in this environment',
      });
      return;
    }

    const abortController = typeof AbortController !== 'undefined' ? new AbortController() : null;
    const entry = {
      kind: 'HttpRequest',
      abort: abortController ?? undefined,
      cancelled: false,
    };
    this._pending.set(taskId, entry);

    const method = (command.method || 'GET').toUpperCase();
    const headers = parseHeaderLines(command.headers);
    const requestOptions = {
      method,
      headers,
      signal: abortController?.signal,
    };
    if (method !== 'GET' && method !== 'HEAD' && command.body && command.body.byteLength > 0) {
      requestOptions.body = command.body;
    }

    Promise.resolve()
      .then(() => this._fetch(validated.url, requestOptions))
      .then(async (response) => {
        if (this._allowedOrigins && typeof response?.url === 'string' && response.url.length > 0) {
          const finalUrl = validateHttpUrl(response.url, this._location?.origin ?? null);
          if (!finalUrl || !this._allowedOrigins.includes(finalUrl.parsed.origin)) {
            try {
              response.body?.cancel?.();
            } catch {
              // Ignore stream cancel errors on rejected redirect
            }
            this._pending.delete(taskId);
            if (entry.cancelled || this._disposed) return;
            this.pushEvent({
              type: 'TaskError',
              taskId,
              errorCode: 403,
              message: `Redirected origin not permitted by allowedOrigins policy: ${response.url}`,
            });
            return;
          }
        }
        const buffer = await response.arrayBuffer();
        this._pending.delete(taskId);
        if (entry.cancelled || this._disposed) return;
        this.pushEvent({
          type: 'HttpResponse',
          taskId,
          statusCode: response.status >>> 0,
          body: new Uint8Array(buffer),
        });
      })
      .catch((error) => {
        this._pending.delete(taskId);
        if (entry.cancelled || this._disposed) return;
        this.pushEvent({
          type: 'TaskError',
          taskId,
          errorCode: error?.name === 'AbortError' ? 499 : 502,
          message: String(error?.message ?? error),
        });
      });
  }
}

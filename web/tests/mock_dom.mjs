// Lightweight zero-dependency Mock DOM for deterministic Node tests of DomPaintSink,
// NativeTextFieldHost, WebIntlBridge, WebEffectExecutor, and CujuWebRuntime.

export class MockElement {
  constructor(tagName, ownerDocument, namespaceURI = 'http://www.w3.org/1999/xhtml') {
    this.tagName = tagName.toUpperCase();
    this.localName = tagName.toLowerCase();
    this.ownerDocument = ownerDocument;
    this.namespaceURI = namespaceURI;
    this.parentNode = null;
    this.childNodes = [];
    this.attributes = new Map();
    this.style = {};
    this.textContent = '';
    this.value = '';
    this.type = '';
    this.placeholder = '';
    this.readOnly = false;
    this.disabled = false;
    this.spellcheck = false;
    this.autocomplete = '';
    this.selectionStart = 0;
    this.selectionEnd = 0;
    this.selectionDirection = 'none';
    this.width = 0;
    this.height = 0;
    this.src = '';
    this.alt = '';
    this._listeners = new Map();
    this._bounds = { left: 0, top: 0, width: 800, height: 600, right: 800, bottom: 600 };
  }

  get children() {
    return this.childNodes;
  }

  get isConnected() {
    let current = this;
    while (current.parentNode) {
      current = current.parentNode;
    }
    return Boolean(
      this.ownerDocument &&
        (current === this.ownerDocument.documentElement || current === this.ownerDocument)
    );
  }

  get firstChild() {
    return this.childNodes.length > 0 ? this.childNodes[0] : null;
  }

  get nextSibling() {
    if (!this.parentNode) return null;
    const index = this.parentNode.childNodes.indexOf(this);
    if (index < 0 || index + 1 >= this.parentNode.childNodes.length) return null;
    return this.parentNode.childNodes[index + 1];
  }

  setAttribute(name, value) {
    this.attributes.set(name, String(value));
  }

  getAttribute(name) {
    return this.attributes.has(name) ? this.attributes.get(name) : null;
  }

  removeAttribute(name) {
    this.attributes.delete(name);
    if (name === 'tabindex' && !this.ownerDocument?.blursLate) this._dropFocusIfLost();
  }

  hasAttribute(name) {
    return this.attributes.has(name);
  }

  appendChild(child) {
    if (child.parentNode) {
      child.parentNode.removeChild(child);
    }
    child.parentNode = this;
    this.childNodes.push(child);
    return child;
  }

  insertBefore(child, referenceNode) {
    if (referenceNode === null || referenceNode === undefined) {
      return this.appendChild(child);
    }
    if (child.parentNode) {
      child.parentNode.removeChild(child);
    }
    const index = this.childNodes.indexOf(referenceNode);
    if (index < 0) {
      return this.appendChild(child);
    }
    child.parentNode = this;
    this.childNodes.splice(index, 0, child);
    return child;
  }

  removeChild(child) {
    const index = this.childNodes.indexOf(child);
    if (index >= 0) {
      this.childNodes.splice(index, 1);
      child.parentNode = null;
      child.ownerDocument?.activeElement?._dropFocusIfLost?.();
    }
    return child;
  }

  contains(other) {
    let current = other;
    while (current) {
      if (current === this) return true;
      current = current.parentNode;
    }
    return false;
  }

  addEventListener(type, listener) {
    let listeners = this._listeners.get(type);
    if (!listeners) {
      listeners = new Set();
      this._listeners.set(type, listeners);
    }
    listeners.add(listener);
  }

  removeEventListener(type, listener) {
    const listeners = this._listeners.get(type);
    if (listeners) {
      listeners.delete(listener);
    }
  }

  dispatchEvent(rawEvent) {
    const event = typeof rawEvent === 'string' ? { type: rawEvent } : { ...rawEvent };
    event.target = event.target ?? this;
    event.defaultPrevented = false;
    event.propagationStopped = false;
    event.preventDefault = () => {
      event.defaultPrevented = true;
    };
    event.stopPropagation = () => {
      event.propagationStopped = true;
    };
    const listeners = this._listeners.get(event.type);
    if (listeners) {
      for (const listener of Array.from(listeners)) {
        listener(event);
      }
    }
    return !event.defaultPrevented;
  }

  setSelectionRange(start, end, direction = 'none') {
    this.selectionStart = start;
    this.selectionEnd = end;
    this.selectionDirection = direction ?? 'none';
  }

  get _focusable() {
    const isControl = ['input', 'textarea', 'button'].includes(this.localName);
    return this.attributes.has('tabindex') || (isControl && !this.disabled);
  }

  /** Browsers move focus to `<body>` when the focused element is detached or not focusable. */
  _dropFocusIfLost() {
    const document = this.ownerDocument;
    if (document?.activeElement === this && !(this.isConnected && this._focusable)) {
      document.activeElement = document.body;
    }
  }

  focus() {
    if (!this._focusable) return;
    if (this.ownerDocument) {
      const previous = this.ownerDocument.activeElement;
      if (previous && previous !== this) {
        this.ownerDocument.activeElement = this;
        previous.dispatchEvent({ type: 'blur' });
      } else {
        this.ownerDocument.activeElement = this;
      }
    }
    this.dispatchEvent({ type: 'focus' });
  }

  blur() {
    if (this.ownerDocument && this.ownerDocument.activeElement === this) {
      this.ownerDocument.activeElement = this.ownerDocument.body;
    }
    this.dispatchEvent({ type: 'blur' });
  }

  getBoundingClientRect() {
    return { ...this._bounds };
  }

  getContext() {
    return null;
  }
}

export class MockWindow {
  constructor(document) {
    this.document = document;
    this.devicePixelRatio = 1;
    this._listeners = new Map();
    this.historyEntries = [];
    this.openedUrls = [];
    this.location = {
      origin: 'https://cuju.local',
      pathname: '/',
      search: '',
      hash: '',
    };
    this.history = {
      pushState: (_state, _title, url) => {
        this.historyEntries.push(url);
        const parsed = new URL(url, this.location.origin);
        this.location.pathname = parsed.pathname;
        this.location.search = parsed.search;
        this.location.hash = parsed.hash;
      },
    };
    const store = new Map();
    this.localStorage = {
      get length() {
        return store.size;
      },
      key(index) {
        return Array.from(store.keys())[index] ?? null;
      },
      getItem(key) {
        return store.has(key) ? store.get(key) : null;
      },
      setItem(key, value) {
        store.set(key, String(value));
      },
      removeItem(key) {
        store.delete(key);
      },
      clear() {
        store.clear();
      },
    };
  }

  open(url, target, features) {
    this.openedUrls.push({ url, target, features });
    return null;
  }

  matchMedia(query) {
    return {
      media: query,
      matches: false,
      addEventListener() {},
      removeEventListener() {},
    };
  }

  addEventListener(type, listener) {
    let listeners = this._listeners.get(type);
    if (!listeners) {
      listeners = new Set();
      this._listeners.set(type, listeners);
    }
    listeners.add(listener);
  }

  removeEventListener(type, listener) {
    const listeners = this._listeners.get(type);
    if (listeners) listeners.delete(listener);
  }

  dispatchEvent(rawEvent) {
    const event = typeof rawEvent === 'string' ? { type: rawEvent } : rawEvent;
    const listeners = this._listeners.get(event.type);
    if (listeners) {
      for (const listener of Array.from(listeners)) {
        listener(event);
      }
    }
  }
}

export class MockDocument {
  constructor() {
    this.title = '';
    this.activeElement = null;
    /** Whether an element keeps focus when it loses its `tabindex`, until the next rendering update. */
    this.blursLate = false;
    this.documentElement = new MockElement('html', this);
    this.body = new MockElement('body', this);
    this.documentElement.appendChild(this.body);
    this.defaultView = new MockWindow(this);
  }

  createElement(tag) {
    return new MockElement(tag, this);
  }

  createElementNS(namespace, tag) {
    return new MockElement(tag, this, namespace);
  }
}

export function walkElements(root, callback) {
  callback(root);
  for (const child of root.childNodes) {
    walkElements(child, callback);
  }
}

export function queryAllByTag(root, tag) {
  const target = tag.toUpperCase();
  const matches = [];
  walkElements(root, (element) => {
    if (element.tagName === target) matches.push(element);
  });
  return matches;
}

export function queryByAttribute(root, attributeName, expectedValue) {
  let found = null;
  walkElements(root, (element) => {
    if (!found && element.getAttribute(attributeName) === expectedValue) {
      found = element;
    }
  });
  return found;
}

export function collectAllText(root) {
  const parts = [];
  walkElements(root, (element) => {
    if (element.textContent) parts.push(element.textContent);
  });
  return parts;
}

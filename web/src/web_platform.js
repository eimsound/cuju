// Cuju Web Native DOM Runtime orchestrating CujuWasmHost, DomPaintSink,
// NativeTextFieldHost, WebEffectExecutor, WebIntlBridge, browser events,
// PlatformCmd execution, smart frame scheduling, and Dev Error Overlay.

import { DomPaintSink } from './dom_paint_sink.js';
import { WebEffectExecutor } from './effects.js';
import { WebIntlBridge } from './intl_bridge.js';
import { NativeTextFieldHost } from './native_text_field.js';
import { CujuWasmHost } from './wasm_host.js';
import { mapDomKeyToCujuKeyCode, extractKeyModifiers } from './web_platform/dom_input.js';
import { FrameLoopMethods } from './web_platform/frame_loop.js';
import { PlatformCommandMethods } from './web_platform/platform_cmds.js';
import { PopupMethods } from './web_platform/popups.js';
import { ErrorOverlayMethods } from './web_platform/error_overlay.js';
import { A11yInputMethods } from './web_platform/a11y_input.js';
import { ListenerMethods } from './web_platform/listeners.js';
import { TrappedAnswers } from './web_platform/trapped_answers.js';
import { mixinMethods } from './mixin.js';

export {
  extractKeyModifiers,
  mapDomKeyToCujuKeyCode,
  mapDomPointerButton,
} from './web_platform/dom_input.js';

/**
 * Full Web Native DOM runtime binding a Cuju Wasm app to a DOM container.
 */
export class CujuWebRuntime {
  /**
   * @param {HTMLElement} container
   * @param {CujuWasmHost} wasmHost
   * @param {object} [options]
   */
  constructor(container, wasmHost, options = {}) {
    if (!container) {
      throw new Error('CujuWebRuntime requires a container element');
    }
    if (!wasmHost) {
      throw new Error('CujuWebRuntime requires a CujuWasmHost instance');
    }

    this._container = container;
    this._wasm = wasmHost;
    this._document =
      options.document ??
      container.ownerDocument ??
      (typeof document !== 'undefined' ? document : null);
    this._window =
      options.window ??
      this._document?.defaultView ??
      (typeof globalThis.window !== 'undefined' ? globalThis.window : null);

    this._initializeOptionFields(options);
    this._prepareContainer(container);

    // Subsystems
    const resolvedFontFamily = options.defaultFontFamily ?? options.fontFamily;
    this._ownsTextFields = !options.textFieldHost;
    this._textFields = options.textFieldHost ?? this._createTextFieldHost(resolvedFontFamily);
    this._paintSink = options.paintSink ?? this._createPaintSink(options, resolvedFontFamily);
    this._paintSink.onFontLoaded = () => {
      if (this._initialized) this._queueProportionalAdvances();
    };
    this._effects = options.effectExecutor ?? this._createEffectExecutor(options);
    this._intl =
      options.intlBridge ??
      new WebIntlBridge({
        document: this._document,
        container,
        locale: options.locale,
        direction: options.direction,
        cacheCapacity: options.cacheCapacity,
      });

    this._mountPopupOverlayRoot();
    this._initializeRuntimeState(options);
    this._attachListeners();
  }

  _initializeOptionFields(options) {
    this._developmentMode = Boolean(options.devMode);
    this._renderFlags = options.renderFlags ?? 0;
    this._autoSchedule = options.autoSchedule !== false;
    this._suppressContextMenu = options.suppressContextMenu !== false;
    this._clipToVisualViewport = Boolean(options.clipToVisualViewport);
    this._touchAction =
      options.touchAction === undefined
        ? 'none'
        : options.touchAction === false || options.touchAction === null
          ? null
          : String(options.touchAction);
    this._hasSaveFileWriter = !options.effectExecutor && typeof options.onWriteFile !== 'function';
    this._fileDialogFocusFallbackDelayMilliseconds =
      typeof options.fileDialogFocusFallbackDelayMs === 'number'
        ? options.fileDialogFocusFallbackDelayMs
        : null;
    this._clipboardOverride = options.clipboard ?? null;
    this._onOpenFileDialog =
      typeof options.onOpenFileDialog === 'function' ? options.onOpenFileDialog : null;
    this._onDecodeImage =
      typeof options.onDecodeImage === 'function' ? options.onDecodeImage : null;
    this._onCloseRequested =
      typeof options.onCloseRequested === 'function' ? options.onCloseRequested : null;
    this._onTrap = typeof options.onTrap === 'function' ? options.onTrap : null;
    this._onPaintError = typeof options.onPaintError === 'function' ? options.onPaintError : null;
    this._onFrame = typeof options.onFrame === 'function' ? options.onFrame : null;
    this._maxImageSize =
      typeof options.maxImageSize === 'number' &&
      Number.isFinite(options.maxImageSize) &&
      options.maxImageSize > 0
        ? Math.floor(options.maxImageSize)
        : 16384;
  }

  _prepareContainer(container) {
    // Make container focusable for keyboard input without showing an outline
    if (!container.getAttribute?.('tabindex')) {
      container.setAttribute?.('tabindex', '0');
    }
    if (container.style) {
      if (!container.style.position || container.style.position === 'static') {
        container.style.position = 'relative';
      }
      container.style.outline = 'none';
      container.style.userSelect = 'none';
      if (this._touchAction !== null) {
        this._previousContainerTouchAction = container.style.touchAction ?? '';
        container.style.touchAction = this._touchAction;
      } else {
        this._previousContainerTouchAction = null;
      }
    } else {
      this._previousContainerTouchAction = null;
    }
  }

  _createTextFieldHost(fontFamily) {
    return new NativeTextFieldHost({
      document: this._document,
      fontFamily,
      onInputEvent: (event) => this.enqueueInput(event),
      onKeyIntercept: (event) => {
        this.enqueueInput({
          type: 'KeyDown',
          keyCode: mapDomKeyToCujuKeyCode(event),
          mods: extractKeyModifiers(event),
          repeat: Boolean(event.repeat),
        });
        return true;
      },
    });
  }

  _createPaintSink(options, defaultFontFamily) {
    return new DomPaintSink(this._container, {
      document: this._document,
      textFieldHost: this._textFields,
      displayScale: options.displayScale ?? options.scale ?? (this._window?.devicePixelRatio || 1),
      maxImageSize: options.maxImageSize,
      maxGlyphDriftPx: options.maxGlyphDriftPx,
      defaultFontFamily,
      monoFontFamily: options.monoFontFamily,
      measureText: options.measureText,
      resolveImageUrl: options.resolveImageUrl,
    });
  }

  _createEffectExecutor(options) {
    return new WebEffectExecutor({
      window: this._window,
      history: options.history,
      location: options.location,
      storage: options.storage,
      useIndexedDb: options.useIndexedDb,
      indexedDbName: options.indexedDbName,
      storagePrefix: options.storagePrefix,
      allowNetwork: options.allowNetwork,
      allowedOrigins: options.allowedOrigins,
      routeInternalUrls: options.routeInternalUrls,
      fetch: options.fetch,
      onOpenExternalUrl: options.onOpenExternalUrl,
      onReadFile: options.onReadFile,
      onWriteFile:
        typeof options.onWriteFile === 'function'
          ? options.onWriteFile
          : (command) => this._writeGrantedSaveFile(command),
      onOpenWindow: options.onOpenWindow,
      onCloseWindow: options.onCloseWindow,
      onNotification: options.onNotification,
      onEvent: () => {
        if (this._autoSchedule && this._initialized) {
          this.requestFrame();
        }
      },
    });
  }

  _mountPopupOverlayRoot() {
    // Dedicated popup overlay root (preserved across root paint reconciliations)
    this._popupOverlayRoot = this._document.createElement('div');
    this._popupOverlayRoot.setAttribute('data-cuju-popup-root', '1');
    const popupStyle = this._popupOverlayRoot.style;
    popupStyle.position = 'absolute';
    popupStyle.left = '0px';
    popupStyle.top = '0px';
    popupStyle.width = '100%';
    popupStyle.height = '100%';
    popupStyle.pointerEvents = 'none';
    popupStyle.zIndex = '1000';
    this._container.appendChild(this._popupOverlayRoot);
    this._paintSink.preserveRootChild(this._popupOverlayRoot);

    /** @type {Map<bigint, { popupId: bigint, element: HTMLElement, anchor: number[], width: number, height: number, placement: number, lightDismiss: boolean }>} */
    this._popups = new Map();
  }

  _initializeRuntimeState(options) {
    // Runtime state
    this._pendingInputs = [];
    this._trappedAnswers = new TrappedAnswers();
    this._animationFrameId = null;
    this._delayTimerId = null;
    this._disposed = false;
    this._initialized = false;
    this._quitting = false;

    this._viewport = {
      width: options.width ?? 800,
      height: options.height ?? 600,
      scale: options.scale ?? (this._window?.devicePixelRatio || 1),
    };
    this._forcedDark = options.darkMode ?? null;
    this._appearance = {
      dark: Boolean(this._forcedDark ?? this._queryMedia('(prefers-color-scheme: dark)')),
      highContrast: this._queryMedia('(prefers-contrast: more)'),
      reducedMotion: this._queryMedia('(prefers-reduced-motion: reduce)'),
      accentRgba8: options.accentRgba8 ?? 0x3b82f6ff,
    };

    this._title = '';
    this._cursor = 'default';
    this._imeState = { enabled: false, x: 0, y: 0, width: 0, height: 0 };
    this._nextBitmapId = 1;
    this._lastHeader = null;
    this._lastTrapInformation = null;
    this._errorOverlayElement = null;
    this._frameCount = 0;
    this._forceFullRebuildNextFrame = false;

    // Event listener & observer cleanup list
    this._cleanups = [];
    this._devicePixelRatioCleanup = null;
    this._capturedPointerIds = new Set();
    this._activeFileDialogCleanups = new Set();
    this._saveFileHandles = new Map();
    this._fallbackClipboardText = '';
    this._hasFallbackClipboard = false;
    this._pendingPasteClipboardEvents = new WeakSet();
    this._suppressNextRequestClipboardInCurrentFrame = false;
  }

  get wasmHost() {
    return this._wasm;
  }

  get paintSink() {
    return this._paintSink;
  }

  get textFieldHost() {
    return this._textFields;
  }

  get effects() {
    return this._effects;
  }

  get intl() {
    return this._intl;
  }

  get popupOverlayRoot() {
    return this._popupOverlayRoot;
  }

  get title() {
    return this._title;
  }

  get cursor() {
    return this._cursor;
  }

  get imeState() {
    return { ...this._imeState };
  }

  get lastHeader() {
    return this._lastHeader;
  }

  get lastTrapInfo() {
    return this._lastTrapInformation;
  }

  get errorOverlayElement() {
    return this._errorOverlayElement;
  }

  _queryMedia(query) {
    if (this._window && typeof this._window.matchMedia === 'function') {
      try {
        return Boolean(this._window.matchMedia(query).matches);
      } catch {
        return false;
      }
    }
    return false;
  }

  _measureContainerSize(observedSize = null) {
    if (typeof this._container.getBoundingClientRect === 'function') {
      const bounds = this._container.getBoundingClientRect();
      if (bounds && bounds.width > 0 && bounds.height > 0) {
        return { width: Math.round(bounds.width), height: Math.round(bounds.height) };
      }
    }
    if (observedSize && observedSize.width > 0 && observedSize.height > 0) {
      return { width: Math.round(observedSize.width), height: Math.round(observedSize.height) };
    }
    if (this._container.clientWidth > 0 && this._container.clientHeight > 0) {
      return {
        width: Math.round(this._container.clientWidth),
        height: Math.round(this._container.clientHeight),
      };
    }
    return { width: this._viewport.width, height: this._viewport.height };
  }

  /**
   * Reads CSS safe-area insets (`top`, `right`, `bottom`, `left`) in CSS pixels without
   * mutating the DOM. Reads the CSS custom properties:
   * - `--cuju-safe-area-inset-top`
   * - `--cuju-safe-area-inset-right`
   * - `--cuju-safe-area-inset-bottom`
   * - `--cuju-safe-area-inset-left`
   * (falling back to `--safe-area-inset-{top,right,bottom,left}`) from computed styles on
   * the container or `document.documentElement`, defaulting each edge to `0`.
   *
   * Example CSS in the host page:
   * ```css
   * :root {
   *   --cuju-safe-area-inset-top: env(safe-area-inset-top);
   *   --cuju-safe-area-inset-right: env(safe-area-inset-right);
   *   --cuju-safe-area-inset-bottom: env(safe-area-inset-bottom);
   *   --cuju-safe-area-inset-left: env(safe-area-inset-left);
   * }
   * ```
   * @returns {{ top: number, right: number, bottom: number, left: number }}
   */
  getSafeAreaInsets() {
    const emptyInsets = { top: 0, right: 0, bottom: 0, left: 0 };
    if (!this._window || typeof this._window.getComputedStyle !== 'function') {
      return emptyInsets;
    }
    let containerStyle = null;
    let rootStyle = null;
    try {
      containerStyle = this._window.getComputedStyle(this._container);
    } catch {
      containerStyle = null;
    }
    if (this._document?.documentElement) {
      try {
        rootStyle = this._window.getComputedStyle(this._document.documentElement);
      } catch {
        rootStyle = null;
      }
    }
    return {
      top: readSafeAreaEdgePixels('top', containerStyle, rootStyle),
      right: readSafeAreaEdgePixels('right', containerStyle, rootStyle),
      bottom: readSafeAreaEdgePixels('bottom', containerStyle, rootStyle),
      left: readSafeAreaEdgePixels('left', containerStyle, rootStyle),
    };
  }

  /**
   * Initializes the Wasm core with current container size, DPR, and appearance,
   * and executes the initial paint frame.
   */
  init() {
    if (this._disposed) {
      throw new Error('CujuWebRuntime has been disposed');
    }
    const { width, height } = this._measureViewportSize();
    const scale = this._viewport.scale > 0 ? this._viewport.scale : 1;
    this._viewport.width = width;
    this._viewport.height = height;
    if (typeof this._paintSink.setDisplayScale === 'function') {
      this._paintSink.setDisplayScale(scale);
    }

    const widthPixels = Math.max(1, Math.round(width * scale));
    const heightPixels = Math.max(1, Math.round(height * scale));
    this._wasm.init(widthPixels, heightPixels, scale, this._appearance.dark);
    this._initialized = true;
    this._queueProportionalAdvances();

    return this.stepOnce([
      {
        type: 'Appearance',
        dark: this._appearance.dark,
        highContrast: this._appearance.highContrast,
        reducedMotion: this._appearance.reducedMotion,
        accentRgba8: this._appearance.accentRgba8,
      },
    ]);
  }

  /**
   * Returns combined runtime, Wasm memory, PaintSink, popup, and effect diagnostics.
   */
  getStats() {
    return {
      frameCount: this._frameCount,
      initialized: this._initialized,
      disposed: this._disposed,
      viewport: { ...this._viewport },
      appearance: { ...this._appearance },
      title: this._title,
      cursor: this._cursor,
      activePopups: this._popups.size,
      pendingInputs: this._pendingInputs.length,
      pendingEffects: this._effects.pendingCount,
      hasErrorOverlay: this._errorOverlayElement !== null,
      lastTrapInfo: this._lastTrapInformation,
      wasm: this._wasm.getMemoryStats(),
      paintSink: this._paintSink.getStats(),
      intl: {
        locale: this._intl.locale,
        direction: this._intl.direction,
        cache: this._intl.getCacheStats(),
      },
    };
  }

  /**
   * Stops scheduling, detaches all DOM/window listeners, clears popups and error overlay,
   * and disposes PaintSink, Effects, and (optionally) WasmHost.
   * @param {{ disposeWasm?: boolean }} [options]
   */
  dispose(options = {}) {
    if (this._disposed) return;
    this._disposed = true;
    this._cancelScheduledFrame();

    for (let i = this._cleanups.length - 1; i >= 0; i--) {
      try {
        this._cleanups[i]();
      } catch {
        // Ignore cleanup errors
      }
    }
    this._cleanups.length = 0;

    if (this._activeFileDialogCleanups) {
      for (const abortFileDialog of Array.from(this._activeFileDialogCleanups)) {
        try {
          abortFileDialog();
        } catch {
          // Ignore file dialog cleanup errors
        }
      }
      this._activeFileDialogCleanups.clear();
    }
    this._saveFileHandles?.clear();
    this._suppressNextRequestClipboardInCurrentFrame = false;

    if (this._capturedPointerIds) {
      for (const pointerId of Array.from(this._capturedPointerIds)) {
        this._releasePointerCapture?.(pointerId);
      }
      this._capturedPointerIds.clear();
    }

    if (this._container.style && this._previousContainerTouchAction !== null) {
      this._container.style.touchAction = this._previousContainerTouchAction;
    }

    for (const popupId of Array.from(this._popups.keys())) {
      this.closePopup(popupId);
    }
    if (this._popupOverlayRoot.parentNode) {
      this._popupOverlayRoot.parentNode.removeChild(this._popupOverlayRoot);
    }
    this.dismissErrorOverlay();
    this._effects.dispose();
    this._paintSink.dispose();
    if (this._ownsTextFields) {
      this._textFields.dispose();
    }
    if (options.disposeWasm !== false) {
      this._wasm.dispose();
    }
  }
}

mixinMethods(
  CujuWebRuntime,
  FrameLoopMethods,
  PlatformCommandMethods,
  PopupMethods,
  ErrorOverlayMethods,
  ListenerMethods,
  A11yInputMethods,
);

/**
 * Convenience entry point: loads a Cuju Wasm module (or uses a provided `CujuWasmHost`),
 * mounts `CujuWebRuntime` onto `container`, initializes it, and renders the first frame.
 * @param {HTMLElement} container
 * @param {object} options
 * @returns {Promise<CujuWebRuntime>}
 */
export async function mountCujuApp(container, options = {}) {
  const wasmSource = options.wasm ?? options.wasmUrl;
  const wasmHost =
    options.wasmHost ??
    (await CujuWasmHost.load(wasmSource, {
      imports: options.imports,
      fetch: options.fetch,
      autoRecover: options.autoRecover,
      snapshotOnChange: options.snapshotOnChange,
      onStdout: options.onStdout,
      onStderr: options.onStderr,
    }));

  const runtime = new CujuWebRuntime(container, wasmHost, options);
  runtime.init();
  return runtime;
}

function readSafeAreaEdgePixels(edgeName, containerStyle, rootStyle) {
  const propertyNames = [
    `--cuju-safe-area-inset-${edgeName}`,
    `--safe-area-inset-${edgeName}`,
  ];
  for (const styleDeclaration of [containerStyle, rootStyle]) {
    if (!styleDeclaration || typeof styleDeclaration.getPropertyValue !== 'function') {
      continue;
    }
    for (const propertyName of propertyNames) {
      const rawValue = styleDeclaration.getPropertyValue(propertyName);
      if (typeof rawValue === 'string' && rawValue.trim().length > 0) {
        const parsedPixels = Number.parseFloat(rawValue);
        if (Number.isFinite(parsedPixels) && parsedPixels >= 0) {
          return parsedPixels;
        }
      }
    }
  }
  return 0;
}

// Browser event wiring: pointer, keyboard, IME, drag-and-drop, resize, DPR, and appearance.

import { KEY_ESCAPE, KEY_TAB } from '../protocol.js';
import { utf16OffsetToUtf8ByteOffset } from '../native_text_field.js';
import { mapDomKeyToCujuKeyCode, extractKeyModifiers, mapDomPointerButton } from './dom_input.js';

const VISUAL_VIEWPORT_ZOOM_THRESHOLD = 1.01;

/** `CujuWebRuntime` methods installed on its prototype by `mixinMethods`. */
export class ListenerMethods {
  /** Registration order is observable (dispose removes in reverse); keep the call sequence. */
  _attachListeners() {
    this._attachPointerListeners();
    this._attachWheelListener();
    this._attachKeyListeners();
    this._attachA11yInputListeners();
    this._attachCompositionListeners();
    this._attachDragAndDropListeners();
    this._attachContextMenuListener();
    this._attachPasteListener();
    this._attachWindowFocusListeners();
    this._watchContainerResize();
    this._watchVisualViewport();
    this._watchDevicePixelRatio();
    this._watchAppearanceQueries();
  }

  _addListener(target, type, listener, options) {
    if (!target || typeof target.addEventListener !== 'function') return;
    target.addEventListener(type, listener, options);
    this._cleanups.push(() => target.removeEventListener(type, listener, options));
  }

  /** Pointer coordinates of `event` relative to the container. */
  _localPoint(event) {
    if (typeof this._container.getBoundingClientRect === 'function') {
      const bounds = this._container.getBoundingClientRect();
      return { x: event.clientX - bounds.left, y: event.clientY - bounds.top };
    }
    return { x: event.clientX ?? 0, y: event.clientY ?? 0 };
  }

  _attachPointerListeners() {
    this._addListener(this._container, 'pointermove', (event) => {
      const { x, y } = this._localPoint(event);
      this.enqueueInput({
        type: 'PointerMove',
        x,
        y,
        mods: extractKeyModifiers(event),
      });
    });

    this._addListener(this._container, 'pointerdown', (event) => {
      const { x, y } = this._localPoint(event);
      // Light-dismiss popups when clicking outside popup elements
      for (const [popupId, record] of Array.from(this._popups.entries())) {
        if (
          record.lightDismiss &&
          record.element !== event.target &&
          !record.element.contains?.(event.target)
        ) {
          this.closePopup(popupId);
        }
      }
      if (this._isA11yPress(event)) return;
      if (this._shouldCapturePointer(event)) {
        this._capturePointer(event.pointerId);
      }
      this.enqueueInput({
        type: 'PointerDown',
        x,
        y,
        button: mapDomPointerButton(event.button),
        clickCount: event.detail > 0 ? event.detail : 1,
        mods: extractKeyModifiers(event),
      });
    });

    this._addListener(this._container, 'pointerup', (event) => {
      if (this._isA11yPress(event)) return;
      this._releasePointerCapture(event.pointerId);
      const { x, y } = this._localPoint(event);
      this.enqueueInput({
        type: 'PointerUp',
        x,
        y,
        button: mapDomPointerButton(event.button),
        mods: extractKeyModifiers(event),
      });
    });

    this._addListener(this._container, 'pointerleave', () => {
      this.enqueueInput({ type: 'PointerLeave' });
    });

    this._addListener(this._container, 'pointercancel', (event) => {
      this._releasePointerCapture(event?.pointerId);
      this.enqueueInput({ type: 'PointerCancel' });
    });
  }

  _shouldCapturePointer(event) {
    if (event.pointerId == null) {
      return false;
    }
    const target = event.target;
    if (
      this._errorOverlayElement &&
      target &&
      (target === this._errorOverlayElement || this._errorOverlayElement.contains?.(target))
    ) {
      return false;
    }
    if (target && typeof target.tagName === 'string') {
      const tagName = target.tagName.toUpperCase();
      if (
        tagName === 'BUTTON' ||
        tagName === 'INPUT' ||
        tagName === 'TEXTAREA' ||
        tagName === 'SELECT' ||
        tagName === 'A'
      ) {
        return false;
      }
    }
    return true;
  }

  _capturePointer(pointerId) {
    if (pointerId == null || typeof this._container.setPointerCapture !== 'function') {
      return;
    }
    try {
      this._container.setPointerCapture(pointerId);
      this._capturedPointerIds?.add(pointerId);
    } catch {
      // Synthetic or already-released pointer events may reject capture
    }
  }

  _releasePointerCapture(pointerId) {
    if (pointerId == null) {
      return;
    }
    const wasCaptured = this._capturedPointerIds?.delete(pointerId) ?? false;
    if (typeof this._container.releasePointerCapture !== 'function') {
      return;
    }
    try {
      if (
        wasCaptured ||
        (typeof this._container.hasPointerCapture === 'function' &&
          this._container.hasPointerCapture(pointerId))
      ) {
        this._container.releasePointerCapture(pointerId);
      }
    } catch {
      // Ignore release errors for synthetic or already-released pointers
    }
  }

  _attachWheelListener() {
    this._addListener(
      this._container,
      'wheel',
      (event) => {
        const { x, y } = this._localPoint(event);
        let dx = event.deltaX ?? 0;
        let dy = event.deltaY ?? 0;
        if (event.deltaMode === 1) {
          dx *= 16;
          dy *= 16;
        } else if (event.deltaMode === 2) {
          dx *= this._viewport.width || 800;
          dy *= this._viewport.height || 600;
        }
        this.enqueueInput({
          type: 'Scroll',
          x,
          y,
          dx,
          dy,
          mods: extractKeyModifiers(event),
        });
      },
      { passive: true }
    );
  }

  _attachKeyListeners() {
    this._addListener(this._container, 'keydown', (event) => this._handleKeyDown(event));

    this._addListener(this._container, 'keyup', (event) => {
      this.enqueueInput({
        type: 'KeyUp',
        keyCode: mapDomKeyToCujuKeyCode(event),
        mods: extractKeyModifiers(event),
      });
    });
  }

  _handleKeyDown(event) {
    if (event.isComposing || event.keyCode === 229) return;
    if (this._handleA11yAdjustKey(event)) return;
    const keyCode = mapDomKeyToCujuKeyCode(event);
    const modifiers = extractKeyModifiers(event);
    const isBrowserZoomShortcut =
      (event.ctrlKey || event.metaKey) &&
      !event.altKey &&
      (event.key === '=' ||
        event.key === '+' ||
        event.key === '-' ||
        event.key === '0' ||
        event.code === 'Equal' ||
        event.code === 'Minus' ||
        event.code === 'Digit0' ||
        event.code === 'NumpadAdd' ||
        event.code === 'NumpadSubtract' ||
        event.code === 'Numpad0');
    if (
      (keyCode === KEY_TAB || isBrowserZoomShortcut) &&
      typeof event.preventDefault === 'function'
    ) {
      event.preventDefault();
    }
    if (keyCode === KEY_ESCAPE) {
      for (const [popupId, record] of Array.from(this._popups.entries())) {
        if (record.lightDismiss) this.closePopup(popupId);
      }
    }
    this.enqueueInput({
      type: 'KeyDown',
      keyCode,
      mods: modifiers,
      repeat: Boolean(event.repeat),
    });
    if (
      this._textFields.getActiveFieldId() === 0n &&
      typeof event.key === 'string' &&
      event.key.length === 1 &&
      !event.ctrlKey &&
      !event.metaKey &&
      !event.altKey
    ) {
      this.enqueueInput({ type: 'TextInput', text: event.key });
    }
  }

  _attachCompositionListeners() {
    this._addListener(this._container, 'compositionupdate', (event) => {
      if (this._textFields.getActiveFieldId() !== 0n) return;
      const text = typeof event.data === 'string' ? event.data : '';
      this.enqueueInput({
        type: 'ImePreedit',
        cursorStart: 0,
        cursorEnd: utf16OffsetToUtf8ByteOffset(text, text.length),
        text,
      });
    });

    this._addListener(this._container, 'compositionend', (event) => {
      if (this._textFields.getActiveFieldId() !== 0n) return;
      const text = typeof event.data === 'string' ? event.data : '';
      this.enqueueInput({ type: 'ImePreedit', cursorStart: 0, cursorEnd: 0, text: '' });
      if (text) {
        this.enqueueInput({ type: 'TextInput', text });
      }
    });
  }

  _attachDragAndDropListeners() {
    this._addListener(this._container, 'dragover', (event) => {
      if (typeof event.preventDefault === 'function') {
        event.preventDefault();
      }
    });

    this._addListener(this._container, 'drop', (event) => {
      if (typeof event.preventDefault === 'function') {
        event.preventDefault();
      }
      const files = event.dataTransfer?.files;
      if (files && files.length > 0) {
        const names = [];
        for (let i = 0; i < files.length; i++) {
          if (files[i]?.name) names.push(files[i].name);
        }
        if (names.length > 0) {
          this._effects.pushEvent({
            type: 'FilesDropped',
            taskId: 0n,
            paths: names.join('\n'),
          });
        }
      }
    });
  }

  _isNativeTextFieldTarget(target) {
    if (!target) return false;
    const tagName = typeof target.tagName === 'string' ? target.tagName.toUpperCase() : '';
    if (tagName === 'INPUT' || tagName === 'TEXTAREA' || target.isContentEditable) {
      return true;
    }
    const activeFieldId = this._textFields.getActiveFieldId();
    if (activeFieldId !== 0n) {
      const activeField = this._textFields.getField(activeFieldId);
      if (activeField && activeField.element === target) {
        return true;
      }
    }
    return false;
  }

  _attachContextMenuListener() {
    this._addListener(this._container, 'contextmenu', (event) => {
      if (!this._suppressContextMenu) return;
      if (this._isNativeTextFieldTarget(event.target)) return;
      if (typeof event.preventDefault === 'function') {
        event.preventDefault();
      }
    });
  }

  _attachPasteListener() {
    this._addListener(this._container, 'paste', (event) => {
      if (this._textFields.getActiveFieldId() !== 0n) return;
      if (this._isNativeTextFieldTarget(event.target)) return;
      const clipboardText = event.clipboardData?.getData?.('text/plain');
      if (typeof clipboardText !== 'string' || clipboardText.length === 0) return;
      if (typeof event.preventDefault === 'function') {
        event.preventDefault();
      }
      this._fallbackClipboardText = clipboardText;
      this._hasFallbackClipboard = true;
      const clipboardEvent = { type: 'ClipboardData', text: clipboardText };
      this._pendingPasteClipboardEvents?.add(clipboardEvent);
      this.enqueueInput(clipboardEvent);
    });
  }

  _attachWindowFocusListeners() {
    this._addListener(this._window, 'focus', () => {
      this.enqueueInput({ type: 'Focus', focused: true });
    });

    this._addListener(this._window, 'blur', () => {
      this.enqueueInput({ type: 'Focus', focused: false });
    });
  }

  /** Updates the viewport and queues `Resize` only when size or scale actually changed. */
  _emitResize(width, height, scale) {
    const nextWidth = Math.max(1, Math.round(width));
    const nextHeight = Math.max(1, Math.round(height));
    const nextScale = scale > 0 ? scale : 1;
    if (
      nextWidth === this._viewport.width &&
      nextHeight === this._viewport.height &&
      nextScale === this._viewport.scale
    ) {
      return;
    }
    this._viewport.width = nextWidth;
    this._viewport.height = nextHeight;
    this._viewport.scale = nextScale;
    if (typeof this._paintSink.setDisplayScale === 'function') {
      this._paintSink.setDisplayScale(nextScale);
    }
    this.enqueueInput({
      type: 'Resize',
      widthPx: Math.max(1, Math.round(nextWidth * nextScale)),
      heightPx: Math.max(1, Math.round(nextHeight * nextScale)),
      scale: nextScale,
    });
  }

  // ResizeObserver (or window resize fallback)
  _watchContainerResize() {
    const ResizeObserverConstructor = this._window?.ResizeObserver ?? globalThis.ResizeObserver;
    if (typeof ResizeObserverConstructor === 'function') {
      const resizeObserver = new ResizeObserverConstructor((entries) => {
        const entry = entries[0];
        if (!entry) return;
        const observedBox = entry.contentRect;
        const containerBounds =
          typeof this._container.getBoundingClientRect === 'function'
            ? this._container.getBoundingClientRect()
            : null;
        const hasValidContainerBounds =
          containerBounds && containerBounds.width > 0 && containerBounds.height > 0;
        const hasValidObservedBox =
          observedBox && observedBox.width > 0 && observedBox.height > 0;
        if (hasValidContainerBounds || hasValidObservedBox) {
          const { width, height } = this._measureViewportSize(observedBox);
          this._emitResize(
            width,
            height,
            this._window?.devicePixelRatio || this._viewport.scale
          );
        }
      });
      try {
        resizeObserver.observe(this._container);
        this._cleanups.push(() => resizeObserver.disconnect());
      } catch {
        // Mock element might not be an instanceof real Element
      }
    } else {
      this._addListener(this._window, 'resize', () => {
        const { width, height } = this._measureViewportSize();
        this._emitResize(width, height, this._window?.devicePixelRatio || this._viewport.scale);
      });
    }
  }

  /**
   * Unified viewport size measurement shared by `ResizeObserver`, `window.resize`,
   * `visualViewport.resize`, and `init()` so resize sources never oscillate between
   * `contentRect` and border-box or overwrite each other.
   *
   * Height is only clipped to `visualViewport` when a native text field is actively focused
   * (virtual keyboard open, including when iOS Safari auto-zooms on focus) or when
   * `clipToVisualViewport: true` was explicitly configured without user pinch-zoom
   * (`visualViewport.scale > 1.01`).
   * @param {{ width: number, height: number } | null} [observedSize=null]
   * @returns {{ width: number, height: number }}
   */
  _measureViewportSize(observedSize = null) {
    const baseSize = this._measureContainerSize(observedSize);

    const visualViewport = this._window?.visualViewport;
    if (!visualViewport || !(visualViewport.width > 0) || !(visualViewport.height > 0)) {
      return baseSize;
    }

    const hasActiveNativeTextField =
      typeof this._textFields?.getActiveFieldId === 'function' &&
      this._textFields.getActiveFieldId() !== 0n;
    if (!this._clipToVisualViewport && !hasActiveNativeTextField) {
      return baseSize;
    }

    if (!hasActiveNativeTextField) {
      const visualViewportScale =
        typeof visualViewport.scale === 'number' && Number.isFinite(visualViewport.scale)
          ? visualViewport.scale
          : 1;
      if (visualViewportScale > VISUAL_VIEWPORT_ZOOM_THRESHOLD) {
        return baseSize;
      }
    }

    const bounds =
      typeof this._container.getBoundingClientRect === 'function'
        ? this._container.getBoundingClientRect()
        : null;
    const containerTop = bounds && Number.isFinite(bounds.top) ? Math.max(0, bounds.top) : 0;
    const visualViewportOffsetTop =
      typeof visualViewport.offsetTop === 'number' && Number.isFinite(visualViewport.offsetTop)
        ? Math.max(0, visualViewport.offsetTop)
        : 0;
    const visibleBottom = visualViewportOffsetTop + visualViewport.height;
    const availableHeight = visibleBottom - containerTop;
    const effectiveHeight =
      availableHeight > 0 ? Math.min(baseSize.height, Math.round(availableHeight)) : baseSize.height;
    return {
      width: Math.max(1, baseSize.width),
      height: Math.max(1, effectiveHeight),
    };
  }

  // Mobile virtual keyboard & visual viewport adaptation
  _watchVisualViewport() {
    const visualViewport = this._window?.visualViewport;
    if (!visualViewport) return;
    this._addListener(visualViewport, 'resize', () => {
      const { width, height } = this._measureViewportSize();
      this._emitResize(width, height, this._window?.devicePixelRatio || this._viewport.scale);
    });
  }

  // DPR change watcher via matchMedia
  _watchDevicePixelRatio() {
    this._rearmDevicePixelRatioQuery();
    this._cleanups.push(() => this._releaseDevicePixelRatioQuery());
  }

  /** Each `change` is one-shot: re-subscribe to the query for the new ratio. */
  _rearmDevicePixelRatioQuery() {
    this._releaseDevicePixelRatioQuery();
    if (!this._window || typeof this._window.matchMedia !== 'function') return;
    const devicePixelRatio = this._window.devicePixelRatio || 1;
    const mediaQuery = this._window.matchMedia(`(resolution: ${devicePixelRatio}dppx)`);
    const onChange = () => {
      const nextDevicePixelRatio = this._window?.devicePixelRatio || 1;
      this._emitResize(this._viewport.width, this._viewport.height, nextDevicePixelRatio);
      this._rearmDevicePixelRatioQuery();
    };
    if (typeof mediaQuery.addEventListener === 'function') {
      mediaQuery.addEventListener('change', onChange, { once: true });
      this._devicePixelRatioCleanup = () => mediaQuery.removeEventListener('change', onChange);
    }
  }

  _releaseDevicePixelRatioQuery() {
    if (this._devicePixelRatioCleanup) {
      this._devicePixelRatioCleanup();
      this._devicePixelRatioCleanup = null;
    }
  }

  // Appearance media queries (dark / high-contrast / reduced-motion)
  _watchAppearanceQueries() {
    if (this._forcedDark === null) {
      this._watchAppearanceQuery('(prefers-color-scheme: dark)', 'dark');
    }
    this._watchAppearanceQuery('(prefers-contrast: more)', 'highContrast');
    this._watchAppearanceQuery('(prefers-reduced-motion: reduce)', 'reducedMotion');
  }

  _watchAppearanceQuery(query, field) {
    if (!this._window || typeof this._window.matchMedia !== 'function') return;
    const mediaQuery = this._window.matchMedia(query);
    const onChange = (event) => {
      this._appearance[field] = Boolean(event.matches);
      this.enqueueInput({
        type: 'Appearance',
        dark: this._appearance.dark,
        highContrast: this._appearance.highContrast,
        reducedMotion: this._appearance.reducedMotion,
        accentRgba8: this._appearance.accentRgba8,
      });
    };
    if (typeof mediaQuery.addEventListener === 'function') {
      mediaQuery.addEventListener('change', onChange);
      this._cleanups.push(() => mediaQuery.removeEventListener('change', onChange));
    }
  }
}

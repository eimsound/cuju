// `PlatformCmd` execution: title, cursor, clipboard, window actions, file dialog, image decode.

import {
  CURSOR_CROSSHAIR,
  CURSOR_DEFAULT,
  CURSOR_GRAB,
  CURSOR_GRABBING,
  CURSOR_HIDDEN,
  CURSOR_MOVE,
  CURSOR_NOT_ALLOWED,
  CURSOR_POINTER,
  CURSOR_PROGRESS,
  CURSOR_RESIZE_E,
  CURSOR_RESIZE_EW,
  CURSOR_RESIZE_N,
  CURSOR_RESIZE_NE,
  CURSOR_RESIZE_NESW,
  CURSOR_RESIZE_NS,
  CURSOR_RESIZE_NW,
  CURSOR_RESIZE_NWSE,
  CURSOR_RESIZE_S,
  CURSOR_RESIZE_SE,
  CURSOR_RESIZE_SW,
  CURSOR_RESIZE_W,
  CURSOR_TEXT,
  CURSOR_WAIT,
  FILE_DIALOG_MODE_OPEN_DIRECTORY,
  FILE_DIALOG_MODE_OPEN_FILE,
  FILE_DIALOG_MODE_OPEN_MULTIPLE,
  FILE_DIALOG_MODE_SAVE_FILE,
  IMAGE_DECODE_KIND_SVG,
  WINDOW_ACTION_CLOSE,
  WINDOW_ACTION_SET_FULLSCREEN,
  WINDOW_ACTION_UNSET_FULLSCREEN,
  WINDOW_MATERIAL_NONE,
} from '../protocol.js';

const FILE_DIALOG_FOCUS_FALLBACK_DELAY_MILLISECONDS = 300;
const MAX_GRANTED_SAVE_FILE_HANDLES = 64;
const DEFAULT_SVG_WIDTH_PIXELS = 300;
const DEFAULT_SVG_HEIGHT_PIXELS = 150;
const DEFAULT_MAX_IMAGE_DIMENSION = 16384;
const MAX_IMAGE_PIXELS = 64 * 1024 * 1024;

const CURSOR_CSS_MAP = new Map([
  [CURSOR_DEFAULT, 'default'],
  [CURSOR_POINTER, 'pointer'],
  [CURSOR_TEXT, 'text'],
  [CURSOR_CROSSHAIR, 'crosshair'],
  [CURSOR_MOVE, 'move'],
  [CURSOR_GRAB, 'grab'],
  [CURSOR_GRABBING, 'grabbing'],
  [CURSOR_WAIT, 'wait'],
  [CURSOR_PROGRESS, 'progress'],
  [CURSOR_NOT_ALLOWED, 'not-allowed'],
  [CURSOR_RESIZE_N, 'n-resize'],
  [CURSOR_RESIZE_S, 's-resize'],
  [CURSOR_RESIZE_E, 'e-resize'],
  [CURSOR_RESIZE_W, 'w-resize'],
  [CURSOR_RESIZE_NE, 'ne-resize'],
  [CURSOR_RESIZE_NW, 'nw-resize'],
  [CURSOR_RESIZE_SE, 'se-resize'],
  [CURSOR_RESIZE_SW, 'sw-resize'],
  [CURSOR_RESIZE_EW, 'ew-resize'],
  [CURSOR_RESIZE_NS, 'ns-resize'],
  [CURSOR_RESIZE_NESW, 'nesw-resize'],
  [CURSOR_RESIZE_NWSE, 'nwse-resize'],
  [CURSOR_HIDDEN, 'none'],
]);

/** `CujuWebRuntime` methods installed on its prototype by `mixinMethods`. */
export class PlatformCommandMethods {
  /**
   * Executes a single decoded `PlatformCmd`.
   * @param {object} command
   */
  _executePlatformCommand(command) {
    switch (command.type) {
      case 'SetTitle': {
        this._title = command.title;
        if (this._document) {
          this._document.title = command.title;
        }
        break;
      }
      case 'SetCursor': {
        const css = CURSOR_CSS_MAP.get(command.shape) ?? 'default';
        this._cursor = css;
        if (this._container.style) {
          this._container.style.cursor = css;
        }
        break;
      }
      case 'SetClipboard': {
        this._handleSetClipboard(command.text ?? '');
        break;
      }
      case 'RequestClipboard': {
        this._handleRequestClipboard();
        break;
      }
      case 'SetImeEnabled': {
        this._imeState = {
          enabled: Boolean(command.enabled),
          x: command.x,
          y: command.y,
          width: command.width,
          height: command.height,
        };
        break;
      }
      case 'OpenPopup': {
        this._openOrRepositionPopup(
          command.popupId,
          command.anchor,
          command.width,
          command.height,
          command.placement
        );
        break;
      }
      case 'ClosePopup': {
        this.closePopup(command.popupId);
        break;
      }
      case 'WindowAction': {
        this._handleWindowAction(command.action, command.edgeFlags);
        break;
      }
      case 'OpenFileDialog': {
        this._handleOpenFileDialog(command.reqId, command.mode, command.title);
        break;
      }
      case 'RequestImageDecode': {
        this._handleImageDecode(command);
        break;
      }
      case 'SetWindowMaterial': {
        this._container.setAttribute?.('data-cuju-material', String(command.material));
        if (this._container.style) {
          if (command.material !== WINDOW_MATERIAL_NONE && command.blurRadius > 0) {
            const blurValue = `blur(${command.blurRadius}px)`;
            this._container.style.backdropFilter = blurValue;
            this._container.style.webkitBackdropFilter = blurValue;
          } else {
            this._container.style.backdropFilter = '';
            this._container.style.webkitBackdropFilter = '';
          }
        }
        break;
      }
      case 'SetFontConfig': {
        const family = typeof command.family === 'string' ? command.family : '';
        const monospaceFamily = typeof command.monoFamily === 'string' ? command.monoFamily : '';
        this._fontConfiguration = { family, monospaceFamily };
        this._paintSink.setFontConfig(family, monospaceFamily);
        if (this._textFields && typeof this._textFields.setFontFamily === 'function') {
          this._textFields.setFontFamily(this._paintSink.defaultFontFamily);
        }
        this._queueProportionalAdvances();
        break;
      }
      case 'ReleaseBitmap': {
        this._paintSink.releaseBitmap(command.bitmapId);
        break;
      }
      default:
        break;
    }
  }

  _handleWindowAction(action) {
    switch (action) {
      case WINDOW_ACTION_CLOSE:
        if (this._onCloseRequested) {
          this._onCloseRequested();
        }
        break;
      case WINDOW_ACTION_SET_FULLSCREEN:
        if (typeof this._container.requestFullscreen === 'function') {
          this._container.requestFullscreen().catch(() => {});
        }
        break;
      case WINDOW_ACTION_UNSET_FULLSCREEN:
        if (
          this._document &&
          typeof this._document.exitFullscreen === 'function' &&
          this._document.fullscreenElement
        ) {
          this._document.exitFullscreen().catch(() => {});
        }
        break;
      default:
        // Minimize/Maximize/Drag/Resize are desktop WM concepts; safe no-op on Web
        break;
    }
  }

  _handleSetClipboard(text) {
    const clipboardText = typeof text === 'string' ? text : String(text ?? '');
    this._fallbackClipboardText = clipboardText;
    this._hasFallbackClipboard = true;

    if (this._clipboardOverride && typeof this._clipboardOverride.writeText === 'function') {
      Promise.resolve()
        .then(() => this._clipboardOverride.writeText(clipboardText))
        .catch(() => {
          this._writeClipboardLegacy(clipboardText);
        });
      return;
    }

    const navigatorClipboard = this._getNavigatorClipboard();
    if (navigatorClipboard && typeof navigatorClipboard.writeText === 'function') {
      Promise.resolve()
        .then(() => navigatorClipboard.writeText(clipboardText))
        .catch(() => {
          this._writeClipboardLegacy(clipboardText);
        });
      return;
    }

    this._writeClipboardLegacy(clipboardText);
  }

  /**
   * Reads text from the clipboard and enqueues `ClipboardData`.
   *
   * If a browser `paste` event on the container already delivered `ClipboardData` in the
   * current frame step, the first `RequestClipboard` emitted by that frame is suppressed to
   * prevent double-pasting on Ctrl+V.
   *
   * Fallback behavior: when `navigator.clipboard.readText()` is unavailable or rejects (for
   * example, when Firefox/Safari denies programmatic clipboard read without user permission),
   * the runtime falls back to the last in-memory text captured via `SetClipboard` or a container
   * `paste` event; if no fallback text has been captured yet, no `ClipboardData` event is emitted.
   */
  _handleRequestClipboard() {
    if (this._suppressNextRequestClipboardInCurrentFrame) {
      this._suppressNextRequestClipboardInCurrentFrame = false;
      return;
    }

    const navigatorClipboard = this._getNavigatorClipboard();
    const reader =
      this._clipboardOverride && typeof this._clipboardOverride.readText === 'function'
        ? () => this._clipboardOverride.readText()
        : navigatorClipboard && typeof navigatorClipboard.readText === 'function'
          ? () => navigatorClipboard.readText()
          : null;

    if (reader) {
      Promise.resolve()
        .then(() => reader())
        .then((text) => {
          if (!this._disposed && typeof text === 'string') {
            this._fallbackClipboardText = text;
            this._hasFallbackClipboard = true;
            this.enqueueInput({ type: 'ClipboardData', text });
          }
        })
        .catch(() => {
          if (!this._disposed && this._hasFallbackClipboard) {
            this.enqueueInput({ type: 'ClipboardData', text: this._fallbackClipboardText });
          }
        });
      return;
    }

    if (!this._disposed && this._hasFallbackClipboard) {
      this.enqueueInput({ type: 'ClipboardData', text: this._fallbackClipboardText });
    }
  }

  _getNavigatorClipboard() {
    if (this._window?.navigator?.clipboard) {
      return this._window.navigator.clipboard;
    }
    if (typeof navigator !== 'undefined' && navigator.clipboard) {
      return navigator.clipboard;
    }
    return null;
  }

  _writeClipboardLegacy(text) {
    if (
      this._disposed ||
      !this._document ||
      typeof this._document.execCommand !== 'function' ||
      typeof this._document.createElement !== 'function' ||
      !this._document.body ||
      typeof this._document.body.appendChild !== 'function'
    ) {
      return;
    }
    const previousActiveElement = this._document.activeElement;
    const temporaryTextarea = this._document.createElement('textarea');
    temporaryTextarea.value = text;
    temporaryTextarea.readOnly = true;
    temporaryTextarea.setAttribute?.('aria-hidden', 'true');
    if (temporaryTextarea.style) {
      temporaryTextarea.style.position = 'fixed';
      temporaryTextarea.style.left = '-9999px';
      temporaryTextarea.style.top = '0px';
      temporaryTextarea.style.opacity = '0';
    }
    try {
      this._document.body.appendChild(temporaryTextarea);
      temporaryTextarea.focus?.();
      temporaryTextarea.select?.();
      this._document.execCommand('copy');
    } catch {
      // Legacy clipboard copy is best-effort and may be disallowed outside user gestures
    } finally {
      if (temporaryTextarea.parentNode) {
        temporaryTextarea.parentNode.removeChild(temporaryTextarea);
      }
      if (previousActiveElement && typeof previousActiveElement.focus === 'function') {
        try {
          previousActiveElement.focus({ preventScroll: true });
        } catch {
          try {
            previousActiveElement.focus();
          } catch {
            // Ignore focus restoration failures
          }
        }
      }
    }
  }

  _handleOpenFileDialog(requestId, mode, title) {
    if (this._onOpenFileDialog) {
      Promise.resolve(this._onOpenFileDialog({ reqId: requestId, mode, title }))
        .then((result) => {
          if (this._disposed) return;
          this.enqueueInput({
            type: 'FileDialogResult',
            reqId: requestId,
            accepted: Boolean(result?.accepted),
            path: String(result?.path ?? ''),
          });
        })
        .catch(() => {
          if (!this._disposed) {
            this.enqueueInput({
              type: 'FileDialogResult',
              reqId: requestId,
              accepted: false,
              path: '',
            });
          }
        });
      return;
    }

    if (mode === FILE_DIALOG_MODE_SAVE_FILE) {
      this._handleSaveFileDialog(requestId);
      return;
    }

    if (!this._document || typeof this._document.createElement !== 'function') {
      this.enqueueInput({ type: 'FileDialogResult', reqId: requestId, accepted: false, path: '' });
      return;
    }

    const inputElement = this._document.createElement('input');
    inputElement.type = 'file';
    inputElement.tabIndex = -1;
    inputElement.setAttribute?.('aria-hidden', 'true');
    if (inputElement.style) {
      inputElement.style.display = 'none';
    }

    switch (mode) {
      case FILE_DIALOG_MODE_OPEN_MULTIPLE:
        inputElement.multiple = true;
        break;
      case FILE_DIALOG_MODE_OPEN_DIRECTORY:
        inputElement.multiple = false;
        inputElement.webkitdirectory = true;
        inputElement.setAttribute?.('webkitdirectory', '');
        inputElement.setAttribute?.('directory', '');
        break;
      case FILE_DIALOG_MODE_OPEN_FILE:
      default:
        inputElement.multiple = false;
        break;
    }

    if (this._document.body && typeof this._document.body.appendChild === 'function') {
      this._document.body.appendChild(inputElement);
    }

    const supportsNativeCancelEvent = 'oncancel' in inputElement;
    const shouldAttachFocusFallback =
      !supportsNativeCancelEvent && mode !== FILE_DIALOG_MODE_OPEN_DIRECTORY;

    let settled = false;
    let focusFallbackTimerId = null;

    const cleanupDialog = () => {
      if (focusFallbackTimerId !== null) {
        clearTimeout(focusFallbackTimerId);
        focusFallbackTimerId = null;
      }
      inputElement.removeEventListener?.('change', onChange);
      inputElement.removeEventListener?.('cancel', onCancel);
      if (shouldAttachFocusFallback) {
        this._window?.removeEventListener?.('focus', onWindowFocus);
      }
      if (inputElement.parentNode) {
        inputElement.parentNode.removeChild(inputElement);
      }
      this._activeFileDialogCleanups?.delete(abortDialog);
    };

    const finishDialog = (accepted, path) => {
      if (settled) return;
      settled = true;
      cleanupDialog();
      if (!this._disposed) {
        this.enqueueInput({
          type: 'FileDialogResult',
          reqId: requestId,
          accepted,
          path,
        });
      }
    };

    const abortDialog = () => {
      if (settled) return;
      settled = true;
      cleanupDialog();
    };

    const onChange = () => {
      const selectedFiles = inputElement.files ? Array.from(inputElement.files) : [];
      if (selectedFiles.length === 0) {
        finishDialog(false, '');
        return;
      }
      // Match native portal.rs parity: return only the first selected path without inventing delimiters.
      const selectedPath =
        mode === FILE_DIALOG_MODE_OPEN_DIRECTORY
          ? extractDirectoryName(selectedFiles[0])
          : typeof selectedFiles[0]?.name === 'string'
            ? selectedFiles[0].name
            : '';
      finishDialog(selectedPath.length > 0, selectedPath);
    };

    const onCancel = () => {
      finishDialog(false, '');
    };

    const onWindowFocus = () => {
      if (settled || focusFallbackTimerId !== null) return;
      const delayMilliseconds =
        this._fileDialogFocusFallbackDelayMilliseconds ??
        FILE_DIALOG_FOCUS_FALLBACK_DELAY_MILLISECONDS;
      focusFallbackTimerId = setTimeout(() => {
        focusFallbackTimerId = null;
        if (settled) return;
        if (inputElement.files && inputElement.files.length > 0) {
          onChange();
        } else {
          finishDialog(false, '');
        }
      }, delayMilliseconds);
    };

    if (!this._activeFileDialogCleanups) {
      this._activeFileDialogCleanups = new Set();
    }
    this._activeFileDialogCleanups.add(abortDialog);

    inputElement.addEventListener('change', onChange);
    inputElement.addEventListener('cancel', onCancel);
    if (shouldAttachFocusFallback) {
      this._window?.addEventListener?.('focus', onWindowFocus);
    }

    try {
      if (typeof inputElement.click === 'function') {
        inputElement.click();
      }
    } catch {
      finishDialog(false, '');
    }
  }

  _handleSaveFileDialog(requestId) {
    if (
      this._hasSaveFileWriter &&
      this._window &&
      typeof this._window.showSaveFilePicker === 'function'
    ) {
      Promise.resolve()
        .then(() => this._window.showSaveFilePicker({}))
        .then((fileHandle) => {
          if (this._disposed) return;
          const fileName = typeof fileHandle?.name === 'string' ? fileHandle.name : '';
          const canWriteHandle = typeof fileHandle?.createWritable === 'function';
          if (fileName.length === 0 || !canWriteHandle) {
            this.enqueueInput({
              type: 'FileDialogResult',
              reqId: requestId,
              accepted: false,
              path: '',
            });
            return;
          }
          this._rememberSaveFileHandle(fileName, fileHandle);
          this.enqueueInput({
            type: 'FileDialogResult',
            reqId: requestId,
            accepted: true,
            path: fileName,
          });
        })
        .catch(() => {
          if (!this._disposed) {
            this.enqueueInput({
              type: 'FileDialogResult',
              reqId: requestId,
              accepted: false,
              path: '',
            });
          }
        });
      return;
    }

    this.enqueueInput({ type: 'FileDialogResult', reqId: requestId, accepted: false, path: '' });
  }

  _rememberSaveFileHandle(handlePath, fileHandle) {
    if (!this._saveFileHandles) {
      this._saveFileHandles = new Map();
    }
    this._saveFileHandles.delete(handlePath);
    this._saveFileHandles.set(handlePath, fileHandle);
    while (this._saveFileHandles.size > MAX_GRANTED_SAVE_FILE_HANDLES) {
      const oldestKey = this._saveFileHandles.keys().next().value;
      this._saveFileHandles.delete(oldestKey);
    }
  }

  async _writeGrantedSaveFile(command) {
    const targetPath = typeof command?.path === 'string' ? command.path : '';
    const fileHandle = this._saveFileHandles?.get(targetPath);
    if (!fileHandle || typeof fileHandle.createWritable !== 'function') {
      const unavailableError = new Error('Filesystem write is unavailable in the Web sandbox');
      unavailableError.errorCode = 403;
      throw unavailableError;
    }
    const writableStream = await fileHandle.createWritable();
    try {
      const payloadBytes =
        command.data instanceof Uint8Array ? command.data : new Uint8Array(command.data ?? 0);
      await writableStream.write(payloadBytes);
      await writableStream.close();
    } catch (error) {
      if (typeof writableStream.abort === 'function') {
        try {
          await writableStream.abort();
        } catch {
          // Ignore abort errors after write failure
        }
      }
      throw error;
    }
  }

  _handleImageDecode(command) {
    const bitmapId = this._nextBitmapId++;
    if (this._onDecodeImage) {
      Promise.resolve(this._onDecodeImage(command, bitmapId))
        .then((result) => {
          if (this._disposed) return;
          if (result?.ok) {
            this._paintSink.registerBitmap(bitmapId, result);
          }
          this.enqueueInput({
            type: 'ImageDecoded',
            reqId: command.reqId,
            bitmapId: result?.ok ? bitmapId : 0,
            width: result?.width ?? 0,
            height: result?.height ?? 0,
            ok: Boolean(result?.ok),
          });
        })
        .catch(() => {
          if (!this._disposed) {
            this.enqueueInput({
              type: 'ImageDecoded',
              reqId: command.reqId,
              bitmapId: 0,
              width: 0,
              height: 0,
              ok: false,
            });
          }
        });
      return;
    }

    const isSvg = command.kind === IMAGE_DECODE_KIND_SVG;
    const canCreateBitmap = typeof createImageBitmap === 'function';
    if (typeof Blob !== 'undefined' && (canCreateBitmap || isSvg)) {
      const mimeType = isSvg ? 'image/svg+xml' : 'application/octet-stream';
      const blob = new Blob([command.data], { type: mimeType });
      this._decodeImageBlob(blob, isSvg, command.widthPx, command.heightPx, command.data)
        .then((decodedEntry) => {
          if (this._disposed) {
            decodedEntry.bitmap?.close?.();
            return;
          }
          this._paintSink.registerBitmap(bitmapId, decodedEntry);
          this.enqueueInput({
            type: 'ImageDecoded',
            reqId: command.reqId,
            bitmapId,
            width: decodedEntry.width,
            height: decodedEntry.height,
            ok: true,
          });
        })
        .catch(() => {
          if (!this._disposed) {
            this.enqueueInput({
              type: 'ImageDecoded',
              reqId: command.reqId,
              bitmapId: 0,
              width: 0,
              height: 0,
              ok: false,
            });
          }
        });
    } else {
      this.enqueueInput({
        type: 'ImageDecoded',
        reqId: command.reqId,
        bitmapId: 0,
        width: 0,
        height: 0,
        ok: false,
      });
    }
  }

  async _decodeImageBlob(blob, isSvg, requestedWidthPixels, requestedHeightPixels, rawData) {
    const maxDimension =
      typeof this._maxImageSize === 'number' &&
      Number.isFinite(this._maxImageSize) &&
      this._maxImageSize > 0
        ? Math.floor(this._maxImageSize)
        : DEFAULT_MAX_IMAGE_DIMENSION;
    const bitmapOptions = isSvg
      ? buildImageBitmapResizeOptions(requestedWidthPixels, requestedHeightPixels, maxDimension)
      : null;

    let decodedBitmap = null;
    if (typeof createImageBitmap === 'function') {
      try {
        const bitmap = bitmapOptions
          ? await createImageBitmap(blob, bitmapOptions)
          : await createImageBitmap(blob);
        if (bitmap && bitmap.width > 0 && bitmap.height > 0) {
          decodedBitmap = bitmap;
        } else {
          bitmap?.close?.();
          if (!isSvg) {
            throw new Error('Decoded raster bitmap has zero dimensions');
          }
        }
      } catch (primaryError) {
        if (!isSvg) {
          throw primaryError;
        }
      }
    }

    if (decodedBitmap) {
      try {
        validateImageDimensions(decodedBitmap.width, decodedBitmap.height, maxDimension);
      } catch (dimensionError) {
        decodedBitmap.close?.();
        throw dimensionError;
      }
      return {
        width: decodedBitmap.width,
        height: decodedBitmap.height,
        bitmap: decodedBitmap,
      };
    }

    if (!isSvg) {
      throw new Error('createImageBitmap is unavailable for raster decoding');
    }

    return this._decodeSvgBlobViaImageFallback(
      blob,
      requestedWidthPixels,
      requestedHeightPixels,
      rawData,
      maxDimension
    );
  }

  async _decodeSvgBlobViaImageFallback(
    blob,
    requestedWidthPixels,
    requestedHeightPixels,
    rawData,
    maxDimension = DEFAULT_MAX_IMAGE_DIMENSION
  ) {
    const UrlConstructor = this._window?.URL ?? globalThis.URL;
    const ImageConstructor = this._window?.Image ?? globalThis.Image;
    if (
      !UrlConstructor ||
      typeof UrlConstructor.createObjectURL !== 'function' ||
      typeof ImageConstructor !== 'function'
    ) {
      throw new Error('SVG Image fallback is unavailable in this environment');
    }

    const objectUrl = UrlConstructor.createObjectURL(blob);
    try {
      const imageElement = await loadImageFromUrl(ImageConstructor, objectUrl);
      const { width: targetWidth, height: targetHeight } = resolveSvgTargetDimensions(
        imageElement,
        requestedWidthPixels,
        requestedHeightPixels,
        rawData,
        maxDimension
      );

      if (!(imageElement.width > 0)) {
        imageElement.width = targetWidth;
      }
      if (!(imageElement.height > 0)) {
        imageElement.height = targetHeight;
      }

      const canvas = this._createRasterCanvas(targetWidth, targetHeight);
      const context = canvas?.getContext?.('2d');
      if (!context || typeof context.drawImage !== 'function') {
        throw new Error('2D canvas context is unavailable for SVG rasterization');
      }
      context.drawImage(imageElement, 0, 0, targetWidth, targetHeight);

      if (typeof createImageBitmap === 'function') {
        try {
          const bitmap = await createImageBitmap(canvas);
          return {
            width: bitmap.width || targetWidth,
            height: bitmap.height || targetHeight,
            bitmap,
          };
        } catch {
          // Fall through to ImageData pixel extraction when createImageBitmap(canvas) rejects
        }
      }

      if (typeof context.getImageData === 'function') {
        const imageData = context.getImageData(0, 0, targetWidth, targetHeight);
        if (imageData && imageData.data) {
          return {
            width: imageData.width || targetWidth,
            height: imageData.height || targetHeight,
            pixels: imageData.data,
          };
        }
      }

      throw new Error('Failed to extract rasterized SVG bitmap or pixels');
    } finally {
      if (typeof UrlConstructor.revokeObjectURL === 'function') {
        UrlConstructor.revokeObjectURL(objectUrl);
      }
    }
  }

  _createRasterCanvas(width, height) {
    const OffscreenCanvasConstructor =
      this._window?.OffscreenCanvas ?? globalThis.OffscreenCanvas;
    if (typeof OffscreenCanvasConstructor === 'function') {
      try {
        return new OffscreenCanvasConstructor(width, height);
      } catch {
        // Fall through to HTML <canvas>
      }
    }
    if (this._document && typeof this._document.createElement === 'function') {
      const canvasElement = this._document.createElement('canvas');
      canvasElement.width = width;
      canvasElement.height = height;
      return canvasElement;
    }
    return null;
  }
}

function extractDirectoryName(file) {
  if (!file) return '';
  if (typeof file.webkitRelativePath === 'string' && file.webkitRelativePath.length > 0) {
    const firstSlashIndex = file.webkitRelativePath.indexOf('/');
    return firstSlashIndex > 0
      ? file.webkitRelativePath.slice(0, firstSlashIndex)
      : file.webkitRelativePath;
  }
  return typeof file.name === 'string' ? file.name : '';
}

function validateImageDimensions(width, height, maxDimension = DEFAULT_MAX_IMAGE_DIMENSION) {
  if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) {
    throw new Error(`Invalid image dimensions: ${width}x${height}`);
  }
  if (width > maxDimension || height > maxDimension) {
    throw new Error(
      `Image dimensions ${width}x${height} exceed maximum dimension ${maxDimension}`
    );
  }
  if (width * height > MAX_IMAGE_PIXELS) {
    throw new Error(`Image pixel count ${width * height} exceeds maximum ${MAX_IMAGE_PIXELS}`);
  }
}

function buildImageBitmapResizeOptions(
  requestedWidthPixels,
  requestedHeightPixels,
  maxDimension = DEFAULT_MAX_IMAGE_DIMENSION
) {
  if (
    (requestedWidthPixels !== undefined &&
      (!Number.isFinite(requestedWidthPixels) || requestedWidthPixels < 0)) ||
    (requestedHeightPixels !== undefined &&
      (!Number.isFinite(requestedHeightPixels) || requestedHeightPixels < 0))
  ) {
    throw new Error(
      `Invalid requested SVG dimensions: ${requestedWidthPixels}x${requestedHeightPixels}`
    );
  }
  const options = {};
  let hasOption = false;
  if (requestedWidthPixels > 0) {
    const resizeWidth = Math.round(requestedWidthPixels);
    if (resizeWidth <= 0 || resizeWidth > maxDimension) {
      throw new Error(
        `Requested SVG width ${resizeWidth} exceeds maximum dimension ${maxDimension}`
      );
    }
    options.resizeWidth = resizeWidth;
    hasOption = true;
  }
  if (requestedHeightPixels > 0) {
    const resizeHeight = Math.round(requestedHeightPixels);
    if (resizeHeight <= 0 || resizeHeight > maxDimension) {
      throw new Error(
        `Requested SVG height ${resizeHeight} exceeds maximum dimension ${maxDimension}`
      );
    }
    options.resizeHeight = resizeHeight;
    hasOption = true;
  }
  if (options.resizeWidth && options.resizeHeight) {
    validateImageDimensions(options.resizeWidth, options.resizeHeight, maxDimension);
  }
  return hasOption ? options : null;
}

function parseSvgViewBoxDimensions(rawData) {
  if (!rawData || rawData.byteLength === 0) {
    return null;
  }
  let svgSource = '';
  try {
    svgSource =
      typeof rawData === 'string' ? rawData : new TextDecoder('utf-8').decode(rawData);
  } catch {
    return null;
  }
  const viewBoxMatch = svgSource.match(/<svg\b[^>]*\bviewBox\s*=\s*["']([^"']+)["']/i);
  if (!viewBoxMatch) {
    return null;
  }
  const numbers = viewBoxMatch[1]
    .trim()
    .split(/[\s,]+/)
    .map((part) => Number.parseFloat(part));
  if (numbers.length === 4 && Number.isFinite(numbers[2]) && Number.isFinite(numbers[3])) {
    const viewBoxWidth = numbers[2];
    const viewBoxHeight = numbers[3];
    if (viewBoxWidth > 0 && viewBoxHeight > 0) {
      return {
        width: Math.max(1, Math.round(viewBoxWidth)),
        height: Math.max(1, Math.round(viewBoxHeight)),
      };
    }
  }
  return null;
}

function resolveSvgTargetDimensions(
  imageElement,
  requestedWidthPixels,
  requestedHeightPixels,
  rawData,
  maxDimension = DEFAULT_MAX_IMAGE_DIMENSION
) {
  if (
    (requestedWidthPixels !== undefined &&
      (!Number.isFinite(requestedWidthPixels) || requestedWidthPixels < 0)) ||
    (requestedHeightPixels !== undefined &&
      (!Number.isFinite(requestedHeightPixels) || requestedHeightPixels < 0))
  ) {
    throw new Error(
      `Invalid requested SVG dimensions: ${requestedWidthPixels}x${requestedHeightPixels}`
    );
  }
  const naturalWidth = imageElement.naturalWidth || imageElement.width || 0;
  const naturalHeight = imageElement.naturalHeight || imageElement.height || 0;
  const viewBoxDimensions =
    naturalWidth > 0 && naturalHeight > 0 ? null : parseSvgViewBoxDimensions(rawData);
  const intrinsicWidth = naturalWidth > 0 ? naturalWidth : (viewBoxDimensions?.width ?? 0);
  const intrinsicHeight = naturalHeight > 0 ? naturalHeight : (viewBoxDimensions?.height ?? 0);

  let targetWidth;
  let targetHeight;
  if (requestedWidthPixels > 0 && requestedHeightPixels > 0) {
    targetWidth = Math.max(1, Math.round(requestedWidthPixels));
    targetHeight = Math.max(1, Math.round(requestedHeightPixels));
  } else if (requestedWidthPixels > 0) {
    targetWidth = Math.max(1, Math.round(requestedWidthPixels));
    targetHeight =
      intrinsicWidth > 0 && intrinsicHeight > 0
        ? Math.max(1, Math.round((targetWidth * intrinsicHeight) / intrinsicWidth))
        : targetWidth;
  } else if (requestedHeightPixels > 0) {
    targetHeight = Math.max(1, Math.round(requestedHeightPixels));
    targetWidth =
      intrinsicWidth > 0 && intrinsicHeight > 0
        ? Math.max(1, Math.round((targetHeight * intrinsicWidth) / intrinsicHeight))
        : targetHeight;
  } else {
    targetWidth =
      intrinsicWidth > 0 ? Math.max(1, Math.round(intrinsicWidth)) : DEFAULT_SVG_WIDTH_PIXELS;
    targetHeight =
      intrinsicHeight > 0 ? Math.max(1, Math.round(intrinsicHeight)) : DEFAULT_SVG_HEIGHT_PIXELS;
  }

  validateImageDimensions(targetWidth, targetHeight, maxDimension);
  return { width: targetWidth, height: targetHeight };
}

function loadImageFromUrl(ImageConstructor, objectUrl) {
  return new Promise((resolve, reject) => {
    const image = new ImageConstructor();
    image.onload = () => {
      image.onload = null;
      image.onerror = null;
      resolve(image);
    };
    image.onerror = (errorEvent) => {
      image.onload = null;
      image.onerror = null;
      reject(errorEvent instanceof Error ? errorEvent : new Error('Failed to load SVG image'));
    };
    image.src = objectUrl;
  });
}

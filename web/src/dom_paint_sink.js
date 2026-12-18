// True Native DOM Retained Reconciler for Cuju PaintOp & A11yDiffOp streams.
// Architecture invariant: ZERO full-screen <canvas>.
// Every retained NodeId maps to a stable DOM <div> element that survives RetainNode
// across frames without recreating or detaching its subtree.

import { NativeTextFieldHost } from './native_text_field.js';
import { GlyphMetricsMethods } from './dom_paint_sink/glyph_metrics.js';
import { PaintOperationMethods } from './dom_paint_sink/paint_ops.js';
import { RetainedTreeMethods } from './dom_paint_sink/retained_tree.js';
import { DrawMethods } from './dom_paint_sink/draw.js';
import { A11yMethods } from './dom_paint_sink/a11y.js';
import { A11yFocusMethods } from './dom_paint_sink/a11y_focus.js';
import { A11yOrderMethods } from './dom_paint_sink/a11y_order.js';
import { A11yStandInMethods } from './dom_paint_sink/a11y_stand_ins.js';
import { A11yTargetMethods } from './dom_paint_sink/a11y_targets.js';
import { A11yTextMethods } from './dom_paint_sink/a11y_text.js';
import { mixinMethods } from './mixin.js';

export { splitGlyphSpanByDrift } from './dom_paint_sink/glyph_metrics.js';

const DEFAULT_FONT_FAMILY =
  'system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif';
const DEFAULT_MONOSPACE_FONT_FAMILY =
  'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace';

function formatCssFontFamily(raw) {
  const trimmed = typeof raw === 'string' ? raw.trim() : '';
  if (!trimmed) return '';
  if (trimmed.includes(',') || trimmed.includes('"') || trimmed.includes("'")) {
    return trimmed;
  }
  return /\s/.test(trimmed) ? `"${trimmed}"` : trimmed;
}

let nextSinkInstanceId = 1;

/**
 * Retained Native DOM PaintSink reconciling Cuju `PaintOp` and `A11yDiffOp` streams.
 */
export class DomPaintSink {
  /**
   * @param {HTMLElement} rootElement
   * @param {object} [options]
   * @param {Document} [options.document]
   * @param {NativeTextFieldHost} [options.textFieldHost]
   * @param {number} [options.maxImageSize=8192]
   * @param {number} [options.maxGlyphDriftPx=1.5]
   * @param {string} [options.defaultFontFamily]
   * @param {(text: string, fontSpecification: string, fontSize: number, bold: boolean) => number} [options.measureText]
   * @param {(bitmapId: number) => string | null} [options.resolveImageUrl]
   */
  constructor(rootElement, options = {}) {
    if (!rootElement) {
      throw new Error('DomPaintSink requires a rootElement');
    }
    this._rootElement = rootElement;
    this._document =
      options.document ??
      rootElement.ownerDocument ??
      (typeof document !== 'undefined' ? document : null);
    if (!this._document) {
      throw new Error('DomPaintSink requires a Document instance');
    }

    this._sinkId = nextSinkInstanceId++;
    this._maxImageSize = Math.max(1, options.maxImageSize ?? 8192);
    this._explicitMaxGlyphDrift = options.maxGlyphDriftPx !== undefined;
    this._maxGlyphDriftPixels = options.maxGlyphDriftPx ?? 1.5;
    this._initialFontFamily = options.defaultFontFamily ?? DEFAULT_FONT_FAMILY;
    this._hasInitialMonospaceFontFamily =
      typeof options.monoFontFamily === 'string' && options.monoFontFamily.trim().length > 0;
    this._initialMonospaceFontFamily = this._hasInitialMonospaceFontFamily
      ? options.monoFontFamily
      : `${DEFAULT_MONOSPACE_FONT_FAMILY}, ${this._initialFontFamily}`;
    this._defaultFontFamily = this._initialFontFamily;
    this._monospaceFontFamily = this._initialMonospaceFontFamily;
    this._customMeasureText = typeof options.measureText === 'function' ? options.measureText : null;
    this._resolveImageUrl =
      typeof options.resolveImageUrl === 'function' ? options.resolveImageUrl : null;
    const optionDisplayScale = options.displayScale;
    const windowDevicePixelRatio = this._document?.defaultView?.devicePixelRatio;
    this._displayScale =
      typeof optionDisplayScale === 'number' &&
      Number.isFinite(optionDisplayScale) &&
      optionDisplayScale > 0
        ? optionDisplayScale
        : typeof windowDevicePixelRatio === 'number' &&
            Number.isFinite(windowDevicePixelRatio) &&
            windowDevicePixelRatio > 0
          ? windowDevicePixelRatio
          : 1;
    this._cssZoom = 1;

    this._textFieldHost =
      options.textFieldHost ??
      new NativeTextFieldHost({
        document: this._document,
        fontFamily: this._defaultFontFamily,
      });
    this._ownsTextFieldHost = !options.textFieldHost;

    // Configure root surface container (NO full-screen <canvas>)
    const rootStyle = this._rootElement.style;
    if (!rootStyle.position || rootStyle.position === 'static') {
      rootStyle.position = 'relative';
    }
    rootStyle.overflow = 'hidden';

    // Shared hidden <svg aria-hidden="true"><defs/></svg> for deduplicated DefinePath
    this._definitionsSvg = this._createSvgElement('svg');
    this._definitionsSvg.setAttribute('aria-hidden', 'true');
    this._definitionsSvg.setAttribute('data-cuju-svg-defs', String(this._sinkId));
    const definitionsStyle = this._definitionsSvg.style;
    definitionsStyle.position = 'absolute';
    definitionsStyle.width = '0px';
    definitionsStyle.height = '0px';
    definitionsStyle.overflow = 'hidden';
    definitionsStyle.pointerEvents = 'none';
    this._definitionsElement = this._createSvgElement('defs');
    this._definitionsSvg.appendChild(this._definitionsElement);
    this._rootElement.appendChild(this._definitionsSvg);

    // Inner zoom surface holding the painted DOM tree, native text fields, and root a11y stand-ins.
    // Keeping rootElement strictly host-sized lets ResizeObserver fire normally while zoomed and
    // keeps root-level overlays (popups, error banner) unscaled at OS-logical coordinates.
    this._surfaceElement = this._document.createElement('div');
    this._surfaceElement.setAttribute('data-cuju-surface', '1');
    const surfaceStyle = this._surfaceElement.style;
    surfaceStyle.position = 'absolute';
    surfaceStyle.left = '0px';
    surfaceStyle.top = '0px';
    surfaceStyle.width = '100%';
    surfaceStyle.height = '100%';
    surfaceStyle.transformOrigin = '';
    surfaceStyle.transform = '';
    this._rootElement.appendChild(this._surfaceElement);

    this._preservedRootNodes = new Set([this._definitionsSvg, this._surfaceElement]);
    this._preservedSurfaceNodes = new Set();

    // Retained state
    /** @type {Map<bigint, object>} */
    this._nodes = new Map();
    /** @type {bigint[]} */
    this._rootChildren = [];
    /** @type {bigint[]} */
    this._rootPreviousChildren = [];
    /** @type {Set<bigint>} */
    this._rootTextFieldIds = new Set();
    /** @type {{ clip: HTMLElement[], layer: HTMLElement[], transform: HTMLElement[] }} */
    this._rootScopePool = { clip: [], layer: [], transform: [] };
    /** @type {WeakMap<HTMLElement, number>} Scale of each `PushTransform` wrapper. */
    this._transformScales = new WeakMap();
    /** @type {Map<number, { pathId: number, fillRule: number, viewbox: number[], svg: string, domId: string, element: Element }>} */
    this._paths = new Map();
    /** @type {Map<number, { width: number, height: number, pixels?: Uint8Array | Uint8ClampedArray, url?: string, bitmap?: unknown }>} */
    this._bitmaps = new Map();
    /** @type {Map<number, { family: string, weight?: string | number, style?: string, baselineRatio?: number }>} */
    this._fonts = new Map();
    /** @type {Map<string, number>} */
    this._metricsCache = new Map();
    /** @type {CanvasRenderingContext2D | null} */
    this._measureContext = null;
    /** @type {(() => void) | null} Called when a font was loaded, which can change text widths. */
    this.onFontLoaded = null;

    this._initializeA11yState();

    // Frame & diagnostic counters
    this._frameCount = 0;
    this._resetCount = 0;
    this._lastClear = null;
    this._lastBatchStatistics = { beginCount: 0, retainCount: 0, dropCount: 0, opCount: 0 };
    this._totalStatistics = { beginCount: 0, retainCount: 0, dropCount: 0 };
  }

  _initializeA11yState() {
    this._a11yRootId = 0n;
    this._a11yFocusId = 0n;
    /** @type {Map<bigint, object>} */
    this._a11yNodes = new Map();
    /** @type {Map<bigint, { element: HTMLElement, node: object, labelPainted: boolean }>} */
    this._a11yExposed = new Map();
    /** Whether painted elements or accessibility nodes changed since the last sync of the two. */
    this._a11yStale = false;
    /** @type {Map<HTMLElement, string>} `aria-owns` of hosts whose DOM order is not the reading order. */
    this._a11yOwns = new Map();
    /** @type {Set<HTMLElement>} Painted text with `aria-hidden`. */
    this._a11yHiddenText = new Set();
    this._frameOwnsFocus = false;
    /** @type {((event: MouseEvent) => void) | null} Set by `CujuWebRuntime`. */
    this._a11yClickHandler = null;
    this._onA11yClick = (event) => this._a11yClickHandler?.(event);
    /** @type {Map<bigint, { element: HTMLElement, box: string }>} */
    this._a11yStandIns = new Map();
    /** @type {Map<bigint, HTMLElement>} Wrapper of the stand-ins inside each painted host. */
    this._a11yLayers = new Map();
  }

  get rootElement() {
    return this._rootElement;
  }

  get surfaceElement() {
    return this._surfaceElement;
  }

  get textFieldHost() {
    return this._textFieldHost;
  }

  get defsElement() {
    return this._definitionsElement;
  }

  get maxImageSize() {
    return this._maxImageSize;
  }

  get defaultFontFamily() {
    return this._defaultFontFamily;
  }

  get monoFontFamily() {
    return this._monospaceFontFamily;
  }

  get displayScale() {
    return this._displayScale;
  }

  get cssZoom() {
    return this._cssZoom;
  }

  /**
   * Updates the host display scale (devicePixelRatio / OS scale) used to derive
   * CSS zoom (`FrameClear.scale / displayScale`) on subsequent `FrameClear` ops.
   * Does not mutate the active DOM transform immediately so DPR changes do not
   * flash a stale zoom ratio before the matching resized frame arrives.
   * @param {number} scale
   */
  setDisplayScale(scale) {
    const nextScale =
      typeof scale === 'number' && Number.isFinite(scale) && scale > 0 ? scale : 1;
    if (nextScale === this._displayScale) return;
    this._displayScale = nextScale;
  }

  /**
   * Updates default and monospace CSS font stacks. Passing empty strings resets to
   * the system default font and system monospace font (with fallback to default font).
   * @param {string} [family='']
   * @param {string} [monospaceFamily='']
   * @returns {boolean} `true` if either stack changed
   */
  setFontConfig(family = '', monospaceFamily = '') {
    const customDefault = formatCssFontFamily(family);
    const customMonospace = formatCssFontFamily(monospaceFamily);
    const nextDefault = customDefault
      ? `${customDefault}, ${this._initialFontFamily}`
      : this._initialFontFamily;
    const baseMonospace = this._hasInitialMonospaceFontFamily
      ? this._initialMonospaceFontFamily
      : `${DEFAULT_MONOSPACE_FONT_FAMILY}, ${nextDefault}`;
    const nextMonospace = customMonospace ? `${customMonospace}, ${baseMonospace}` : baseMonospace;
    if (nextDefault === this._defaultFontFamily && nextMonospace === this._monospaceFontFamily) {
      return false;
    }
    this._defaultFontFamily = nextDefault;
    this._monospaceFontFamily = nextMonospace;
    this._metricsCache.clear();
    this._boldAdvances = undefined;
    this._regularAdvances = undefined;
    if (this._textFieldHost && typeof this._textFieldHost.setFontFamily === 'function') {
      this._textFieldHost.setFontFamily(nextDefault);
    }
    return true;
  }

  /**
   * Registers a root-level overlay element (e.g. popup overlay or dev error banner)
   * so root reconciliation never removes it.
   * @param {HTMLElement} element
   */
  preserveRootChild(element) {
    this._preservedRootNodes.add(element);
  }

  /**
   * Unregisters a previously preserved root-level overlay element so it is not retained.
   * @param {HTMLElement} element
   */
  unpreserveRootChild(element) {
    if (element && element !== this._definitionsSvg && element !== this._surfaceElement) {
      this._preservedRootNodes.delete(element);
    }
  }

  /**
   * Registers a font descriptor (and loads via `FontFace` if `source` is provided in a browser).
   * @param {number} fontId
   * @param {{ family: string, weight?: string | number, style?: string, source?: string | ArrayBuffer, descriptors?: FontFaceDescriptors, baselineRatio?: number }} specification
   */
  async registerFontFace(fontId, specification) {
    this._fonts.set(fontId >>> 0, {
      family: specification.family,
      weight: specification.weight,
      style: specification.style,
      baselineRatio: specification.baselineRatio ?? 0.8,
    });
    if (
      specification.source &&
      typeof globalThis.FontFace === 'function' &&
      this._document.fonts &&
      typeof this._document.fonts.add === 'function'
    ) {
      const face = new globalThis.FontFace(
        specification.family,
        specification.source,
        specification.descriptors
      );
      const loaded = await face.load();
      this._document.fonts.add(loaded);
      this._metricsCache.clear();
      this._boldAdvances = undefined;
      this._regularAdvances = undefined;
      this.onFontLoaded?.();
      return loaded;
    }
    return null;
  }

  /**
   * Registers decoded bitmap data or a resolved asset URL for `DrawImage`.
   * @param {number} bitmapId
   * @param {{ width?: number, height?: number, pixels?: Uint8Array | Uint8ClampedArray, url?: string, bitmap?: unknown }} entry
   */
  registerBitmap(bitmapId, entry) {
    this._bitmaps.set(bitmapId >>> 0, entry);
  }

  /** @param {number} bitmapId */
  releaseBitmap(bitmapId) {
    this._bitmaps.get(bitmapId >>> 0)?.bitmap?.close?.();
    this._bitmaps.delete(bitmapId >>> 0);
  }

  /** @param {bigint | number} nodeId */
  holdsNode(nodeId) {
    const id = typeof nodeId === 'bigint' ? nodeId : BigInt(nodeId);
    const record = this._nodes.get(id);
    return Boolean(record && record.alive);
  }

  /** @param {bigint | number} nodeId */
  getNode(nodeId) {
    const id = typeof nodeId === 'bigint' ? nodeId : BigInt(nodeId);
    return this._nodes.get(id) ?? null;
  }

  /** @param {string} testId */
  findNodeByTestId(testId) {
    for (const record of this._nodes.values()) {
      if (record.alive && record.testId === testId) {
        return record;
      }
    }
    return null;
  }

  /** @param {number} pathId */
  getPathDef(pathId) {
    return this._paths.get(pathId >>> 0) ?? null;
  }

  getStats() {
    return {
      frameCount: this._frameCount,
      resetCount: this._resetCount,
      liveNodeCount: this._nodes.size,
      definedPathCount: this._paths.size,
      textFieldCount: this._textFieldHost.size,
      lastClear: this._lastClear,
      displayScale: this._displayScale,
      cssZoom: this._cssZoom,
      lastBatch: { ...this._lastBatchStatistics },
      totals: { ...this._totalStatistics },
      a11yRootId: this._a11yRootId,
      a11yFocusId: this._a11yFocusId,
      a11yNodeCount: this._a11yNodes.size,
    };
  }

  /** Clears all retained nodes, paths, and text fields. */
  reset() {
    this._resetCount++;
    const ownsFocus = this._ownsDomFocus();
    this._clearRetainedDom();
    this._a11yNodes.clear();
    this._a11yExposed.clear();
    this._a11yHiddenText.clear();
    this._a11yOwns.clear();
    this._clearA11yStandIns();
    this._a11yRootId = 0n;
    this._a11yFocusId = 0n;
    this._lastClear = null;
    this._resetRootZoom();
    this._lastBatchStatistics = { beginCount: 0, retainCount: 0, dropCount: 0, opCount: 0 };
    if (ownsFocus && this._isDomFocusLost()) {
      this._returnDomFocus();
    }
  }

  /** Tears down the sink and releases resources. */
  dispose() {
    this.reset();
    if (this._ownsTextFieldHost) {
      this._textFieldHost.dispose();
    }
    if (this._surfaceElement.parentNode) {
      this._surfaceElement.parentNode.removeChild(this._surfaceElement);
    }
    if (this._definitionsSvg.parentNode) {
      this._definitionsSvg.parentNode.removeChild(this._definitionsSvg);
    }
    this._bitmaps.clear();
    this._fonts.clear();
    this._metricsCache.clear();
  }
}

mixinMethods(
  DomPaintSink,
  GlyphMetricsMethods,
  PaintOperationMethods,
  RetainedTreeMethods,
  DrawMethods,
  A11yMethods,
  A11yFocusMethods,
  A11yOrderMethods,
  A11yStandInMethods,
  A11yTargetMethods,
  A11yTextMethods,
);

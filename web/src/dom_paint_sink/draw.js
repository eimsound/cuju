// DOM/SVG element builders for the drawing `PaintOp`s (quad, shadow, underline, text, path, image)
// and the CSS shorthand formatting they use.

import {
  GLYPH_FONT_ID_MONOSPACE,
  GLYPH_SPAN_FLAG_BOLD,
  GLYPH_SPAN_FLAG_ITALIC,
  GLYPH_SPAN_FLAG_MONOSPACE,
  PATH_FILL_RULE_EVEN_ODD,
  colorF32ToCss,
  rgba8ToCss,
} from '../protocol.js';
import { splitGlyphSpanByDrift, isUniformHeuristicAdvances } from './glyph_metrics.js';

const SVG_NAMESPACE = 'http://www.w3.org/2000/svg';

export function formatRadiiCss(radii) {
  const [topLeft, topRight, bottomRight, bottomLeft] = radii;
  if (topLeft === 0 && topRight === 0 && bottomRight === 0 && bottomLeft === 0) {
    return '0px';
  }
  if (topLeft === topRight && topRight === bottomRight && bottomRight === bottomLeft) {
    return `${topLeft}px`;
  }
  return `${topLeft}px ${topRight}px ${bottomRight}px ${bottomLeft}px`;
}

function formatBorderWidthsCss(widths) {
  // Edges order in protocol: [left, top, right, bottom] -> CSS: top right bottom left
  const [left, top, right, bottom] = widths;
  if (left === 0 && top === 0 && right === 0 && bottom === 0) {
    return '0px';
  }
  if (left === top && top === right && right === bottom) {
    return `${top}px`;
  }
  return `${top}px ${right}px ${bottom}px ${left}px`;
}

function hasAnyPositive(values) {
  for (let i = 0; i < values.length; i++) {
    if (values[i] > 0) return true;
  }
  return false;
}

function placeImageBox(style, left, top, width, height) {
  style.position = 'absolute';
  style.left = `${left}px`;
  style.top = `${top}px`;
  style.width = `${Math.max(0, width)}px`;
  style.height = `${Math.max(0, height)}px`;
}

/** The part of a bitmap the pixel rectangle `source` shows, as fractions of it; null for all of it. */
function cropOf(source, bitmap) {
  if (!bitmap || !(bitmap.width > 0) || !(bitmap.height > 0)) return null;
  const [x, y] = [source[0] / bitmap.width, source[1] / bitmap.height];
  const [widthFraction, heightFraction] = [source[2] / bitmap.width, source[3] / bitmap.height];
  return widthFraction > 0 && heightFraction > 0 && (widthFraction < 1 || heightFraction < 1)
    ? { x, y, width: widthFraction, height: heightFraction }
    : null;
}

function paintBitmapIntoCanvas(canvas, registered, nearest, width, height) {
  if (typeof canvas.getContext !== 'function') return;
  const context = canvas.getContext('2d');
  if (!context) return;
  if (registered.bitmap && typeof context.drawImage === 'function') {
    context.imageSmoothingEnabled = !nearest;
    context.drawImage(registered.bitmap, 0, 0, width, height);
  } else if (
    registered.pixels &&
    registered.width > 0 &&
    registered.height > 0 &&
    typeof context.putImageData === 'function' &&
    typeof globalThis.ImageData === 'function'
  ) {
    const clamped =
      registered.pixels instanceof Uint8ClampedArray
        ? registered.pixels
        : new Uint8ClampedArray(registered.pixels);
    const imageData = new globalThis.ImageData(clamped, registered.width, registered.height);
    context.putImageData(imageData, 0, 0);
  }
}

/** `DomPaintSink` methods installed on its prototype by `mixinMethods`. */
export class DrawMethods {
  _createSvgElement(tag) {
    if (typeof this._document.createElementNS === 'function') {
      return this._document.createElementNS(SVG_NAMESPACE, tag);
    }
    const element = this._document.createElement(tag);
    element.namespaceURI = SVG_NAMESPACE;
    return element;
  }

  _buildFillQuad(operation, originX, originY) {
    const element = this._document.createElement('div');
    element.setAttribute('data-cuju-quad', '1');
    const [boundsX, boundsY, boundsWidth, boundsHeight] = operation.bounds;
    const style = element.style;
    style.position = 'absolute';
    style.left = `${boundsX - originX}px`;
    style.top = `${boundsY - originY}px`;
    style.width = `${Math.max(0, boundsWidth)}px`;
    style.height = `${Math.max(0, boundsHeight)}px`;
    style.boxSizing = 'border-box';
    style.pointerEvents = 'none';
    if (operation.background[3] > 0) {
      style.backgroundColor = colorF32ToCss(operation.background);
    }
    if (operation.borderColor[3] > 0 && hasAnyPositive(operation.borderWidths)) {
      style.borderStyle = 'solid';
      style.borderColor = colorF32ToCss(operation.borderColor);
      style.borderWidth = formatBorderWidthsCss(operation.borderWidths);
    }
    const radiiCss = formatRadiiCss(operation.radii);
    if (radiiCss !== '0px') {
      style.borderRadius = radiiCss;
    }
    return element;
  }

  _buildDrawShadow(operation, originX, originY) {
    const element = this._document.createElement('div');
    element.setAttribute('data-cuju-shadow', '1');
    const [boundsX, boundsY, boundsWidth, boundsHeight] = operation.bounds;
    const [offsetX, offsetY] = operation.offset;
    const blur = Math.max(0, operation.sigma * 2);
    const spread = operation.spread ?? 0;
    const color = colorF32ToCss(operation.color);
    const insetPrefix = operation.inset ? 'inset ' : '';
    const style = element.style;
    style.position = 'absolute';
    style.left = `${boundsX - originX}px`;
    style.top = `${boundsY - originY}px`;
    style.width = `${Math.max(0, boundsWidth)}px`;
    style.height = `${Math.max(0, boundsHeight)}px`;
    style.pointerEvents = 'none';
    style.boxShadow = `${insetPrefix}${offsetX}px ${offsetY}px ${blur}px ${spread}px ${color}`;
    const radiiCss = formatRadiiCss(operation.radii);
    if (radiiCss !== '0px') {
      style.borderRadius = radiiCss;
    }
    return element;
  }

  _buildDrawUnderline(operation, originX, originY) {
    const [boundsX, boundsY, boundsWidth, boundsHeight] = operation.bounds;
    const color = colorF32ToCss(operation.color);
    const thickness = Math.max(1, operation.thickness);
    if (!operation.wavy) {
      const element = this._document.createElement('div');
      element.setAttribute('data-cuju-underline', 'straight');
      const style = element.style;
      style.position = 'absolute';
      style.left = `${boundsX - originX}px`;
      style.top = `${boundsY - originY}px`;
      style.width = `${Math.max(0, boundsWidth)}px`;
      style.height = `${thickness}px`;
      style.backgroundColor = color;
      style.pointerEvents = 'none';
      return element;
    }

    const underlineWidth = Math.max(1, boundsWidth);
    const underlineHeight = Math.max(thickness * 2 + 2, boundsHeight || thickness * 2 + 2);
    const svg = this._createSvgElement('svg');
    svg.setAttribute('data-cuju-underline', 'wavy');
    svg.setAttribute('aria-hidden', 'true');
    svg.setAttribute('width', String(underlineWidth));
    svg.setAttribute('height', String(underlineHeight));
    svg.setAttribute('viewBox', `0 0 ${underlineWidth} ${underlineHeight}`);
    const style = svg.style;
    style.position = 'absolute';
    style.left = `${boundsX - originX}px`;
    style.top = `${boundsY - originY}px`;
    style.overflow = 'visible';
    style.pointerEvents = 'none';

    const path = this._createSvgElement('path');
    const middleY = underlineHeight / 2;
    const amplitude = Math.max(1, (underlineHeight - thickness) / 2);
    const step = 4;
    let pathData = `M 0 ${middleY}`;
    let direction = -1;
    for (let x = 0; x < underlineWidth; x += step) {
      const controlX = Math.min(underlineWidth, x + step / 2);
      const endX = Math.min(underlineWidth, x + step);
      pathData += ` Q ${controlX} ${middleY + direction * amplitude} ${endX} ${middleY}`;
      direction = -direction;
    }
    path.setAttribute('d', pathData);
    path.setAttribute('fill', 'none');
    path.setAttribute('stroke', color);
    path.setAttribute('stroke-width', String(thickness));
    svg.appendChild(path);
    return svg;
  }

  _buildGlyphSpans(operation, originX, originY) {
    const fontId = operation.fontId >>> 0;
    const fontRecord = this._fonts.get(fontId);
    const fontSize = operation.size > 0 ? operation.size : 14;
    const bold = (operation.spanFlags & GLYPH_SPAN_FLAG_BOLD) !== 0;
    const monospace =
      (operation.spanFlags & GLYPH_SPAN_FLAG_MONOSPACE) !== 0 ||
      (!fontRecord && fontId === GLYPH_FONT_ID_MONOSPACE);
    const italic = (operation.spanFlags & GLYPH_SPAN_FLAG_ITALIC) !== 0;
    const fontFamily =
      fontRecord?.family ?? (monospace ? this._monospaceFontFamily : this._defaultFontFamily);
    const color = rgba8ToCss(operation.colorRgba8);

    // Preserve natural browser proportional kerning when Clever only emitted uniform
    // narrow/wide heuristic advances (unless the caller explicitly configured drift splitting).
    const shouldSplit =
      this._maxGlyphDriftPixels > 0 &&
      (this._explicitMaxGlyphDrift ||
        !isUniformHeuristicAdvances(
          operation.text,
          operation.advances,
          fontSize,
          bold && !monospace,
          this._boldAdvances,
          this._regularAdvances
        ));
    const segments = shouldSplit
      ? splitGlyphSpanByDrift(
          operation.text,
          operation.advances,
          this._maxGlyphDriftPixels,
          (segmentText) => this._measureTextWidth(segmentText, fontFamily, fontSize, bold, italic)
        )
      : operation.text
        ? [{ offsetX: 0, text: operation.text }]
        : [];

    const spans = new Array(segments.length);
    for (let i = 0; i < segments.length; i++) {
      const segment = segments[i];
      const span = this._document.createElement('span');
      span.setAttribute('data-cuju-text', '1');
      span.textContent = segment.text;
      const style = span.style;
      style.position = 'absolute';
      style.left = `${operation.x + segment.offsetX - originX}px`;
      style.top = `${operation.y - originY}px`;
      style.fontFamily = fontFamily;
      style.fontSize = `${fontSize}px`;
      style.fontWeight = bold ? '700' : String(fontRecord?.weight ?? '400');
      if (italic || fontRecord?.style === 'italic') {
        style.fontStyle = 'italic';
      }
      style.color = color;
      style.whiteSpace = 'pre';
      style.lineHeight = '1';
      style.pointerEvents = 'none';
      spans[i] = span;
    }
    return spans;
  }

  _upsertPathDefinition(operation) {
    const pathId = operation.pathId >>> 0;
    const domId = `cuju-path-${this._sinkId}-${pathId}`;
    const fillRuleValue =
      (operation.fillRule & PATH_FILL_RULE_EVEN_ODD) !== 0 ? 'evenodd' : 'nonzero';
    let entry = this._paths.get(pathId);
    if (!entry) {
      const pathElement = this._createSvgElement('path');
      pathElement.setAttribute('id', domId);
      pathElement.setAttribute('d', operation.svg);
      pathElement.setAttribute('fill-rule', fillRuleValue);
      this._definitionsElement.appendChild(pathElement);
      entry = {
        pathId,
        fillRule: operation.fillRule,
        viewbox: operation.viewbox.slice(),
        svg: operation.svg,
        domId,
        element: pathElement,
      };
      this._paths.set(pathId, entry);
    } else {
      if (entry.svg !== operation.svg) {
        entry.svg = operation.svg;
        entry.element.setAttribute('d', operation.svg);
      }
      if (entry.fillRule !== operation.fillRule) {
        entry.fillRule = operation.fillRule;
        entry.element.setAttribute('fill-rule', fillRuleValue);
      }
      entry.viewbox = operation.viewbox.slice();
    }
  }

  _buildDrawPath(operation, originX, originY) {
    const pathId = operation.pathId >>> 0;
    const definition = this._paths.get(pathId);
    const [boundsX, boundsY, boundsWidth, boundsHeight] = operation.bounds;
    const color = rgba8ToCss(operation.colorRgba8);

    const svg = this._createSvgElement('svg');
    svg.setAttribute('data-cuju-path', String(pathId));
    svg.setAttribute('aria-hidden', 'true');
    svg.setAttribute('width', String(Math.max(1, boundsWidth)));
    svg.setAttribute('height', String(Math.max(1, boundsHeight)));
    const viewBox = definition
      ? definition.viewbox
      : [0, 0, Math.max(1, boundsWidth), Math.max(1, boundsHeight)];
    svg.setAttribute('viewBox', `${viewBox[0]} ${viewBox[1]} ${viewBox[2]} ${viewBox[3]}`);
    svg.setAttribute('preserveAspectRatio', 'none');

    const style = svg.style;
    style.position = 'absolute';
    style.left = `${boundsX - originX}px`;
    style.top = `${boundsY - originY}px`;
    style.width = `${Math.max(1, boundsWidth)}px`;
    style.height = `${Math.max(1, boundsHeight)}px`;
    style.overflow = 'visible';
    style.pointerEvents = 'none';

    const useElement = this._createSvgElement('use');
    const href = `#${definition ? definition.domId : `cuju-path-${this._sinkId}-${pathId}`}`;
    useElement.setAttribute('href', href);
    if (operation.isStroke) {
      useElement.setAttribute('fill', 'none');
      useElement.setAttribute('stroke', color);
      useElement.setAttribute('stroke-width', String(Math.max(0.5, operation.strokeWidth)));
      useElement.setAttribute('stroke-linecap', 'round');
      useElement.setAttribute('stroke-linejoin', 'round');
    } else {
      useElement.setAttribute('fill', color);
      useElement.setAttribute('stroke', 'none');
      useElement.setAttribute(
        'fill-rule',
        definition && (definition.fillRule & PATH_FILL_RULE_EVEN_ODD) !== 0
          ? 'evenodd'
          : 'nonzero'
      );
    }
    svg.appendChild(useElement);
    return svg;
  }

  _buildDrawImage(operation, originX, originY) {
    const image = this._buildPlacedImage(operation, originX, originY);
    const alpha = (operation.tintRgba8 ?? 0xffffffff) & 0xff;
    if (alpha < 0xff) image.style.opacity = String(alpha / 0xff);
    return image;
  }

  _buildPlacedImage(operation, originX, originY) {
    const crop = cropOf(operation.src, this._bitmaps.get(operation.bitmapId >>> 0));
    if (!crop) return this._buildWholeImage(operation, originX, originY);
    const [destinationX, destinationY, destinationWidth, destinationHeight] = operation.dst;
    const frame = this._document.createElement('div');
    placeImageBox(
      frame.style,
      destinationX - originX,
      destinationY - originY,
      destinationWidth,
      destinationHeight
    );
    frame.style.overflow = 'hidden';
    frame.style.borderRadius = formatRadiiCss(operation.radii);
    frame.style.pointerEvents = 'none';
    const [width, height] = [destinationWidth / crop.width, destinationHeight / crop.height];
    const destinationBounds = [-crop.x * width, -crop.y * height, width, height];
    frame.appendChild(
      this._buildWholeImage({ ...operation, dst: destinationBounds, radii: [0, 0, 0, 0] }, 0, 0)
    );
    return frame;
  }

  _buildWholeImage(operation, originX, originY) {
    const bitmapId = operation.bitmapId >>> 0;
    const [destinationX, destinationY, destinationWidth, destinationHeight] = operation.dst;
    const clampedWidth = Math.min(this._maxImageSize, Math.max(1, Math.round(destinationWidth)));
    const clampedHeight = Math.min(this._maxImageSize, Math.max(1, Math.round(destinationHeight)));
    const radiiCss = formatRadiiCss(operation.radii);
    const registered = this._bitmaps.get(bitmapId);
    const resolvedUrl =
      registered?.url ?? (this._resolveImageUrl ? this._resolveImageUrl(bitmapId) : null);

    // Prefer native <img> whenever an asset URL is available
    if (resolvedUrl) {
      const imageElement = this._document.createElement('img');
      imageElement.setAttribute('data-cuju-image', String(bitmapId));
      imageElement.src = resolvedUrl;
      imageElement.alt = '';
      const style = imageElement.style;
      placeImageBox(
        style,
        destinationX - originX,
        destinationY - originY,
        destinationWidth,
        destinationHeight
      );
      style.objectFit = 'fill';
      style.pointerEvents = 'none';
      if (operation.nearest) {
        style.imageRendering = 'pixelated';
      }
      if (radiiCss !== '0px') {
        style.borderRadius = radiiCss;
      }
      return imageElement;
    }

    // Local bounded bitmap <canvas> strictly sized to local destination/source bounds (NEVER full-screen)
    if (registered && (registered.pixels || registered.bitmap)) {
      const canvas = this._document.createElement('canvas');
      canvas.setAttribute('data-cuju-image-canvas', String(bitmapId));
      canvas.setAttribute('aria-hidden', 'true');
      this._sizeBitmapBacking(canvas, registered, clampedWidth, clampedHeight);
      const style = canvas.style;
      placeImageBox(
        style,
        destinationX - originX,
        destinationY - originY,
        destinationWidth,
        destinationHeight
      );
      style.pointerEvents = 'none';
      if (operation.nearest) {
        style.imageRendering = 'pixelated';
      }
      if (radiiCss !== '0px') {
        style.borderRadius = radiiCss;
      }
      paintBitmapIntoCanvas(canvas, registered, operation.nearest, clampedWidth, clampedHeight);
      return canvas;
    }

    // Fallback placeholder <img> with metadata (no canvas)
    const imageElement = this._document.createElement('img');
    imageElement.setAttribute('data-cuju-image', String(bitmapId));
    imageElement.alt = '';
    const style = imageElement.style;
    placeImageBox(
      style,
      destinationX - originX,
      destinationY - originY,
      destinationWidth,
      destinationHeight
    );
    style.pointerEvents = 'none';
    if (radiiCss !== '0px') {
      style.borderRadius = radiiCss;
    }
    return imageElement;
  }

  /** Raw pixels keep their source resolution; decoded bitmaps are sized to the destination. */
  _sizeBitmapBacking(canvas, registered, clampedWidth, clampedHeight) {
    const useRawPixels =
      !registered.bitmap &&
      Boolean(registered.pixels) &&
      registered.width > 0 &&
      registered.height > 0;
    const backingWidth = useRawPixels
      ? Math.min(this._maxImageSize, Math.max(1, Math.round(registered.width)))
      : clampedWidth;
    const backingHeight = useRawPixels
      ? Math.min(this._maxImageSize, Math.max(1, Math.round(registered.height)))
      : clampedHeight;
    canvas.width = backingWidth;
    canvas.height = backingHeight;
  }
}

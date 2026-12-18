import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import { encodePaintOps } from '../src/protocol.js';
import { DomPaintSink, splitGlyphSpanByDrift } from '../src/dom_paint_sink.js';
import { MockDocument, queryAllByTag, queryByAttribute } from './mock_dom.mjs';

describe('DomPaintSink retained DOM reconciler', () => {
  it('deduplicates DefinePath in shared hidden <svg><defs> and renders DrawPath via <use>', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, { document });

    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 200, height: 100, testId: 'vec' },
      { type: 'DefinePath', pathId: 7, fillRule: 2, viewbox: [0, 0, 32, 32], svg: 'M0 0L32 32Z' },
      { type: 'DefinePath', pathId: 7, fillRule: 2, viewbox: [0, 0, 32, 32], svg: 'M0 0L32 32Z' },
      { type: 'DrawPath', pathId: 7, bounds: [10, 10, 48, 48], isStroke: false, strokeWidth: 0, colorRgba8: 0xff0000ff },
      { type: 'DrawPath', pathId: 7, bounds: [70, 10, 48, 48], isStroke: true, strokeWidth: 2.5, colorRgba8: 0x00ff00ff },
      { type: 'EndNode' },
    ]);

    // Exactly ONE <path> in shared <defs> despite two DefinePath + two DrawPath calls
    assert.equal(sink.defsElement.childNodes.length, 1);
    const definedPath = sink.defsElement.childNodes[0];
    assert.equal(definedPath.getAttribute('d'), 'M0 0L32 32Z');
    assert.equal(definedPath.getAttribute('fill-rule'), 'evenodd');

    const uses = queryAllByTag(root, 'use');
    assert.equal(uses.length, 2);
    assert.equal(uses[0].getAttribute('href'), `#${definedPath.getAttribute('id')}`);
    assert.equal(uses[0].getAttribute('fill'), 'rgb(255, 0, 0)');
    assert.equal(uses[1].getAttribute('fill'), 'none');
    assert.equal(uses[1].getAttribute('stroke'), 'rgb(0, 255, 0)');
    assert.equal(uses[1].getAttribute('stroke-width'), '2.5');
    sink.dispose();
  });

  it('splits DrawGlyphSpan into positioned <span> segments when advance drift exceeds threshold', () => {
    // Core expects 10px per glyph, browser measures 12px per glyph -> drift of 2px > 1.5px triggers split
    const segments = splitGlyphSpanByDrift(
      'ABCD',
      [10, 10, 10, 10],
      1.5,
      (segmentText) => segmentText.length * 12
    );
    assert.ok(segments.length > 1, `expected split spans, got ${JSON.stringify(segments)}`);
    assert.equal(segments.map((segment) => segment.text).join(''), 'ABCD');
    assert.equal(segments[0].offsetX, 0);
    assert.ok(segments[1].offsetX > 0);

    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, {
      document,
      maxGlyphDriftPx: 1.5,
      measureText: (text) => text.length * 12,
    });
    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 10, y: 20, width: 200, height: 40, testId: 'lbl' },
      {
        type: 'DrawGlyphSpan',
        x: 10,
        y: 24,
        fontId: 0,
        size: 14,
        colorRgba8: 0xffffffff,
        spanFlags: 0,
        text: 'ABCD',
        advances: [10, 10, 10, 10],
      },
      { type: 'EndNode' },
    ]);
    const spans = queryAllByTag(root, 'span');
    assert.equal(spans.length, segments.length);
    sink.dispose();

    // With default options (no explicit maxGlyphDriftPx), uniform narrow/wide heuristic
    // advances stay as a single crisp native <span> so proportional browser kerning is preserved.
    const secondRoot = document.createElement('div');
    const secondSink = new DomPaintSink(secondRoot, {
      document,
      measureText: (text) => text.length * 7.2,
    });
    secondSink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 10, y: 20, width: 200, height: 40, testId: 'lbl2' },
      {
        type: 'DrawGlyphSpan',
        x: 10,
        y: 24,
        fontId: 0,
        size: 14,
        colorRgba8: 0xffffffff,
        spanFlags: 0,
        text: 'Count: 0',
        advances: Array.from('Count: 0', () => 14 * 0.6),
      },
      { type: 'EndNode' },
    ]);
    const secondSpans = queryAllByTag(secondRoot, 'span');
    assert.equal(secondSpans.length, 1);
    assert.equal(secondSpans[0].textContent, 'Count: 0');
    secondSink.dispose();
  });

  it('measures bold advances once per font, and keeps bold text drawn with them in one <span>', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    let measured = 0;
    const sink = new DomPaintSink(root, {
      document,
      measureText: (text, _fontSpecification, size, bold) => {
        measured++;
        return text.length * size * (bold ? 0.7 : 0.5);
      },
    });
    const advances = sink.boldAdvances();
    assert.equal(advances.length, 101);
    assert.ok(advances.every((advance) => advance === 700));
    const after = measured;
    sink.boldAdvances();
    assert.equal(measured, after);

    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 200, height: 40, testId: 'bold' },
      {
        type: 'DrawGlyphSpan',
        x: 0,
        y: 0,
        fontId: 0,
        size: 20,
        colorRgba8: 0xffffffff,
        spanFlags: 1,
        text: 'Café 中',
        advances: Array.from('Café 中', () => 14),
      },
      { type: 'EndNode' },
    ]);
    assert.equal(queryAllByTag(root, 'span').length, 1);
    assert.equal(new DomPaintSink(document.createElement('div'), { document }).boldAdvances(), null);
    sink.dispose();
  });

  it('measures regular advances once per font, and keeps regular text drawn with them in one <span>', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    let measured = 0;
    const sink = new DomPaintSink(root, {
      document,
      measureText: (text, _fontSpecification, size, bold) => {
        measured++;
        return text.length * size * (bold ? 0.7 : 0.52);
      },
    });
    const advances = sink.regularAdvances();
    assert.equal(advances.length, 101);
    assert.ok(advances.every((advance) => advance === 520));
    const after = measured;
    sink.regularAdvances();
    assert.equal(measured, after);

    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 200, height: 40, testId: 'regular' },
      {
        type: 'DrawGlyphSpan',
        x: 0,
        y: 0,
        fontId: 0,
        size: 20,
        colorRgba8: 0xffffffff,
        spanFlags: 0,
        text: 'Café 中',
        advances: Array.from('Café 中', () => 10.4),
      },
      { type: 'EndNode' },
    ]);
    assert.equal(queryAllByTag(root, 'span').length, 1);
    assert.equal(new DomPaintSink(document.createElement('div'), { document }).regularAdvances(), null);
    sink.dispose();
  });

  it('handles Clip, Layer (opacity + backdrop-filter), Transform, Shadow, Underline, and bounded Image', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, {
      document,
      resolveImageUrl: (id) => (id === 1 ? 'https://cdn.example/icon.png' : null),
    });
    sink.registerBitmap(2, { width: 32, height: 24, pixels: new Uint8Array(32 * 24 * 4) });

    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 800, height: 600, testId: 'scene' },
      { type: 'DrawShadow', bounds: [10, 10, 100, 50], radii: [8, 8, 8, 8], offset: [0, 4], sigma: 5, spread: 1, color: [0, 0, 0, 0.5], inset: false },
      { type: 'DrawUnderline', bounds: [10, 70, 80, 6], color: [1, 0, 0, 1], thickness: 2, wavy: true },
      { type: 'PushClip', bounds: [20, 80, 200, 150], radii: [8, 8, 8, 8] },
      { type: 'PushLayer', opacity: 0.75, bounds: [20, 80, 200, 150], radii: [8, 8, 8, 8], blurSigma: 6 },
      { type: 'PushTransform', scale: 1.25, tx: 5, ty: 10, pivotX: 120, pivotY: 155 },
      { type: 'DrawImage', bitmapId: 1, src: [0, 0, 64, 64], dst: [30, 90, 48, 48], radii: [4, 4, 4, 4], tintRgba8: 0xffffffff, nearest: false },
      { type: 'DrawImage', bitmapId: 2, src: [0, 0, 32, 24], dst: [90, 90, 32, 24], radii: [0, 0, 0, 0], tintRgba8: 0xffffffff, nearest: true },
      { type: 'PopTransform' },
      { type: 'PopLayer' },
      { type: 'PopClip' },
      { type: 'EndNode' },
    ]);

    const images = queryAllByTag(root, 'img');
    assert.equal(images.length, 1);
    assert.equal(images[0].src, 'https://cdn.example/icon.png');

    // Local bitmap canvas MUST be strictly bounded to local destination (32x24), NEVER full-screen (800x600)
    const canvases = queryAllByTag(root, 'canvas');
    assert.equal(canvases.length, 1);
    assert.equal(canvases[0].width, 32);
    assert.equal(canvases[0].height, 24);

    const layerElement = queryByAttribute(root, 'data-cuju-layer', '1');
    assert.equal(layerElement.style.opacity, '0.75');
    assert.equal(layerElement.style.backdropFilter, 'blur(12px)');
    assert.equal(layerElement.style.webkitBackdropFilter, 'blur(12px)');

    // Rejects unbalanced scope cleanly
    assert.throws(() => sink.applyOps([{ type: 'PushClip', bounds: [0, 0, 10, 10], radii: [0, 0, 0, 0] }]));
    sink.dispose();
  });

  it('crops DrawImage to its source rectangle', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, { document });
    sink.registerBitmap(3, { width: 64, height: 32, pixels: new Uint8Array(64 * 32 * 4) });
    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 400, height: 300, testId: 'crop' },
      { type: 'DrawImage', bitmapId: 3, src: [16, 0, 32, 32], dst: [10, 20, 100, 50], radii: [8, 8, 8, 8], tintRgba8: 0xffffffff, nearest: false },
      { type: 'EndNode' },
    ]);
    const canvas = queryAllByTag(root, 'canvas')[0];
    assert.equal(canvas.style.width, '200px');
    assert.equal(canvas.style.left, '-50px');
    assert.equal(canvas.parentNode.style.width, '100px');
    assert.equal(canvas.parentNode.style.overflow, 'hidden');
    assert.equal(canvas.parentNode.style.borderRadius, '8px');
    sink.dispose();
  });

  it('draws DrawImage with the opacity of its tint', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, { document });
    sink.registerBitmap(3, { width: 64, height: 32, pixels: new Uint8Array(64 * 32 * 4) });
    const draw = (sourceBounds, tintRgba8) => {
      sink.applyOps([
        { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 400, height: 300, testId: 'tint' },
        { type: 'DrawImage', bitmapId: 3, src: sourceBounds, dst: [10, 20, 100, 50], radii: [0, 0, 0, 0], tintRgba8, nearest: false },
        { type: 'EndNode' },
      ]);
      return queryAllByTag(root, 'canvas')[0];
    };
    assert.equal(draw([0, 0, 64, 32], 0xffffffff).style.opacity ?? '', '');
    assert.equal(draw([0, 0, 64, 32], 0xffffff33).style.opacity, '0.2');
    const cropped = draw([16, 0, 32, 32], 0xffffff66);
    assert.equal(cropped.parentNode.style.opacity, '0.4');
    assert.equal(cropped.style.opacity ?? '', '');
    sink.dispose();
  });

  it('sizes DrawImage raw-pixels canvas backing store to source dimensions and supports unpreserveRootChild', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, { document, maxImageSize: 512 });

    // Source is 64x32, destination is 128x96 -> canvas backing store must be 64x32 (scaled via CSS 128x96)
    sink.registerBitmap(5, { width: 64, height: 32, pixels: new Uint8Array(64 * 32 * 4) });
    // Source exceeds maxImageSize -> clamped to maxImageSize
    sink.registerBitmap(6, { width: 1024, height: 600, pixels: new Uint8Array(4) });

    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 400, height: 300, testId: 'imgs' },
      { type: 'DrawImage', bitmapId: 5, src: [0, 0, 64, 32], dst: [0, 0, 128, 96], radii: [0, 0, 0, 0], tintRgba8: 0xffffffff, nearest: false },
      { type: 'DrawImage', bitmapId: 6, src: [0, 0, 1024, 600], dst: [0, 100, 100, 60], radii: [0, 0, 0, 0], tintRgba8: 0xffffffff, nearest: false },
      { type: 'EndNode' },
    ]);

    const canvases = queryAllByTag(root, 'canvas');
    assert.equal(canvases.length, 2);
    assert.equal(canvases[0].width, 64);
    assert.equal(canvases[0].height, 32);
    assert.equal(canvases[0].style.width, '128px');
    assert.equal(canvases[0].style.height, '96px');
    assert.equal(canvases[1].width, 512);
    assert.equal(canvases[1].height, 512);

    // preserveRootChild / unpreserveRootChild
    const overlay = document.createElement('div');
    root.appendChild(overlay);
    sink.preserveRootChild(overlay);
    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 400, height: 300, testId: 'imgs' },
      { type: 'EndNode' },
    ]);
    assert.strictEqual(overlay.parentNode, root);

    sink.unpreserveRootChild(overlay);
    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 400, height: 300, testId: 'imgs' },
      { type: 'EndNode' },
    ]);
    assert.strictEqual(overlay.parentNode, null);
    sink.dispose();
  });

  it('maps per-edge FillQuad borderWidths [left, top, right, bottom] to CSS border-width: top right bottom left', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, { document });

    // Roundtrip through binary encodePaintOps -> applyBytes for Fluent 2 split-stroke & asymmetric edges
    const bytes = encodePaintOps([
      { type: 'FrameClear', rgba8: 0xf3f3f3ff, scale: 1, widthPx: 300, heightPx: 120 },
      { type: 'BeginNode', nodeId: 100n, x: 0, y: 0, width: 300, height: 120, testId: 'split_root' },
      // Quad 1: Fluent 2 main 3-side border: Edges(left=1, top=1, right=1, bottom=0) -> CSS "1px 1px 0px 1px"
      {
        type: 'FillQuad',
        bounds: [10, 10, 100, 32],
        background: [0, 0, 0, 0],
        borderColor: [0.55, 0.55, 0.55, 1],
        borderWidths: [1, 1, 1, 0],
        radii: [4, 4, 4, 4],
      },
      // Quad 2: Fluent 2 focused bottom accent: Edges(left=0, top=0, right=0, bottom=2) -> CSS "0px 0px 2px 0px"
      {
        type: 'FillQuad',
        bounds: [10, 10, 100, 32],
        background: [0, 0, 0, 0],
        borderColor: [0, 0.404, 0.753, 1],
        borderWidths: [0, 0, 0, 2],
        radii: [4, 4, 4, 4],
      },
      // Quad 3: Asymmetric all-4-sides: Edges(left=1, top=2, right=3, bottom=4) -> CSS "2px 3px 4px 1px"
      {
        type: 'FillQuad',
        bounds: [10, 56, 100, 32],
        background: [1, 1, 1, 1],
        borderColor: [0, 0, 0, 1],
        borderWidths: [1, 2, 3, 4],
        radii: [2, 4, 6, 8],
      },
      // Quad 4: Uniform: Edges(2, 2, 2, 2) -> CSS "2px"
      {
        type: 'FillQuad',
        bounds: [130, 56, 100, 32],
        background: [1, 1, 1, 1],
        borderColor: [0, 0, 0, 1],
        borderWidths: [2, 2, 2, 2],
        radii: [0, 0, 0, 0],
      },
      { type: 'EndNode' },
    ]);

    sink.applyBytes(bytes);

    const node = sink.getNode(100n);
    assert.ok(node, 'expected split_root node');
    const quads = node.element.childNodes.filter(
      (element) => element.getAttribute('data-cuju-quad') === '1'
    );
    assert.equal(quads.length, 4);

    // Quad 1: 3-side border (left=1, top=1, right=1, bottom=0) -> top right bottom left = "1px 1px 0px 1px"
    assert.equal(quads[0].style.backgroundColor ?? '', '');
    assert.equal(quads[0].style.borderStyle, 'solid');
    assert.equal(quads[0].style.borderWidth, '1px 1px 0px 1px');
    assert.equal(quads[0].style.borderRadius, '4px');

    // Quad 2: bottom accent (left=0, top=0, right=0, bottom=2) -> "0px 0px 2px 0px"
    assert.equal(quads[1].style.backgroundColor ?? '', '');
    assert.equal(quads[1].style.borderStyle, 'solid');
    assert.equal(quads[1].style.borderWidth, '0px 0px 2px 0px');
    assert.equal(quads[1].style.borderRadius, '4px');

    // Quad 3: asymmetric edges [left=1, top=2, right=3, bottom=4] -> "2px 3px 4px 1px"
    assert.equal(quads[2].style.borderWidth, '2px 3px 4px 1px');
    assert.equal(quads[2].style.borderRadius, '2px 4px 6px 8px');

    // Quad 4: uniform [2, 2, 2, 2] -> "2px", zero radii omitted
    assert.equal(quads[3].style.borderWidth, '2px');
    assert.equal(quads[3].style.borderRadius ?? '', '');

    sink.dispose();
  });

  it('renders monospace glyph spans (fontId=1 or spanFlags bit 1) and applies setFontConfig', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, { document });

    // Default monospace stack prefers ui-monospace / monospace and falls back to default font
    assert.ok(sink.monoFontFamily.includes('ui-monospace'));
    assert.ok(sink.monoFontFamily.includes('monospace'));
    assert.ok(sink.monoFontFamily.includes(sink.defaultFontFamily));

    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 300, height: 120, testId: 'fonts' },
      {
        type: 'DrawGlyphSpan',
        x: 0,
        y: 0,
        fontId: 0,
        size: 14,
        colorRgba8: 0x111111ff,
        spanFlags: 0,
        text: 'prop',
        advances: Array.from('prop', () => 14 * 0.6),
      },
      {
        type: 'DrawGlyphSpan',
        x: 0,
        y: 20,
        fontId: 1,
        size: 14,
        colorRgba8: 0x111111ff,
        spanFlags: 2,
        text: 'mono',
        advances: [8.4, 8.4, 8.4, 8.4],
      },
      {
        type: 'DrawGlyphSpan',
        x: 0,
        y: 40,
        fontId: 1,
        size: 14,
        colorRgba8: 0x111111ff,
        spanFlags: 3,
        text: 'boldmono',
        advances: Array.from('boldmono', () => 8.4),
      },
      {
        type: 'PlaceTextField',
        fieldId: 7n,
        bounds: [0, 60, 160, 28],
        fieldFlags: 0,
        selStart: 0,
        selEnd: 0,
        fontSize: 14,
        textColorRgba8: 0x111111ff,
        text: 'hi',
      },
      { type: 'EndNode' },
    ]);

    const firstSpans = queryAllByTag(root, 'span');
    assert.equal(firstSpans.length, 3);
    assert.equal(firstSpans[0].style.fontFamily, sink.defaultFontFamily);
    assert.equal(firstSpans[1].style.fontFamily, sink.monoFontFamily);
    assert.equal(firstSpans[1].style.fontWeight, '400');
    assert.equal(firstSpans[1].style.fontStyle ?? '', '');
    assert.equal(firstSpans[2].style.fontFamily, sink.monoFontFamily);
    assert.equal(firstSpans[2].style.fontWeight, '700');
    assert.equal(firstSpans[2].style.fontStyle ?? '', '');

    // Custom font config updates default & monospace stacks + existing native text field fontFamily
    assert.equal(sink.setFontConfig('Inter', 'JetBrains Mono'), true);
    assert.equal(sink.setFontConfig('Inter', 'JetBrains Mono'), false);
    assert.ok(sink.defaultFontFamily.startsWith('Inter, '));
    assert.ok(sink.monoFontFamily.startsWith('"JetBrains Mono", ui-monospace'));
    assert.ok(sink.monoFontFamily.endsWith(sink.defaultFontFamily));
    assert.equal(sink.textFieldHost.getField(7n).element.style.fontFamily, sink.defaultFontFamily);

    // Empty strings reset cleanly back to system defaults
    assert.equal(sink.setFontConfig('', ''), true);
    assert.ok(!sink.defaultFontFamily.startsWith('Inter'));
    assert.ok(sink.monoFontFamily.startsWith('ui-monospace'));
    assert.equal(sink.textFieldHost.getField(7n).element.style.fontFamily, sink.defaultFontFamily);

    sink.dispose();
  });

  it('restores initial monoFontFamily option on reset and keeps registerFontFace(1) collision-free', async () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const customInitialMonospace = '"Fira Code", monospace';
    const sink = new DomPaintSink(root, {
      document,
      defaultFontFamily: '"Custom Sans", sans-serif',
      monoFontFamily: customInitialMonospace,
    });

    assert.equal(sink.monoFontFamily, customInitialMonospace);
    assert.equal(sink.setFontConfig('Inter', 'JetBrains Mono'), true);
    assert.equal(sink.monoFontFamily, `"JetBrains Mono", ${customInitialMonospace}`);
    assert.equal(sink.setFontConfig('', ''), true);
    assert.equal(sink.defaultFontFamily, '"Custom Sans", sans-serif');
    assert.equal(sink.monoFontFamily, customInitialMonospace);

    // Explicit registerFontFace(1, ...) must take precedence over built-in fontId===1 monospace fallback
    await sink.registerFontFace(1, { family: 'CustomSerif', weight: '500' });
    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 300, height: 80, testId: 'custom_font' },
      {
        type: 'DrawGlyphSpan',
        x: 0,
        y: 0,
        fontId: 1,
        size: 14,
        colorRgba8: 0x111111ff,
        spanFlags: 0,
        text: 'serif',
        advances: Array.from('serif', () => 8.4),
      },
      {
        type: 'DrawGlyphSpan',
        x: 0,
        y: 20,
        fontId: 0,
        size: 14,
        colorRgba8: 0x111111ff,
        spanFlags: 2,
        text: 'monoflag',
        advances: Array.from('monoflag', () => 8.4),
      },
      { type: 'EndNode' },
    ]);

    const spans = queryAllByTag(root, 'span');
    assert.equal(spans.length, 2);
    assert.equal(spans[0].style.fontFamily, 'CustomSerif');
    assert.equal(spans[0].style.fontWeight, '500');
    assert.equal(spans[1].style.fontFamily, customInitialMonospace);

    sink.dispose();
  });

  it('applies CSS scale transform on inner surfaceElement without overwriting rootElement sizing, and avoids flash on setDisplayScale', () => {
    const document = new MockDocument();

    // 1. Host CSS-sized container (normal browser usage: #cuju-root { width: 100%; height: 100% })
    const cssRoot = document.createElement('div');
    cssRoot._bounds = { left: 0, top: 0, width: 800, height: 600, right: 800, bottom: 600 };
    const cssSink = new DomPaintSink(cssRoot, { document, displayScale: 2 });
    const surface = cssSink.surfaceElement;
    assert.strictEqual(surface.parentNode, cssRoot);
    assert.equal(cssRoot.style.overflow, 'hidden');

    // userScale = 1.0 (operation.scale === displayScale === 2): unscaled, rootElement untouched
    cssSink.applyOps([
      { type: 'FrameClear', rgba8: 0xf3f3f3ff, scale: 2, widthPx: 1600, heightPx: 1200 },
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 800, height: 600, testId: 'main' },
      { type: 'EndNode' },
    ]);
    assert.equal(cssSink.displayScale, 2);
    assert.equal(cssSink.cssZoom, 1);
    assert.strictEqual(cssSink.getNode(1n).element.parentNode, surface);
    assert.equal(cssRoot.style.width, undefined);
    assert.equal(cssRoot.style.height, undefined);
    assert.equal(cssRoot.style.transform, undefined);
    assert.equal(cssRoot.style.transformOrigin, undefined);
    assert.equal(surface.style.transform, '');
    assert.equal(surface.style.transformOrigin, '');
    assert.equal(surface.style.width, '100%');
    assert.equal(surface.style.height, '100%');

    // userScale = 1.5 (operation.scale = 3, displayScale = 2): ONLY inner surface scales by 1.5; rootElement untouched!
    cssSink.applyOps([
      { type: 'FrameClear', rgba8: 0xf3f3f3ff, scale: 3, widthPx: 1600, heightPx: 1200 },
    ]);
    assert.equal(cssSink.cssZoom, 1.5);
    assert.equal(cssRoot.style.width, undefined);
    assert.equal(cssRoot.style.height, undefined);
    assert.equal(cssRoot.style.transform, undefined);
    assert.equal(cssRoot.style.transformOrigin, undefined);
    assert.equal(surface.style.transform, 'scale(1.5)');
    assert.equal(surface.style.transformOrigin, '0 0');
    assert.equal(surface.style.width, `${1600 / 3}px`);
    assert.equal(surface.style.height, '400px');

    // setDisplayScale MUST NOT immediately flash a stale transform before the next FrameClear arrives
    cssSink.setDisplayScale(1);
    assert.equal(cssSink.displayScale, 1);
    assert.equal(cssSink.cssZoom, 1.5);
    assert.equal(surface.style.transform, 'scale(1.5)');
    assert.equal(surface.style.width, `${1600 / 3}px`);

    // Next FrameClear matching displayScale=1 & userScale=1.5 (operation.scale = 1.5) updates cleanly
    cssSink.applyOps([
      { type: 'FrameClear', rgba8: 0xf3f3f3ff, scale: 1.5, widthPx: 800, heightPx: 600 },
    ]);
    assert.equal(cssSink.cssZoom, 1.5);
    assert.equal(surface.style.transform, 'scale(1.5)');
    assert.equal(surface.style.width, `${800 / 1.5}px`);
    assert.equal(surface.style.height, '400px');

    // userScale = 0.75 (zoomed out): rootElement stays host-sized with overflow:hidden clipping surface
    cssSink.applyOps([
      { type: 'FrameClear', rgba8: 0xf3f3f3ff, scale: 0.75, widthPx: 800, heightPx: 600 },
    ]);
    assert.equal(cssSink.cssZoom, 0.75);
    assert.equal(cssRoot.style.overflow, 'hidden');
    assert.equal(cssRoot.style.width, undefined);
    assert.equal(cssRoot.style.height, undefined);
    assert.equal(cssRoot.style.transform, undefined);
    assert.equal(surface.style.transform, 'scale(0.75)');
    assert.equal(surface.style.transformOrigin, '0 0');
    assert.equal(surface.style.width, `${800 / 0.75}px`);
    assert.equal(surface.style.height, '800px');

    // Returning to userScale = 1.0 clears surface transform back to 100% x 100%
    cssSink.applyOps([
      { type: 'FrameClear', rgba8: 0xf3f3f3ff, scale: 1, widthPx: 800, heightPx: 600 },
    ]);
    assert.equal(cssSink.cssZoom, 1);
    assert.equal(surface.style.transform, '');
    assert.equal(surface.style.transformOrigin, '');
    assert.equal(surface.style.width, '100%');
    assert.equal(surface.style.height, '100%');
    assert.equal(cssRoot.style.width, undefined);
    assert.equal(cssRoot.style.height, undefined);

    // reset() clears active zoom transform on surfaceElement
    cssSink.applyOps([
      { type: 'FrameClear', rgba8: 0xf3f3f3ff, scale: 1.5, widthPx: 800, heightPx: 600 },
    ]);
    assert.equal(cssSink.cssZoom, 1.5);
    cssSink.reset();
    assert.equal(cssSink.cssZoom, 1);
    assert.equal(surface.style.transform, '');
    assert.equal(surface.style.transformOrigin, '');
    assert.equal(surface.style.width, '100%');
    assert.equal(surface.style.height, '100%');

    // 2. Fallback for unsized container (0x0 layout box): root gets OS-logical size, surface gets zoom
    const unsizedRoot = document.createElement('div');
    unsizedRoot._bounds = { left: 0, top: 0, width: 0, height: 0, right: 0, bottom: 0 };
    const unsizedSink = new DomPaintSink(unsizedRoot, { document, displayScale: 2 });
    unsizedSink.applyOps([
      { type: 'FrameClear', rgba8: 0xf3f3f3ff, scale: 3, widthPx: 1600, heightPx: 1200 },
    ]);
    assert.equal(unsizedSink.cssZoom, 1.5);
    assert.equal(unsizedRoot.style.width, '800px');
    assert.equal(unsizedRoot.style.height, '600px');
    assert.equal(unsizedRoot.style.transform, undefined);
    assert.equal(unsizedSink.surfaceElement.style.transform, 'scale(1.5)');
    assert.equal(unsizedSink.surfaceElement.style.width, `${1600 / 3}px`);
    assert.equal(unsizedSink.surfaceElement.style.height, '400px');

    unsizedSink.dispose();
    cssSink.dispose();
  });
});

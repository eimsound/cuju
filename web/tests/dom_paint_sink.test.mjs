import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import {
  A11Y_FLAG_CHECKED,
  A11Y_FLAG_DISABLED,
  A11Y_FLAG_EXPANDED,
  A11Y_FLAG_FOCUSABLE,
  A11Y_FLAG_MIXED,
  A11Y_FLAG_SELECTED,
  A11Y_ROLE_BUTTON,
  A11Y_ROLE_CHECK_BOX,
  A11Y_ROLE_HEADING,
  A11Y_ROLE_SLIDER,
  A11Y_ROLE_TAB,
  TEXT_FIELD_FLAG_FOCUSED,
} from '../src/protocol.js';
import { DomPaintSink } from '../src/dom_paint_sink.js';
import { MockDocument, queryAllByTag, queryByAttribute } from './mock_dom.mjs';

describe('DomPaintSink retained DOM reconciler', () => {
  it('preserves exact DOM element identity across RetainNode and drops cleanly on DropNode', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, { document });

    // Frame 1: root container node #10 with child node #20
    sink.applyOps([
      { type: 'FrameClear', rgba8: 0x18181bff, scale: 1, widthPx: 800, heightPx: 600 },
      { type: 'BeginNode', nodeId: 10n, x: 0, y: 0, width: 800, height: 600, testId: 'root' },
      { type: 'BeginNode', nodeId: 20n, x: 20, y: 30, width: 120, height: 40, testId: 'card' },
      {
        type: 'FillQuad',
        bounds: [20, 30, 120, 40],
        background: [0.2, 0.4, 0.8, 1],
        borderColor: [1, 1, 1, 0.5],
        borderWidths: [1, 1, 1, 1],
        radii: [6, 6, 6, 6],
      },
      {
        type: 'DrawGlyphSpan',
        x: 28,
        y: 42,
        fontId: 0,
        size: 14,
        colorRgba8: 0xffffffff,
        spanFlags: 1,
        text: 'Hello',
        advances: [8.4, 8.4, 8.4, 8.4, 8.4],
      },
      { type: 'EndNode' },
      { type: 'EndNode' },
    ]);

    const cardNodeBefore = sink.getNode(20n);
    const cardElementBefore = cardNodeBefore.element;
    const cardQuadBefore = cardElementBefore.childNodes[0];
    assert.equal(cardElementBefore.getAttribute('data-testid'), 'card');
    assert.equal(cardElementBefore.style.transform, 'translate3d(20px, 30px, 0)');
    // Accessible focus indicator: transparent 2px outline preserves high-contrast mode visibility
    assert.equal(cardElementBefore.style.outline, '2px solid transparent');
    // Verify ZERO <canvas> elements exist for standard UI
    assert.equal(queryAllByTag(root, 'canvas').length, 0);

    // Frame 2: RetainNode shifts #20 to (20, 80) — element AND subtree MUST stay identical!
    const secondFrameStatistics = sink.applyOps([
      { type: 'BeginNode', nodeId: 10n, x: 0, y: 0, width: 800, height: 600, testId: 'root' },
      { type: 'RetainNode', nodeId: 20n, x: 20, y: 80 },
      { type: 'EndNode' },
    ]);
    assert.equal(secondFrameStatistics.retainCount, 1);
    const cardNodeAfter = sink.getNode(20n);
    assert.strictEqual(cardNodeAfter.element, cardElementBefore);
    assert.strictEqual(cardNodeAfter.element.childNodes[0], cardQuadBefore);
    assert.equal(cardElementBefore.style.transform, 'translate3d(20px, 80px, 0)');
    assert.equal(cardNodeAfter.y, 80);

    // Frame 3: DropNode(#20) removes it from DOM and registry
    sink.applyOps([{ type: 'DropNode', nodeId: 20n }]);
    assert.equal(sink.holdsNode(20n), false);
    assert.equal(cardElementBefore.parentNode, null);
    sink.dispose();
  });

  it('applies A11yDiffOp ARIA attributes and focus sync onto retained DOM nodes', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, { document });

    sink.applyOps([
      { type: 'BeginNode', nodeId: 10n, x: 0, y: 0, width: 100, height: 32, testId: 'btn' },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 11n, x: 0, y: 40, width: 100, height: 32, testId: 'chk' },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 12n, x: 0, y: 80, width: 200, height: 24, testId: 'sld' },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 13n, x: 0, y: 120, width: 100, height: 28, testId: 'tab' },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 14n, x: 0, y: 160, width: 200, height: 28, testId: 'hdr' },
      { type: 'EndNode' },
    ]);

    sink.applyA11yDiff([
      { type: 'SetRoot', rootId: 10n, focusId: 0n },
      {
        type: 'UpsertNode',
        nodeId: 10n,
        parentId: 0n,
        role: A11Y_ROLE_BUTTON,
        flags: A11Y_FLAG_FOCUSABLE | A11Y_FLAG_EXPANDED,
        bounds: [0, 0, 100, 32],
        children: [],
        label: 'Menu',
        value: '',
      },
      {
        type: 'UpsertNode',
        nodeId: 11n,
        parentId: 0n,
        role: A11Y_ROLE_CHECK_BOX,
        flags: A11Y_FLAG_FOCUSABLE | A11Y_FLAG_MIXED | A11Y_FLAG_DISABLED,
        bounds: [0, 40, 100, 32],
        children: [],
        label: 'Select All',
        value: '',
      },
      {
        type: 'UpsertNode',
        nodeId: 12n,
        parentId: 0n,
        role: A11Y_ROLE_SLIDER,
        flags: A11Y_FLAG_FOCUSABLE,
        bounds: [0, 80, 200, 24],
        children: [],
        label: 'Volume',
        value: '65%',
      },
      {
        type: 'UpsertNode',
        nodeId: 13n,
        parentId: 0n,
        role: A11Y_ROLE_TAB,
        flags: A11Y_FLAG_FOCUSABLE | A11Y_FLAG_SELECTED,
        bounds: [0, 120, 100, 28],
        children: [],
        label: 'Overview',
        value: '',
      },
      {
        type: 'UpsertNode',
        nodeId: 14n,
        parentId: 0n,
        role: A11Y_ROLE_HEADING,
        flags: 0,
        bounds: [0, 160, 200, 28],
        children: [],
        label: 'Gallery',
        value: '',
      },
      { type: 'SetFocus', nodeId: 10n },
    ]);

    const buttonElement = sink.getNode(10n).element;
    assert.equal(buttonElement.getAttribute('role'), 'button');
    assert.equal(buttonElement.getAttribute('aria-label'), 'Menu');
    assert.equal(buttonElement.getAttribute('aria-expanded'), 'true');
    assert.equal(buttonElement.getAttribute('tabindex'), '0');
    assert.strictEqual(document.activeElement, buttonElement);

    const checkboxElement = sink.getNode(11n).element;
    assert.equal(checkboxElement.getAttribute('role'), 'checkbox');
    assert.equal(checkboxElement.getAttribute('aria-checked'), 'mixed');
    assert.equal(checkboxElement.getAttribute('aria-disabled'), 'true');
    assert.equal(checkboxElement.getAttribute('tabindex'), null);

    const sliderElement = sink.getNode(12n).element;
    assert.equal(sliderElement.getAttribute('role'), 'slider');
    assert.equal(sliderElement.getAttribute('aria-valuenow'), '65');
    assert.equal(sliderElement.getAttribute('aria-valuemin'), '0');
    assert.equal(sliderElement.getAttribute('aria-valuemax'), '100');

    const tabElement = sink.getNode(13n).element;
    assert.equal(tabElement.getAttribute('role'), 'tab');
    assert.equal(tabElement.getAttribute('aria-selected'), 'true');

    const headingElement = sink.getNode(14n).element;
    assert.equal(headingElement.getAttribute('role'), 'heading');
    assert.equal(headingElement.getAttribute('aria-level'), '2');

    // Checked checkbox
    sink.applyA11yDiff([
      {
        type: 'UpsertNode',
        nodeId: 11n,
        parentId: 0n,
        role: A11Y_ROLE_CHECK_BOX,
        flags: A11Y_FLAG_FOCUSABLE | A11Y_FLAG_CHECKED,
        bounds: [0, 40, 100, 32],
        children: [],
        label: 'Select All',
        value: '',
      },
      { type: 'RemoveNode', nodeId: 14n },
    ]);
    assert.equal(checkboxElement.getAttribute('aria-checked'), 'true');
    assert.equal(headingElement.getAttribute('role'), null);
    sink.dispose();
  });

  it('pools PushClip/PushLayer/PushTransform wrappers per node and root without reparenting or blurring focused inputs', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    document.body.appendChild(root);
    const sink = new DomPaintSink(root, { document });

    const makeFrame = (blurSigma, includeSecondClip) => {
      const operations = [
        { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 400, height: 300, testId: 'scroll' },
        { type: 'PushClip', bounds: [10, 10, 300, 200], radii: [4, 4, 4, 4] },
        { type: 'PushLayer', opacity: 0.9, bounds: [10, 10, 300, 200], radii: [4, 4, 4, 4], blurSigma },
        { type: 'PushTransform', scale: 1, tx: 0, ty: -20, pivotX: 10, pivotY: 10 },
        {
          type: 'PlaceTextField',
          fieldId: 42n,
          bounds: [20, 20, 200, 32],
          fieldFlags: TEXT_FIELD_FLAG_FOCUSED,
          selStart: 2,
          selEnd: 2,
          fontSize: 14,
          textColorRgba8: 0xffffffff,
          text: 'hi',
        },
        { type: 'PopTransform' },
        { type: 'PopLayer' },
        { type: 'PopClip' },
      ];
      if (includeSecondClip) {
        operations.push(
          { type: 'PushClip', bounds: [50, 50, 100, 100], radii: [0, 0, 0, 0] },
          { type: 'PopClip' }
        );
      }
      operations.push({ type: 'EndNode' });
      return operations;
    };

    sink.applyOps(makeFrame(4, true));
    const clipBefore = queryByAttribute(root, 'data-cuju-clip', '1');
    const layerBefore = queryByAttribute(root, 'data-cuju-layer', '1');
    const transformBefore = queryByAttribute(root, 'data-cuju-transform', '1');
    const inputElement = sink.textFieldHost.getField(42n).element;
    assert.strictEqual(document.activeElement, inputElement);
    assert.equal(layerBefore.style.backdropFilter, 'blur(8px)');
    assert.equal(sink.getNode(1n).scopePool.clip.length, 2);

    let blurCount = 0;
    inputElement.addEventListener('blur', () => {
      blurCount++;
    });

    // Rebuild node: pooled wrappers keep exact identity, blurSigma=0 clears backdropFilter, unused 2nd clip pruned
    sink.applyOps(makeFrame(0, false));
    assert.strictEqual(queryByAttribute(root, 'data-cuju-clip', '1'), clipBefore);
    assert.strictEqual(queryByAttribute(root, 'data-cuju-layer', '1'), layerBefore);
    assert.strictEqual(queryByAttribute(root, 'data-cuju-transform', '1'), transformBefore);
    assert.equal(layerBefore.style.backdropFilter, '');
    assert.equal(layerBefore.style.webkitBackdropFilter, '');
    assert.equal(sink.getNode(1n).scopePool.clip.length, 1);
    assert.strictEqual(document.activeElement, inputElement);
    assert.equal(blurCount, 0);

    // Root-level scopes are also pooled across frames inside the inner surface
    sink.applyOps([
      { type: 'PushClip', bounds: [0, 0, 100, 100], radii: [0, 0, 0, 0] },
      { type: 'PopClip' },
    ]);
    const rootClipBefore = sink.surfaceElement.childNodes.find(
      (element) => element.getAttribute('data-cuju-clip') === '1'
    );
    assert.ok(rootClipBefore);
    assert.equal(rootClipBefore.style.width, '100px');
    sink.applyOps([
      { type: 'PushClip', bounds: [5, 5, 120, 120], radii: [2, 2, 2, 2] },
      { type: 'PopClip' },
    ]);
    const rootClipAfter = sink.surfaceElement.childNodes.find(
      (element) => element.getAttribute('data-cuju-clip') === '1'
    );
    assert.strictEqual(rootClipAfter, rootClipBefore);
    assert.equal(rootClipAfter.style.width, '120px');

    sink.dispose();
  });

  it('defers PlaceTextField focus until after DOM attachment and removes stale fields on rebuild without touching RetainNode fields', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    document.body.appendChild(root);

    let connectedDuringFocus = null;
    const originalCreateElement = document.createElement.bind(document);
    document.createElement = (tag) => {
      const element = originalCreateElement(tag);
      if (tag === 'input') {
        const originalFocus = element.focus.bind(element);
        element.focus = (...focusArguments) => {
          connectedDuringFocus = element.isConnected;
          return originalFocus(...focusArguments);
        };
      }
      return element;
    };

    const sink = new DomPaintSink(root, { document });

    // Frame 1: node 10 has field 100 (focused), node 20 has field 200
    sink.applyOps([
      { type: 'BeginNode', nodeId: 10n, x: 0, y: 0, width: 300, height: 40, testId: 'a' },
      {
        type: 'PlaceTextField',
        fieldId: 100n,
        bounds: [0, 0, 200, 32],
        fieldFlags: TEXT_FIELD_FLAG_FOCUSED,
        selStart: 0,
        selEnd: 0,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: 'one',
      },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 20n, x: 0, y: 50, width: 300, height: 40, testId: 'b' },
      {
        type: 'PlaceTextField',
        fieldId: 200n,
        bounds: [0, 50, 200, 32],
        fieldFlags: 0,
        selStart: 0,
        selEnd: 0,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: 'two',
      },
      { type: 'EndNode' },
    ]);

    assert.equal(connectedDuringFocus, true, 'focus() must run AFTER root reconcileChildren attaches element');
    assert.strictEqual(document.activeElement, sink.textFieldHost.getField(100n).element);
    assert.equal(sink.textFieldHost.getActiveFieldId(), 100n);
    assert.equal(sink.textFieldHost.size, 2);

    // Frame 2: node 10 rebuilds WITHOUT field 100; node 20 is RETAINED -> field 100 removed, field 200 preserved!
    sink.applyOps([
      { type: 'BeginNode', nodeId: 10n, x: 0, y: 0, width: 300, height: 40, testId: 'a' },
      { type: 'EndNode' },
      { type: 'RetainNode', nodeId: 20n, x: 0, y: 50 },
    ]);

    assert.equal(sink.textFieldHost.getField(100n), null);
    assert.ok(sink.textFieldHost.getField(200n) !== null);
    assert.equal(sink.textFieldHost.size, 1);
    sink.dispose();

    // Detached root must NOT falsely set activeFieldId
    const detachedRoot = document.createElement('div');
    const detachedSink = new DomPaintSink(detachedRoot, { document });
    detachedSink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 200, height: 40, testId: 'detached' },
      {
        type: 'PlaceTextField',
        fieldId: 99n,
        bounds: [0, 0, 200, 32],
        fieldFlags: TEXT_FIELD_FLAG_FOCUSED,
        selStart: 0,
        selEnd: 0,
        fontSize: 14,
        textColorRgba8: 0xffffffff,
        text: 'x',
      },
      { type: 'EndNode' },
    ]);
    assert.equal(detachedSink.textFieldHost.getActiveFieldId(), 0n);
    detachedSink.dispose();
  });

  it('forgets the accessibility node and focus with RemoveNode so recreated NodeIds never resurrect stale ARIA', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    const sink = new DomPaintSink(root, { document });

    sink.applyOps([
      { type: 'BeginNode', nodeId: 77n, x: 0, y: 0, width: 100, height: 32, testId: 'btn' },
      { type: 'EndNode' },
    ]);
    sink.applyA11yDiff([
      {
        type: 'UpsertNode',
        nodeId: 77n,
        parentId: 0n,
        role: A11Y_ROLE_BUTTON,
        flags: A11Y_FLAG_FOCUSABLE,
        bounds: [0, 0, 100, 32],
        children: [],
        label: 'Old Label',
        value: '',
      },
      { type: 'SetFocus', nodeId: 77n },
    ]);
    assert.equal(sink.getStats().a11yNodeCount, 1);
    assert.equal(sink.getStats().a11yFocusId, 77n);

    // What the core sends when a control disappears
    sink.applyOps([{ type: 'DropNode', nodeId: 77n }]);
    sink.applyA11yDiff([{ type: 'RemoveNode', nodeId: 77n }]);
    assert.equal(sink.getStats().a11yNodeCount, 0);
    assert.equal(sink.getStats().a11yFocusId, 0n);

    // Recreating node 77n must NOT inherit stale ARIA attributes
    sink.applyOps([
      { type: 'BeginNode', nodeId: 77n, x: 0, y: 0, width: 100, height: 32, testId: 'fresh' },
      { type: 'EndNode' },
    ]);
    const freshElement = sink.getNode(77n).element;
    assert.equal(freshElement.getAttribute('role'), null);
    assert.equal(freshElement.getAttribute('aria-label'), null);
    sink.dispose();
  });

  it('preserves reparented subtrees across A{W{X}} -> B{RetainNode X}, A{} and A{X} -> A{}, B{RetainNode X}', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    document.body.appendChild(root);
    const sink = new DomPaintSink(root, { document });

    // Frame 1: A(10) -> W(20) -> X(30) with leaf quad, and empty B(40)
    sink.applyOps([
      { type: 'BeginNode', nodeId: 10n, x: 0, y: 0, width: 400, height: 300, testId: 'A' },
      { type: 'BeginNode', nodeId: 20n, x: 10, y: 10, width: 200, height: 100, testId: 'W' },
      { type: 'BeginNode', nodeId: 30n, x: 20, y: 20, width: 100, height: 40, testId: 'X' },
      {
        type: 'FillQuad',
        bounds: [20, 20, 100, 40],
        background: [0.2, 0.5, 0.9, 1],
        borderColor: [0, 0, 0, 0],
        borderWidths: [0, 0, 0, 0],
        radii: [0, 0, 0, 0],
      },
      { type: 'EndNode' },
      { type: 'EndNode' },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 40n, x: 0, y: 300, width: 400, height: 200, testId: 'B' },
      { type: 'EndNode' },
    ]);

    const xElementBefore = sink.getNode(30n).element;
    const xQuadBefore = xElementBefore.childNodes[0];

    // Frame 2: B retains X BEFORE A closes (unvisited wrapper W still references X in W.children)
    sink.applyOps([
      { type: 'BeginNode', nodeId: 40n, x: 0, y: 300, width: 400, height: 200, testId: 'B' },
      { type: 'RetainNode', nodeId: 30n, x: 30, y: 320 },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 10n, x: 0, y: 0, width: 400, height: 300, testId: 'A' },
      { type: 'EndNode' },
    ]);

    assert.equal(sink.holdsNode(20n), false, 'unvisited wrapper W must be removed');
    assert.equal(sink.holdsNode(30n), true, 'reparented node X must stay alive');
    assert.strictEqual(sink.getNode(30n).element, xElementBefore);
    assert.strictEqual(sink.getNode(30n).element.childNodes[0], xQuadBefore);
    assert.strictEqual(xElementBefore.parentNode, sink.getNode(40n).element);

    // Frame 3: B closes BEFORE A opens and retains X (A{X} -> A{}, B{RetainNode X} order)
    sink.applyOps([
      { type: 'BeginNode', nodeId: 40n, x: 0, y: 300, width: 400, height: 200, testId: 'B' },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 10n, x: 0, y: 0, width: 400, height: 300, testId: 'A' },
      { type: 'RetainNode', nodeId: 30n, x: 15, y: 25 },
      { type: 'EndNode' },
    ]);

    assert.equal(sink.holdsNode(30n), true, 'node X reparented after previous parent closed must stay alive');
    assert.strictEqual(sink.getNode(30n).element, xElementBefore);
    assert.strictEqual(xElementBefore.parentNode, sink.getNode(10n).element);

    // Frame 4: Wrap X in W2(21) under A, then in Frame 5 close A first, then retain X under B
    sink.applyOps([
      { type: 'BeginNode', nodeId: 10n, x: 0, y: 0, width: 400, height: 300, testId: 'A' },
      { type: 'BeginNode', nodeId: 21n, x: 5, y: 5, width: 200, height: 100, testId: 'W2' },
      { type: 'RetainNode', nodeId: 30n, x: 15, y: 25 },
      { type: 'EndNode' },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 40n, x: 0, y: 300, width: 400, height: 200, testId: 'B' },
      { type: 'EndNode' },
    ]);
    sink.applyOps([
      { type: 'BeginNode', nodeId: 10n, x: 0, y: 0, width: 400, height: 300, testId: 'A' },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 40n, x: 0, y: 300, width: 400, height: 200, testId: 'B' },
      { type: 'RetainNode', nodeId: 30n, x: 40, y: 340 },
      { type: 'EndNode' },
    ]);

    assert.equal(sink.holdsNode(21n), false, 'unvisited wrapper W2 must be removed');
    assert.equal(sink.holdsNode(30n), true, 'node X must survive deferred cleanup');
    assert.strictEqual(xElementBefore.parentNode, sink.getNode(40n).element);
    sink.dispose();
  });

  it('does not re-attach a ghost DOM node on same-frame RetainNode followed by DropNode', () => {
    const document = new MockDocument();
    const root = document.createElement('div');
    document.body.appendChild(root);
    const sink = new DomPaintSink(root, { document });

    // Frame 1: create parent(1) with child(2) and root sibling(3)
    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 300, height: 200, testId: 'parent' },
      { type: 'BeginNode', nodeId: 2n, x: 10, y: 10, width: 80, height: 30, testId: 'child' },
      { type: 'EndNode' },
      { type: 'EndNode' },
      { type: 'BeginNode', nodeId: 3n, x: 0, y: 210, width: 80, height: 30, testId: 'sibling' },
      { type: 'EndNode' },
    ]);

    const childElement = sink.getNode(2n).element;
    const siblingElement = sink.getNode(3n).element;

    // Frame 2: RetainNode then DropNode inside open parent scope AND at root scope
    sink.applyOps([
      { type: 'BeginNode', nodeId: 1n, x: 0, y: 0, width: 300, height: 200, testId: 'parent' },
      { type: 'RetainNode', nodeId: 2n, x: 12, y: 12 },
      { type: 'DropNode', nodeId: 2n },
      { type: 'EndNode' },
      { type: 'RetainNode', nodeId: 3n, x: 0, y: 215 },
      { type: 'DropNode', nodeId: 3n },
    ]);

    assert.equal(sink.holdsNode(2n), false);
    assert.equal(childElement.parentNode, null, 'dropped child must not be re-attached as ghost');
    assert.equal(sink.getNode(1n).element.childNodes.includes(childElement), false);

    assert.equal(sink.holdsNode(3n), false);
    assert.equal(siblingElement.parentNode, null, 'dropped root sibling must not be re-attached as ghost');
    assert.equal(sink.surfaceElement.childNodes.includes(siblingElement), false);
    sink.dispose();
  });
});

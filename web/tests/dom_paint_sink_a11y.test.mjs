import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

import {
  A11Y_FLAG_CLICKABLE,
  A11Y_FLAG_DISABLED,
  A11Y_FLAG_EXPANDED,
  A11Y_FLAG_FOCUSABLE,
  A11Y_ROLE_BUTTON,
  A11Y_ROLE_GROUP,
  A11Y_ROLE_LABEL,
  A11Y_ROLE_PASSWORD_INPUT,
  A11Y_ROLE_STATUS,
  A11Y_ROLE_TAB,
  A11Y_ROLE_TAB_LIST,
} from '../src/protocol.js';
import { DomPaintSink } from '../src/dom_paint_sink.js';
import { MockDocument, queryByAttribute } from './mock_dom.mjs';

const BAR = 10n;
const INTERACTIVE = A11Y_FLAG_FOCUSABLE | A11Y_FLAG_CLICKABLE;

function createSink() {
  const document = new MockDocument();
  const root = document.createElement('div');
  root.setAttribute('tabindex', '0');
  document.body.appendChild(root);
  return { document, root, sink: new DomPaintSink(root, { document }) };
}

/** A container painted at (100, 20) whose buttons are drawn as plain quads, like a title bar. */
function barOperations(inner = [], width = 400) {
  return [
    { type: 'BeginNode', nodeId: BAR, x: 100, y: 20, width, height: 40, testId: 'bar' },
    {
      type: 'FillQuad',
      bounds: [104, 24, 40, 32],
      background: [0, 0, 0, 1],
      borderColor: [0, 0, 0, 0],
      borderWidths: [0, 0, 0, 0],
      radii: [0, 0, 0, 0],
    },
    ...inner,
    { type: 'EndNode' },
  ];
}

const paintBar = (sink, inner) => sink.applyOps(barOperations(inner));

function upsert(nodeId, parentId, role, label, bounds, children = [], flags = INTERACTIVE) {
  return { type: 'UpsertNode', nodeId, parentId, role, flags, bounds, children, label, value: '' };
}

const bar = (children) =>
  upsert(BAR, 0n, A11Y_ROLE_GROUP, 'Title bar', [100, 20, 400, 40], children, 0);
const back = (flags) =>
  upsert(11n, BAR, A11Y_ROLE_BUTTON, 'Back', [104, 24, 40, 32], [], flags);
const toggle = () => upsert(12n, BAR, A11Y_ROLE_BUTTON, 'Toggle', [148, 24, 40, 32]);

const byLabel = (root, label) => queryByAttribute(root, 'aria-label', label);
const box = (element) => [element.style.left, element.style.top, element.style.width, element.style.height];

describe('DomPaintSink stand-ins for accessibility nodes without a paint node', () => {
  it('gives buttons painted inside their container a role, name, state and position', () => {
    const { root, sink } = createSink();
    paintBar(sink);
    // The diff lists nodes in registration order; siblings follow the parent's `children`.
    sink.applyA11yDiff([toggle(), back(INTERACTIVE | A11Y_FLAG_DISABLED), bar([11n, 12n])]);

    const backElement = byLabel(root, 'Back');
    assert.ok(backElement, 'the unpainted button needs an element');
    assert.equal(backElement.getAttribute('role'), 'button');
    assert.equal(backElement.getAttribute('aria-disabled'), 'true');
    assert.equal(backElement.getAttribute('data-cuju-a11y-id'), '11');
    assert.deepEqual(box(backElement), ['4px', '4px', '40px', '32px']);
    assert.equal(backElement.style.pointerEvents, 'none');
    assert.ok(sink.getNode(BAR).element.contains(backElement), 'nested in its accessibility parent');
    assert.deepEqual(backElement.parentNode.childNodes, [backElement, byLabel(root, 'Toggle')]);

    // Enabling it updates the same element
    sink.applyA11yDiff([back(INTERACTIVE)]);
    assert.equal(byLabel(root, 'Back'), backElement);
    assert.equal(backElement.getAttribute('aria-disabled'), null);
    assert.equal(backElement.getAttribute('tabindex'), '0');
    sink.dispose();
  });

  it('describes a button by its value, which ARIA buttons do not have', () => {
    const { root, sink } = createSink();
    paintBar(sink);
    const show = (value) => sink.applyA11yDiff([bar([12n]), { ...toggle(), value }]);
    for (const value of ['Apple', 'Pear', '']) {
      show(value);
      assert.equal(byLabel(root, 'Toggle').getAttribute('aria-description'), value || null);
    }
  });

  it('does not repeat in the description that a button is expanded', () => {
    const { root, sink } = createSink();
    paintBar(sink);
    const show = (flags, value) => {
      sink.applyA11yDiff([bar([12n]), { ...toggle(), flags, value }]);
      const element = byLabel(root, 'Toggle');
      return [element.getAttribute('aria-expanded'), element.getAttribute('aria-description')];
    };
    assert.deepEqual(show(INTERACTIVE | A11Y_FLAG_EXPANDED, 'expanded'), ['true', null]);
    assert.deepEqual(show(INTERACTIVE, 'collapsed'), [null, 'collapsed']);
    assert.deepEqual(show(INTERACTIVE | A11Y_FLAG_EXPANDED, 'Apple'), ['true', 'Apple']);
    sink.dispose();
  });

  it('keeps the element attached while its container repaints, and follows a move', () => {
    const { root, sink } = createSink();
    paintBar(sink);
    sink.applyA11yDiff([bar([11n]), back()]);
    const backElement = byLabel(root, 'Back');
    const layer = backElement.parentNode;
    const barElement = sink.getNode(BAR).element;
    const removed = [];
    const removeChild = barElement.removeChild.bind(barElement);
    barElement.removeChild = (child) => removed.push(child) && removeChild(child);

    paintBar(sink);
    sink.applyA11yBytes(new Uint8Array(0));
    assert.equal(byLabel(root, 'Back'), backElement);
    assert.ok(!removed.includes(layer), 'a repaint must not detach the stand-ins');

    sink.applyA11yDiff([{ ...back(), bounds: [204, 24, 40, 32] }]);
    assert.deepEqual(box(backElement), ['104px', '4px', '40px', '32px']);
    sink.dispose();
  });

  it('nests unpainted children in unpainted parents and drops them with RemoveNode', () => {
    const { root, sink } = createSink();
    paintBar(sink);
    sink.applyA11yDiff([
      bar([20n]),
      upsert(20n, BAR, A11Y_ROLE_TAB_LIST, 'Pages', [110, 30, 200, 20], [21n, 22n], 0),
      upsert(21n, 20n, A11Y_ROLE_TAB, 'One', [110, 30, 100, 20]),
      upsert(22n, 20n, A11Y_ROLE_TAB, 'Two', [210, 30, 100, 20]),
    ]);
    const list = byLabel(root, 'Pages');
    assert.equal(list.getAttribute('role'), 'tablist');
    assert.deepEqual(list.childNodes, [byLabel(root, 'One'), byLabel(root, 'Two')]);
    assert.deepEqual(box(byLabel(root, 'Two')), ['100px', '0px', '100px', '20px']);

    sink.applyA11yDiff([
      { type: 'RemoveNode', nodeId: 20n },
      { type: 'RemoveNode', nodeId: 21n },
      { type: 'RemoveNode', nodeId: 22n },
      bar([]),
    ]);
    assert.equal(byLabel(root, 'Pages'), null);
    assert.equal(byLabel(root, 'One'), null);
    assert.equal(queryByAttribute(root, 'data-cuju-a11y-layer', '1'), null);
    sink.dispose();
  });

  it('steps aside once the node is painted and leaves plain labels to their painted text', () => {
    const { root, sink } = createSink();
    paintBar(sink);
    const title = upsert(13n, BAR, A11Y_ROLE_LABEL, 'Title', [200, 24, 80, 32], [], 0);
    sink.applyA11yDiff([bar([11n, 13n]), back(), title]);
    assert.equal(byLabel(root, 'Title'), null);

    paintBar(sink, [
      { type: 'BeginNode', nodeId: 11n, x: 104, y: 24, width: 40, height: 32, testId: 'back' },
      { type: 'EndNode' },
    ]);
    sink.applyA11yBytes(new Uint8Array(0));
    assert.equal(byLabel(root, 'Back'), sink.getNode(11n).element);
    assert.equal(queryByAttribute(root, 'data-cuju-a11y-stand-in', '1'), null);
    sink.dispose();
  });

  it('receives DOM focus and returns it to the container when it disappears', () => {
    const { document, root, sink } = createSink();
    paintBar(sink);
    sink.applyA11yDiff([bar([11n]), back(), { type: 'SetFocus', nodeId: 11n }]);
    assert.equal(document.activeElement, byLabel(root, 'Back'));

    sink.applyA11yDiff([{ type: 'RemoveNode', nodeId: 11n }, bar([])]);
    assert.equal(document.activeElement, root, 'the container must keep hearing the keyboard');

    // Focus the user moved elsewhere is never pulled back
    sink.applyA11yDiff([bar([11n]), back(), { type: 'SetFocus', nodeId: 11n }]);
    const outside = document.createElement('input');
    document.body.appendChild(outside);
    outside.focus();
    sink.applyA11yDiff([{ type: 'RemoveNode', nodeId: 11n }, bar([])]);
    assert.equal(document.activeElement, outside);
    sink.dispose();
  });

  it('hands DOM focus to the container when the focused control is disabled', () => {
    for (const blursLate of [false, true]) {
      const { document, root, sink } = createSink();
      document.blursLate = blursLate;
      paintBar(sink);
      sink.applyA11yDiff([bar([11n]), back(), { type: 'SetFocus', nodeId: 11n }]);

      paintBar(sink);
      sink.applyA11yDiff([back(INTERACTIVE | A11Y_FLAG_DISABLED)]);
      assert.equal(document.activeElement, root, `blursLate: ${blursLate}`);
      sink.dispose();
    }
  });

  it('takes back the DOM focus that a press moved to the container', () => {
    const { document, root, sink } = createSink();
    const nextFrame = () => sink.applyA11yBytes(new Uint8Array(0));
    paintBar(sink);
    sink.applyA11yDiff([bar([11n]), back(), { type: 'SetFocus', nodeId: 11n }]);

    root.focus();
    nextFrame();
    assert.equal(document.activeElement, byLabel(root, 'Back'));

    for (const parent of [root, document.body]) {
      const other = document.createElement('input');
      parent.appendChild(other);
      other.focus();
      nextFrame();
      assert.equal(document.activeElement, other, 'focus anywhere else is left alone');
    }

    sink.applyA11yDiff([{ type: 'SetFocus', nodeId: 0n }]);
    root.focus();
    nextFrame();
    assert.equal(document.activeElement, root, 'nothing in the app has focus');
    sink.dispose();
  });

  it('keeps a control that is no longer painted on its own', () => {
    const node = [
      { type: 'BeginNode', nodeId: 11n, x: 104, y: 24, width: 40, height: 32, testId: 'back' },
      { type: 'EndNode' },
    ];
    for (const drop of [[], [{ type: 'DropNode', nodeId: 11n }]]) {
      const { document, root, sink } = createSink();
      paintBar(sink, node);
      sink.applyA11yDiff([bar([11n]), back(), { type: 'SetFocus', nodeId: 11n }]);
      const painted = sink.getNode(11n).element;
      assert.equal(byLabel(root, 'Back'), painted);

      // The accessibility tree stays the same, so the core sends nothing about it.
      sink.applyOps([...barOperations(), ...drop]);
      sink.applyA11yBytes(new Uint8Array(0));
      const standIn = byLabel(root, 'Back');
      assert.equal(standIn?.getAttribute('data-cuju-a11y-stand-in'), '1');
      assert.equal(document.activeElement, standIn);

      paintBar(sink, node);
      sink.applyA11yBytes(new Uint8Array(0));
      assert.equal(byLabel(root, 'Back'), sink.getNode(11n).element);
      assert.equal(document.activeElement, sink.getNode(11n).element);
      sink.dispose();
    }
  });

  it('keeps DOM focus on a control whose container moves or is rebuilt after a trap', () => {
    const { document, root, sink } = createSink();
    const node = (nodeId) => [
      { type: 'BeginNode', nodeId, x: 0, y: 0, width: 40, height: 40, testId: '' },
      { type: 'EndNode' },
    ];
    const a11y = [upsert(10n, 0n, A11Y_ROLE_GROUP, 'Bar', [0, 0, 40, 40], [11n], 0), back()];
    sink.applyOps([...node(10n), ...node(20n)]);
    sink.applyA11yDiff([...a11y, { type: 'SetFocus', nodeId: 11n }]);
    const backElement = byLabel(root, 'Back');
    assert.equal(document.activeElement, backElement);

    for (const order of [[20n, 10n], [10n, 20n]]) {
      sink.applyOps(order.map((nodeId) => ({ type: 'RetainNode', nodeId, x: 0, y: 0 })));
      sink.applyA11yBytes(new Uint8Array(0));
      assert.equal(document.activeElement, backElement);
    }

    sink.reset();
    assert.equal(document.activeElement, root);
    sink.applyOps(node(10n));
    sink.applyA11yDiff([...a11y, { type: 'SetRoot', rootId: 10n, focusId: 11n }]);
    assert.equal(document.activeElement, byLabel(root, 'Back'));
    sink.dispose();
  });

  it('reads painted and unpainted children in the order of the accessibility tree', () => {
    const { root, sink } = createSink();
    const painted = { type: 'BeginNode', nodeId: 20n, x: 150, y: 24, width: 9, height: 9 };
    paintBar(sink, [painted, { type: 'EndNode' }]);
    const search = upsert(20n, BAR, A11Y_ROLE_GROUP, 'Search', [150, 24, 9, 9]);
    sink.applyA11yDiff([bar([11n, 20n, 12n]), back(), search, toggle()]);

    const barElement = sink.getNode(BAR).element;
    const owned = () =>
      barElement
        .getAttribute('aria-owns')
        ?.split(' ')
        .map((id) => queryByAttribute(root, 'id', id).getAttribute('aria-label'));
    assert.deepEqual(owned(), ['Back', 'Search', 'Toggle']);
    sink.applyA11yDiff([bar([12n, 20n]), { type: 'RemoveNode', nodeId: 11n }]);
    assert.deepEqual(owned(), ['Toggle', 'Search']);
    sink.applyA11yDiff([bar([20n]), { type: 'RemoveNode', nodeId: 12n }]);
    assert.equal(barElement.getAttribute('aria-owns'), null, 'painted children are in order anyway');
    sink.dispose();
  });

  it('syncs only after a change', () => {
    const { root, sink } = createSink();
    let syncs = 0;
    const originalSync = sink._syncA11yStandIns;
    sink._syncA11yStandIns = function () {
      syncs++;
      originalSync.call(this);
    };
    const synced = (operations, a11yOperations = []) => {
      syncs = 0;
      sink.applyOps(operations);
      sink.applyA11yDiff(a11yOperations);
      return syncs === 1;
    };
    const retain = (x) => ({ type: 'RetainNode', nodeId: BAR, x, y: 20 });

    assert.equal(synced(barOperations(), [bar([11n]), back()]), true);
    assert.equal(synced([]), false);
    assert.equal(synced([retain(100)]), false);
    assert.equal(synced([retain(200)]), false, 'stand-ins move with their host');
    assert.equal(synced([], [{ type: 'SetFocus', nodeId: 11n }]), false);
    assert.equal(sink._document.activeElement, byLabel(root, 'Back'));

    assert.equal(synced(barOperations()), true);
    assert.equal(synced([], [back()]), true);
    assert.equal(synced([], [{ type: 'RemoveNode', nodeId: 11n }]), true);
    assert.equal(synced([], [back()]), true);
    assert.equal(synced([{ type: 'DropNode', nodeId: BAR }]), true);
    sink.dispose();
  });

  it('undoes the scale of a transformed container', () => {
    const { root, sink } = createSink();
    const halfSize = { type: 'PushTransform', scale: 0.5, tx: -50, ty: -10, pivotX: 100, pivotY: 20 };
    sink.applyOps([halfSize, ...barOperations(), { type: 'PopTransform' }]);
    sink.applyA11yDiff([
      { ...bar([11n]), bounds: [50, 10, 200, 20] },
      { ...back(), bounds: [60, 12, 20, 16] },
    ]);
    assert.deepEqual(box(byLabel(root, 'Back')), ['20px', '4px', '40px', '32px']);
    sink.dispose();
  });

  it('takes no scale from the size of a container that fits its content', () => {
    const { root, sink } = createSink();
    sink.applyOps(barOperations([], 928)); // opened with all available space, 400px wide once laid out
    sink.applyA11yDiff([bar([11n]), back()]);
    assert.deepEqual(box(byLabel(root, 'Back')), ['4px', '4px', '40px', '32px']);
    sink.dispose();
  });

  it('survives parent cycles, orphans and a reset', () => {
    const { root, sink } = createSink();
    paintBar(sink);
    sink.applyA11yDiff([
      upsert(31n, 32n, A11Y_ROLE_GROUP, 'A', [0, 0, 10, 10], [32n]),
      upsert(32n, 31n, A11Y_ROLE_GROUP, 'B', [0, 0, 10, 10], [31n]),
      upsert(33n, 33n, A11Y_ROLE_GROUP, 'Self', [0, 0, 10, 10]),
      upsert(34n, 99n, A11Y_ROLE_BUTTON, 'Orphan', [5, 6, 10, 10]),
    ]);
    for (const label of ['A', 'B', 'Self', 'Orphan']) {
      assert.ok(root.contains(byLabel(root, label)), `${label} must have an element`);
    }
    assert.deepEqual(box(byLabel(root, 'Orphan')), ['5px', '6px', '10px', '10px']);

    paintBar(sink);
    assert.ok(byLabel(root, 'Orphan'), 'root reconciliation keeps the root layer');
    sink.reset();
    assert.equal(queryByAttribute(root, 'data-cuju-a11y-stand-in', '1'), null);
    assert.equal(queryByAttribute(root, 'data-cuju-a11y-layer', '1'), null);
    sink.dispose();
  });
});

describe('DomPaintSink text field accessibility', () => {
  const FIELD = 40n;
  const placeholder = {
    type: 'DrawGlyphSpan',
    x: 8,
    y: 9,
    fontId: 0,
    size: 14,
    colorRgba8: 0xffffffff,
    spanFlags: 0,
    text: 'Password',
    advances: [],
  };
  const native = {
    type: 'PlaceTextField',
    fieldId: FIELD,
    bounds: [0, 0, 200, 32],
    fieldFlags: 0,
    selStart: 0,
    selEnd: 0,
    fontSize: 14,
    textColorRgba8: 0xffffffff,
    text: '',
  };
  const paintField = (sink, inner) =>
    sink.applyOps([
      { type: 'BeginNode', nodeId: FIELD, x: 0, y: 0, width: 200, height: 32, testId: '' },
      ...inner,
      { type: 'EndNode' },
    ]);
  const field = (label) =>
    upsert(FIELD, 0n, A11Y_ROLE_PASSWORD_INPUT, label, [0, 0, 200, 32], [], A11Y_FLAG_FOCUSABLE);

  it('puts the name on the native input alone and hides the painted placeholder', () => {
    const { root, sink } = createSink();
    paintField(sink, [placeholder, native]);
    sink.applyA11yDiff([field('secret')]);

    const painted = sink.getNode(FIELD).element;
    const input = sink.textFieldHost.getField(FIELD).element;
    assert.equal(byLabel(root, 'secret'), input);
    assert.equal(input.getAttribute('role'), null, 'an <input> has its own role');
    for (const name of ['role', 'aria-label', 'data-cuju-a11y-id', 'tabindex']) {
      assert.equal(painted.getAttribute(name), null, name);
    }
    const text = painted.childNodes.find((element) => element.textContent === 'Password');
    assert.equal(text.getAttribute('aria-hidden'), 'true');

    sink.applyA11yDiff([field('renamed')]);
    assert.equal(byLabel(root, 'renamed'), input);
    sink.dispose();
  });

  it('moves the state to the painted node when the native input goes away', () => {
    const { sink } = createSink();
    paintField(sink, [placeholder, native]);
    sink.applyA11yDiff([field('secret')]);
    paintField(sink, [placeholder]);
    sink.applyA11yBytes(new Uint8Array(0));

    const painted = sink.getNode(FIELD).element;
    assert.equal(painted.getAttribute('role'), 'textbox');
    assert.equal(painted.getAttribute('aria-label'), 'secret');
    const text = painted.childNodes.find((element) => element.textContent === 'Password');
    assert.equal(text.getAttribute('aria-hidden'), null);
    sink.dispose();
  });
});

describe('DomPaintSink text that an accessibility node repeats', () => {
  const text = (x, y, content) => ({
    type: 'DrawGlyphSpan',
    x,
    y,
    fontId: 0,
    size: 14,
    colorRgba8: 0xffffffff,
    spanFlags: 0,
    text: content,
    advances: [],
  });
  const readable = (sink) =>
    sink
      .getNode(BAR)
      .texts.filter(({ element }) => element.getAttribute('aria-hidden') !== 'true')
      .map(({ element }) => element.textContent);
  const tab = (label) => upsert(11n, BAR, A11Y_ROLE_TAB, label, [104, 24, 80, 32]);

  it('hides the painted text of a stand-in, but nothing else', () => {
    const { sink } = createSink();
    const inner = [text(108, 33, 'Inbo…'), text(160, 33, '5'), text(300, 33, 'Inbox')];
    paintBar(sink, inner);
    sink.applyA11yDiff([bar([11n]), tab('Inbox')]);
    assert.deepEqual(readable(sink), ['5', 'Inbox'], 'the badge and text elsewhere stay');

    paintBar(sink, inner); // new elements
    sink.applyA11yBytes(new Uint8Array(0));
    assert.deepEqual(readable(sink), ['5', 'Inbox']);

    sink.applyA11yDiff([tab('Outbox')]);
    assert.deepEqual(readable(sink), ['Inbo…', '5', 'Inbox']);
    sink.dispose();
  });

  it('names a label or message that shows its text only by that text', () => {
    const { sink } = createSink();
    const barElement = () => sink.getNode(BAR).element;
    const state = () => [barElement().getAttribute('role'), barElement().getAttribute('aria-label')];
    const node = (role, label) => upsert(BAR, 0n, role, label, [100, 20, 400, 40], [], 0);

    paintBar(sink, [text(108, 33, 'Saved to'), text(108, 50, 'disk')]);
    sink.applyA11yDiff([node(A11Y_ROLE_LABEL, 'Saved to disk')]);
    assert.deepEqual(state(), [null, null]);
    sink.applyA11yDiff([node(A11Y_ROLE_STATUS, 'Saved to disk')]);
    assert.deepEqual(state(), ['status', null]);
    sink.applyA11yDiff([node(A11Y_ROLE_STATUS, 'Success')]);
    assert.deepEqual(state(), ['status', 'Success']);

    sink.applyA11yDiff([node(A11Y_ROLE_LABEL, 'Logo')]);
    paintBar(sink);
    sink.applyA11yBytes(new Uint8Array(0));
    assert.deepEqual(state(), ['note', 'Logo'], 'without painted text the name is needed');
    sink.dispose();
  });
});

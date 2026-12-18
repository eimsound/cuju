// Reading order. Stand-ins come after everything their host paints, and a painted child is never
// inside a stand-in. `aria-owns` gives both the children and the order of the accessibility tree
// without moving elements, which would cost focus and repaints.

/** `DomPaintSink` methods installed on its prototype by `mixinMethods`. */
export class A11yOrderMethods {
  _syncA11yOrder() {
    /** @type {Map<HTMLElement, string>} */
    const owns = new Map();
    for (const id of this._a11yLayers.keys()) {
      const host = this._nodes.get(id);
      if (host) this._collectOwned(id, host.element, owns);
    }
    for (const [id, standIn] of this._a11yStandIns) {
      const children = this._a11yNodes.get(id).children ?? [];
      if (children.some((child) => this._nodes.has(BigInt(child)))) {
        this._collectOwned(id, standIn.element, owns);
      }
    }
    for (const element of this._a11yOwns.keys()) {
      if (!owns.has(element)) element.removeAttribute('aria-owns');
    }
    for (const [element, ids] of owns) {
      if (this._a11yOwns.get(element) !== ids) element.setAttribute('aria-owns', ids);
    }
    this._a11yOwns = owns;
  }

  _collectOwned(nodeId, element, owns) {
    const ids = [];
    const seen = new Set([nodeId]);
    const visit = (parentId) => {
      for (const child of this._a11yNodes.get(parentId)?.children ?? []) {
        const id = BigInt(child);
        if (seen.has(id)) continue;
        seen.add(id);
        const childElement = this._a11yElementOf(id);
        if (!childElement) {
          visit(id); // a label without an element of its own
        } else if (!childElement.contains(element)) {
          const domId = `cuju-a11y-${this._sinkId}-${id}`;
          if (childElement.getAttribute('id') !== domId) childElement.setAttribute('id', domId);
          ids.push(domId);
        }
      }
    };
    visit(nodeId);
    if (ids.length > 0) owns.set(element, ids.join(' '));
  }
}

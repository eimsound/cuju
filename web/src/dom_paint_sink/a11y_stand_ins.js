// Stand-in elements for accessibility nodes that were not painted as a node of their own.
//
// A widget may register an accessibility node and draw straight into its container's paint node
// (title bar buttons, navigation items, menu rows). No DOM element then carries its `NodeId`, so
// the node gets an empty, transparent element inside the nearest accessibility ancestor's element.

import { A11Y_ROLE_LABEL } from '../protocol.js';
import { reconcileChildren } from './retained_tree.js';

/** `DomPaintSink` methods installed on its prototype by `mixinMethods`. */
export class A11yStandInMethods {
  /**
   * Creates, places and removes stand-ins so that every accessibility node has one element.
   * Runs after a frame's paint ops and accessibility diff; unchanged elements are not touched.
   */
  _syncA11yStandIns() {
    const standIns = this._a11yStandIns;
    for (const [id, record] of standIns) {
      if (!this._needsA11yStandIn(id)) {
        record.element.parentNode?.removeChild(record.element);
        standIns.delete(id);
      }
    }
    for (const id of this._a11yNodes.keys()) {
      if (!standIns.has(id) && this._needsA11yStandIn(id)) {
        standIns.set(id, this._createA11yStandIn());
      }
    }
    this._placeA11yStandIns();
  }

  /** Painted nodes have an element already; the text of a plain label is painted as DOM text. */
  _needsA11yStandIn(nodeId) {
    const node = this._a11yNodes.get(nodeId);
    if (!node || this._nodes.has(nodeId)) return false;
    return node.role !== A11Y_ROLE_LABEL || (node.children?.length ?? 0) > 0;
  }

  _createA11yStandIn() {
    const element = this._document.createElement('div');
    element.setAttribute('data-cuju-a11y-stand-in', '1');
    const style = element.style;
    style.position = 'absolute';
    style.boxSizing = 'border-box';
    style.outline = '2px solid transparent';
    // Pointer input keeps going to whatever is painted (or the native input) underneath.
    style.pointerEvents = 'none';
    return { element, box: '' };
  }

  _placeA11yStandIns() {
    /** @type {Map<bigint, bigint[]>} */
    const byHost = new Map();
    for (const id of this._a11yStandIns.keys()) {
      const hostId = this._a11yStandInHost(id);
      const ids = byHost.get(hostId);
      if (ids) {
        ids.push(id);
      } else {
        byHost.set(hostId, [id]);
      }
    }

    for (const [hostId, ids] of byHost) {
      this._sortLikeA11yChildren(hostId, ids);
      const origin = this._a11yHostOrigin(hostId);
      for (const id of ids) {
        this._positionA11yStandIn(id, origin);
      }
    }

    for (const [id, record] of this._a11yStandIns) {
      reconcileChildren(record.element, this._a11yStandInElements(byHost.get(id)));
    }
    for (const [hostId, layer] of this._a11yLayers) {
      if (!byHost.has(hostId) || this._a11yStandIns.has(hostId)) {
        this._removeA11yLayer(hostId, layer);
      }
    }
    for (const [hostId, ids] of byHost) {
      if (!this._a11yStandIns.has(hostId)) {
        reconcileChildren(this._a11yLayerOf(hostId), this._a11yStandInElements(ids));
      }
    }
  }

  _a11yStandInElements(ids = []) {
    return ids.map((id) => this._a11yStandIns.get(id).element);
  }

  /** Nearest accessibility ancestor that has an element, or `0n` for the surface root. */
  _a11yStandInHost(nodeId) {
    const seen = new Set([nodeId]);
    let host = 0n;
    let id = BigInt(this._a11yNodes.get(nodeId).parentId ?? 0n);
    while (!this._nodes.has(id)) {
      if (seen.has(id)) return 0n; // A parent cycle cannot be nested in the DOM.
      seen.add(id);
      if (host === 0n && this._a11yStandIns.has(id)) host = id;
      const parent = this._a11yNodes.get(id);
      if (!parent) return host;
      id = BigInt(parent.parentId ?? 0n);
    }
    return host === 0n ? id : host;
  }

  _sortLikeA11yChildren(hostId, ids) {
    const order = new Map();
    for (const child of this._a11yNodes.get(hostId)?.children ?? []) {
      order.set(BigInt(child), order.size);
    }
    const rank = (id) => order.get(id) ?? order.size;
    ids.sort((firstId, secondId) => rank(firstId) - rank(secondId));
  }

  /**
   * Accessibility bounds are in surface coordinates, a painted host's children in its own. The two
   * differ in scale when the host is inside a `PushTransform`. (The size in `BeginNode` is no help:
   * a container that fits its content is opened with the space available to it.)
   */
  _a11yHostOrigin(hostId) {
    const node = this._a11yNodes.get(hostId);
    const record = this._nodes.get(hostId);
    if (!node) {
      return { x: record?.x ?? 0, y: record?.y ?? 0, scale: 1 };
    }
    const [x, y] = node.bounds;
    return { x, y, scale: this._transformScaleAround(record?.element ?? null) };
  }

  _transformScaleAround(element) {
    let scale = 1;
    for (let current = element; current && current !== this._rootElement; current = current.parentNode) {
      scale *= this._transformScales.get(current) ?? 1;
    }
    return scale > 0 ? scale : 1;
  }

  _positionA11yStandIn(nodeId, origin) {
    const record = this._a11yStandIns.get(nodeId);
    const [x, y, width, height] = this._a11yNodes.get(nodeId).bounds;
    const left = (x - origin.x) / origin.scale;
    const top = (y - origin.y) / origin.scale;
    const scaledWidth = Math.max(0, width) / origin.scale;
    const scaledHeight = Math.max(0, height) / origin.scale;
    const box = `${left} ${top} ${scaledWidth} ${scaledHeight}`;
    if (record.box === box) return;
    record.box = box;
    const style = record.element.style;
    style.left = `${left}px`;
    style.top = `${top}px`;
    style.width = `${scaledWidth}px`;
    style.height = `${scaledHeight}px`;
  }

  /** The wrapper holding a painted host's stand-ins; `_applyEndNode` keeps it across repaints. */
  _a11yLayerOf(hostId) {
    let layer = this._a11yLayers.get(hostId);
    if (!layer) {
      layer = this._document.createElement('div');
      layer.setAttribute('data-cuju-a11y-layer', '1');
      const style = layer.style;
      style.position = 'absolute';
      style.left = '0px';
      style.top = '0px';
      style.width = '0px';
      style.height = '0px';
      style.pointerEvents = 'none';
      this._a11yLayers.set(hostId, layer);
      if (hostId === 0n) this._preservedSurfaceNodes.add(layer);
    }
    const hostElement = this._nodes.get(hostId)?.element ?? this._surfaceElement;
    if (layer.parentNode !== hostElement) {
      hostElement.appendChild(layer);
    }
    return layer;
  }

  _removeA11yLayer(hostId, layer) {
    this._a11yLayers.delete(hostId);
    this._preservedSurfaceNodes.delete(layer);
    layer.parentNode?.removeChild(layer);
  }

  _clearA11yStandIns() {
    for (const record of this._a11yStandIns.values()) {
      record.element.parentNode?.removeChild(record.element);
    }
    this._a11yStandIns.clear();
    for (const [hostId, layer] of this._a11yLayers) {
      this._removeA11yLayer(hostId, layer);
    }
  }
}

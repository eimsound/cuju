// `PaintOp` batch application: the per-frame reconcile loop over the retained DOM.

import { decodePaintOps, rgba8ToCss } from '../protocol.js';
import { reconcileChildren } from './retained_tree.js';
import { formatRadiiCss } from './draw.js';

/** Scratch state of one `applyOps` batch: allocated once per frame, shared by every operation handler. */
function createFrameState(sink, frameId) {
  const rootScope = {
    kind: 'root',
    nodeId: 0n,
    element: sink._surfaceElement,
    originX: 0,
    originY: 0,
    domChildren: [],
  };
  return {
    frameId,
    beginCount: 0,
    retainCount: 0,
    dropCount: 0,
    rootScope,
    scopeStack: [rootScope],
    /** @type {bigint[]} */
    nodeStack: [],
    sawRootStructureOperations: false,
    rootScopeCursor: { clip: 0, layer: 0, transform: 0 },
    previousRootTextFieldIds: sink._rootTextFieldIds,
    /** @type {Set<bigint>} */
    nextRootTextFieldIds: new Set(),
    /** @type {Set<bigint>} */
    emittedFieldIdsThisFrame: new Set(),
    /** @type {Set<bigint>} */
    candidateRemovedFieldIds: new Set(),
    /** @type {bigint[]} */
    staleSubtreeCandidates: [],
  };
}

function currentScope(frame) {
  return frame.scopeStack[frame.scopeStack.length - 1];
}

function currentNodeId(frame) {
  const stack = frame.nodeStack;
  return stack.length > 0 ? stack[stack.length - 1] : 0n;
}

function pushScope(frame, kind, nodeId, element, originX, originY) {
  frame.scopeStack.push({ kind, nodeId, element, originX, originY, domChildren: [] });
}

/** `DomPaintSink` methods installed on its prototype by `mixinMethods`. */
export class PaintOperationMethods {
  /**
   * Decodes a binary `PaintOp` stream and applies it to the retained DOM tree.
   * @param {Uint8Array | ArrayBuffer} bytes
   */
  applyBytes(bytes) {
    if (!bytes || bytes.byteLength === 0) {
      return this.applyOps([]);
    }
    const operations = decodePaintOps(bytes);
    return this.applyOps(operations);
  }

  /**
   * Applies an array of decoded `PaintOp` records to the retained DOM tree.
   * Validates scope balance before committing DOM mutations.
   * @param {readonly object[]} operations
   */
  applyOps(operations) {
    this._validateScopeBalance(operations);
    this._noteFrameFocus();

    this._frameCount++;
    const frameId = this._frameCount;
    const nodeCount = this._nodes.size;
    const resetCount = this._resetCount;

    this._rootPreviousChildren = this._rootChildren;
    this._rootChildren = [];

    const frame = createFrameState(this, frameId);
    for (let index = 0; index < operations.length; index++) {
      this._applyOperation(frame, operations[index]);
    }

    const rootRebuilt = this._finishRootScope(frame);
    this._a11yStale ||=
      frame.beginCount > 0 ||
      rootRebuilt ||
      this._nodes.size !== nodeCount ||
      this._resetCount !== resetCount;
    this._removeStaleTextFields(frame);

    // Flush deferred text field focus AFTER root reconcileChildren has attached all DOM subtrees
    if (typeof this._textFieldHost.flushPendingFocus === 'function') {
      this._textFieldHost.flushPendingFocus();
    }

    this._lastBatchStatistics = {
      beginCount: frame.beginCount,
      retainCount: frame.retainCount,
      dropCount: frame.dropCount,
      opCount: operations.length,
    };

    return this._lastBatchStatistics;
  }

  _applyOperation(frame, operation) {
    let scope;
    switch (operation.type) {
      case 'Reset':
        this._applyReset(frame);
        break;
      case 'FrameClear':
        this._applyFrameClear(operation);
        break;
      case 'BeginNode':
        this._applyBeginNode(frame, operation);
        break;
      case 'EndNode':
        this._applyEndNode(frame);
        break;
      case 'RetainNode':
        this._applyRetainNode(frame, operation);
        break;
      case 'DropNode':
        this._applyDropNode(frame, operation);
        break;
      case 'FillQuad':
        scope = currentScope(frame);
        scope.domChildren.push(this._buildFillQuad(operation, scope.originX, scope.originY));
        break;
      case 'DrawShadow':
        scope = currentScope(frame);
        scope.domChildren.push(this._buildDrawShadow(operation, scope.originX, scope.originY));
        break;
      case 'DrawUnderline':
        scope = currentScope(frame);
        scope.domChildren.push(this._buildDrawUnderline(operation, scope.originX, scope.originY));
        break;
      case 'PushClip':
        this._applyPushClip(frame, operation);
        break;
      case 'PushLayer':
        this._applyPushLayer(frame, operation);
        break;
      case 'PushTransform':
        this._applyPushTransform(frame, operation);
        break;
      case 'PopClip':
      case 'PopLayer':
      case 'PopTransform':
        this._applyPopScope(frame);
        break;
      case 'DrawGlyphSpan':
        this._applyGlyphSpan(frame, operation);
        break;
      case 'DefinePath':
        this._upsertPathDefinition(operation);
        break;
      case 'DrawPath':
        scope = currentScope(frame);
        scope.domChildren.push(this._buildDrawPath(operation, scope.originX, scope.originY));
        break;
      case 'DrawImage':
        scope = currentScope(frame);
        scope.domChildren.push(this._buildDrawImage(operation, scope.originX, scope.originY));
        break;
      case 'ReleaseBitmap':
        this.releaseBitmap(operation.bitmapId);
        break;
      case 'PlaceTextField':
        this._applyPlaceTextField(frame, operation);
        break;
      default:
        throw new Error(`Unsupported PaintOp type: ${String(operation.type)}`);
    }
  }

  _applyReset(frame) {
    this._resetCount++;
    this._clearRetainedDom();
    frame.rootScope.domChildren.length = 0;
    this._rootChildren = [];
    this._rootPreviousChildren = [];
    frame.rootScopeCursor.clip = 0;
    frame.rootScopeCursor.layer = 0;
    frame.rootScopeCursor.transform = 0;
    frame.previousRootTextFieldIds.clear();
    frame.nextRootTextFieldIds.clear();
    frame.emittedFieldIdsThisFrame.clear();
    frame.candidateRemovedFieldIds.clear();
    frame.staleSubtreeCandidates.length = 0;
    frame.sawRootStructureOperations = false;
  }

  _applyFrameClear(operation) {
    this._lastClear = {
      rgba8: operation.rgba8,
      scale: operation.scale,
      widthPx: operation.widthPx,
      heightPx: operation.heightPx,
    };
    this._rootElement.style.backgroundColor = rgba8ToCss(operation.rgba8);
    this._applyRootScale(this._lastClear);
  }

  _applyRootScale(clear) {
    const scale = clear.scale > 0 ? clear.scale : 1;
    const displayScale = this._displayScale > 0 ? this._displayScale : 1;
    const rawZoom = scale / displayScale;
    const cssZoom = Number.isFinite(rawZoom) && rawZoom > 0 ? rawZoom : 1;
    const zoomed = Math.abs(cssZoom - 1) > 1e-4;
    this._cssZoom = zoomed ? cssZoom : 1;

    const logicalWidth = clear.widthPx / scale;
    const logicalHeight = clear.heightPx / scale;
    const surfaceStyle = this._surfaceElement.style;

    if (zoomed) {
      surfaceStyle.transformOrigin = '0 0';
      surfaceStyle.transform = `scale(${cssZoom})`;
      surfaceStyle.width = logicalWidth > 0 ? `${logicalWidth}px` : '100%';
      surfaceStyle.height = logicalHeight > 0 ? `${logicalHeight}px` : '100%';
    } else {
      surfaceStyle.transform = '';
      surfaceStyle.transformOrigin = '';
      surfaceStyle.width = '100%';
      surfaceStyle.height = '100%';
    }

    const hasCssLayoutBox =
      typeof this._rootElement.getBoundingClientRect === 'function' &&
      this._rootElement.getBoundingClientRect().width > 0 &&
      this._rootElement.getBoundingClientRect().height > 0;
    if (!hasCssLayoutBox) {
      const hostWidth = clear.widthPx / displayScale;
      const hostHeight = clear.heightPx / displayScale;
      if (hostWidth > 0) this._rootElement.style.width = `${hostWidth}px`;
      if (hostHeight > 0) this._rootElement.style.height = `${hostHeight}px`;
    }
  }

  _resetRootZoom() {
    this._cssZoom = 1;
    const surfaceStyle = this._surfaceElement.style;
    surfaceStyle.transform = '';
    surfaceStyle.transformOrigin = '';
    surfaceStyle.width = '100%';
    surfaceStyle.height = '100%';
  }

  /** Links `nodeId` under the innermost open node, or into the root child list. */
  _linkChildNode(frame, nodeId, record) {
    const parentNodeId = currentNodeId(frame);
    if (record) {
      const previousParentId = record.parentNodeId ?? 0n;
      if (previousParentId !== 0n && previousParentId !== parentNodeId) {
        const previousParent = this._nodes.get(previousParentId);
        if (previousParent) {
          previousParent.children = previousParent.children.filter((id) => id !== nodeId);
        }
      }
      record.parentNodeId = parentNodeId;
    }
    if (parentNodeId !== 0n) {
      const parentRecord = this._nodes.get(parentNodeId);
      if (parentRecord) parentRecord.children.push(nodeId);
    } else {
      frame.sawRootStructureOperations = true;
      this._rootChildren.push(nodeId);
    }
  }

  _applyBeginNode(frame, operation) {
    const nodeId =
      typeof operation.nodeId === 'bigint' ? operation.nodeId : BigInt(operation.nodeId);
    if (frame.nodeStack.includes(nodeId)) {
      throw new Error(`PaintOp.BeginNode(${nodeId}) cannot nest inside active ancestor`);
    }
    frame.beginCount++;
    this._totalStatistics.beginCount++;

    const parentScope = currentScope(frame);
    const record =
      this._nodes.get(nodeId) || this._createNodeRecord(nodeId, operation, frame.frameId);
    this._linkChildNode(frame, nodeId, record);
    this._reopenNodeRecord(record, operation, frame.frameId);
    this._syncNodeTestId(record, operation.testId ?? '');

    const relativeX = operation.x - parentScope.originX;
    const relativeY = operation.y - parentScope.originY;
    this._setNodeStyleCached(record, 'transform', `translate3d(${relativeX}px, ${relativeY}px, 0)`);
    this._setNodeStyleCached(record, 'width', `${Math.max(0, operation.width)}px`);
    this._setNodeStyleCached(record, 'height', `${Math.max(0, operation.height)}px`);

    parentScope.domChildren.push(record.element);
    frame.nodeStack.push(nodeId);
    pushScope(frame, 'node', nodeId, record.element, operation.x, operation.y);
  }

  _createNodeRecord(nodeId, operation, frameId) {
    const element = this._document.createElement('div');
    element.setAttribute('data-cuju-node-id', String(nodeId));
    element.style.position = 'absolute';
    element.style.left = '0px';
    element.style.top = '0px';
    element.style.boxSizing = 'border-box';
    element.style.outline = '2px solid transparent';
    const record = {
      nodeId,
      parentNodeId: 0n,
      element,
      testId: '',
      x: operation.x,
      y: operation.y,
      width: operation.width,
      height: operation.height,
      alive: true,
      lastVisitedFrame: frameId,
      beginCount: 0,
      retainCount: 0,
      children: [],
      previousChildren: [],
      textFieldIds: new Set(),
      previousTextFieldIds: new Set(),
      /**
       * Text drawn by the node itself, not by its children. `x`, `y`: a point on it, from the
       * node's origin.
       * @type {{ element: HTMLElement, text: string, x: number, y: number }[]}
       */
      texts: [],
      scopePool: { clip: [], layer: [], transform: [] },
      scopeCursor: { clip: 0, layer: 0, transform: 0 },
      styleCache: Object.create(null),
    };
    this._nodes.set(nodeId, record);
    return record;
  }

  /** Starts a rebuild of a retained record: new geometry, previous children kept for diffing. */
  _reopenNodeRecord(record, operation, frameId) {
    record.alive = true;
    record.lastVisitedFrame = frameId;
    record.x = operation.x;
    record.y = operation.y;
    record.width = operation.width;
    record.height = operation.height;
    record.beginCount++;
    record.previousChildren = record.children;
    record.children = [];
    record.previousTextFieldIds = record.textFieldIds;
    record.textFieldIds = new Set();
    record.texts = [];
    record.scopeCursor.clip = 0;
    record.scopeCursor.layer = 0;
    record.scopeCursor.transform = 0;
  }

  _syncNodeTestId(record, nextTestId) {
    if (record.testId !== nextTestId) {
      record.testId = nextTestId;
      if (nextTestId) {
        record.element.setAttribute('data-testid', nextTestId);
      } else if (typeof record.element.removeAttribute === 'function') {
        record.element.removeAttribute('data-testid');
      }
    }
  }

  _applyEndNode(frame) {
    const closed = frame.scopeStack.pop();
    const finishedId = frame.nodeStack.pop();
    const a11yLayer = this._a11yLayers.get(finishedId);
    if (a11yLayer) closed.domChildren.push(a11yLayer);
    reconcileChildren(closed.element, closed.domChildren);
    const record = this._nodes.get(finishedId);
    if (record) {
      this._pruneScopePool(record.scopePool, record.scopeCursor);
      for (const fieldId of record.previousTextFieldIds) {
        if (!record.textFieldIds.has(fieldId)) {
          frame.candidateRemovedFieldIds.add(fieldId);
        }
      }
      record.previousTextFieldIds.clear();
      const stale = record.previousChildren;
      record.previousChildren = [];
      for (let i = 0; i < stale.length; i++) {
        frame.staleSubtreeCandidates.push(stale[i]);
      }
    }
  }

  _markUnvisitedSubtreesDead(nodeIds, frameId, frame = null) {
    for (let i = 0; i < nodeIds.length; i++) {
      const id = nodeIds[i];
      const record = this._nodes.get(id);
      if (record && record.lastVisitedFrame !== frameId) {
        this._markSubtreeDead(id, frameId, frame);
      }
    }
  }

  _applyRetainNode(frame, operation) {
    const nodeId =
      typeof operation.nodeId === 'bigint' ? operation.nodeId : BigInt(operation.nodeId);
    if (frame.nodeStack.includes(nodeId)) {
      throw new Error(`PaintOp.RetainNode(${nodeId}) cannot reference active ancestor`);
    }
    const record = this._nodes.get(nodeId);
    if (!record || !record.alive) {
      throw new Error(`PaintOp.RetainNode(${nodeId}) references unknown or dead node`);
    }
    if (this._subtreeContainsAny(nodeId, frame.nodeStack)) {
      throw new Error(`PaintOp.RetainNode(${nodeId}) would create an ancestor cycle`);
    }

    frame.retainCount++;
    this._totalStatistics.retainCount++;

    const parentScope = currentScope(frame);
    this._linkChildNode(frame, nodeId, record);

    // Keep existing DOM element & subtree intact in place!
    // Only update its transform if relative offset changed.
    const relativeX = operation.x - parentScope.originX;
    const relativeY = operation.y - parentScope.originY;
    this._setNodeStyleCached(record, 'transform', `translate3d(${relativeX}px, ${relativeY}px, 0)`);

    this._shiftAndTouchRetainedSubtree(nodeId, operation.x, operation.y, frame.frameId);
    parentScope.domChildren.push(record.element);
  }

  _applyDropNode(frame, operation) {
    const nodeId =
      typeof operation.nodeId === 'bigint' ? operation.nodeId : BigInt(operation.nodeId);
    if (frame.nodeStack.includes(nodeId)) {
      throw new Error(`PaintOp.DropNode(${nodeId}) cannot drop active open node`);
    }
    frame.dropCount++;
    this._totalStatistics.dropCount++;
    const droppedRecord = this._nodes.get(nodeId);
    const droppedElement = droppedRecord ? droppedRecord.element : null;
    if (droppedElement) {
      for (let i = 0; i < frame.scopeStack.length; i++) {
        const scopeChildren = frame.scopeStack[i].domChildren;
        for (let j = scopeChildren.length - 1; j >= 0; j--) {
          if (scopeChildren[j] === droppedElement) {
            scopeChildren.splice(j, 1);
          }
        }
      }
    }
    this._markSubtreeDead(nodeId, null, frame);
    this._detachNodeId(nodeId);
  }

  _applyPushClip(frame, operation) {
    const scope = currentScope(frame);
    const [boundsX, boundsY, boundsWidth, boundsHeight] = operation.bounds;
    const ownerNodeId = currentNodeId(frame);
    const clipElement = this._acquireScopeElement(ownerNodeId, 'clip', frame.rootScopeCursor);
    const clipStyle = clipElement.style;
    clipStyle.position = 'absolute';
    clipStyle.left = `${boundsX - scope.originX}px`;
    clipStyle.top = `${boundsY - scope.originY}px`;
    clipStyle.width = `${Math.max(0, boundsWidth)}px`;
    clipStyle.height = `${Math.max(0, boundsHeight)}px`;
    clipStyle.overflow = 'hidden';
    clipStyle.borderRadius = formatRadiiCss(operation.radii);
    scope.domChildren.push(clipElement);
    pushScope(frame, 'clip', ownerNodeId, clipElement, boundsX, boundsY);
  }

  _applyPushLayer(frame, operation) {
    const scope = currentScope(frame);
    const [boundsX, boundsY, boundsWidth, boundsHeight] = operation.bounds;
    const ownerNodeId = currentNodeId(frame);
    const layerElement = this._acquireScopeElement(ownerNodeId, 'layer', frame.rootScopeCursor);
    const layerStyle = layerElement.style;
    layerStyle.position = 'absolute';
    layerStyle.left = `${boundsX - scope.originX}px`;
    layerStyle.top = `${boundsY - scope.originY}px`;
    layerStyle.width = `${Math.max(0, boundsWidth)}px`;
    layerStyle.height = `${Math.max(0, boundsHeight)}px`;
    layerStyle.isolation = 'isolate';
    layerStyle.opacity = String(Math.min(1, Math.max(0, operation.opacity)));
    layerStyle.borderRadius = formatRadiiCss(operation.radii);
    if (operation.blurSigma > 0) {
      const blurValue = `blur(${operation.blurSigma * 2}px)`;
      layerStyle.backdropFilter = blurValue;
      layerStyle.webkitBackdropFilter = blurValue;
    } else {
      layerStyle.backdropFilter = '';
      layerStyle.webkitBackdropFilter = '';
    }
    scope.domChildren.push(layerElement);
    pushScope(frame, 'layer', ownerNodeId, layerElement, boundsX, boundsY);
  }

  _applyPushTransform(frame, operation) {
    const scope = currentScope(frame);
    const ownerNodeId = currentNodeId(frame);
    const transformElement = this._acquireScopeElement(
      ownerNodeId,
      'transform',
      frame.rootScopeCursor
    );
    const transformStyle = transformElement.style;
    transformStyle.position = 'absolute';
    transformStyle.left = '0px';
    transformStyle.top = '0px';
    transformStyle.width = '0px';
    transformStyle.height = '0px';
    transformStyle.overflow = 'visible';
    transformStyle.transformOrigin = `${operation.pivotX - scope.originX}px ${operation.pivotY - scope.originY}px`;
    transformStyle.transform = `translate3d(${operation.tx}px, ${operation.ty}px, 0) scale(${operation.scale})`;
    this._transformScales.set(transformElement, operation.scale);
    scope.domChildren.push(transformElement);
    pushScope(frame, 'transform', ownerNodeId, transformElement, scope.originX, scope.originY);
  }

  /** `PopClip` / `PopLayer` / `PopTransform`: commit the innermost wrapper's children. */
  _applyPopScope(frame) {
    const closed = frame.scopeStack.pop();
    reconcileChildren(closed.element, closed.domChildren);
  }

  _applyGlyphSpan(frame, operation) {
    const scope = currentScope(frame);
    const spans = this._buildGlyphSpans(operation, scope.originX, scope.originY);
    const record = this._nodes.get(currentNodeId(frame));
    for (let i = 0; i < spans.length; i++) {
      scope.domChildren.push(spans[i]);
      record?.texts.push({
        element: spans[i],
        text: operation.text,
        x: operation.x - record.x,
        y: operation.y + operation.size / 2 - record.y,
      });
    }
  }

  _applyPlaceTextField(frame, operation) {
    const scope = currentScope(frame);
    const fieldId =
      typeof operation.fieldId === 'bigint' ? operation.fieldId : BigInt(operation.fieldId);
    const element = this._textFieldHost.place(
      operation,
      scope.element,
      scope.originX,
      scope.originY,
      { deferFocus: true }
    );
    scope.domChildren.push(element);
    frame.emittedFieldIdsThisFrame.add(fieldId);
    const ownerNodeId = currentNodeId(frame);
    if (ownerNodeId !== 0n) {
      const ownerRecord = this._nodes.get(ownerNodeId);
      if (ownerRecord) {
        ownerRecord.textFieldIds.add(fieldId);
      }
    } else {
      frame.nextRootTextFieldIds.add(fieldId);
    }
  }

  /**
   * Reconciles the root children and, when the root was rebuilt, its pooled wrappers and fields.
   * @returns {boolean} Whether the root itself has wrappers or fields, which may have changed.
   */
  _finishRootScope(frame) {
    const { rootScopeCursor, nextRootTextFieldIds } = frame;
    const sawRootScopes =
      rootScopeCursor.clip > 0 || rootScopeCursor.layer > 0 || rootScopeCursor.transform > 0;
    const sawRootRebuild =
      frame.sawRootStructureOperations || sawRootScopes || nextRootTextFieldIds.size > 0;

    this._reconcileRootChildren(frame);
    this._markUnvisitedSubtreesDead(frame.staleSubtreeCandidates, frame.frameId, frame);
    frame.staleSubtreeCandidates.length = 0;

    if (sawRootRebuild) {
      this._pruneScopePool(this._rootScopePool, rootScopeCursor);
      for (const fieldId of frame.previousRootTextFieldIds) {
        if (!nextRootTextFieldIds.has(fieldId)) {
          frame.candidateRemovedFieldIds.add(fieldId);
        }
      }
      this._rootTextFieldIds = nextRootTextFieldIds;
    }
    return sawRootScopes || nextRootTextFieldIds.size > 0 || frame.previousRootTextFieldIds.size > 0;
  }

  // Reconcile painted children inside the inner zoom surface (preserving root a11y layer),
  // and prune any unpreserved direct children on rootElement (preserving SVG <defs>, surface & overlays).
  _reconcileRootChildren(frame) {
    const domChildren = frame.rootScope.domChildren;
    if (frame.sawRootStructureOperations) {
      reconcileChildren(this._surfaceElement, domChildren, this._preservedSurfaceNodes);
      reconcileChildren(this._rootElement, [], this._preservedRootNodes);
      for (let i = 0; i < this._rootPreviousChildren.length; i++) {
        frame.staleSubtreeCandidates.push(this._rootPreviousChildren[i]);
      }
    } else {
      // Batch only carried auxiliary ops / DropNode; keep surviving prior roots
      this._rootChildren = this._rootPreviousChildren.filter((id) => this.holdsNode(id));
      if (domChildren.length > 0) {
        const merged = [];
        for (const id of this._rootChildren) {
          const record = this._nodes.get(id);
          if (record) merged.push(record.element);
        }
        for (const extra of domChildren) {
          merged.push(extra);
        }
        reconcileChildren(this._surfaceElement, merged, this._preservedSurfaceNodes);
      }
    }
    this._rootPreviousChildren = [];
  }

  // Remove stale text fields dropped during rebuilt nodes / root without touching retained ones
  _removeStaleTextFields(frame) {
    const candidates = frame.candidateRemovedFieldIds;
    if (candidates.size > 0) {
      for (const fieldId of candidates) {
        if (
          !frame.emittedFieldIdsThisFrame.has(fieldId) &&
          !this._isTextFieldOwnedByLiveNode(fieldId)
        ) {
          this._textFieldHost.remove(fieldId);
        }
      }
    }
  }
}

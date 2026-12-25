// Retained node tree bookkeeping: child reconciliation, scope validation and pooling,
// subtree retain/drop, and teardown of retained DOM.

/**
 * Reconciles `parentElement`'s child list against `desiredChildren` using minimal DOM
 * operations so retained elements that stay in order are never detached from the DOM.
 * @param {HTMLElement} parentElement
 * @param {HTMLElement[]} desiredChildren
 * @param {Set<HTMLElement>} [preserveSet]
 */
export function reconcileChildren(parentElement, desiredChildren, preserveSet = null) {
  const desiredSet = new Set(desiredChildren);
  // First remove children not in desiredChildren (and not in preserveSet)
  let current = parentElement.firstChild;
  while (current) {
    const next = current.nextSibling;
    if (!desiredSet.has(current) && !(preserveSet && preserveSet.has(current))) {
      parentElement.removeChild(current);
    }
    current = next;
  }

  // Now ensure order matches desiredChildren via minimal insertBefore calls
  let cursor = parentElement.firstChild;
  // Skip preserved leading nodes (like hidden SVG defs container on root)
  while (cursor && preserveSet && preserveSet.has(cursor) && !desiredSet.has(cursor)) {
    cursor = cursor.nextSibling;
  }

  for (let i = 0; i < desiredChildren.length; i++) {
    const child = desiredChildren[i];
    if (child === cursor) {
      cursor = cursor.nextSibling;
      while (cursor && preserveSet && preserveSet.has(cursor) && !desiredSet.has(cursor)) {
        cursor = cursor.nextSibling;
      }
    } else {
      parentElement.insertBefore(child, cursor);
    }
  }
}

/** `DomPaintSink` methods installed on its prototype by `mixinMethods`. */
export class RetainedTreeMethods {
  _validateScopeBalance(operations) {
    /** @type {Array<'node' | 'clip' | 'layer' | 'transform'>} */
    const stack = [];
    for (let i = 0; i < operations.length; i++) {
      const operation = operations[i];
      switch (operation.type) {
        case 'Reset':
          if (stack.length > 0) {
            throw new Error(
              `PaintOp.Reset at index ${i} inside open ${stack[stack.length - 1]} scope`
            );
          }
          break;
        case 'BeginNode':
          stack.push('node');
          break;
        case 'EndNode':
          if (stack.length === 0 || stack[stack.length - 1] !== 'node') {
            throw new Error(`Unbalanced PaintOp.EndNode at index ${i}`);
          }
          stack.pop();
          break;
        case 'PushClip':
          stack.push('clip');
          break;
        case 'PopClip':
          if (stack.length === 0 || stack[stack.length - 1] !== 'clip') {
            throw new Error(`Unbalanced PaintOp.PopClip at index ${i}`);
          }
          stack.pop();
          break;
        case 'PushLayer':
          stack.push('layer');
          break;
        case 'PopLayer':
          if (stack.length === 0 || stack[stack.length - 1] !== 'layer') {
            throw new Error(`Unbalanced PaintOp.PopLayer at index ${i}`);
          }
          stack.pop();
          break;
        case 'PushTransform':
          stack.push('transform');
          break;
        case 'PopTransform':
          if (stack.length === 0 || stack[stack.length - 1] !== 'transform') {
            throw new Error(`Unbalanced PaintOp.PopTransform at index ${i}`);
          }
          stack.pop();
          break;
        default:
          break;
      }
    }
    if (stack.length > 0) {
      throw new Error(`Unclosed PaintOp ${stack[stack.length - 1]} scope at end of batch`);
    }
  }

  _acquireScopeElement(ownerNodeId, kind, rootCursor) {
    let pool;
    let cursor;
    if (ownerNodeId !== 0n) {
      const record = this._nodes.get(ownerNodeId);
      pool = record.scopePool[kind];
      cursor = record.scopeCursor;
    } else {
      pool = this._rootScopePool[kind];
      cursor = rootCursor;
    }
    const index = cursor[kind]++;
    let element = pool[index];
    if (!element) {
      element = this._document.createElement('div');
      element.setAttribute(`data-cuju-${kind}`, '1');
      pool.push(element);
    }
    return element;
  }

  _pruneScopePool(scopePool, cursor) {
    for (const kind of ['clip', 'layer', 'transform']) {
      const list = scopePool[kind];
      const used = cursor[kind];
      if (list.length > used) {
        for (let i = used; i < list.length; i++) {
          const element = list[i];
          if (element && element.parentNode) {
            element.parentNode.removeChild(element);
          }
        }
        list.length = used;
      }
    }
  }

  _clearScopePool(scopePool) {
    for (const kind of ['clip', 'layer', 'transform']) {
      const list = scopePool[kind];
      for (let i = 0; i < list.length; i++) {
        const element = list[i];
        if (element && element.parentNode) {
          element.parentNode.removeChild(element);
        }
      }
      list.length = 0;
    }
  }

  _isTextFieldOwnedByLiveNode(fieldId) {
    if (this._rootTextFieldIds.has(fieldId)) {
      return true;
    }
    for (const record of this._nodes.values()) {
      if (record.alive && record.textFieldIds.has(fieldId)) {
        return true;
      }
    }
    return false;
  }

  _setNodeStyleCached(record, property, value) {
    if (record.styleCache[property] !== value) {
      record.styleCache[property] = value;
      record.element.style[property] = value;
    }
  }

  _subtreeContainsAny(rootId, targets) {
    if (targets.length === 0) return false;
    const targetSet = new Set(targets);
    const visited = new Set();
    const stack = [rootId];
    while (stack.length > 0) {
      const id = stack.pop();
      if (visited.has(id)) continue;
      visited.add(id);
      if (targetSet.has(id)) return true;
      const record = this._nodes.get(id);
      if (record && record.alive) {
        for (let i = 0; i < record.children.length; i++) {
          stack.push(record.children[i]);
        }
      }
    }
    return false;
  }

  _shiftAndTouchRetainedSubtree(rootId, newX, newY, frameId) {
    const root = this._nodes.get(rootId);
    if (!root) return;
    const dx = newX - root.x;
    const dy = newY - root.y;
    root.x = newX;
    root.y = newY;
    root.lastVisitedFrame = frameId;
    root.retainCount++;

    const visited = new Set([rootId]);
    const stack = root.children.slice();
    while (stack.length > 0) {
      const childId = stack.pop();
      if (visited.has(childId)) continue;
      visited.add(childId);
      const child = this._nodes.get(childId);
      if (child && child.alive) {
        child.x += dx;
        child.y += dy;
        child.lastVisitedFrame = frameId;
        for (let i = 0; i < child.children.length; i++) {
          stack.push(child.children[i]);
        }
      }
    }
  }

  /** The accessibility node, if any, stays until its own `RemoveNode`: it gets a stand-in. */
  _markSubtreeDead(nodeId, currentFrameId = null, frame = null) {
    const record = this._nodes.get(nodeId);
    if (!record) return;
    if (currentFrameId !== null && record.lastVisitedFrame === currentFrameId) {
      return;
    }
    const children = record.children.slice();
    record.alive = false;
    record.parentNodeId = 0n;
    record.children = [];
    record.previousChildren = [];
    for (const fieldId of record.textFieldIds) {
      if (frame) {
        frame.candidateRemovedFieldIds.add(fieldId);
      } else {
        this._textFieldHost.remove(fieldId);
      }
    }
    record.textFieldIds.clear();
    for (const fieldId of record.previousTextFieldIds) {
      if (frame) {
        frame.candidateRemovedFieldIds.add(fieldId);
      } else {
        this._textFieldHost.remove(fieldId);
      }
    }
    record.previousTextFieldIds.clear();
    this._clearScopePool(record.scopePool);
    if (record.element.parentNode) {
      record.element.parentNode.removeChild(record.element);
    }
    this._nodes.delete(nodeId);
    for (let i = 0; i < children.length; i++) {
      this._markSubtreeDead(children[i], currentFrameId, frame);
    }
  }

  _detachNodeId(nodeId) {
    this._rootChildren = this._rootChildren.filter((id) => id !== nodeId);
    this._rootPreviousChildren = this._rootPreviousChildren.filter((id) => id !== nodeId);
    for (const record of this._nodes.values()) {
      record.children = record.children.filter((id) => id !== nodeId);
      record.previousChildren = record.previousChildren.filter((id) => id !== nodeId);
    }
  }

  _clearRetainedDom() {
    this._textFieldHost.clear();
    this._rootTextFieldIds.clear();
    this._clearScopePool(this._rootScopePool);
    for (const record of this._nodes.values()) {
      this._clearScopePool(record.scopePool);
      if (record.element.parentNode) {
        record.element.parentNode.removeChild(record.element);
      }
    }
    this._nodes.clear();
    this._rootChildren = [];
    this._rootPreviousChildren = [];
    for (const definition of this._paths.values()) {
      if (definition.element.parentNode) {
        definition.element.parentNode.removeChild(definition.element);
      }
    }
    this._paths.clear();
    reconcileChildren(this._surfaceElement, [], this._preservedSurfaceNodes);
    reconcileChildren(this._rootElement, [], this._preservedRootNodes);
  }
}

// Painted text is DOM text and read as such. Where an accessibility node says the same, only one
// of the two may be exposed.

import {
  A11Y_FLAG_FOCUSABLE,
  A11Y_ROLE_ALERT,
  A11Y_ROLE_LABEL,
  A11Y_ROLE_STATUS,
  A11Y_ROLE_TOOLTIP,
} from '../protocol.js';

/** Roles whose content is read out, unlike that of a button. */
const MESSAGE_ROLES = new Set([A11Y_ROLE_ALERT, A11Y_ROLE_STATUS, A11Y_ROLE_TOOLTIP]);

const withoutSpace = (text) => text.replace(/\s+/g, '');

/** `text` as a control's label contains it: painted text may be shortened with an ellipsis. */
function isPartOfLabel(text, label) {
  const shown = text.replace(/(…|\.{3})\s*$/, '').trim();
  return shown !== '' && label.includes(shown);
}

/** `DomPaintSink` methods installed on its prototype by `mixinMethods`. */
export class A11yTextMethods {
  /** Whether the painted text inside the node's element makes its label redundant. */
  _isLabelPainted(nodeId, node) {
    const texts = this._nodes.get(nodeId)?.texts ?? [];
    if (texts.length === 0 || ((node.flags ?? 0) & A11Y_FLAG_FOCUSABLE) !== 0) return false;
    if (node.role === A11Y_ROLE_LABEL) return true;
    if (!MESSAGE_ROLES.has(node.role) || !node.label) return false;
    const painted = texts.map((text) => text.element.textContent).join(''); // lines of a paragraph
    return withoutSpace(painted).includes(withoutSpace(node.label));
  }

  /** Hides painted text that the name of a text field or of a stand-in already covers. */
  _syncA11yHiddenText() {
    const hidden = new Set();
    for (const id of this._a11yNodes.keys()) {
      if (this._textFieldHost.getField(id)) {
        // Placeholder and trailing glyph; what the user typed is in the native input.
        for (const text of this._nodes.get(id)?.texts ?? []) hidden.add(text.element);
      }
    }
    for (const id of this._a11yStandIns.keys()) {
      this._collectTextOfStandIn(id, hidden);
    }
    for (const element of this._a11yHiddenText) {
      if (!hidden.has(element)) element.removeAttribute('aria-hidden');
    }
    for (const element of hidden) {
      if (!this._a11yHiddenText.has(element)) element.setAttribute('aria-hidden', 'true');
    }
    this._a11yHiddenText = hidden;
  }

  /** The text of a control without a paint node is painted into its host, within its bounds. */
  _collectTextOfStandIn(nodeId, hidden) {
    const node = this._a11yNodes.get(nodeId);
    if (!node.label || (node.children?.length ?? 0) > 0) return;
    let hostId = this._a11yStandInHost(nodeId);
    while (this._a11yStandIns.has(hostId)) hostId = this._a11yStandInHost(hostId);
    const texts = this._nodes.get(hostId)?.texts ?? [];
    if (texts.length === 0) return;

    const origin = this._a11yHostOrigin(hostId);
    const left = (node.bounds[0] - origin.x) / origin.scale;
    const top = (node.bounds[1] - origin.y) / origin.scale;
    const right = left + node.bounds[2] / origin.scale;
    const bottom = top + node.bounds[3] / origin.scale;
    for (const { element, text, x, y } of texts) {
      const inside = x >= left && x < right && y >= top && y < bottom;
      if (inside && isPartOfLabel(text, node.label)) hidden.add(element);
    }
  }
}

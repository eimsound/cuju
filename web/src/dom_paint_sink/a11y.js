// Accessibility: `A11yDiffOp` -> native ARIA attributes on `NodeId` DOM elements.
// Nodes without a painted element get one from `a11y_stand_ins.js`.

import {
  A11Y_FLAG_CHECKED,
  A11Y_FLAG_DISABLED,
  A11Y_FLAG_EXPANDED,
  A11Y_FLAG_FOCUSABLE,
  A11Y_FLAG_HIDDEN,
  A11Y_FLAG_MIXED,
  A11Y_FLAG_MODAL,
  A11Y_FLAG_READ_ONLY,
  A11Y_FLAG_REQUIRED,
  A11Y_FLAG_SELECTED,
  A11Y_ROLE_ALERT,
  A11Y_ROLE_BUTTON,
  A11Y_ROLE_CHECK_BOX,
  A11Y_ROLE_DIALOG,
  A11Y_ROLE_GENERIC,
  A11Y_ROLE_GROUP,
  A11Y_ROLE_HEADING,
  A11Y_ROLE_IMAGE,
  A11Y_ROLE_LABEL,
  A11Y_ROLE_LINK,
  A11Y_ROLE_LIST,
  A11Y_ROLE_LIST_ITEM,
  A11Y_ROLE_MENU,
  A11Y_ROLE_MENU_ITEM,
  A11Y_ROLE_MULTILINE_TEXT_INPUT,
  A11Y_ROLE_PASSWORD_INPUT,
  A11Y_ROLE_PROGRESS_INDICATOR,
  A11Y_ROLE_RADIO_BUTTON,
  A11Y_ROLE_SCROLL_VIEW,
  A11Y_ROLE_SLIDER,
  A11Y_ROLE_STATUS,
  A11Y_ROLE_SWITCH,
  A11Y_ROLE_TAB,
  A11Y_ROLE_TAB_LIST,
  A11Y_ROLE_TAB_PANEL,
  A11Y_ROLE_TEXT_INPUT,
  A11Y_ROLE_TOOLTIP,
  A11Y_ROLE_WINDOW,
  decodeA11yDiff,
} from '../protocol.js';

const A11Y_ROLE_MAP = new Map([
  [A11Y_ROLE_GENERIC, 'generic'],
  [A11Y_ROLE_WINDOW, 'application'],
  [A11Y_ROLE_GROUP, 'group'],
  [A11Y_ROLE_LABEL, 'note'],
  [A11Y_ROLE_BUTTON, 'button'],
  [A11Y_ROLE_TEXT_INPUT, 'textbox'],
  [A11Y_ROLE_MULTILINE_TEXT_INPUT, 'textbox'],
  [A11Y_ROLE_PASSWORD_INPUT, 'textbox'],
  [A11Y_ROLE_CHECK_BOX, 'checkbox'],
  [A11Y_ROLE_SWITCH, 'switch'],
  [A11Y_ROLE_RADIO_BUTTON, 'radio'],
  [A11Y_ROLE_SLIDER, 'slider'],
  [A11Y_ROLE_PROGRESS_INDICATOR, 'progressbar'],
  [A11Y_ROLE_HEADING, 'heading'],
  [A11Y_ROLE_IMAGE, 'img'],
  [A11Y_ROLE_LINK, 'link'],
  [A11Y_ROLE_LIST, 'list'],
  [A11Y_ROLE_LIST_ITEM, 'listitem'],
  [A11Y_ROLE_MENU, 'menu'],
  [A11Y_ROLE_MENU_ITEM, 'menuitem'],
  [A11Y_ROLE_TAB_LIST, 'tablist'],
  [A11Y_ROLE_TAB, 'tab'],
  [A11Y_ROLE_TAB_PANEL, 'tabpanel'],
  [A11Y_ROLE_SCROLL_VIEW, 'region'],
  [A11Y_ROLE_DIALOG, 'dialog'],
  [A11Y_ROLE_TOOLTIP, 'tooltip'],
  [A11Y_ROLE_STATUS, 'status'],
  [A11Y_ROLE_ALERT, 'alert'],
]);

/** `DomPaintSink` methods installed on its prototype by `mixinMethods`. */
export class A11yMethods {
  /**
   * Decodes a binary `A11yDiffOp` stream and applies ARIA updates onto DOM nodes.
   * @param {Uint8Array | ArrayBuffer} bytes
   */
  applyA11yBytes(bytes) {
    if (!bytes || bytes.byteLength === 0) {
      // The frame's paint ops alone can add, move or drop the elements stand-ins depend on.
      return this.applyA11yDiff([]);
    }
    const operations = decodeA11yDiff(bytes);
    return this.applyA11yDiff(operations);
  }

  /**
   * Applies incremental `A11yDiffOp` records onto retained `NodeId` DOM elements.
   * @param {readonly object[]} operations
   * @returns {number} Number of applied operations
   */
  applyA11yDiff(operations) {
    this._frameOwnsFocus ||= this._ownsDomFocus();
    let focusMoved = false;
    for (let i = 0; i < operations.length; i++) {
      const operation = operations[i];
      switch (operation.type) {
        case 'SetRoot': {
          this._a11yRootId =
            typeof operation.rootId === 'bigint' ? operation.rootId : BigInt(operation.rootId);
          this._a11yFocusId =
            typeof operation.focusId === 'bigint' ? operation.focusId : BigInt(operation.focusId);
          focusMoved = true;
          this._a11yStale = true;
          break;
        }
        case 'UpsertNode': {
          const nodeId =
            typeof operation.nodeId === 'bigint' ? operation.nodeId : BigInt(operation.nodeId);
          this._a11yNodes.set(nodeId, operation);
          this._a11yStale = true;
          break;
        }
        case 'RemoveNode': {
          const nodeId =
            typeof operation.nodeId === 'bigint' ? operation.nodeId : BigInt(operation.nodeId);
          this._a11yNodes.delete(nodeId);
          this._a11yStale = true;
          if (this._a11yFocusId === nodeId) {
            this._a11yFocusId = 0n;
          }
          break;
        }
        case 'SetFocus': {
          const nodeId =
            typeof operation.nodeId === 'bigint' ? operation.nodeId : BigInt(operation.nodeId);
          this._a11yFocusId = nodeId;
          focusMoved = true;
          break;
        }
        default:
          break;
      }
    }
    if (this._a11yStale) {
      this._a11yStale = false;
      this._syncA11yStandIns();
      this._syncA11yState();
      this._syncA11yHiddenText();
      this._syncA11yOrder();
    }
    this._settleDomFocus(focusMoved);
    return operations.length;
  }

  /**
   * The element exposing `nodeId`: the native input of a text field (the node painted around it
   * would be a second text box), else the painted node, else its stand-in.
   */
  _a11yElementOf(nodeId) {
    const record =
      this._textFieldHost.getField(nodeId) ??
      this._nodes.get(nodeId) ??
      this._a11yStandIns.get(nodeId);
    return record?.element ?? null;
  }

  /** Puts the state of each accessibility node on the element that now exposes it, and only there. */
  _syncA11yState() {
    const exposed = this._a11yExposed;
    for (const [id, previous] of exposed) {
      if (this._a11yElementOf(id) !== previous.element || !this._a11yNodes.has(id)) {
        this._clearA11yAttributes(previous.element);
        this._listenForA11yClick(previous.element, null);
        exposed.delete(id);
      }
    }
    for (const [id, node] of this._a11yNodes) {
      const labelPainted = this._isLabelPainted(id, node);
      const previous = exposed.get(id);
      if (previous?.node === node && previous.labelPainted === labelPainted) continue;
      const element = this._a11yElementOf(id);
      if (!element) continue;
      if (this._textFieldHost.getField(id)) {
        this._applyA11yStateToField(element, node);
      } else {
        this._applyA11yStateToElement(element, node);
        if (labelPainted) {
          this._setOrRemoveAttribute(element, 'aria-label', null);
          if (node.role === A11Y_ROLE_LABEL) this._setOrRemoveAttribute(element, 'role', null);
        }
        this._listenForA11yClick(element, node);
      }
      exposed.set(id, { element, node, labelPainted });
    }
  }

  /** Role, value, disabled and read-only are those of the `<input>` / `<textarea>` itself. */
  _applyA11yStateToField(element, node) {
    const flags = node.flags ?? 0;
    element.setAttribute('data-cuju-a11y-id', String(node.nodeId));
    this._setOrRemoveAttribute(element, 'aria-label', node.label || null);
    this._setOrRemoveAttribute(
      element,
      'aria-hidden',
      (flags & A11Y_FLAG_HIDDEN) !== 0 ? 'true' : null
    );
    this._setOrRemoveAttribute(
      element,
      'aria-required',
      (flags & A11Y_FLAG_REQUIRED) !== 0 ? 'true' : null
    );
  }

  _applyA11yStateToElement(element, node) {
    const roleName = A11Y_ROLE_MAP.get(node.role) ?? 'generic';
    const flags = node.flags ?? 0;

    element.setAttribute('role', roleName);
    element.setAttribute('data-cuju-a11y-id', String(node.nodeId));

    if (node.label) {
      element.setAttribute('aria-label', node.label);
    } else if (typeof element.removeAttribute === 'function') {
      element.removeAttribute('aria-label');
    }

    const disabled = (flags & A11Y_FLAG_DISABLED) !== 0;
    const focusable = (flags & A11Y_FLAG_FOCUSABLE) !== 0;
    const readOnly = (flags & A11Y_FLAG_READ_ONLY) !== 0;
    const hidden = (flags & A11Y_FLAG_HIDDEN) !== 0;
    const checked = (flags & A11Y_FLAG_CHECKED) !== 0;
    const mixed = (flags & A11Y_FLAG_MIXED) !== 0;
    const selected = (flags & A11Y_FLAG_SELECTED) !== 0;
    const expanded = (flags & A11Y_FLAG_EXPANDED) !== 0;
    const modal = (flags & A11Y_FLAG_MODAL) !== 0;
    const required = (flags & A11Y_FLAG_REQUIRED) !== 0;

    this._setOrRemoveAttribute(element, 'aria-disabled', disabled ? 'true' : null);
    this._setOrRemoveAttribute(element, 'aria-readonly', readOnly ? 'true' : null);
    this._setOrRemoveAttribute(element, 'aria-hidden', hidden ? 'true' : null);
    this._setOrRemoveAttribute(element, 'aria-modal', modal ? 'true' : null);
    this._setOrRemoveAttribute(element, 'aria-required', required ? 'true' : null);

    // Checked / mixed state for checkboxes, switches, radios
    const isCheckableRole =
      node.role === A11Y_ROLE_CHECK_BOX ||
      node.role === A11Y_ROLE_SWITCH ||
      node.role === A11Y_ROLE_RADIO_BUTTON;
    if (isCheckableRole || checked || mixed) {
      element.setAttribute('aria-checked', mixed ? 'mixed' : checked ? 'true' : 'false');
    } else {
      this._setOrRemoveAttribute(element, 'aria-checked', null);
    }

    // Selected state for tabs / list items / options
    if (selected || node.role === A11Y_ROLE_TAB) {
      element.setAttribute('aria-selected', selected ? 'true' : 'false');
    } else {
      this._setOrRemoveAttribute(element, 'aria-selected', null);
    }

    // Expanded state
    if (expanded) {
      element.setAttribute('aria-expanded', 'true');
    } else {
      this._setOrRemoveAttribute(element, 'aria-expanded', null);
    }

    // Multiline text input
    this._setOrRemoveAttribute(
      element,
      'aria-multiline',
      node.role === A11Y_ROLE_MULTILINE_TEXT_INPUT ? 'true' : null
    );

    // ARIA has no value for buttons: the chosen item of a combo box, the date of a date picker.
    // `aria-expanded` already says that a button is expanded.
    const isDescribed =
      node.role === A11Y_ROLE_BUTTON && !(expanded && node.value === 'expanded');
    this._setOrRemoveAttribute(element, 'aria-description', (isDescribed && node.value) || null);

    // Heading level
    this._setOrRemoveAttribute(element, 'aria-level', node.role === A11Y_ROLE_HEADING ? '2' : null);

    // Range widgets (slider / progress)
    if (node.role === A11Y_ROLE_SLIDER || node.role === A11Y_ROLE_PROGRESS_INDICATOR) {
      element.setAttribute('aria-valuemin', '0');
      element.setAttribute('aria-valuemax', '100');
      const numericValue = Number.parseFloat(String(node.value ?? '').replace('%', ''));
      if (Number.isFinite(numericValue)) {
        element.setAttribute('aria-valuenow', String(numericValue));
      }
      if (node.value) {
        element.setAttribute('aria-valuetext', node.value);
      }
    } else {
      this._setOrRemoveAttribute(element, 'aria-valuemin', null);
      this._setOrRemoveAttribute(element, 'aria-valuemax', null);
      this._setOrRemoveAttribute(element, 'aria-valuenow', null);
      this._setOrRemoveAttribute(element, 'aria-valuetext', null);
    }

    // Tabindex for keyboard/AT focusability
    if (focusable && !disabled && !hidden) {
      element.setAttribute('tabindex', '0');
    } else {
      this._setOrRemoveAttribute(element, 'tabindex', null);
    }
  }

  _setOrRemoveAttribute(element, name, value) {
    if (value !== null && value !== undefined) {
      element.setAttribute(name, value);
    } else if (typeof element.removeAttribute === 'function') {
      element.removeAttribute(name);
    }
  }

  _clearA11yAttributes(element) {
    const attributes = [
      'role',
      'data-cuju-a11y-id',
      'aria-label',
      'aria-disabled',
      'aria-readonly',
      'aria-hidden',
      'aria-modal',
      'aria-required',
      'aria-checked',
      'aria-selected',
      'aria-expanded',
      'aria-multiline',
      'aria-description',
      'aria-level',
      'aria-valuemin',
      'aria-valuemax',
      'aria-valuenow',
      'aria-valuetext',
      'tabindex',
    ];
    for (const attributeName of attributes) {
      this._setOrRemoveAttribute(element, attributeName, null);
    }
  }
}

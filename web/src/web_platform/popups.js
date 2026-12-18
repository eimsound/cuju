// Popup placement and the popup overlay containers.

import {
  POPUP_FLAG_LIGHT_DISMISS,
  POPUP_PLACE_ABOVE,
  POPUP_PLACE_BELOW,
  POPUP_PLACE_LEFT,
  POPUP_PLACE_RIGHT,
  POPUP_PLACEMENT_SIDE_MASK,
} from '../protocol.js';

function resolvePopupBounds(anchor, width, height, placement, viewportWidth, viewportHeight) {
  const [anchorX, anchorY, anchorWidth, anchorHeight] = anchor;
  const side = placement & POPUP_PLACEMENT_SIDE_MASK;
  let x = anchorX;
  let y = anchorY + anchorHeight;
  switch (side) {
    case POPUP_PLACE_ABOVE:
      x = anchorX;
      y = anchorY - height;
      break;
    case POPUP_PLACE_LEFT:
      x = anchorX - width;
      y = anchorY;
      break;
    case POPUP_PLACE_RIGHT:
      x = anchorX + anchorWidth;
      y = anchorY;
      break;
    case POPUP_PLACE_BELOW:
    default:
      x = anchorX;
      y = anchorY + anchorHeight;
      break;
  }
  if (viewportWidth > 0) {
    x = Math.max(0, Math.min(x, Math.max(0, viewportWidth - width)));
  }
  if (viewportHeight > 0) {
    y = Math.max(0, Math.min(y, Math.max(0, viewportHeight - height)));
  }
  return { x, y, width, height };
}

/** `CujuWebRuntime` methods installed on its prototype by `mixinMethods`. */
export class PopupMethods {
  /**
   * Opens or repositions a popup container inside the dedicated popup overlay root.
   * @param {bigint | number} popupId
   * @param {readonly [number, number, number, number]} anchor
   * @param {number} width
   * @param {number} height
   * @param {number} [placement=0]
   */
  repositionPopup(popupId, anchor, width, height, placement = 0) {
    return this._openOrRepositionPopup(popupId, anchor, width, height, placement);
  }

  _openOrRepositionPopup(popupId, anchor, width, height, placement) {
    const id = typeof popupId === 'bigint' ? popupId : BigInt(popupId);
    const bounds = resolvePopupBounds(
      anchor,
      width,
      height,
      placement,
      this._viewport.width,
      this._viewport.height
    );
    let record = this._popups.get(id);
    if (!record) {
      const element = this._document.createElement('div');
      element.setAttribute('data-cuju-popup-id', String(id));
      element.setAttribute('role', 'dialog');
      const style = element.style;
      style.position = 'absolute';
      style.pointerEvents = 'auto';
      style.boxSizing = 'border-box';
      this._popupOverlayRoot.appendChild(element);
      record = {
        popupId: id,
        element,
        anchor: anchor.slice(),
        width,
        height,
        placement,
        lightDismiss: (placement & POPUP_FLAG_LIGHT_DISMISS) !== 0,
      };
      this._popups.set(id, record);
    }
    record.anchor = anchor.slice();
    record.width = width;
    record.height = height;
    record.placement = placement;
    record.lightDismiss = (placement & POPUP_FLAG_LIGHT_DISMISS) !== 0;

    const style = record.element.style;
    style.left = `${bounds.x}px`;
    style.top = `${bounds.y}px`;
    style.width = `${Math.max(0, bounds.width)}px`;
    style.height = `${Math.max(0, bounds.height)}px`;
    return record;
  }

  /**
   * Closes and removes a popup container by `popupId`.
   * @param {bigint | number} popupId
   */
  closePopup(popupId) {
    const id = typeof popupId === 'bigint' ? popupId : BigInt(popupId);
    const record = this._popups.get(id);
    if (!record) return false;
    this._popups.delete(id);
    if (record.element.parentNode) {
      record.element.parentNode.removeChild(record.element);
    }
    return true;
  }
}

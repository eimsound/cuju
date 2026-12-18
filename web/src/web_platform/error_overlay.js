// Dismissible dev error overlay shown after Wasm trap recovery.

/** `CujuWebRuntime` methods installed on its prototype by `mixinMethods`. */
export class ErrorOverlayMethods {
  _showDevelopmentErrorOverlay(trapInformation) {
    this.dismissErrorOverlay();
    if (!this._document) return;

    const overlay = this._document.createElement('div');
    overlay.setAttribute('data-cuju-error-overlay', '1');
    overlay.setAttribute('role', 'alert');
    overlay.setAttribute('aria-live', 'assertive');
    const overlayStyle = overlay.style;
    overlayStyle.position = 'absolute';
    overlayStyle.left = '12px';
    overlayStyle.right = '12px';
    overlayStyle.bottom = '12px';
    overlayStyle.zIndex = '2000';
    overlayStyle.padding = '12px 14px';
    overlayStyle.borderRadius = '8px';
    overlayStyle.backgroundColor = 'rgba(24, 24, 27, 0.95)';
    overlayStyle.color = '#fef2f2';
    overlayStyle.border = '1px solid #ef4444';
    overlayStyle.boxShadow = '0 8px 24px rgba(0, 0, 0, 0.45)';
    overlayStyle.fontFamily = 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace';
    overlayStyle.fontSize = '12px';
    overlayStyle.lineHeight = '1.45';
    overlayStyle.display = 'flex';
    overlayStyle.alignItems = 'flex-start';
    overlayStyle.justifyContent = 'space-between';
    overlayStyle.gap = '12px';
    overlayStyle.pointerEvents = 'auto';
    overlay.addEventListener('pointerdown', (event) => {
      event.stopPropagation?.();
    });
    overlay.addEventListener('pointerup', (event) => {
      event.stopPropagation?.();
    });

    const messageBox = this._document.createElement('div');
    const titleElement = this._document.createElement('strong');
    titleElement.textContent = trapInformation.recovered
      ? `Cuju Wasm Trap Recovered (code=${trapInformation.trapStatus})`
      : `Cuju Wasm Unrecoverable Trap (code=${trapInformation.trapStatus})`;
    titleElement.style.color = '#fca5a5';
    titleElement.style.display = 'block';

    const detailElement = this._document.createElement('div');
    const sourceLabel = trapInformation.recovered
      ? trapInformation.restoredFromSnapshot
        ? 'Restored from last-good snapshot + full DOM rebuild.'
        : 'Reinitialized core state + full DOM rebuild.'
      : 'Automatic recovery failed; Wasm instance was reset.';
    detailElement.textContent = `${trapInformation.operation}: ${trapInformation.description}. ${sourceLabel}`;

    messageBox.appendChild(titleElement);
    messageBox.appendChild(detailElement);

    const dismissButton = this._document.createElement('button');
    dismissButton.setAttribute('type', 'button');
    dismissButton.setAttribute('data-cuju-error-dismiss', '1');
    dismissButton.textContent = 'Dismiss';
    const buttonStyle = dismissButton.style;
    buttonStyle.background = '#dc2626';
    buttonStyle.color = '#ffffff';
    buttonStyle.border = 'none';
    buttonStyle.borderRadius = '4px';
    buttonStyle.padding = '4px 10px';
    buttonStyle.cursor = 'pointer';
    buttonStyle.fontSize = '12px';
    buttonStyle.flexShrink = '0';
    dismissButton.addEventListener('click', () => {
      this.dismissErrorOverlay();
    });

    overlay.appendChild(messageBox);
    overlay.appendChild(dismissButton);

    this._errorOverlayElement = overlay;
    this._paintSink.preserveRootChild(overlay);
    this._container.appendChild(overlay);
  }

  /**
   * Dismisses and removes the Dev Error Overlay if currently shown.
   */
  dismissErrorOverlay() {
    if (!this._errorOverlayElement) return;
    if (typeof this._paintSink.unpreserveRootChild === 'function') {
      this._paintSink.unpreserveRootChild(this._errorOverlayElement);
    }
    if (this._errorOverlayElement.parentNode) {
      this._errorOverlayElement.parentNode.removeChild(this._errorOverlayElement);
    }
    this._errorOverlayElement = null;
  }

  /**
   * Triggers a deterministic Wasm trap (`renderMode = 99`) to verify trap recovery
   * and the Dev Error Overlay. Only enabled when `devMode: true`.
   */
  triggerTrapTest() {
    if (!this._developmentMode) {
      throw new Error('triggerTrapTest() is only available when devMode: true');
    }
    return this.stepOnce([], 99);
  }
}

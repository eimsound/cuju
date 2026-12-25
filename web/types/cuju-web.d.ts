// TypeScript declarations for the zero-dependency Cuju Web Native DOM runtime.

export const CUJU_PROTOCOL_VERSION: 1;
export const CUJU_SCENE_MAGIC: 0x554a5543;
export const CUJU_SCENE_VERSION: 1;
export const CUJU_NO_NEXT_FRAME: bigint;

export const RENDER_MODE_GPU_SCENE: 0;
export const RENDER_MODE_PAINT_SINK: 1;
export const RENDER_MODE_MASK: 3;
export const RENDER_FLAG_DISABLE_MEMO: 0x100;
export const RENDER_FLAG_DISABLE_PATCH: 0x200;
export const RENDER_FLAG_FORCE_FULL_REBUILD: 0x400;

export const FRAME_FLAG_HAS_CHANGES: 1;
export const FRAME_FLAG_FULL_REDRAW: 2;
export const FRAME_FLAG_QUIT_REQUESTED: 4;
export const FRAME_FLAG_HAS_A11Y_DIFF: 8;

export const FRAME_HEADER_BYTES: 64;
export const RECORD_HEADER_BYTES: 6;

export const OP_INPUT_POINTER_MOVE: 1;
export const OP_INPUT_POINTER_DOWN: 2;
export const OP_INPUT_POINTER_UP: 3;
export const OP_INPUT_POINTER_LEAVE: 4;
export const OP_INPUT_POINTER_CANCEL: 5;
export const OP_INPUT_SCROLL: 6;
export const OP_INPUT_KEY_DOWN: 7;
export const OP_INPUT_KEY_UP: 8;
export const OP_INPUT_TEXT_INPUT: 9;
export const OP_INPUT_IME_PREEDIT: 10;
export const OP_INPUT_RESIZE: 11;
export const OP_INPUT_FOCUS: 12;
export const OP_INPUT_APPEARANCE: 13;
export const OP_INPUT_CLIPBOARD_DATA: 14;
export const OP_INPUT_NATIVE_TEXT_FIELD_EVENT: 15;
export const OP_INPUT_TICK: 16;
export const OP_INPUT_A11Y_ACTION: 17;
export const OP_INPUT_CLOSE_REQUESTED: 18;
export const OP_INPUT_FILE_DIALOG_RESULT: 19;
export const OP_INPUT_IMAGE_DECODED: 20;
export const OP_INPUT_FONT_METRICS: 21;
export const OP_INPUT_BOLD_ADVANCES: 22;
export const OP_INPUT_REGULAR_ADVANCES: 23;
export const OP_INPUT_IME_DELETE_SURROUNDING: 24;

export const OP_PAINT_RESET: 1;
export const OP_PAINT_FRAME_CLEAR: 2;
export const OP_PAINT_BEGIN_NODE: 3;
export const OP_PAINT_END_NODE: 4;
export const OP_PAINT_RETAIN_NODE: 5;
export const OP_PAINT_DROP_NODE: 6;
export const OP_PAINT_FILL_QUAD: 7;
export const OP_PAINT_DRAW_SHADOW: 8;
export const OP_PAINT_DRAW_UNDERLINE: 9;
export const OP_PAINT_PUSH_CLIP: 10;
export const OP_PAINT_POP_CLIP: 11;
export const OP_PAINT_PUSH_LAYER: 12;
export const OP_PAINT_POP_LAYER: 13;
export const OP_PAINT_PUSH_TRANSFORM: 14;
export const OP_PAINT_POP_TRANSFORM: 15;
export const OP_PAINT_DRAW_GLYPH_SPAN: 16;
export const OP_PAINT_DEFINE_PATH: 17;
export const OP_PAINT_DRAW_PATH: 18;
export const OP_PAINT_DRAW_IMAGE: 19;
export const OP_PAINT_RELEASE_BITMAP: 20;
export const OP_PAINT_PLACE_TEXT_FIELD: 21;

export const OP_PLAT_SET_CURSOR: 1;
export const OP_PLAT_SET_TITLE: 2;
export const OP_PLAT_SET_CLIPBOARD: 3;
export const OP_PLAT_REQUEST_CLIPBOARD: 4;
export const OP_PLAT_SET_IME_ENABLED: 5;
export const OP_PLAT_OPEN_POPUP: 6;
export const OP_PLAT_CLOSE_POPUP: 7;
export const OP_PLAT_WINDOW_ACTION: 8;
export const OP_PLAT_OPEN_FILE_DIALOG: 9;
export const OP_PLAT_REQUEST_IMAGE_DECODE: 10;
export const OP_PLAT_SET_WINDOW_MATERIAL: 11;
export const OP_PLAT_SET_FONT_CONFIG: 12;
export const OP_PLAT_RELEASE_BITMAP: 13;

export const OP_A11Y_SET_ROOT: 1;
export const OP_A11Y_UPSERT_NODE: 2;
export const OP_A11Y_REMOVE_NODE: 3;
export const OP_A11Y_SET_FOCUS: 4;

export const TASK_ID_INVALID: bigint;
export const TASK_ID_FIRST: bigint;
export const EFFECT_WIRE_MAGIC: 0x434a4546;
export const EFFECT_WIRE_VERSION: 1;
export const EFFECT_BATCH_CMD: 1;
export const EFFECT_BATCH_EVENT: 2;
export const EFFECT_WIRE_HEADER_BYTES: 16;
export const EFFECT_MIN_RECORD_BYTES: 14;
export const EFFECT_MAX_BATCH_ITEMS: 65536;

export const EFFECT_OP_DELAY: 1;
export const EFFECT_OP_HTTP_REQUEST: 2;
export const EFFECT_OP_READ_FILE: 3;
export const EFFECT_OP_WRITE_FILE: 4;
export const EFFECT_OP_OPEN_URL: 5;
export const EFFECT_OP_STORAGE_GET: 6;
export const EFFECT_OP_STORAGE_SET: 7;
export const EFFECT_OP_STORAGE_REMOVE: 8;
export const EFFECT_OP_CANCEL_TASK: 9;
export const EFFECT_OP_OPEN_WINDOW: 10;
export const EFFECT_OP_CLOSE_WINDOW: 11;
export const EFFECT_OP_NOTIFICATION: 12;

export const EFFECT_EVT_OP_TIMER_FIRED: 1;
export const EFFECT_EVT_OP_HTTP_RESPONSE: 2;
export const EFFECT_EVT_OP_FILE_DATA: 3;
export const EFFECT_EVT_OP_STORAGE_VALUE: 4;
export const EFFECT_EVT_OP_TASK_OK: 5;
export const EFFECT_EVT_OP_TASK_ERROR: 6;
export const EFFECT_EVT_OP_FILES_DROPPED: 7;
export const EFFECT_EVT_OP_URL_NAVIGATED: 8;
export const EFFECT_EVT_OP_NOTIFICATION: 9;

export const KEY_BACKSPACE: 8;
export const KEY_TAB: 9;
export const KEY_ENTER: 13;
export const KEY_ESCAPE: 27;
export const KEY_SPACE: 32;
export const KEY_PAGE_UP: 33;
export const KEY_PAGE_DOWN: 34;
export const KEY_END: 35;
export const KEY_HOME: 36;
export const KEY_ARROW_LEFT: 37;
export const KEY_ARROW_UP: 38;
export const KEY_ARROW_RIGHT: 39;
export const KEY_ARROW_DOWN: 40;
export const KEY_DELETE: 46;
export const KEY_A: 65;
export const KEY_C: 67;
export const KEY_V: 86;
export const KEY_X: 88;
export const KEY_Y: 89;
export const KEY_Z: 90;
export const KEY_CONTEXT_MENU: 93;
export const KEY_F4: 115;
export const KEY_F10: 121;

export const KEY_MOD_NONE: 0;
export const KEY_MOD_SHIFT: 1;
export const KEY_MOD_CONTROL: 2;
export const KEY_MOD_ALT: 4;
export const KEY_MOD_META: 8;
export const KEY_MOD_CAPS_LOCK: 16;
export const KEY_MOD_NUM_LOCK: 32;

export const POINTER_BTN_NONE: 0;
export const POINTER_BTN_PRIMARY: 1;
export const POINTER_BTN_SECONDARY: 2;
export const POINTER_BTN_MIDDLE: 3;

export const CURSOR_DEFAULT: 0;
export const CURSOR_POINTER: 1;
export const CURSOR_TEXT: 2;
export const CURSOR_CROSSHAIR: 3;
export const CURSOR_MOVE: 4;
export const CURSOR_GRAB: 5;
export const CURSOR_GRABBING: 6;
export const CURSOR_WAIT: 7;
export const CURSOR_PROGRESS: 8;
export const CURSOR_NOT_ALLOWED: 9;
export const CURSOR_RESIZE_N: 10;
export const CURSOR_RESIZE_S: 11;
export const CURSOR_RESIZE_E: 12;
export const CURSOR_RESIZE_W: 13;
export const CURSOR_RESIZE_NE: 14;
export const CURSOR_RESIZE_NW: 15;
export const CURSOR_RESIZE_SE: 16;
export const CURSOR_RESIZE_SW: 17;
export const CURSOR_RESIZE_EW: 18;
export const CURSOR_RESIZE_NS: 19;
export const CURSOR_RESIZE_NESW: 20;
export const CURSOR_RESIZE_NWSE: 21;
export const CURSOR_HIDDEN: 22;

export const POPUP_PLACE_BELOW: 0;
export const POPUP_PLACE_ABOVE: 1;
export const POPUP_PLACE_LEFT: 2;
export const POPUP_PLACE_RIGHT: 3;
export const POPUP_PLACEMENT_SIDE_MASK: 3;
export const POPUP_PLACEMENT_ALIGN_SHIFT: 2;
export const POPUP_PLACEMENT_ALIGN_MASK: 3;
export const POPUP_PLACEMENT_ADJUSTMENTS_SHIFT: 8;
export const POPUP_PLACEMENT_ADJUSTMENTS_MASK: 7;
export const POPUP_FLAG_LIGHT_DISMISS: 16;
export const POPUP_FLAG_OPAQUE: 32;

export const WINDOW_ACTION_CLOSE: 0;
export const WINDOW_ACTION_MINIMIZE: 1;
export const WINDOW_ACTION_MAXIMIZE: 2;
export const WINDOW_ACTION_RESTORE: 3;
export const WINDOW_ACTION_BEGIN_DRAG: 4;
export const WINDOW_ACTION_BEGIN_RESIZE: 5;
export const WINDOW_ACTION_SET_FULLSCREEN: 6;
export const WINDOW_ACTION_UNSET_FULLSCREEN: 7;

export const WINDOW_MATERIAL_NONE: 0;
export const WINDOW_MATERIAL_BLUR: 1;
export const WINDOW_MATERIAL_ACRYLIC: 2;
export const WINDOW_MATERIAL_MICA: 3;
export const WINDOW_MATERIAL_MICA_ALT: 4;
export const WINDOW_MATERIAL_VIBRANCY: 5;

export const IMAGE_DECODE_KIND_AUTO: 0;
export const IMAGE_DECODE_KIND_SVG: 1;
export const IMAGE_DECODE_KIND_RASTER: 2;

export const FILE_DIALOG_MODE_OPEN_FILE: 0;
export const FILE_DIALOG_MODE_OPEN_MULTIPLE: 1;
export const FILE_DIALOG_MODE_OPEN_DIRECTORY: 2;
export const FILE_DIALOG_MODE_SAVE_FILE: 3;

export const NOTIFICATION_WIRE_MAGIC: 0x434a4e54;
export const NOTIFICATION_WIRE_VERSION: 1;
export const NOTIFICATION_MAX_ACTIONS: 4096;

export const NOTIFICATION_CMD_POST: 1;
export const NOTIFICATION_CMD_WITHDRAW: 2;

export const NOTIFICATION_URGENCY_LOW: 0;
export const NOTIFICATION_URGENCY_NORMAL: 1;
export const NOTIFICATION_URGENCY_CRITICAL: 2;

export const NOTIFICATION_EVENT_SHOWN: 0;
export const NOTIFICATION_EVENT_ACTIVATED: 1;
export const NOTIFICATION_EVENT_ACTION_CLICKED: 2;
export const NOTIFICATION_EVENT_DISMISSED: 3;
export const NOTIFICATION_EVENT_WITHDRAWN: 4;
export const NOTIFICATION_EVENT_EXPIRED: 5;
export const NOTIFICATION_EVENT_LOST: 6;

export const TEXT_FIELD_FLAG_MULTILINE: 1;
export const TEXT_FIELD_FLAG_PASSWORD: 2;
export const TEXT_FIELD_FLAG_READ_ONLY: 4;
export const TEXT_FIELD_FLAG_DISABLED: 8;
export const TEXT_FIELD_FLAG_FOCUSED: 16;

export const NATIVE_TEXT_EVENT_REPLACE: 1;
export const NATIVE_TEXT_EVENT_SELECTION: 2;
export const NATIVE_TEXT_EVENT_FOCUS: 3;
export const NATIVE_TEXT_EVENT_BLUR: 4;

export const PATH_FILL_RULE_NONZERO: 0;
export const PATH_FILL_RULE_EVEN_ODD: 2;

export const GLYPH_SPAN_FLAG_BOLD: 1;
export const GLYPH_SPAN_FLAG_MONOSPACE: 2;
export const GLYPH_SPAN_FLAG_ITALIC: 4;

export const GLYPH_FONT_ID_PROPORTIONAL: 0;
export const GLYPH_FONT_ID_MONOSPACE: 1;

export const A11Y_ROLE_GENERIC: 0;
export const A11Y_ROLE_WINDOW: 1;
export const A11Y_ROLE_GROUP: 2;
export const A11Y_ROLE_LABEL: 3;
export const A11Y_ROLE_BUTTON: 4;
export const A11Y_ROLE_TEXT_INPUT: 5;
export const A11Y_ROLE_MULTILINE_TEXT_INPUT: 6;
export const A11Y_ROLE_PASSWORD_INPUT: 7;
export const A11Y_ROLE_CHECK_BOX: 8;
export const A11Y_ROLE_SWITCH: 9;
export const A11Y_ROLE_RADIO_BUTTON: 10;
export const A11Y_ROLE_SLIDER: 11;
export const A11Y_ROLE_PROGRESS_INDICATOR: 12;
export const A11Y_ROLE_HEADING: 13;
export const A11Y_ROLE_IMAGE: 14;
export const A11Y_ROLE_LINK: 15;
export const A11Y_ROLE_LIST: 16;
export const A11Y_ROLE_LIST_ITEM: 17;
export const A11Y_ROLE_MENU: 18;
export const A11Y_ROLE_MENU_ITEM: 19;
export const A11Y_ROLE_TAB_LIST: 20;
export const A11Y_ROLE_TAB: 21;
export const A11Y_ROLE_TAB_PANEL: 22;
export const A11Y_ROLE_SCROLL_VIEW: 23;
export const A11Y_ROLE_DIALOG: 24;
export const A11Y_ROLE_TOOLTIP: 25;
export const A11Y_ROLE_STATUS: 26;
export const A11Y_ROLE_ALERT: 27;

export const A11Y_FLAG_FOCUSABLE: 1;
export const A11Y_FLAG_CLICKABLE: 2;
export const A11Y_FLAG_DISABLED: 4;
export const A11Y_FLAG_READ_ONLY: 8;
export const A11Y_FLAG_HIDDEN: 16;
export const A11Y_FLAG_CHECKED: 32;
export const A11Y_FLAG_MIXED: 64;
export const A11Y_FLAG_SELECTED: 128;
export const A11Y_FLAG_EXPANDED: 256;
export const A11Y_FLAG_MODAL: 512;
export const A11Y_FLAG_REQUIRED: 1024;
export const A11Y_FLAG_CONTEXT_MENU: 2048;

export const A11Y_ACTION_CLICK: 1;
export const A11Y_ACTION_FOCUS: 2;
export const A11Y_ACTION_BLUR: 3;
export const A11Y_ACTION_SET_VALUE: 4;
export const A11Y_ACTION_INCREMENT: 5;
export const A11Y_ACTION_DECREMENT: 6;
export const A11Y_ACTION_EXPAND: 7;
export const A11Y_ACTION_COLLAPSE: 8;
export const A11Y_ACTION_SCROLL_INTO_VIEW: 9;
export const A11Y_ACTION_SHOW_CONTEXT_MENU: 10;

export const TRAP_SHADOW_STACK_OVERFLOW: 14;

export type Vec2 = [number, number];
export type Vec4 = [number, number, number, number];

export class CodecError extends Error {
  readonly code: string;
  readonly details: Record<string, unknown>;
  constructor(code: string, message: string, details?: Record<string, unknown>);
}

export interface FrameHeader {
  frameId: bigint;
  nextFrameDelayMs: bigint;
  protocolVersion: number;
  renderMode: number;
  flags: number;
  clearColorRgba8: number;
  clipCount: number;
  quadCount: number;
  shadowCount: number;
  underlineCount: number;
  monoSpriteCount: number;
  polySpriteCount: number;
  layerCount: number;
  pathFillCount: number;
}

export type InputEvent =
  | { type: 'PointerMove'; x: number; y: number; mods?: number }
  | { type: 'PointerDown'; x: number; y: number; button?: number; clickCount?: number; mods?: number }
  | { type: 'PointerUp'; x: number; y: number; button?: number; mods?: number }
  | { type: 'PointerLeave' }
  | { type: 'PointerCancel' }
  | { type: 'Scroll' | 'Wheel'; x: number; y: number; dx: number; dy: number; mods?: number }
  | { type: 'KeyDown'; keyCode: number; mods?: number; repeat?: boolean }
  | { type: 'KeyUp'; keyCode: number; mods?: number }
  | { type: 'TextInput' | 'ImeCommit'; text: string }
  | { type: 'ImePreedit'; cursorStart: number; cursorEnd: number; text: string }
  | { type: 'Resize' | 'ScaleChanged'; widthPx: number; heightPx: number; scale: number }
  | { type: 'Focus' | 'FocusChanged'; focused: boolean }
  | {
      type: 'Appearance' | 'AppearanceChanged';
      dark: boolean;
      highContrast: boolean;
      reducedMotion: boolean;
      accentRgba8: number;
    }
  | { type: 'ClipboardData' | 'ClipboardPaste'; text: string }
  | {
      type: 'NativeTextFieldEvent';
      fieldId: bigint | number;
      kind: number;
      selStart: number;
      selEnd: number;
      text: string;
    }
  | { type: 'Tick'; timestampMs: bigint | number }
  | { type: 'A11yAction'; nodeId: bigint | number; action: number; value: string }
  | { type: 'CloseRequested' }
  | { type: 'FileDialogResult'; reqId: number; accepted: boolean; path: string }
  | { type: 'ImageDecoded'; reqId: number; bitmapId: number; width: number; height: number; ok: boolean }
  | {
      type: 'FontMetrics';
      regular: number;
      regularWide: number;
      bold: number;
      boldWide: number;
      emoji: number;
    }
  | { type: 'BoldAdvances'; milli: number[] }
  | { type: 'RegularAdvances'; milli: number[] }
  | { type: 'ImeDeleteSurrounding'; beforeBytes: number; afterBytes: number };

export type PaintOp =
  | { type: 'Reset' }
  | { type: 'FrameClear'; rgba8: number; scale: number; widthPx: number; heightPx: number }
  | { type: 'BeginNode'; nodeId: bigint; x: number; y: number; width: number; height: number; testId: string }
  | { type: 'EndNode' }
  | { type: 'RetainNode'; nodeId: bigint; x: number; y: number }
  | { type: 'DropNode'; nodeId: bigint }
  | { type: 'FillQuad'; bounds: Vec4; background: Vec4; borderColor: Vec4; borderWidths: Vec4; radii: Vec4 }
  | {
      type: 'DrawShadow';
      bounds: Vec4;
      radii: Vec4;
      offset: Vec2;
      sigma: number;
      spread: number;
      color: Vec4;
      inset: boolean;
    }
  | { type: 'DrawUnderline'; bounds: Vec4; color: Vec4; thickness: number; wavy: boolean }
  | { type: 'PushClip'; bounds: Vec4; radii: Vec4 }
  | { type: 'PopClip' }
  | { type: 'PushLayer'; opacity: number; bounds: Vec4; radii: Vec4; blurSigma: number }
  | { type: 'PopLayer' }
  | { type: 'PushTransform'; scale: number; tx: number; ty: number; pivotX: number; pivotY: number }
  | { type: 'PopTransform' }
  | {
      type: 'DrawGlyphSpan';
      x: number;
      y: number;
      fontId: number;
      size: number;
      colorRgba8: number;
      spanFlags: number;
      text: string;
      advances: number[];
    }
  | { type: 'DefinePath'; pathId: number; fillRule: number; viewbox: Vec4; svg: string }
  | {
      type: 'DrawPath';
      pathId: number;
      bounds: Vec4;
      isStroke: boolean;
      strokeWidth: number;
      colorRgba8: number;
    }
  | {
      type: 'DrawImage';
      bitmapId: number;
      src: Vec4;
      dst: Vec4;
      radii: Vec4;
      tintRgba8: number;
      nearest: boolean;
    }
  | { type: 'ReleaseBitmap'; bitmapId: number }
  | {
      type: 'PlaceTextField';
      fieldId: bigint;
      bounds: Vec4;
      fieldFlags: number;
      selStart: number;
      selEnd: number;
      fontSize: number;
      textColorRgba8: number;
      text: string;
    };

export type PlatformCmd =
  | { type: 'SetCursor'; shape: number }
  | { type: 'SetTitle'; title: string }
  | { type: 'SetClipboard'; text: string }
  | { type: 'RequestClipboard' }
  | { type: 'SetImeEnabled'; enabled: boolean; x: number; y: number; width: number; height: number }
  | { type: 'OpenPopup'; popupId: bigint; anchor: Vec4; width: number; height: number; placement: number }
  | { type: 'ClosePopup'; popupId: bigint }
  | { type: 'WindowAction'; action: number; edgeFlags: number }
  | { type: 'OpenFileDialog'; reqId: number; mode: number; title: string }
  | {
      type: 'RequestImageDecode';
      reqId: number;
      kind: number;
      widthPx: number;
      heightPx: number;
      data: Uint8Array;
    }
  | { type: 'SetWindowMaterial'; material: number; blurRadius: number }
  | { type: 'SetFontConfig'; family: string; monoFamily: string }
  | { type: 'ReleaseBitmap'; bitmapId: number };

export type A11yDiffOp =
  | { type: 'SetRoot'; rootId: bigint; focusId: bigint }
  | {
      type: 'UpsertNode';
      nodeId: bigint;
      parentId: bigint;
      role: number;
      flags: number;
      bounds: Vec4;
      children: bigint[];
      label: string;
      value: string;
    }
  | { type: 'RemoveNode'; nodeId: bigint }
  | { type: 'SetFocus'; nodeId: bigint };

export type EffectCmd =
  | { type: 'Delay'; taskId: bigint; delayMs: bigint }
  | { type: 'HttpRequest'; taskId: bigint; method: string; url: string; headers: string; body: Uint8Array }
  | { type: 'ReadFile'; taskId: bigint; path: string }
  | { type: 'WriteFile'; taskId: bigint; path: string; data: Uint8Array }
  | { type: 'OpenUrl'; taskId: bigint; url: string }
  | { type: 'StorageGet'; taskId: bigint; key: string }
  | { type: 'StorageSet'; taskId: bigint; key: string; value: Uint8Array }
  | { type: 'StorageRemove'; taskId: bigint; key: string }
  | { type: 'CancelTask'; taskId: bigint; targetTaskId: bigint }
  | {
      type: 'OpenWindow';
      taskId: bigint;
      windowId: bigint;
      parentWindowId: bigint;
      widthPx: number;
      heightPx: number;
      modal: boolean;
      title: string;
    }
  | { type: 'CloseWindow'; taskId: bigint; windowId: bigint }
  | { type: 'Notification'; taskId: bigint; payload: Uint8Array };

export interface NotificationAction {
  actionId: string;
  label: string;
}

export type NotificationCmd =
  | {
      type: 'Show';
      notificationId: bigint;
      title: string;
      body?: string;
      subtitle?: string;
      tag?: string;
      urgency?: number;
      actions?: NotificationAction[];
    }
  | {
      type: 'Withdraw';
      notificationId: bigint;
    };

export type EffectEvent =
  | { type: 'TimerFired'; taskId: bigint }
  | { type: 'HttpResponse'; taskId: bigint; statusCode: number; body: Uint8Array }
  | { type: 'FileData'; taskId: bigint; data: Uint8Array }
  | { type: 'StorageValue'; taskId: bigint; found: boolean; key: string; value: Uint8Array }
  | { type: 'TaskOk'; taskId: bigint }
  | { type: 'TaskError'; taskId: bigint; errorCode: number; message: string }
  | { type: 'FilesDropped'; taskId: bigint; paths: string }
  | { type: 'UrlNavigated'; taskId: bigint; urlPath: string }
  | { type: 'Notification'; taskId: bigint; change: number; interactive: boolean; actionId: string };

export function f32ToBits(value: number): number;
export function bitsToF32(bits: number): number;
export function rgba8ToCss(rgba8: number): string;
export function colorF32ToCss(color: readonly [number, number, number, number]): string;

export function decodeFrameHeader(input: Uint8Array | ArrayBuffer, offset?: number): FrameHeader;
export function encodeFrameHeader(header: Partial<FrameHeader>): Uint8Array;
export function encodeInputEvents(events: readonly InputEvent[]): Uint8Array;
export function decodeInputEvents(input: Uint8Array | ArrayBuffer): InputEvent[];
export function encodePaintOps(operations: readonly PaintOp[]): Uint8Array;
export function decodePaintOps(input: Uint8Array | ArrayBuffer): PaintOp[];
export function encodePlatformCmds(commands: readonly PlatformCmd[]): Uint8Array;
export function decodePlatformCmds(input: Uint8Array | ArrayBuffer): PlatformCmd[];
export function encodeA11yDiff(operations: readonly A11yDiffOp[]): Uint8Array;
export function decodeA11yDiff(input: Uint8Array | ArrayBuffer): A11yDiffOp[];
export function encodeEffectBatch(commands: readonly EffectCmd[]): Uint8Array;
export function decodeEffectBatch(input: Uint8Array | ArrayBuffer): EffectCmd[];
export function encodeEffectEventBatch(events: readonly EffectEvent[]): Uint8Array;
export function decodeEffectEventBatch(input: Uint8Array | ArrayBuffer): EffectEvent[];
export function encodeNotificationCmd(command: NotificationCmd): Uint8Array;
export function decodeNotificationCmd(input: Uint8Array | ArrayBuffer): NotificationCmd;

export interface TrapInfo {
  trapStatus: number;
  operation: string;
  message: string;
  description: string;
  restoredFromSnapshot: boolean;
  recoveryCount: number;
  recovered: boolean;
}

export interface WasmHostOptions {
  autoRecover?: boolean;
  snapshotOnChange?: boolean;
  onTrap?: (trapInformation: TrapInfo) => void;
  onStdout?: (message: string) => void;
  onStderr?: (message: string) => void;
  imports?: WebAssembly.Imports;
  fetch?: typeof fetch;
}

export interface WasmStepResult {
  status: number;
  header: FrameHeader;
  sceneBytes: Uint8Array;
  paintSinkBytes: Uint8Array;
  platformCmdBytes: Uint8Array;
  a11yBytes: Uint8Array;
  recovered: boolean;
  trapInfo: TrapInfo | null;
}

export interface WasmMemoryStats {
  memoryByteLength: number;
  allocatedHandles: number;
  droppedHandles: number;
  liveHandles: number;
  stepCount: number;
  trapCount: number;
  recoveryCount: number;
  resetCount: number;
  hasLastGoodState: boolean;
  lastGoodStateBytes: number;
}

export function describeTrapStatus(status: number): string;
export function createDefaultEnvImports(
  getMemory: () => WebAssembly.Memory | null,
  options?: WasmHostOptions
): Record<string, Function>;

export class CujuTrapError extends Error {
  readonly trapStatus: number;
  readonly operation: string;
  recovered: boolean;
  trapInfo?: TrapInfo;
  constructor(trapStatus: number, operation: string, detail?: string, cause?: unknown);
}

export class CujuWasmHost {
  constructor(instance: WebAssembly.Instance, options?: WasmHostOptions);
  static load(
    source: ArrayBuffer | ArrayBufferView | WebAssembly.Module | Response | URL | string,
    options?: WasmHostOptions
  ): Promise<CujuWasmHost>;
  abiVersion(): number;
  init(
    widthPixels: number,
    heightPixels: number,
    scale?: number,
    darkMode?: boolean
  ): { status: number; stateBytes: Uint8Array; abiVersion: number };
  step(inputBytes?: Uint8Array | null, renderMode?: number): WasmStepResult;
  saveState(): Uint8Array;
  loadState(snapshotBytes: Uint8Array): Uint8Array;
  getMemoryStats(): WasmMemoryStats;
  getLastGoodState(): Uint8Array | null;
  dispose(): void;
}

export function utf16OffsetToUtf8ByteOffset(text: string, utf16Offset: number): number;
export function utf8ByteOffsetToUtf16Offset(text: string, utf8ByteOffset: number): number;
export function defaultShouldInterceptTextFieldKey(
  event: KeyboardEvent,
  record: { multiline: boolean }
): boolean;

export interface NativeTextFieldHostOptions {
  document?: Document;
  fontFamily?: string;
  onInputEvent?: (event: InputEvent) => void;
  onKeyIntercept?: (event: KeyboardEvent, fieldId: bigint) => boolean;
  shouldInterceptKey?: (event: KeyboardEvent, record: { multiline: boolean }) => boolean;
}

export class NativeTextFieldHost {
  constructor(options?: NativeTextFieldHostOptions);
  setFontFamily(fontFamily?: string): void;
  setInputEventHandler(callback: ((event: InputEvent) => void) | null): void;
  setKeyInterceptHandler(callback: ((event: KeyboardEvent, fieldId: bigint) => boolean) | null): void;
  place(
    state: Extract<PaintOp, { type: 'PlaceTextField' }> & { placeholder?: string },
    parentElement?: HTMLElement | null,
    originX?: number,
    originY?: number,
    options?: { deferFocus?: boolean } | null
  ): HTMLInputElement | HTMLTextAreaElement;
  flushPendingFocus(): boolean;
  remove(fieldId: bigint | number): boolean;
  pruneExcept(liveFieldIds: Set<bigint>): void;
  getField(fieldId: bigint | number): {
    fieldId: bigint;
    multiline: boolean;
    element: HTMLInputElement | HTMLTextAreaElement;
    isComposing: boolean;
    state: Extract<PaintOp, { type: 'PlaceTextField' }> | null;
  } | null;
  getActiveFieldId(): bigint;
  readonly size: number;
  clear(): void;
  dispose(): void;
}

export function splitGlyphSpanByDrift(
  text: string,
  advances: readonly number[],
  maxDriftPixels: number,
  measureText: (text: string) => number
): Array<{ offsetX: number; text: string }>;

export interface DomPaintSinkOptions {
  document?: Document;
  textFieldHost?: NativeTextFieldHost;
  displayScale?: number;
  maxImageSize?: number;
  maxGlyphDriftPx?: number;
  defaultFontFamily?: string;
  monoFontFamily?: string;
  measureText?: (text: string, fontSpecification: string, fontSize: number, bold: boolean) => number;
  resolveImageUrl?: (bitmapId: number) => string | null;
}

export interface RetainedNodeRecord {
  nodeId: bigint;
  element: HTMLElement;
  testId: string;
  x: number;
  y: number;
  width: number;
  height: number;
  alive: boolean;
  lastVisitedFrame: number;
  beginCount: number;
  retainCount: number;
  children: bigint[];
}

export interface DomPaintSinkStats {
  frameCount: number;
  resetCount: number;
  liveNodeCount: number;
  definedPathCount: number;
  textFieldCount: number;
  lastClear: { rgba8: number; scale: number; widthPx: number; heightPx: number } | null;
  displayScale: number;
  cssZoom: number;
  lastBatch: { beginCount: number; retainCount: number; dropCount: number; opCount: number };
  totals: { beginCount: number; retainCount: number; dropCount: number };
  a11yRootId: bigint;
  a11yFocusId: bigint;
  a11yNodeCount: number;
}

export class DomPaintSink {
  constructor(rootElement: HTMLElement, options?: DomPaintSinkOptions);
  readonly rootElement: HTMLElement;
  readonly surfaceElement: HTMLElement;
  readonly textFieldHost: NativeTextFieldHost;
  readonly defsElement: SVGDefsElement;
  readonly maxImageSize: number;
  readonly defaultFontFamily: string;
  readonly monoFontFamily: string;
  readonly displayScale: number;
  readonly cssZoom: number;
  setDisplayScale(scale: number): void;
  setFontConfig(family?: string, monospaceFamily?: string): boolean;
  boldAdvances(): number[] | null;
  regularAdvances(): number[] | null;
  onFontLoaded: (() => void) | null;
  preserveRootChild(element: HTMLElement): void;
  unpreserveRootChild(element: HTMLElement): void;
  registerFontFace(
    fontId: number,
    specification: {
      family: string;
      weight?: string | number;
      style?: string;
      source?: string | ArrayBuffer;
      descriptors?: FontFaceDescriptors;
      baselineRatio?: number;
    }
  ): Promise<FontFace | null>;
  registerBitmap(
    bitmapId: number,
    entry: {
      width?: number;
      height?: number;
      pixels?: Uint8Array | Uint8ClampedArray;
      url?: string;
      bitmap?: ImageBitmap;
    }
  ): void;
  releaseBitmap(bitmapId: number): void;
  applyBytes(bytes: Uint8Array | ArrayBuffer): {
    beginCount: number;
    retainCount: number;
    dropCount: number;
    opCount: number;
  };
  applyOps(operations: readonly PaintOp[]): {
    beginCount: number;
    retainCount: number;
    dropCount: number;
    opCount: number;
  };
  applyA11yBytes(bytes: Uint8Array | ArrayBuffer): number;
  applyA11yDiff(operations: readonly A11yDiffOp[]): number;
  holdsNode(nodeId: bigint | number): boolean;
  getNode(nodeId: bigint | number): RetainedNodeRecord | null;
  findNodeByTestId(testId: string): RetainedNodeRecord | null;
  getPathDef(pathId: number): {
    pathId: number;
    fillRule: number;
    viewbox: Vec4;
    svg: string;
    domId: string;
    element: SVGPathElement;
  } | null;
  getStats(): DomPaintSinkStats;
  reset(): void;
  dispose(): void;
}

export interface KvStorageAdapter {
  get(key: string): Uint8Array | null | Promise<Uint8Array | null>;
  set(key: string, value: Uint8Array): void | Promise<void>;
  remove(key: string): boolean | Promise<boolean>;
}

export class MemoryStorageAdapter implements KvStorageAdapter {
  get(key: string): Uint8Array | null;
  set(key: string, value: Uint8Array): void;
  remove(key: string): boolean;
  keys(): string[];
}

export class LocalStorageAdapter implements KvStorageAdapter {
  constructor(storage: Storage, prefix?: string);
  get(key: string): Uint8Array | null;
  set(key: string, value: Uint8Array): void;
  remove(key: string): boolean;
  keys(): string[];
}

export class IndexedDbStorageAdapter implements KvStorageAdapter {
  constructor(databaseName?: string, storeName?: string, indexedDbFactory?: IDBFactory);
  get(key: string): Promise<Uint8Array | null>;
  set(key: string, value: Uint8Array): Promise<void>;
  remove(key: string): Promise<boolean>;
}

export interface WebEffectExecutorOptions {
  storage?: KvStorageAdapter;
  useIndexedDb?: boolean;
  indexedDbName?: string;
  storagePrefix?: string;
  allowNetwork?: boolean;
  allowedOrigins?: string[] | null;
  routeInternalUrls?: boolean;
  window?: Window;
  history?: History;
  location?: Location;
  fetch?: typeof fetch;
  onEvent?: (event: EffectEvent) => void;
  onOpenExternalUrl?: (url: string, taskId: bigint) => void;
  onReadFile?: (command: Extract<EffectCmd, { type: 'ReadFile' }>) => Promise<Uint8Array> | Uint8Array;
  onWriteFile?: (command: Extract<EffectCmd, { type: 'WriteFile' }>) => Promise<void> | void;
  onOpenWindow?: (command: Extract<EffectCmd, { type: 'OpenWindow' }>) => Promise<void> | void;
  onCloseWindow?: (command: Extract<EffectCmd, { type: 'CloseWindow' }>) => Promise<void> | void;
  onNotification?: (
    notificationCommand: NotificationCmd,
    rawCommand: Extract<EffectCmd, { type: 'Notification' }>
  ) =>
    | Promise<{ interactive?: boolean; emitWithdrawn?: boolean } | void>
    | { interactive?: boolean; emitWithdrawn?: boolean }
    | void;
}

export class WebEffectExecutor {
  constructor(options?: WebEffectExecutorOptions);
  readonly storage: KvStorageAdapter;
  readonly pendingCount: number;
  executeBatch(bytes: Uint8Array | ArrayBuffer): EffectCmd[];
  submit(command: EffectCmd): void;
  cancel(taskId: bigint | number): boolean;
  pushEvent(event: EffectEvent): void;
  pollEvents(): EffectEvent[];
  pollEncodedEventBatch(): Uint8Array | null;
  dispose(): void;
}

export function isRtlLocale(locale: string): boolean;

export interface WebIntlBridgeOptions {
  document?: Document;
  container?: HTMLElement | null;
  locale?: string;
  direction?: 'ltr' | 'rtl' | null;
  cacheCapacity?: number;
}

export class WebIntlBridge {
  constructor(options?: WebIntlBridgeOptions);
  readonly locale: string;
  readonly direction: 'ltr' | 'rtl';
  readonly isRtl: boolean;
  setLocale(locale: string, directionOverride?: 'ltr' | 'rtl' | null): void;
  setDirection(direction: 'ltr' | 'rtl' | boolean): void;
  formatNumber(value: number, options?: Intl.NumberFormatOptions, locale?: string): string;
  formatCurrency(
    value: number,
    currency: string,
    options?: Intl.NumberFormatOptions,
    locale?: string
  ): string;
  formatPercent(value: number, options?: Intl.NumberFormatOptions, locale?: string): string;
  formatDate(value: Date | number, options?: Intl.DateTimeFormatOptions, locale?: string): string;
  selectPlural(count: number, options?: Intl.PluralRulesOptions, locale?: string): Intl.LDMLPluralRule;
  getCacheStats(): {
    number: { size: number; hits: number; misses: number };
    date: { size: number; hits: number; misses: number };
    plural: { size: number; hits: number; misses: number };
  };
  clearCache(): void;
}

export function mapDomKeyToCujuKeyCode(event: KeyboardEvent): number;
export function extractKeyModifiers(
  event: MouseEvent | PointerEvent | WheelEvent | KeyboardEvent
): number;
export function mapDomPointerButton(domButton: number): number;

export interface CujuRuntimeOptions
  extends WasmHostOptions,
    Omit<DomPaintSinkOptions, 'textFieldHost'>,
    Omit<WebEffectExecutorOptions, 'onEvent'>,
    Omit<WebIntlBridgeOptions, 'container'> {
  wasm?: ArrayBuffer | ArrayBufferView | WebAssembly.Module | Response | URL | string;
  wasmHost?: CujuWasmHost;
  paintSink?: DomPaintSink;
  textFieldHost?: NativeTextFieldHost;
  effectExecutor?: WebEffectExecutor;
  intlBridge?: WebIntlBridge;
  width?: number;
  height?: number;
  scale?: number;
  /** Dark or light whatever the browser prefers; left out or `null` to follow the browser. */
  darkMode?: boolean | null;
  accentRgba8?: number;
  fontFamily?: string;
  devMode?: boolean;
  renderFlags?: number;
  autoSchedule?: boolean;
  suppressContextMenu?: boolean;
  /**
   * CSS `touch-action` applied to the container (defaults to `'none'`).
   * Pass `null` or `false` to skip overriding container `touch-action` for embedded containers.
   */
  touchAction?: string | false | null;
  /**
   * When `true`, clips viewport height to `window.visualViewport` even when no native text field
   * is focused (defaults to `false`; height still clips automatically while a native text field
   * is actively focused, and pure pinch-zoom is always ignored).
   */
  clipToVisualViewport?: boolean;
  fileDialogFocusFallbackDelayMs?: number;
  clipboard?: { readText?: () => Promise<string> | string; writeText?: (text: string) => Promise<void> | void };
  onOpenFileDialog?: (request: { reqId: number; mode: number; title: string }) => Promise<{ accepted: boolean; path: string }>;
  onDecodeImage?: (
    command: Extract<PlatformCmd, { type: 'RequestImageDecode' }>,
    bitmapId: number
  ) => Promise<{ ok: boolean; width: number; height: number; url?: string; pixels?: Uint8Array }>;
  onCloseRequested?: () => void;
  onPaintError?: (error: unknown) => void;
  onFrame?: (result: CujuFrameResult) => void;
}

export interface CujuFrameResult {
  header: FrameHeader;
  paintStats: { beginCount: number; retainCount: number; dropCount: number; opCount: number };
  a11yApplied: number;
  platformCmds: PlatformCmd[];
  recovered: boolean;
  trapInfo: TrapInfo | null;
  paintError: unknown;
}

export interface SafeAreaInsets {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

export class CujuWebRuntime {
  constructor(container: HTMLElement, wasmHost: CujuWasmHost, options?: CujuRuntimeOptions);
  readonly wasmHost: CujuWasmHost;
  readonly paintSink: DomPaintSink;
  readonly textFieldHost: NativeTextFieldHost;
  readonly effects: WebEffectExecutor;
  readonly intl: WebIntlBridge;
  readonly popupOverlayRoot: HTMLElement;
  readonly title: string;
  readonly cursor: string;
  readonly imeState: { enabled: boolean; x: number; y: number; width: number; height: number };
  readonly lastHeader: FrameHeader | null;
  readonly lastTrapInfo: TrapInfo | null;
  readonly errorOverlayElement: HTMLElement | null;
  /**
   * Reads CSS safe-area insets in CSS pixels without mutating the DOM from:
   * - `--cuju-safe-area-inset-top`
   * - `--cuju-safe-area-inset-right`
   * - `--cuju-safe-area-inset-bottom`
   * - `--cuju-safe-area-inset-left`
   * (falling back to `--safe-area-inset-{top,right,bottom,left}`) on the container or root element.
   */
  getSafeAreaInsets(): SafeAreaInsets;
  init(): CujuFrameResult;
  enqueueInput(event: InputEvent): void;
  requestFrame(): void;
  stepOnce(extraEvents?: readonly InputEvent[], renderMode?: number): CujuFrameResult;
  repositionPopup(
    popupId: bigint | number,
    anchor: Vec4,
    width: number,
    height: number,
    placement?: number
  ): { popupId: bigint; element: HTMLElement; lightDismiss: boolean };
  closePopup(popupId: bigint | number): boolean;
  dismissErrorOverlay(): void;
  triggerTrapTest(): CujuFrameResult;
  getStats(): {
    frameCount: number;
    initialized: boolean;
    disposed: boolean;
    viewport: { width: number; height: number; scale: number };
    appearance: { dark: boolean; highContrast: boolean; reducedMotion: boolean; accentRgba8: number };
    title: string;
    cursor: string;
    activePopups: number;
    pendingInputs: number;
    pendingEffects: number;
    hasErrorOverlay: boolean;
    lastTrapInfo: TrapInfo | null;
    wasm: WasmMemoryStats;
    paintSink: ReturnType<DomPaintSink['getStats']>;
    intl: {
      locale: string;
      direction: 'ltr' | 'rtl';
      cache: ReturnType<WebIntlBridge['getCacheStats']>;
    };
  };
  dispose(options?: { disposeWasm?: boolean }): void;
}

export function mountCujuApp(
  container: HTMLElement,
  options: CujuRuntimeOptions
): Promise<CujuWebRuntime>;

// Wire-protocol constants shared by every Cuju stream codec: versions, flags, opcodes,
// key/pointer/cursor/window codes, and accessibility roles, flags, and actions.

export const CUJU_PROTOCOL_VERSION = 1;
export const CUJU_SCENE_MAGIC = 0x554a5543;
export const CUJU_SCENE_VERSION = 1;
export const CUJU_NO_NEXT_FRAME = 0xffffffffffffffffn;

export const RENDER_MODE_GPU_SCENE = 0;
export const RENDER_MODE_PAINT_SINK = 1;
export const RENDER_MODE_MASK = 3;
export const RENDER_FLAG_DISABLE_MEMO = 0x100;
export const RENDER_FLAG_DISABLE_PATCH = 0x200;
export const RENDER_FLAG_FORCE_FULL_REBUILD = 0x400;

export const FRAME_FLAG_HAS_CHANGES = 1;
export const FRAME_FLAG_FULL_REDRAW = 2;
export const FRAME_FLAG_QUIT_REQUESTED = 4;
export const FRAME_FLAG_HAS_A11Y_DIFF = 8;

export const FRAME_HEADER_BYTES = 64;
export const RECORD_HEADER_BYTES = 6;

// InputEvent opcodes (1..=24)
export const OP_INPUT_POINTER_MOVE = 1;
export const OP_INPUT_POINTER_DOWN = 2;
export const OP_INPUT_POINTER_UP = 3;
export const OP_INPUT_POINTER_LEAVE = 4;
export const OP_INPUT_POINTER_CANCEL = 5;
export const OP_INPUT_SCROLL = 6;
export const OP_INPUT_KEY_DOWN = 7;
export const OP_INPUT_KEY_UP = 8;
export const OP_INPUT_TEXT_INPUT = 9;
export const OP_INPUT_IME_PREEDIT = 10;
export const OP_INPUT_RESIZE = 11;
export const OP_INPUT_FOCUS = 12;
export const OP_INPUT_APPEARANCE = 13;
export const OP_INPUT_CLIPBOARD_DATA = 14;
export const OP_INPUT_NATIVE_TEXT_FIELD_EVENT = 15;
export const OP_INPUT_TICK = 16;
export const OP_INPUT_A11Y_ACTION = 17;
export const OP_INPUT_CLOSE_REQUESTED = 18;
export const OP_INPUT_FILE_DIALOG_RESULT = 19;
export const OP_INPUT_IMAGE_DECODED = 20;
export const OP_INPUT_FONT_METRICS = 21;
export const OP_INPUT_BOLD_ADVANCES = 22;
export const OP_INPUT_REGULAR_ADVANCES = 23;
export const OP_INPUT_IME_DELETE_SURROUNDING = 24;

// PaintOp opcodes (1..=21)
export const OP_PAINT_RESET = 1;
export const OP_PAINT_FRAME_CLEAR = 2;
export const OP_PAINT_BEGIN_NODE = 3;
export const OP_PAINT_END_NODE = 4;
export const OP_PAINT_RETAIN_NODE = 5;
export const OP_PAINT_DROP_NODE = 6;
export const OP_PAINT_FILL_QUAD = 7;
export const OP_PAINT_DRAW_SHADOW = 8;
export const OP_PAINT_DRAW_UNDERLINE = 9;
export const OP_PAINT_PUSH_CLIP = 10;
export const OP_PAINT_POP_CLIP = 11;
export const OP_PAINT_PUSH_LAYER = 12;
export const OP_PAINT_POP_LAYER = 13;
export const OP_PAINT_PUSH_TRANSFORM = 14;
export const OP_PAINT_POP_TRANSFORM = 15;
export const OP_PAINT_DRAW_GLYPH_SPAN = 16;
export const OP_PAINT_DEFINE_PATH = 17;
export const OP_PAINT_DRAW_PATH = 18;
export const OP_PAINT_DRAW_IMAGE = 19;
export const OP_PAINT_RELEASE_BITMAP = 20;
export const OP_PAINT_PLACE_TEXT_FIELD = 21;

// PlatformCmd opcodes (1..=13)
export const OP_PLAT_SET_CURSOR = 1;
export const OP_PLAT_SET_TITLE = 2;
export const OP_PLAT_SET_CLIPBOARD = 3;
export const OP_PLAT_REQUEST_CLIPBOARD = 4;
export const OP_PLAT_SET_IME_ENABLED = 5;
export const OP_PLAT_OPEN_POPUP = 6;
export const OP_PLAT_CLOSE_POPUP = 7;
export const OP_PLAT_WINDOW_ACTION = 8;
export const OP_PLAT_OPEN_FILE_DIALOG = 9;
export const OP_PLAT_REQUEST_IMAGE_DECODE = 10;
export const OP_PLAT_SET_WINDOW_MATERIAL = 11;
export const OP_PLAT_SET_FONT_CONFIG = 12;
export const OP_PLAT_RELEASE_BITMAP = 13;

// A11yDiffOp opcodes (1..=4)
export const OP_A11Y_SET_ROOT = 1;
export const OP_A11Y_UPSERT_NODE = 2;
export const OP_A11Y_REMOVE_NODE = 3;
export const OP_A11Y_SET_FOCUS = 4;

// CJEF Effect wire protocol constants
export const TASK_ID_INVALID = 0n;
export const TASK_ID_FIRST = 1n;
export const EFFECT_WIRE_MAGIC = 0x434a4546;
export const EFFECT_WIRE_VERSION = 1;
export const EFFECT_BATCH_CMD = 1;
export const EFFECT_BATCH_EVENT = 2;
export const EFFECT_WIRE_HEADER_BYTES = 16;
export const EFFECT_MIN_RECORD_BYTES = 14;
export const EFFECT_MAX_BATCH_ITEMS = 65536;

// EffectCmd opcodes (1..=12)
export const EFFECT_OP_DELAY = 1;
export const EFFECT_OP_HTTP_REQUEST = 2;
export const EFFECT_OP_READ_FILE = 3;
export const EFFECT_OP_WRITE_FILE = 4;
export const EFFECT_OP_OPEN_URL = 5;
export const EFFECT_OP_STORAGE_GET = 6;
export const EFFECT_OP_STORAGE_SET = 7;
export const EFFECT_OP_STORAGE_REMOVE = 8;
export const EFFECT_OP_CANCEL_TASK = 9;
export const EFFECT_OP_OPEN_WINDOW = 10;
export const EFFECT_OP_CLOSE_WINDOW = 11;
export const EFFECT_OP_NOTIFICATION = 12;

// EffectEvent opcodes (1..=9)
export const EFFECT_EVT_OP_TIMER_FIRED = 1;
export const EFFECT_EVT_OP_HTTP_RESPONSE = 2;
export const EFFECT_EVT_OP_FILE_DATA = 3;
export const EFFECT_EVT_OP_STORAGE_VALUE = 4;
export const EFFECT_EVT_OP_TASK_OK = 5;
export const EFFECT_EVT_OP_TASK_ERROR = 6;
export const EFFECT_EVT_OP_FILES_DROPPED = 7;
export const EFFECT_EVT_OP_URL_NAVIGATED = 8;
export const EFFECT_EVT_OP_NOTIFICATION = 9;

// Standard virtual key codes (protocol/schema.toml, src/core/protocol/keys.clvr)
export const KEY_BACKSPACE = 8;
export const KEY_TAB = 9;
export const KEY_ENTER = 13;
export const KEY_ESCAPE = 27;
export const KEY_SPACE = 32;
export const KEY_PAGE_UP = 33;
export const KEY_PAGE_DOWN = 34;
export const KEY_END = 35;
export const KEY_HOME = 36;
export const KEY_ARROW_LEFT = 37;
export const KEY_ARROW_UP = 38;
export const KEY_ARROW_RIGHT = 39;
export const KEY_ARROW_DOWN = 40;
export const KEY_DELETE = 46;
export const KEY_A = 65;
export const KEY_C = 67;
export const KEY_V = 86;
export const KEY_X = 88;
export const KEY_Y = 89;
export const KEY_Z = 90;
export const KEY_CONTEXT_MENU = 93;
export const KEY_F4 = 115;
export const KEY_F10 = 121;

// Keyboard modifier bitmask (KeyModifiers)
export const KEY_MOD_NONE = 0;
export const KEY_MOD_SHIFT = 1 << 0;
export const KEY_MOD_CONTROL = 1 << 1;
export const KEY_MOD_ALT = 1 << 2;
export const KEY_MOD_META = 1 << 3;
export const KEY_MOD_CAPS_LOCK = 1 << 4;
export const KEY_MOD_NUM_LOCK = 1 << 5;

// Pointer button codes
export const POINTER_BTN_NONE = 0;
export const POINTER_BTN_PRIMARY = 1;
export const POINTER_BTN_SECONDARY = 2;
export const POINTER_BTN_MIDDLE = 3;

// Cursor shape codes (CursorShape)
export const CURSOR_DEFAULT = 0;
export const CURSOR_POINTER = 1;
export const CURSOR_TEXT = 2;
export const CURSOR_CROSSHAIR = 3;
export const CURSOR_MOVE = 4;
export const CURSOR_GRAB = 5;
export const CURSOR_GRABBING = 6;
export const CURSOR_WAIT = 7;
export const CURSOR_PROGRESS = 8;
export const CURSOR_NOT_ALLOWED = 9;
export const CURSOR_RESIZE_N = 10;
export const CURSOR_RESIZE_S = 11;
export const CURSOR_RESIZE_E = 12;
export const CURSOR_RESIZE_W = 13;
export const CURSOR_RESIZE_NE = 14;
export const CURSOR_RESIZE_NW = 15;
export const CURSOR_RESIZE_SE = 16;
export const CURSOR_RESIZE_SW = 17;
export const CURSOR_RESIZE_EW = 18;
export const CURSOR_RESIZE_NS = 19;
export const CURSOR_RESIZE_NESW = 20;
export const CURSOR_RESIZE_NWSE = 21;
export const CURSOR_HIDDEN = 22;

// Popup placement & flags
export const POPUP_PLACE_BELOW = 0;
export const POPUP_PLACE_ABOVE = 1;
export const POPUP_PLACE_LEFT = 2;
export const POPUP_PLACE_RIGHT = 3;
export const POPUP_PLACEMENT_SIDE_MASK = 3;
export const POPUP_PLACEMENT_ALIGN_SHIFT = 2;
export const POPUP_PLACEMENT_ALIGN_MASK = 3;
export const POPUP_PLACEMENT_ADJUSTMENTS_SHIFT = 8;
export const POPUP_PLACEMENT_ADJUSTMENTS_MASK = 7;
export const POPUP_FLAG_LIGHT_DISMISS = 16;
export const POPUP_FLAG_OPAQUE = 32;

// Window actions (WindowActionKind)
export const WINDOW_ACTION_CLOSE = 0;
export const WINDOW_ACTION_MINIMIZE = 1;
export const WINDOW_ACTION_MAXIMIZE = 2;
export const WINDOW_ACTION_RESTORE = 3;
export const WINDOW_ACTION_BEGIN_DRAG = 4;
export const WINDOW_ACTION_BEGIN_RESIZE = 5;
export const WINDOW_ACTION_SET_FULLSCREEN = 6;
export const WINDOW_ACTION_UNSET_FULLSCREEN = 7;

// Window materials (WindowMaterial)
export const WINDOW_MATERIAL_NONE = 0;
export const WINDOW_MATERIAL_BLUR = 1;
export const WINDOW_MATERIAL_ACRYLIC = 2;
export const WINDOW_MATERIAL_MICA = 3;
export const WINDOW_MATERIAL_MICA_ALT = 4;
export const WINDOW_MATERIAL_VIBRANCY = 5;

// Image decode kinds (RequestImageDecode.kind)
export const IMAGE_DECODE_KIND_AUTO = 0;
export const IMAGE_DECODE_KIND_SVG = 1;
export const IMAGE_DECODE_KIND_RASTER = 2;

// File chooser dialog modes (PlatformCmd::OpenFileDialog.mode)
export const FILE_DIALOG_MODE_OPEN_FILE = 0;
export const FILE_DIALOG_MODE_OPEN_MULTIPLE = 1;
export const FILE_DIALOG_MODE_OPEN_DIRECTORY = 2;
export const FILE_DIALOG_MODE_SAVE_FILE = 3;

// CJNT system notification wire constants (protocol/schema.toml [notification_wire])
export const NOTIFICATION_WIRE_MAGIC = 0x434a4e54;
export const NOTIFICATION_WIRE_VERSION = 1;
export const NOTIFICATION_MAX_ACTIONS = 4096;

// System notification command kinds ([enums.notification_cmd_kind])
export const NOTIFICATION_CMD_POST = 1;
export const NOTIFICATION_CMD_WITHDRAW = 2;

// System notification urgency levels ([enums.notification_urgency])
export const NOTIFICATION_URGENCY_LOW = 0;
export const NOTIFICATION_URGENCY_NORMAL = 1;
export const NOTIFICATION_URGENCY_CRITICAL = 2;

// System notification event kinds ([enums.notification_event_kind])
export const NOTIFICATION_EVENT_SHOWN = 0;
export const NOTIFICATION_EVENT_ACTIVATED = 1;
export const NOTIFICATION_EVENT_ACTION_CLICKED = 2;
export const NOTIFICATION_EVENT_DISMISSED = 3;
export const NOTIFICATION_EVENT_WITHDRAWN = 4;
export const NOTIFICATION_EVENT_EXPIRED = 5;
export const NOTIFICATION_EVENT_LOST = 6;

// Native text field flags & event kinds
export const TEXT_FIELD_FLAG_MULTILINE = 1;
export const TEXT_FIELD_FLAG_PASSWORD = 2;
export const TEXT_FIELD_FLAG_READ_ONLY = 4;
export const TEXT_FIELD_FLAG_DISABLED = 8;
export const TEXT_FIELD_FLAG_FOCUSED = 16;

export const NATIVE_TEXT_EVENT_REPLACE = 1;
export const NATIVE_TEXT_EVENT_SELECTION = 2;
export const NATIVE_TEXT_EVENT_FOCUS = 3;
export const NATIVE_TEXT_EVENT_BLUR = 4;

// Path fill rules
export const PATH_FILL_RULE_NONZERO = 0;
export const PATH_FILL_RULE_EVEN_ODD = 2;

// DrawGlyphSpan style flags & font family ids
export const GLYPH_SPAN_FLAG_BOLD = 1;
export const GLYPH_SPAN_FLAG_MONOSPACE = 2;
export const GLYPH_SPAN_FLAG_ITALIC = 4;

export const GLYPH_FONT_ID_PROPORTIONAL = 0;
export const GLYPH_FONT_ID_MONOSPACE = 1;

// Accessibility roles (src/core/protocol/a11y.clvr)
export const A11Y_ROLE_GENERIC = 0;
export const A11Y_ROLE_WINDOW = 1;
export const A11Y_ROLE_GROUP = 2;
export const A11Y_ROLE_LABEL = 3;
export const A11Y_ROLE_BUTTON = 4;
export const A11Y_ROLE_TEXT_INPUT = 5;
export const A11Y_ROLE_MULTILINE_TEXT_INPUT = 6;
export const A11Y_ROLE_PASSWORD_INPUT = 7;
export const A11Y_ROLE_CHECK_BOX = 8;
export const A11Y_ROLE_SWITCH = 9;
export const A11Y_ROLE_RADIO_BUTTON = 10;
export const A11Y_ROLE_SLIDER = 11;
export const A11Y_ROLE_PROGRESS_INDICATOR = 12;
export const A11Y_ROLE_HEADING = 13;
export const A11Y_ROLE_IMAGE = 14;
export const A11Y_ROLE_LINK = 15;
export const A11Y_ROLE_LIST = 16;
export const A11Y_ROLE_LIST_ITEM = 17;
export const A11Y_ROLE_MENU = 18;
export const A11Y_ROLE_MENU_ITEM = 19;
export const A11Y_ROLE_TAB_LIST = 20;
export const A11Y_ROLE_TAB = 21;
export const A11Y_ROLE_TAB_PANEL = 22;
export const A11Y_ROLE_SCROLL_VIEW = 23;
export const A11Y_ROLE_DIALOG = 24;
export const A11Y_ROLE_TOOLTIP = 25;
export const A11Y_ROLE_STATUS = 26;
export const A11Y_ROLE_ALERT = 27;

// Accessibility flags
export const A11Y_FLAG_FOCUSABLE = 1;
export const A11Y_FLAG_CLICKABLE = 2;
export const A11Y_FLAG_DISABLED = 4;
export const A11Y_FLAG_READ_ONLY = 8;
export const A11Y_FLAG_HIDDEN = 16;
export const A11Y_FLAG_CHECKED = 32;
export const A11Y_FLAG_MIXED = 64;
export const A11Y_FLAG_SELECTED = 128;
export const A11Y_FLAG_EXPANDED = 256;
export const A11Y_FLAG_MODAL = 512;
export const A11Y_FLAG_REQUIRED = 1024;
export const A11Y_FLAG_CONTEXT_MENU = 2048;

// Accessibility actions
export const A11Y_ACTION_CLICK = 1;
export const A11Y_ACTION_FOCUS = 2;
export const A11Y_ACTION_BLUR = 3;
export const A11Y_ACTION_SET_VALUE = 4;
export const A11Y_ACTION_INCREMENT = 5;
export const A11Y_ACTION_DECREMENT = 6;
export const A11Y_ACTION_EXPAND = 7;
export const A11Y_ACTION_COLLAPSE = 8;
export const A11Y_ACTION_SCROLL_INTO_VIEW = 9;
export const A11Y_ACTION_SHOW_CONTEXT_MENU = 10;

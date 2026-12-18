//! Fixture: a generated Clever app that reports the `renderMode` flags it receives.

use std::fs;
use std::path::PathBuf;

use cuju_platform::IMAGE_DECODE_KIND_RASTER;
use cuju_testing::imaging::write_png;

pub(super) fn write_flag_aware_test_app(directory: &std::path::Path, version_tag: &str) -> PathBuf {
    let toml = "[package]\nname = \"cuju.runner_test\"\n";
    fs::write(directory.join("clever.toml"), toml).expect("write clever.toml");
    let source_directory = directory.join("src");
    fs::create_dir_all(&source_directory).expect("create test app src dir");

    // Generate a valid 2x2 RGBA8 premultiplied PNG for RequestImageDecode E2E tests.
    let png_path = directory.join("tiny_2x2.png");
    let png_pixels: [u8; 16] = [
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
    ];
    write_png(&png_path, 2, 2, &png_pixels).expect("write test 2x2 PNG");
    let png_bytes = fs::read(&png_path).expect("read test 2x2 PNG");
    let mut push_png_lines = String::new();
    for byte in &png_bytes {
        push_png_lines.push_str(&format!("  out.push(0x{byte:02X}u8)\n"));
    }
    let png_length = png_bytes.len() as u32;
    let image_decode_kind_raster = IMAGE_DECODE_KIND_RASTER;

    let source = format!(
        r#"package cuju.runner_test

const PROTOCOL_VERSION: U32 = 1u32
const SCENE_MAGIC: U32 = 0x554A_5543u32
const SCENE_VERSION: U32 = 1u32
const STATE_MAGIC: U32 = 0x5445_5354u32
const FRAME_DELAY_NONE: U64 = 0xFFFF_FFFF_FFFF_FFFFu64

const RENDER_MODE_MASK: U32 = 3u32
const FLAG_HAS_FRAME_CHANGES: U32 = 1u32

const OP_INPUT_POINTER_DOWN: U8 = 2u8
const OP_INPUT_KEY_DOWN: U8 = 7u8
const OP_INPUT_CLIPBOARD_DATA: U8 = 14u8
const OP_INPUT_IMAGE_DECODED: U8 = 20u8

const OP_CMD_SET_CURSOR: U8 = 1u8
const OP_CMD_SET_TITLE: U8 = 2u8
const OP_CMD_SET_CLIPBOARD: U8 = 3u8
const OP_CMD_REQUEST_CLIPBOARD: U8 = 4u8
const OP_CMD_SET_IME_ENABLED: U8 = 5u8
const OP_CMD_OPEN_POPUP: U8 = 6u8
const OP_CMD_CLOSE_POPUP: U8 = 7u8
const OP_CMD_RELEASE_BITMAP: U8 = 13u8
const OP_CMD_WINDOW_ACTION: U8 = 8u8
const OP_CMD_OPEN_FILE_DIALOG: U8 = 9u8
const OP_CMD_REQUEST_IMAGE_DECODE: U8 = 10u8
const OP_CMD_SET_WINDOW_MATERIAL: U8 = 11u8
const IMAGE_DECODE_KIND_RASTER: U32 = {image_decode_kind_raster}u32

const OP_A11Y_SET_ROOT: U8 = 1u8
const OP_A11Y_UPSERT_NODE: U8 = 2u8

const KEY_TRIGGER_TRAP: U32 = 0xDEADu32
const KEY_TRAP_WHEN_HIGH_FLAGS: U32 = 0xBEEFu32
const KEY_EXERCISE_CMDS: U32 = 0x1111u32
const KEY_CLOSE_POPUP: U32 = 0x2222u32
const KEY_WINDOW_ACTIONS: U32 = 0x3333u32
const KEY_IMAGE_DECODE: U32 = 0x4444u32
const KEY_RELEASE_IMAGE: U32 = 0x5555u32

data FrameHeader(
  val frameId: U64,
  val nextFrameDelayMs: U64,
  val protocolVersion: U32,
  val renderMode: U32,
  val flags: U32,
  val clearColorRgba8: U32,
  val clipCount: U32,
  val quadCount: U32,
  val shadowCount: U32,
  val underlineCount: U32,
  val monoSpriteCount: U32,
  val polySpriteCount: U32,
  val layerCount: U32,
  val pathFillCount: U32
)

data AppState(
  val frameCounter: U32,
  val clickCount: U32,
  val lastModeBits: U32,
  val clipboardSeen: U32,
  val imgOkCount: U32,
  val imgErrCount: U32,
  val imgLastBmp: U32,
  val imgLastW: U32,
  val imgLastH: U32
)

fun readState(bytes: &Slice<U8>): AppState? {{
  if (bytes.len != 40u64) {{
    return null
  }}
  if (bytes.loadLe32(0u64) != STATE_MAGIC) {{
    return null
  }}
  Some(
    AppState(
      frameCounter = bytes.loadLe32(4u64),
      clickCount = bytes.loadLe32(8u64),
      lastModeBits = bytes.loadLe32(12u64),
      clipboardSeen = bytes.loadLe32(16u64),
      imgOkCount = bytes.loadLe32(20u64),
      imgErrCount = bytes.loadLe32(24u64),
      imgLastBmp = bytes.loadLe32(28u64),
      imgLastW = bytes.loadLe32(32u64),
      imgLastH = bytes.loadLe32(36u64)
    )
  )
}}

fun writeState(st: &AppState, out: &mut Buf<U8>) {{
  out.clear()
  out.pushLe32(STATE_MAGIC)
  out.pushLe32(st.frameCounter)
  out.pushLe32(st.clickCount)
  out.pushLe32(st.lastModeBits)
  out.pushLe32(st.clipboardSeen)
  out.pushLe32(st.imgOkCount)
  out.pushLe32(st.imgErrCount)
  out.pushLe32(st.imgLastBmp)
  out.pushLe32(st.imgLastW)
  out.pushLe32(st.imgLastH)
}}

fun pushRecordHeader(out: &mut Buf<U8>, op: U8, flags: U8, payloadLen: U32) {{
  out.push(op)
  out.push(flags)
  out.pushLe32(payloadLen)
}}

fun emitEmptyScene(out: &mut Buf<U8>) {{
  out.pushLe32(SCENE_MAGIC)
  out.pushLe32(SCENE_VERSION)
  for (_ in 0u64 until 14u64) {{
    out.pushLe32(0u32)
  }}
}}

fun emitTitle(out: &mut Buf<U8>, modeBits: U32, st: &AppState) {{
  val clicks = st.clickCount
  val cbSeen = st.clipboardSeen
  val imgOk = st.imgOkCount
  val imgErr = st.imgErrCount
  val imgBmp = st.imgLastBmp
  val imgW = st.imgLastW
  val imgH = st.imgLastH
  val title = if (imgOk == 0u32 && imgErr == 0u32) {{
    "{version_tag} mode=$modeBits clicks=$clicks cb=$cbSeen"
  }} else {{
    "{version_tag} mode=$modeBits clicks=$clicks cb=$cbSeen img_ok=$imgOk img_err=$imgErr bmp=$imgBmp w=$imgW h=$imgH"
  }}
  val utf8 = title.utf8
  val utf8Len = utf8.len.truncU32()
  pushRecordHeader(out, OP_CMD_SET_TITLE, 0u8, 4u32 + utf8Len)
  out.pushLe32(utf8Len)
  out.append(utf8)
}}

fun emitWindowActions(out: &mut Buf<U8>) {{
  // WindowAction(Maximize = 2, edge_flags = 0)
  pushRecordHeader(out, OP_CMD_WINDOW_ACTION, 0u8, 5u32)
  out.pushLe32(2u32)
  out.push(0u8)

  // WindowAction(BeginResize = 5, edge_flags = 6)
  pushRecordHeader(out, OP_CMD_WINDOW_ACTION, 0u8, 5u32)
  out.pushLe32(5u32)
  out.push(6u8)
}}

fun emitImageDecodeRequests(out: &mut Buf<U8>) {{
  // Request 101: valid 2x2 PNG raster (IMAGE_DECODE_KIND_RASTER)
  pushRecordHeader(out, OP_CMD_REQUEST_IMAGE_DECODE, 0u8, 20u32 + {png_length}u32)
  out.pushLe32(101u32)
  out.pushLe32(IMAGE_DECODE_KIND_RASTER)
  out.pushLe32(2u32)
  out.pushLe32(2u32)
  out.pushLe32({png_length}u32)
{push_png_lines}
  // Request 102: corrupt bytes (IMAGE_DECODE_KIND_RASTER)
  val bad = b"not-a-valid-png"
  pushRecordHeader(out, OP_CMD_REQUEST_IMAGE_DECODE, 0u8, 20u32 + bad.len.truncU32())
  out.pushLe32(102u32)
  out.pushLe32(IMAGE_DECODE_KIND_RASTER)
  out.pushLe32(2u32)
  out.pushLe32(2u32)
  out.pushLe32(bad.len.truncU32())
  out.append(bad)
}}

fun emitPlatformExercises(out: &mut Buf<U8>, a11yOut: &mut Buf<U8>) {{
  // SetCursor(Pointer = 1)
  pushRecordHeader(out, OP_CMD_SET_CURSOR, 0u8, 4u32)
  out.pushLe32(1u32)

  // SetClipboard("cuju-clip")
  val clipText = b"cuju-clip"
  pushRecordHeader(out, OP_CMD_SET_CLIPBOARD, 0u8, 4u32 + clipText.len.truncU32())
  out.pushLe32(clipText.len.truncU32())
  out.append(clipText)

  // RequestClipboard
  pushRecordHeader(out, OP_CMD_REQUEST_CLIPBOARD, 0u8, 0u32)

  // SetImeEnabled
  pushRecordHeader(out, OP_CMD_SET_IME_ENABLED, 0u8, 20u32)
  out.pushLe32(1u32)
  out.pushLe32(10.0f32.toBits())
  out.pushLe32(20.0f32.toBits())
  out.pushLe32(2.0f32.toBits())
  out.pushLe32(16.0f32.toBits())

  // OpenPopup(popup_id = 7)
  pushRecordHeader(out, OP_CMD_OPEN_POPUP, 0u8, 36u32)
  out.pushLe64(7u64)
  out.pushLe32(10.0f32.toBits())
  out.pushLe32(20.0f32.toBits())
  out.pushLe32(80.0f32.toBits())
  out.pushLe32(24.0f32.toBits())
  out.pushLe32(140.0f32.toBits())
  out.pushLe32(90.0f32.toBits())
  out.pushLe32(0u32)

  // OpenFileDialog(req_id = 3)
  val dlgTitle = b"Open"
  pushRecordHeader(out, OP_CMD_OPEN_FILE_DIALOG, 0u8, 12u32 + dlgTitle.len.truncU32())
  out.pushLe32(3u32)
  out.pushLe32(0u32)
  out.pushLe32(dlgTitle.len.truncU32())
  out.append(dlgTitle)

  // SetWindowMaterial(Blur = 1, 16.0)
  pushRecordHeader(out, OP_CMD_SET_WINDOW_MATERIAL, 0u8, 8u32)
  out.pushLe32(1u32)
  out.pushLe32(16.0f32.toBits())

  // A11yDiff: SetRoot + UpsertNode(root=1)
  pushRecordHeader(a11yOut, OP_A11Y_SET_ROOT, 0u8, 16u32)
  a11yOut.pushLe64(1u64)
  a11yOut.pushLe64(1u64)

  val label = b"Root"
  pushRecordHeader(a11yOut, OP_A11Y_UPSERT_NODE, 0u8, 52u32 + label.len.truncU32())
  a11yOut.pushLe64(1u64)
  a11yOut.pushLe64(0u64)
  a11yOut.pushLe32(1u32)
  a11yOut.pushLe32(0u32)
  a11yOut.pushLe32(0.0f32.toBits())
  a11yOut.pushLe32(0.0f32.toBits())
  a11yOut.pushLe32(320.0f32.toBits())
  a11yOut.pushLe32(240.0f32.toBits())
  a11yOut.pushLe32(0u32)
  a11yOut.pushLe32(label.len.truncU32())
  a11yOut.append(label)
  a11yOut.pushLe32(0u32)
}}

export fun cuju_abi_version(): U32 = 1u32
export fun cuju_add(a: U32, b: U32): U32 = a + b
export fun cuju_bytes_empty(): Bytes = Bytes()

export fun cuju_init(
  widthPx: U32,
  heightPx: U32,
  scaleBits: U32,
  darkMode: U32,
  stateOut: &mut Buf<U8>
): U32 {{
  val _ = widthPx + heightPx + scaleBits + darkMode
  writeState(
    AppState(
      frameCounter = 0u32,
      clickCount = 0u32,
      lastModeBits = 0u32,
      clipboardSeen = 0u32,
      imgOkCount = 0u32,
      imgErrCount = 0u32,
      imgLastBmp = 0u32,
      imgLastW = 0u32,
      imgLastH = 0u32
    ),
    stateOut
  )
  0u32
}}

export fun cuju_step(
  stateIn: &Slice<U8>,
  inputBytes: &Slice<U8>,
  renderMode: U32,
  outHeader: &mut FrameHeader,
  stateOut: &mut Buf<U8>,
  outSceneBytes: &mut Buf<U8>,
  outPaintSinkBytes: &mut Buf<U8>,
  outPlatformCmds: &mut Buf<U8>,
  outA11yBytes: &mut Buf<U8>
): U32 {{
  val parsed = readState(stateIn)
  if (parsed == null) {{
    return 1u32
  }}
  var st = parsed

  var pos = 0u64
  var triggerTrap = false
  var triggerTrapWhenHigh = false
  var exerciseCmds = false
  var closePopup = false
  var windowActions = false
  var imageDecode = false
  var releaseImage = false

  while (pos + 6u64 <= inputBytes.len) decreases (inputBytes.len - pos) {{
    val op = inputBytes[pos]
    val payloadLen = inputBytes.loadLe32(pos + 2u64).toU64()
    val payloadPos = pos + 6u64
    if (payloadLen > inputBytes.len - payloadPos) {{
      break
    }}
    if (op == OP_INPUT_POINTER_DOWN && payloadLen == 20u64) {{
      st = st.copy(clickCount = st.clickCount +% 1u32)
    }} else if (op == OP_INPUT_KEY_DOWN && payloadLen == 12u64) {{
      val keyCode = inputBytes.loadLe32(payloadPos)
      if (keyCode == KEY_TRIGGER_TRAP) {{
        triggerTrap = true
      }} else if (keyCode == KEY_TRAP_WHEN_HIGH_FLAGS) {{
        triggerTrapWhenHigh = true
      }} else if (keyCode == KEY_EXERCISE_CMDS) {{
        exerciseCmds = true
      }} else if (keyCode == KEY_CLOSE_POPUP) {{
        closePopup = true
      }} else if (keyCode == KEY_WINDOW_ACTIONS) {{
        windowActions = true
      }} else if (keyCode == KEY_IMAGE_DECODE) {{
        imageDecode = true
      }} else if (keyCode == KEY_RELEASE_IMAGE) {{
        releaseImage = true
      }}
    }} else if (op == OP_INPUT_CLIPBOARD_DATA) {{
      st = st.copy(clipboardSeen = st.clipboardSeen +% 1u32)
    }} else if (op == OP_INPUT_IMAGE_DECODED && payloadLen == 20u64) {{
      val bmpId = inputBytes.loadLe32(payloadPos + 4u64)
      val w = inputBytes.loadLe32(payloadPos + 8u64)
      val h = inputBytes.loadLe32(payloadPos + 12u64)
      val okFlag = inputBytes.loadLe32(payloadPos + 16u64)
      if (okFlag != 0u32) {{
        st = st.copy(
          imgOkCount = st.imgOkCount +% 1u32,
          imgLastBmp = bmpId,
          imgLastW = w,
          imgLastH = h
        )
      }} else {{
        st = st.copy(imgErrCount = st.imgErrCount +% 1u32)
      }}
    }}
    pos = payloadPos + payloadLen
  }}

  if (triggerTrap) {{
    val trap: U32? = null
    val _ = trap!!
  }}
  if (triggerTrapWhenHigh && renderMode != (renderMode & RENDER_MODE_MASK)) {{
    val trap: U32? = null
    val _ = trap!!
  }}

  val baseMode = renderMode & RENDER_MODE_MASK
  val nextFrame = st.frameCounter + 1u32
  st = st.copy(frameCounter = nextFrame, lastModeBits = renderMode)

  outSceneBytes.clear()
  outPaintSinkBytes.clear()
  outPlatformCmds.clear()
  outA11yBytes.clear()

  if (baseMode == 0u32) {{
    emitEmptyScene(outSceneBytes)
  }}
  emitTitle(outPlatformCmds, renderMode, st)
  if (exerciseCmds) {{
    emitPlatformExercises(outPlatformCmds, outA11yBytes)
  }}
  if (closePopup) {{
    pushRecordHeader(outPlatformCmds, OP_CMD_CLOSE_POPUP, 0u8, 8u32)
    outPlatformCmds.pushLe64(7u64)
  }}
  if (windowActions) {{
    emitWindowActions(outPlatformCmds)
  }}
  if (imageDecode) {{
    emitImageDecodeRequests(outPlatformCmds)
  }}
  if (releaseImage) {{
    pushRecordHeader(outPlatformCmds, OP_CMD_RELEASE_BITMAP, 0u8, 4u32)
    outPlatformCmds.pushLe32(st.imgLastBmp)
  }}

  outHeader = FrameHeader(
    frameId = nextFrame.toU64(),
    nextFrameDelayMs = FRAME_DELAY_NONE,
    protocolVersion = PROTOCOL_VERSION,
    renderMode = renderMode,
    flags = FLAG_HAS_FRAME_CHANGES,
    clearColorRgba8 = 0x2030_40FFu32,
    clipCount = 0u32,
    quadCount = 0u32,
    shadowCount = 0u32,
    underlineCount = 0u32,
    monoSpriteCount = 0u32,
    polySpriteCount = 0u32,
    layerCount = 0u32,
    pathFillCount = 0u32
  )

  writeState(st, stateOut)
  0u32
}}

export fun cuju_save_state(stateIn: &Slice<U8>, out: &mut Buf<U8>): U32 {{
  val parsed = readState(stateIn)
  if (parsed == null) {{
    out.clear()
    return 1u32
  }}
  val st = parsed
  writeState(st, out)
  0u32
}}

export fun cuju_load_state(stateData: &Slice<U8>, stateOut: &mut Buf<U8>): U32 {{
  val parsed = readState(stateData)
  if (parsed == null) {{
    stateOut.clear()
    return 1u32
  }}
  val st = parsed
  writeState(st, stateOut)
  0u32
}}
"#
    );

    let entry = source_directory.join("main.clvr");
    fs::write(&entry, source).expect("write test src/main.clvr");
    entry
}

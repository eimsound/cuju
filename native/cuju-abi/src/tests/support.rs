//! Shared fixtures: accessibility lookups, click events, temp dirs, and a standalone ABI package.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use cuju_platform::{A11yDiffOp, InputEvent, PlatformCmd};

use crate::*;

pub(super) fn find_a11y_button_center(output: &StepOutput<'_>, label: &str) -> Option<(f32, f32)> {
    let operations = output.decode_a11y_diff().ok()?;
    for operation in operations {
        if let A11yDiffOp::UpsertNode {
            bounds,
            label: node_label,
            ..
        } = operation
            && node_label == label
            && bounds[2] > 0.0
            && bounds[3] > 0.0
        {
            return Some((bounds[0] + bounds[2] * 0.5, bounds[1] + bounds[3] * 0.5));
        }
    }
    None
}

pub(super) fn click_events(x: f32, y: f32) -> [InputEvent; 3] {
    [
        InputEvent::PointerMove { x, y, modifiers: 0 },
        InputEvent::PointerDown {
            x,
            y,
            button: 1,
            click_count: 1,
            modifiers: 0,
        },
        InputEvent::PointerUp {
            x,
            y,
            button: 1,
            modifiers: 0,
        },
    ]
}

pub(super) fn assert_has_title(commands: &[PlatformCmd], expected: &str) {
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, PlatformCmd::SetTitle { title } if title == expected)),
        "expected SetTitle({expected:?}) in {commands:?}"
    );
}

pub(super) struct TempDirGuard(pub(super) PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn make_unique_temp_dir(prefix: &str) -> TempDirGuard {
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "cuju_abi_{prefix}_{}_{nanoseconds}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).expect("create temp test directory");
    TempDirGuard(directory)
}

/// Writes a minimal zero-dependency Clever package matching the Cuju ABI
/// so DSO hot-reload and sibling trap-recovery unit tests compile in <0.5s
/// instead of recompiling the full multi-megabyte Gallery C bundle.
pub(super) fn write_abi_fixture_pkg(directory: &std::path::Path, title_prefix: &str) -> PathBuf {
    let source_directory = directory.join("src");
    fs::create_dir_all(&source_directory).expect("create fixture src dir");
    fs::write(
        directory.join("clever.toml"),
        "[package]\nname = \"cuju.abi_fixture\"\n",
    )
    .expect("write fixture clever.toml");

    let source = format!(
        r#"package cuju.abi_fixture

const PROTOCOL_VERSION: U32 = 1u32
const SCENE_MAGIC: U32 = 0x554A_5543u32
const SCENE_VERSION: U32 = 1u32
const STATE_MAGIC: U32 = 0x4142_4946u32
const FRAME_DELAY_NONE: U64 = 0xFFFF_FFFF_FFFF_FFFFu64
const FLAG_HAS_FRAME_CHANGES: U32 = 1u32
const OP_INPUT_POINTER_DOWN: U8 = 2u8
const OP_CMD_SET_TITLE: U8 = 2u8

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

data FixtureState(
  val frameCounter: U32,
  val clickCount: U32
)

fun readState(bytes: &Slice<U8>): FixtureState? {{
  if (bytes.len != 12u64) {{
    return null
  }}
  if (bytes.loadLe32(0u64) != STATE_MAGIC) {{
    return null
  }}
  Some(FixtureState(frameCounter = bytes.loadLe32(4u64), clickCount = bytes.loadLe32(8u64)))
}}

fun writeState(st: &FixtureState, out: &mut Buf<U8>) {{
  out.clear()
  out.pushLe32(STATE_MAGIC)
  out.pushLe32(st.frameCounter)
  out.pushLe32(st.clickCount)
}}

fun emitEmptyScene(out: &mut Buf<U8>) {{
  out.pushLe32(SCENE_MAGIC)
  out.pushLe32(SCENE_VERSION)
  for (_ in 0u64 until 14u64) {{
    out.pushLe32(0u32)
  }}
}}

fun emitTitle(out: &mut Buf<U8>, clickCount: U32) {{
  val title = "{title_prefix} (clicks=$clickCount)"
  val utf8 = title.utf8
  val utf8Len = utf8.len.truncU32()
  out.push(OP_CMD_SET_TITLE)
  out.push(0u8)
  out.pushLe32(4u32 + utf8Len)
  out.pushLe32(utf8Len)
  out.append(utf8)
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
  writeState(FixtureState(frameCounter = 0u32, clickCount = 0u32), stateOut)
  0u32
}}

export fun cuju_step(
  stateIn: &Slice<U8>,
  eventsIn: &Slice<U8>,
  renderMode: U32,
  outHeader: &mut FrameHeader,
  stateOut: &mut Buf<U8>,
  outSceneBytes: &mut Buf<U8>,
  outPaintSinkBytes: &mut Buf<U8>,
  outPlatformCmds: &mut Buf<U8>,
  outA11yBytes: &mut Buf<U8>
): U32 {{
  if (renderMode > 2u32) {{
    val trap: U32? = null
    val _ = trap!!
  }}
  val parsed = readState(stateIn)
  if (parsed == null) {{
    return 1u32
  }}
  var st = parsed
  var pos: U64 = 0u64
  while (pos + 6u64 <= eventsIn.len) decreases (eventsIn.len - pos) {{
    val op = eventsIn[pos]
    val payloadLen = eventsIn.loadLe32(pos + 2u64).toU64()
    val payloadPos = pos + 6u64
    if (payloadPos + payloadLen > eventsIn.len) {{
      break
    }}
    if (op == OP_INPUT_POINTER_DOWN) {{
      st = st.copy(clickCount = st.clickCount +% 1u32)
    }}
    pos = payloadPos + payloadLen
  }}

  val nextFrame = st.frameCounter + 1u32
  st = st.copy(frameCounter = nextFrame)

  outSceneBytes.clear()
  outPaintSinkBytes.clear()
  outPlatformCmds.clear()
  outA11yBytes.clear()

  if (renderMode == 0u32) {{
    emitEmptyScene(outSceneBytes)
  }}
  emitTitle(outPlatformCmds, st.clickCount)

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
    fs::write(&entry, source).expect("write fixture src/main.clvr");
    entry
}

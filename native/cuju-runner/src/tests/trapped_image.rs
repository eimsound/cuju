//! An image whose decoded answer comes in a frame that traps.

use std::fs;
use std::path::{Path, PathBuf};

use cuju_abi::CleverApp;
use cuju_platform::{KeyModifiers, Platform, RenderMode, SurfaceSize, WindowConfig};
use cuju_testing::imaging::write_png;
use cuju_testing::{HeadlessPlatform, SoftwareRenderer};

use crate::host::{AppHost, AppHostOptions};
use crate::hot_reload::{HotReloader, HotReloaderConfig};
use crate::services_bridge::ServicesBridge;
use crate::tests::support::make_temp_dir;

const KEY_TRAP: u32 = 0xDEAD;

/// An app that loads one image, shows its status in the window title and traps on `KEY_TRAP`.
fn write_image_app(directory: &Path) -> PathBuf {
    let cuju_repository = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("cuju repo root");
    let toml = format!(
        "[package]\nname = \"image_app\"\n\n[deps]\ncuju = {{ path = \"{}\" }}\n",
        cuju_repository.display()
    );
    fs::write(directory.join("clever.toml"), toml).expect("write clever.toml");

    let png_path = directory.join("dot.png");
    write_png(&png_path, 1, 1, &[255, 0, 0, 255]).expect("write PNG");
    let png_hexadecimal: String = fs::read(&png_path)
        .expect("read PNG")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();

    let source = r#"package image_app

import cuju.core.*
import cuju.headless.*
import cuju.basic.*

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

export fun cuju_abi_version(): U32 = CUJU_PROTOCOL_VERSION
export fun cuju_add(a: U32, b: U32): U32 = a + b
export fun cuju_bytes_empty(): Bytes = Bytes()

private fun trapKeyPressed(input: &Bytes): Bool {
  var off = 0u64
  while (off < input.len) decreases (input.len - off) {
    val dec = decodeInputEvent(input, off) ?: return false
    if (dec.nextOffset <= off) { return false }
    off = dec.nextOffset
    val ev = dec.event.share()
    when (ev) {
      is InputEvent.KeyDown -> {
        if (ev.keyCode == KEY_TRAPu32) { return true }
      }
      else -> {}
    }
  }
  false
}

export fun cuju_init(
  widthPx: U32,
  heightPx: U32,
  scaleBits: U32,
  darkMode: U32,
  stateOut: &mut Buf<U8>
): U32 {
  val rt = uiRuntimeNew(widthPx, heightPx, bitsToF32(scaleBits), ThemeMode.Light)
  stateOut.clear()
  encodeUiRuntime(stateOut, rt, sameHost = true)
  0u32
}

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
): U32 {
  val state = stateIn.sub(0u64, stateIn.len).toBuf()
  val input = inputBytes.sub(0u64, inputBytes.len).toBuf()
  var rt = decodeUiRuntime(state, 0u64) ?: return 1u32
  if (trapKeyPressed(input)) {
    val trap: U32? = null
    val _ = trap!!
  }
  var status = ImageStatus.Loading
  val res = uiStepFast(
    rt,
    input,
    renderMode,
    outSceneBytes,
    outPaintSinkBytes,
    outPlatformCmds,
    outA11yBytes
  ) {
    val dot = loadImage("dot") { x"PNG_HEX" }
    image("dot", dot, 10.0f32, 10.0f32, ImageFit.Fill)
    status = dot.status
  }
  val title = when (status) {
    ImageStatus.Loading -> b"loading"
    ImageStatus.Ready -> b"ready"
    ImageStatus.Failed -> b"failed"
  }
  encodePlatformCmd(outPlatformCmds, PlatformCmd.SetTitle(title))
  val h = res.header
  outHeader = FrameHeader(
    frameId = h.frameId,
    nextFrameDelayMs = h.nextFrameDelayMs,
    protocolVersion = h.protocolVersion,
    renderMode = h.renderMode,
    flags = h.flags,
    clearColorRgba8 = h.clearColorRgba8,
    clipCount = h.clipCount,
    quadCount = h.quadCount,
    shadowCount = h.shadowCount,
    underlineCount = h.underlineCount,
    monoSpriteCount = h.monoSpriteCount,
    polySpriteCount = h.polySpriteCount,
    layerCount = h.layerCount,
    pathFillCount = h.pathFillCount
  )
  stateOut.clear()
  encodeUiRuntime(stateOut, rt, sameHost = true)
  0u32
}

export fun cuju_save_state(stateIn: &Slice<U8>, out: &mut Buf<U8>): U32 {
  out.clear()
  out.append(stateIn)
  0u32
}

export fun cuju_load_state(stateData: &Slice<U8>, stateOut: &mut Buf<U8>): U32 {
  stateOut.clear()
  stateOut.append(stateData)
  0u32
}
"#
    .replace("KEY_TRAP", &KEY_TRAP.to_string())
    .replace("PNG_HEX", &png_hexadecimal);

    let source_directory = directory.join("src");
    fs::create_dir_all(&source_directory).expect("create src dir");
    let entry = source_directory.join("main.clvr");
    fs::write(&entry, source).expect("write main.clvr");
    entry
}

#[test]
fn an_image_decoded_in_a_frame_that_traps_still_becomes_ready() {
    let temporary = make_temp_dir("trapped_image");
    let entry = write_image_app(&temporary.0);
    let reloader = HotReloader::new(HotReloaderConfig::new(entry, vec![temporary.0.clone()]))
        .expect("HotReloader");
    let (_, shared_library_path) = reloader.compile_next_generation().expect("compile .so");

    let app = CleverApp::new_dynamic(&shared_library_path, 320, 240, 1.0, false).expect("load .so");
    let platform = HeadlessPlatform::new();
    let services = ServicesBridge::new_headless(Some(platform.waker()));
    let window_config = WindowConfig {
        size: SurfaceSize {
            width: 320,
            height: 240,
        },
        ..WindowConfig::default()
    };
    let options = AppHostOptions {
        base_render_mode: RenderMode::GpuScene,
        offscreen_render: true,
        ..AppHostOptions::default()
    };
    let renderer = SoftwareRenderer::default();
    let mut host = AppHost::new(platform, &window_config, app, renderer, services, options)
        .expect("AppHost::new");
    let window_id = host.window_id();

    host.request_frame();
    while host.last_title() != "loading" {
        host.pump_headless_frame().expect("first frame");
    }
    let waiting = host.last_good_state();

    // The decoded image and the key reach the app in the same frame.
    let press_trap_key = |host: &mut AppHost<HeadlessPlatform, SoftwareRenderer>| {
        host.platform_mut()
            .inject_key_down(window_id, KEY_TRAP, KeyModifiers::empty(), false)
            .expect("inject key");
        host.pump_headless_frame().expect("trap frame");
    };
    press_trap_key(&mut host);
    assert_eq!(host.trap_recoveries(), 1);
    assert_eq!(host.last_good_state(), waiting);
    for _ in 0..5 {
        host.pump_headless_frame().expect("idle pump");
    }
    assert_eq!(
        host.trap_recoveries(),
        1,
        "a trap must not start the next frame"
    );
    assert_eq!(host.last_good_state(), waiting);

    press_trap_key(&mut host);
    assert_eq!(host.trap_recoveries(), 2);
    assert_eq!(host.last_good_state(), waiting);

    // The frame after the good one is asked for by the host.
    host.request_frame();
    host.pump_headless_frame().expect("good frame");
    assert_eq!(host.last_title(), "loading");
    host.pump_headless_frame().expect("frame with the answer");
    assert_eq!(host.last_title(), "ready");
    assert_eq!(host.trap_recoveries(), 2);

    host.shutdown();
}

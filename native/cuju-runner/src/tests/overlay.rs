//! Error overlay and performance HUD: state, composition, and damage.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use cuju_abi::CleverApp;
use cuju_platform::{
    KeyModifiers, Platform, PlatformError, Renderer, SceneData, SurfaceSize, TextureFormat,
    TextureId, WindowConfig,
};
use cuju_testing::{HeadlessPlatform, SoftwareRenderer};

use crate::host::{AppHost, AppHostOptions};
use crate::hot_reload::{HotReloadEvent, HotReloader, HotReloaderConfig};
use crate::services_bridge::ServicesBridge;
use crate::tests::support::make_temp_dir;

#[test]
fn error_overlay_and_perf_hud_state_and_scene_composition() {
    use cuju_platform::ShortcutPlatformKind;

    use crate::overlay::{
        ErrorOverlayKind, ErrorOverlayState, KEY_CODE_F12, KEY_CODE_P, PerfHudState,
        compose_error_overlay, compose_perf_hud,
    };

    // 1. Error Overlay lifecycle: CompileFailed -> active -> Compiled -> auto-cleared.
    let mut error_state = ErrorOverlayState::new();
    assert!(!error_state.is_active());

    let mut clean_scene = SceneData::default();
    compose_error_overlay(&mut clean_scene, 400, 300, 1.0, &error_state);
    assert!(
        clean_scene.quads.is_empty(),
        "inactive ErrorOverlay must leave SceneData untouched"
    );

    error_state.on_hot_reload_event(&HotReloadEvent::CompileFailed {
        generation: 3,
        error: String::from("src/main.clvr:42:10: type mismatch\nexpected I32, got String"),
    });
    assert!(error_state.is_active());
    assert_eq!(
        error_state.active().expect("active").kind,
        ErrorOverlayKind::CompileError { generation: 3 }
    );

    let mut error_scene = SceneData::default();
    compose_error_overlay(&mut error_scene, 400, 300, 1.0, &error_state);
    assert!(
        !error_scene.quads.is_empty() && !error_scene.clips.is_empty(),
        "active ErrorOverlay must emit visible quads and a clip rect"
    );

    // Render onto SoftwareRenderer and confirm visible non-background pixels appear.
    let mut renderer = SoftwareRenderer::default();
    let size = SurfaceSize {
        width: 400,
        height: 300,
    };
    let background = [0.1, 0.1, 0.12, 1.0];
    let mut blank_pixels = vec![0u8; (size.width * size.height * 4) as usize];
    renderer
        .render_to_pixels(&SceneData::default(), size, background, &mut blank_pixels)
        .expect("render blank");
    let mut error_pixels = vec![0u8; (size.width * size.height * 4) as usize];
    renderer
        .render_to_pixels(&error_scene, size, background, &mut error_pixels)
        .expect("render error overlay");
    assert_ne!(
        blank_pixels, error_pixels,
        "ErrorOverlay must produce visibly distinct pixels"
    );

    // Runtime trap replaces compile error cleanly, and Compiled auto-clears.
    error_state.set_runtime_trap(7, "division by zero in cuju_step");
    assert_eq!(
        error_state.active().expect("trap active").kind,
        ErrorOverlayKind::RuntimeTrap { code: 7 }
    );
    error_state.on_hot_reload_event(&HotReloadEvent::Compiled {
        generation: 4,
        shared_library_path: PathBuf::from("/tmp/dummy.so"),
    });
    assert!(
        !error_state.is_active(),
        "HotReloadEvent::Compiled must auto-clear ErrorOverlay"
    );

    // 2. Perf HUD lifecycle, shortcuts, rolling metrics, and scene composition.
    assert!(PerfHudState::is_toggle_shortcut(
        KEY_CODE_F12,
        KeyModifiers::empty(),
        ShortcutPlatformKind::Linux
    ));
    assert!(PerfHudState::is_toggle_shortcut(
        KEY_CODE_P,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ShortcutPlatformKind::Linux
    ));
    assert!(!PerfHudState::is_toggle_shortcut(
        KEY_CODE_P,
        KeyModifiers::META | KeyModifiers::SHIFT,
        ShortcutPlatformKind::Linux
    ));
    assert!(PerfHudState::is_toggle_shortcut(
        KEY_CODE_P,
        KeyModifiers::META | KeyModifiers::SHIFT,
        ShortcutPlatformKind::MacOS
    ));
    assert!(!PerfHudState::is_toggle_shortcut(
        KEY_CODE_P,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ShortcutPlatformKind::MacOS
    ));

    let mut hud = PerfHudState::new(false);
    assert!(!hud.is_enabled());
    let mut hud_disabled_scene = SceneData::default();
    compose_perf_hud(&mut hud_disabled_scene, 400, 300, 1.0, &hud);
    assert!(
        hud_disabled_scene.quads.is_empty(),
        "disabled PerfHud must leave SceneData untouched"
    );

    hud.record_frame(8.0, 12, 3, 1, 0.25);
    hud.record_frame(16.0, 20, 4, 0, 0.12);
    assert_eq!(hud.frame_count, 2);
    assert!((hud.last_frame_milliseconds - 16.0).abs() < 1e-4);
    assert!((hud.peak_frame_milliseconds - 16.0).abs() < 1e-4);
    assert!(
        hud.exponential_moving_average_frame_milliseconds > 8.0
            && hud.exponential_moving_average_frame_milliseconds < 16.0
    );
    assert_eq!(
        (hud.memo_hits, hud.patch_hits, hud.full_rebuilds),
        (20, 4, 0)
    );
    assert!((hud.damage_ratio - 0.12).abs() < 1e-5);
    assert!(hud.estimated_fps() > 60.0);

    assert!(hud.toggle());
    let mut hud_scene = SceneData::default();
    compose_perf_hud(&mut hud_scene, 400, 300, 1.0, &hud);
    assert!(!hud_scene.quads.is_empty());
    let mut hud_pixels = vec![0u8; (size.width * size.height * 4) as usize];
    renderer
        .render_to_pixels(&hud_scene, size, background, &mut hud_pixels)
        .expect("render perf hud");
    assert_ne!(
        blank_pixels, hud_pixels,
        "enabled PerfHud must produce visibly distinct pixels"
    );
}

#[test]
fn error_overlay_card_is_capped_and_centered_on_large_viewport() {
    use crate::overlay::{ErrorOverlayState, compose_error_overlay};

    let mut state = ErrorOverlayState::new();
    state.set_compile_error(2, "error: mismatched types");

    let mut scene = SceneData::default();
    assert!(compose_error_overlay(&mut scene, 1280, 720, 1.0, &state));
    // quads[0] = full-viewport dark scrim; quads[1] = centered error card
    assert!(scene.quads.len() >= 2);
    let scrim = scene.quads[0].bounds;
    assert_eq!(scrim, [0.0, 0.0, 1280.0, 720.0]);

    let [card_x, card_y, card_width, card_height] = scene.quads[1].bounds;
    assert!(
        (1.0..=760.0).contains(&card_width),
        "expected error card width <= 760.0 on 1280x720, got {card_width}"
    );
    assert!(
        (1.0..=360.0).contains(&card_height),
        "expected error card height <= 360.0 on 1280x720, got {card_height}"
    );
    assert!(
        (card_width - 760.0).abs() < 1e-3,
        "expected 760.0, got {card_width}"
    );
    assert!(
        (card_height - 360.0).abs() < 1e-3,
        "expected 360.0, got {card_height}"
    );
    assert!(
        (card_x - (1280.0 - card_width) * 0.5).abs() < 1e-3,
        "card must be horizontally centered, got x={card_x}"
    );
    assert!(
        (card_y - (720.0 - card_height) * 0.5).abs() < 1e-3,
        "card must be vertically centered, got y={card_y}"
    );
}

#[test]
fn perf_hud_rolling_window_clamping_and_damage_ratio() {
    use cuju_platform::DamageRect;

    use crate::overlay::{PerfHudState, compose_perf_hud};

    let mut hud = PerfHudState::new(true);
    assert_eq!(hud.estimated_fps(), 0.0);

    // Non-finite and negative values clamp cleanly to 0.0
    hud.record_frame(f32::NAN, 1, 2, 3, f32::INFINITY);
    assert_eq!(hud.frame_count, 1);
    assert_eq!(hud.last_frame_milliseconds, 0.0);
    assert_eq!(hud.damage_ratio, 0.0);

    hud.record_frame(40.0, 5, 6, 7, 1.5);
    assert_eq!(hud.peak_frame_milliseconds, 40.0);
    assert_eq!(hud.damage_ratio, 1.0);

    // Pushing 60 samples of 8.0ms evicts the 40.0ms spike from the 60-frame rolling window
    for _ in 0..60 {
        hud.record_frame(8.0, 10, 1, 0, 0.25);
    }
    assert_eq!(hud.recent_frame_ms().len(), 60);
    assert!((hud.peak_frame_milliseconds - 8.0).abs() < 1e-5);

    // Damage ratio calculation with clamping to viewport bounds
    let mut scene = SceneData::default();
    assert_eq!(
        PerfHudState::compute_damage_ratio(&scene, 400, 200, false),
        0.0
    );
    assert_eq!(
        PerfHudState::compute_damage_ratio(&scene, 400, 200, true),
        1.0
    );
    scene.damage_rectangles.push(DamageRect {
        x: -10,
        y: 0,
        width: 210,
        height: 100,
    });
    let ratio = PerfHudState::compute_damage_ratio(&scene, 400, 200, false);
    assert!((ratio - 0.25).abs() < 1e-5, "expected 0.25, got {ratio}");

    // Composing PerfHud appends HUD damage rect when existing damage_rects is non-empty
    assert!(compose_perf_hud(&mut scene, 400, 200, f32::NAN, &hud));
    assert_eq!(scene.damage_rectangles.len(), 2);
    assert_eq!(scene.clips.len(), 1);
    assert!(scene.quads.len() > 30);
}

#[test]
fn incremental_damage_leaves_zero_ghost_pixels_when_hiding_perf_hud_or_clearing_error_overlay() {
    let temporary = make_temp_dir("overlay_damage_ghost");
    let app_directory = temporary.0.join("app");
    let source_directory = app_directory.join("src");
    fs::create_dir_all(&source_directory).expect("create app/src");

    fs::write(
        app_directory.join("clever.toml"),
        "[package]\nname = \"partial_damage_test\"\n",
    )
    .expect("write clever.toml");

    // Tiny standalone Clever app that emits a clean background with a small partial DamageRect
    // (0, 0, 16, 16) in the top-left corner on every frame — completely disjoint from both the
    // top-right PerfHud and the centered ErrorOverlay.
    let clever_source = r#"package partial_damage_test

const PROTOCOL_VERSION: U32 = 1u32
const SCENE_MAGIC: U32 = 0x554a_5543u32
const SCENE_VERSION: U32 = 1u32
const FRAME_DELAY_NONE: U64 = 0xffff_ffff_ffff_ffffu64
const FLAG_HAS_FRAME_CHANGES: U32 = 1u32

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

export fun cuju_abi_version(): U32 = 1u32
export fun cuju_add(a: U32, b: U32): U32 = a + b
export fun cuju_bytes_empty(): Bytes = Bytes()

export fun cuju_init(
  widthPx: U32,
  heightPx: U32,
  scaleBits: U32,
  darkMode: U32,
  stateOut: &mut Buf<U8>
): U32 {
  val _ = widthPx + heightPx + scaleBits + darkMode
  stateOut.pushLe32(0u32)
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
  val _ = inputBytes.len
  val prev = if (stateIn.len >= 4u64) { stateIn.loadLe32(0u64) } else { 0u32 }
  val next = prev +% 1u32

  outSceneBytes.clear()
  outPaintSinkBytes.clear()
  outPlatformCmds.clear()
  outA11yBytes.clear()

  // Emit CJSC scene with 0 primitives and 1 tiny top-left DamageRect (0, 0, 16, 16)
  outSceneBytes.pushLe32(SCENE_MAGIC)
  outSceneBytes.pushLe32(SCENE_VERSION)
  for (_ in 0u64 until 9u64) {
    outSceneBytes.pushLe32(0u32)
  }
  outSceneBytes.pushLe32(1u32) // damage_rects count = 1
  for (_ in 0u64 until 4u64) {
    outSceneBytes.pushLe32(0u32)
  }
  outSceneBytes.pushLe32(0u32)  // x = 0
  outSceneBytes.pushLe32(0u32)  // y = 0
  outSceneBytes.pushLe32(16u32) // width = 16
  outSceneBytes.pushLe32(16u32) // height = 16

  outHeader = FrameHeader(
    frameId = next.toU64(),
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

  stateOut.pushLe32(next)
  0u32
}

export fun cuju_save_state(stateIn: &Slice<U8>, out: &mut Buf<U8>): U32 {
  out.append(stateIn)
  0u32
}

export fun cuju_load_state(stateData: &Slice<U8>, stateOut: &mut Buf<U8>): U32 {
  stateOut.append(stateData)
  0u32
}
"#;

    let entry = source_directory.join("main.clvr");
    fs::write(&entry, clever_source).expect("write partial_damage_test main.clvr");

    let reloader =
        HotReloader::new(HotReloaderConfig::new(entry, vec![app_directory])).expect("HotReloader");
    let (_generation_zero, shared_library_path) =
        reloader.compile_next_generation().expect("compile .so");

    struct InspectingSoftwareRenderer {
        inner: Arc<Mutex<SoftwareRenderer>>,
        damage_counts: Arc<Mutex<Vec<usize>>>,
    }

    impl Renderer for InspectingSoftwareRenderer {
        fn max_texture_size(&self) -> u32 {
            self.inner.lock().unwrap().max_texture_size()
        }
        fn resize(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
            self.inner.lock().unwrap().resize(size)
        }
        fn render(&mut self, scene: &SceneData, clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
            self.damage_counts
                .lock()
                .unwrap()
                .push(scene.damage_rectangles.len());
            self.inner.lock().unwrap().render(scene, clear_rgba)
        }
        fn render_to_pixels(
            &mut self,
            scene: &SceneData,
            size: SurfaceSize,
            clear_rgba: [f32; 4],
            output_rgba_premultiplied: &mut [u8],
        ) -> Result<(), PlatformError> {
            self.inner.lock().unwrap().render_to_pixels(
                scene,
                size,
                clear_rgba,
                output_rgba_premultiplied,
            )
        }
        fn create_texture(
            &mut self,
            size: SurfaceSize,
            format: TextureFormat,
            mipmapped: bool,
        ) -> Result<TextureId, PlatformError> {
            self.inner
                .lock()
                .unwrap()
                .create_texture(size, format, mipmapped)
        }
        fn update_texture(
            &mut self,
            texture: TextureId,
            x: u32,
            y: u32,
            width: u32,
            height: u32,
            pixels: &[u8],
        ) -> Result<(), PlatformError> {
            self.inner
                .lock()
                .unwrap()
                .update_texture(texture, x, y, width, height, pixels)
        }
        fn destroy_texture(&mut self, texture: TextureId) -> Result<(), PlatformError> {
            self.inner.lock().unwrap().destroy_texture(texture)
        }
    }

    let (width, height) = (360u32, 240u32);
    let mut software_renderer = SoftwareRenderer::default();
    software_renderer
        .resize(SurfaceSize { width, height })
        .expect("resize sw");
    let software_shared = Arc::new(Mutex::new(software_renderer));
    let damage_counts = Arc::new(Mutex::new(Vec::new()));
    let renderer = InspectingSoftwareRenderer {
        inner: Arc::clone(&software_shared),
        damage_counts: Arc::clone(&damage_counts),
    };

    let app =
        CleverApp::new_dynamic(&shared_library_path, width, height, 1.0, false).expect("load .so");
    let platform = HeadlessPlatform::new();
    let services = ServicesBridge::new_headless(Some(platform.waker()));
    let window_config = WindowConfig {
        title: String::from("DamageGhostTest"),
        size: SurfaceSize { width, height },
        ..WindowConfig::default()
    };
    let options = AppHostOptions {
        offscreen_render: false, // Exercise incremental `Renderer::render()` with `damage_rects`!
        ..AppHostOptions::default()
    };

    let mut host = AppHost::new(platform, &window_config, app, renderer, services, options)
        .expect("AppHost::new");

    // Frame 1: baseline render
    host.request_frame();
    host.pump_headless_frame().expect("frame 1");
    let baseline_pixels = software_shared
        .lock()
        .unwrap()
        .capture_frame()
        .expect("baseline");

    // Frame 2: steady-state incremental partial render
    host.request_frame();
    host.pump_headless_frame().expect("frame 2");
    assert_eq!(
        *damage_counts.lock().unwrap().last().unwrap(),
        1,
        "steady-state frame must preserve partial damage_rects"
    );
    assert_eq!(
        software_shared.lock().unwrap().capture_frame().unwrap(),
        baseline_pixels
    );

    // Frame 3: toggle PerfHud ON -> visibly modifies top-right pixels
    assert!(host.toggle_perf_hud());
    host.pump_headless_frame().expect("frame 3 hud on");
    let hud_on_pixels = software_shared
        .lock()
        .unwrap()
        .capture_frame()
        .expect("hud on");
    assert_ne!(
        hud_on_pixels, baseline_pixels,
        "PerfHud must visibly change framebuffer pixels"
    );

    // Frame 4: hide PerfHud via set_perf_hud_enabled(false) -> MUST clear damage_rects and
    // repaint full frame so ZERO PerfHud ghost pixels remain despite app emitting partial damage!
    host.set_perf_hud_enabled(false);
    host.pump_headless_frame().expect("frame 4 hud off");
    assert_eq!(
        *damage_counts.lock().unwrap().last().unwrap(),
        0,
        "hiding PerfHud must clear damage_rects for full-frame repaint"
    );
    let hud_off_pixels = software_shared
        .lock()
        .unwrap()
        .capture_frame()
        .expect("hud off");
    assert_eq!(
        hud_off_pixels, baseline_pixels,
        "hiding PerfHud must leave ZERO ghost pixels in incremental framebuffer"
    );

    // Frame 5: flag must be reset so subsequent steady-state frames resume incremental damage
    host.request_frame();
    host.pump_headless_frame().expect("frame 5 steady");
    assert_eq!(
        *damage_counts.lock().unwrap().last().unwrap(),
        1,
        "force_full_damage_next_frame must reset after repaint"
    );

    // Frame 6: activate ErrorOverlay via CompileFailed -> visibly paints scrim + error card
    host.on_hot_reload_event(HotReloadEvent::CompileFailed {
        generation: 1,
        error: String::from("broken syntax"),
    });
    let error_on_pixels = software_shared
        .lock()
        .unwrap()
        .capture_frame()
        .expect("err on");
    assert_ne!(
        error_on_pixels, baseline_pixels,
        "ErrorOverlay must visibly change framebuffer pixels"
    );

    // Frame 7: clear ErrorOverlay -> MUST clear damage_rects and repaint full frame so ZERO
    // ErrorOverlay ghost pixels remain!
    host.clear_error_overlay();
    host.pump_headless_frame().expect("frame 7 err cleared");
    assert_eq!(
        *damage_counts.lock().unwrap().last().unwrap(),
        0,
        "clearing ErrorOverlay must clear damage_rects for full-frame repaint"
    );
    let error_off_pixels = software_shared
        .lock()
        .unwrap()
        .capture_frame()
        .expect("err off");
    assert_eq!(
        error_off_pixels, baseline_pixels,
        "clearing ErrorOverlay must leave ZERO ghost pixels in incremental framebuffer"
    );

    host.shutdown();
}

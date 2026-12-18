//! Unified `HostEngine` state machine, `AppHost` push-driven loop, retained-update `renderMode`
//! boundary flags, `PlatformCmd` execution, and Wayland/Headless runners.

mod app_host;
mod async_inbox;
mod commands;
mod engine;
mod error;
mod events;
mod frame;
pub(crate) mod run;
mod trapped_answers;
mod waker;
mod window;

pub use app_host::AppHost;
pub use commands::{
    PlatformCmdState, PopupCloseBridge, decode_popup_request, execute_platform_cmds_shared,
};
pub use engine::{
    HostAsyncInbox, HostAsyncMessage, HostEngine, HostEngineConfig, SceneStepOutput,
    ShutdownResources,
};
pub use error::RunnerError;
pub use events::{EventDispatchTarget, HostEventBridge};
#[cfg(target_os = "android")]
pub use run::run_android;
#[cfg(target_os = "ios")]
pub use run::run_ios;
#[cfg(target_os = "macos")]
pub use run::run_macos;
#[cfg(target_os = "linux")]
pub use run::run_wayland;
#[cfg(target_os = "windows")]
pub use run::run_windows;
pub use run::{HeadlessRunResult, run_headless, run_native};
pub use waker::{AutoQuitGuard, RewakeOnDrainWaker};
pub use window::{CSD_RESIZE_CORNER_PX, CSD_RESIZE_EDGE_PX, HostWindow, classify_csd_frame_hit};

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use cuju_abi::CleverApp;
#[cfg(target_os = "ios")]
use cuju_ios::IosMetalRenderer;
#[cfg(target_os = "macos")]
use cuju_macos::MetalRenderer;
use cuju_platform::{
    DecodedImage, FrameHeader, FrameHit, GlyphAtlas, InputEvent, Platform, PlatformError,
    PlatformPopup, PlatformWaker, RenderMode, Renderer, SurfaceHandle, SurfaceSize,
    SystemAppearance, TextureId, TitleBarStyle, WindowState,
};
#[cfg(target_os = "linux")]
use cuju_services::PortalChange;
#[cfg(any(target_os = "linux", target_os = "android"))]
use cuju_vulkan::VulkanRenderer;
#[cfg(target_os = "windows")]
use cuju_windows::D3D11Renderer;

use crate::host::trapped_answers::TrappedAnswers;
use crate::services_bridge::ServicesBridge;

pub use cuju_platform::{
    RENDER_FLAG_DISABLE_MEMO, RENDER_FLAG_DISABLE_PATCH, RENDER_FLAG_FORCE_FULL_REBUILD,
    RENDER_MODE_MASK,
};

/// Compact content fingerprint of a serialized GPU scene plus clear color and viewport size.
/// Used alongside exact scene-byte comparison to skip redundant glyph resolution, Vulkan
/// rendering, and presentation on visually unchanged frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneFingerprint {
    size: SurfaceSize,
    clear_bits: [u32; 4],
    bytes_length: usize,
    hash_low: u64,
    hash_high: u64,
}

impl SceneFingerprint {
    #[inline]
    fn mix64(hash: u64, value: u64) -> u64 {
        let mixed = (hash ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let avalanche = (mixed ^ (mixed >> 32)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        avalanche ^ (avalanche >> 31)
    }

    #[inline]
    fn finalize64(mut value: u64) -> u64 {
        value ^= value >> 30;
        value = value.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value ^= value >> 27;
        value = value.wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    /// Computes a length + 128-bit downward-avalanche finalized fingerprint for `scene_bytes`.
    #[must_use]
    pub fn new(scene_bytes: &[u8], clear_rgba: [f32; 4], size: SurfaceSize) -> Self {
        let length_u64 = scene_bytes.len() as u64;
        let mut hash_primary: u64 = 0xcbf2_9ce4_8422_2325 ^ length_u64;
        let mut hash_secondary: u64 = 0x9e37_79b9_7f4a_7c15 ^ length_u64.rotate_left(29);
        let (chunks, remainder) = scene_bytes.as_chunks::<8>();
        for &chunk in chunks {
            let word = u64::from_le_bytes(chunk);
            hash_primary = Self::mix64(hash_primary, word);
            hash_secondary = Self::mix64(
                hash_secondary ^ word.rotate_left(17),
                word.wrapping_add(0x517c_c1b7_2722_0a95),
            );
        }
        if !remainder.is_empty() {
            let mut tail = [0u8; 8];
            tail[..remainder.len()].copy_from_slice(remainder);
            let word = u64::from_le_bytes(tail);
            hash_primary = Self::mix64(
                hash_primary,
                word ^ (remainder.len() as u64).rotate_left(56),
            );
            hash_secondary = Self::mix64(
                hash_secondary,
                word.rotate_left(13) ^ (remainder.len() as u64),
            );
        }
        Self {
            size,
            clear_bits: clear_rgba.map(f32::to_bits),
            bytes_length: scene_bytes.len(),
            hash_low: Self::finalize64(hash_primary ^ hash_secondary.rotate_left(32)),
            hash_high: Self::finalize64(hash_secondary ^ hash_primary.rotate_left(19)),
        }
    }
}

/// Reads `SceneHeader::damage_rect_count` (offset 44..48) without allocating or decoding the scene.
#[must_use]
pub fn scene_bytes_damage_count(scene_bytes: &[u8]) -> Option<u32> {
    let bytes: [u8; 4] = scene_bytes.get(44..48)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

/// Pushes `event` into `pending`, coalescing consecutive `PointerMove` or `Resize` events in place
/// so high-polling mice and rapid compositor configure bursts never queue redundant work.
pub fn push_coalesced_input_event(pending: &mut Vec<InputEvent>, event: InputEvent) {
    match (&event, pending.last_mut()) {
        (InputEvent::PointerMove { .. }, Some(last @ InputEvent::PointerMove { .. }))
        | (InputEvent::Resize { .. }, Some(last @ InputEvent::Resize { .. })) => {
            *last = event;
        }
        _ => pending.push(event),
    }
}

/// Maximum consecutive [`PlatformError::SurfaceLost`] recovery attempts before failing cleanly.
pub const MAX_SURFACE_LOST_RETRIES: u32 = 3;

/// Platform-level operations that require `&mut Platform` (deferred outside `WindowEvents::on_event`).
pub enum DeferredPlatformOp {
    SetClipboard(String),
    RequestClipboard,
    Quit,
}

pub type RendererFactory<R> =
    Box<dyn FnMut(SurfaceHandle, SurfaceSize) -> Result<R, PlatformError>>;

/// Returns `appearance` with `forced_dark` overriding the dark bit when set.
#[must_use]
pub fn with_forced_dark(
    appearance: SystemAppearance,
    forced_dark: Option<bool>,
) -> SystemAppearance {
    SystemAppearance {
        dark: forced_dark.unwrap_or(appearance.dark),
        ..appearance
    }
}

/// Converts optional minimum width/height into a [`SurfaceSize`], defaulting an unset axis to `1`.
#[must_use]
pub fn min_window_size(min_width: Option<u32>, min_height: Option<u32>) -> Option<SurfaceSize> {
    match (min_width, min_height) {
        (Some(width), Some(height)) => Some(SurfaceSize { width, height }),
        (Some(width), None) => Some(SurfaceSize { width, height: 1 }),
        (None, Some(height)) => Some(SurfaceSize { width: 1, height }),
        (None, None) => None,
    }
}

/// Logical size times scale, rounded and clamped to at least one physical pixel per axis.
#[must_use]
pub fn physical_surface_size(width: u32, height: u32, scale: f32) -> SurfaceSize {
    SurfaceSize {
        width: ((width as f32) * scale).round().max(1.0) as u32,
        height: ((height as f32) * scale).round().max(1.0) as u32,
    }
}

/// Builds a lazy [`VulkanRenderer`] factory for Wayland surfaces (falling back to headless Vulkan
/// for headless surface handles).
///
/// Safety invariant for callers: the owning host MUST drop the created [`VulkanRenderer`] strictly
/// before dropping the `WaylandWindow` and `WaylandPlatform` (guaranteed by [`HostEngine`] and
/// [`ShutdownResources`]).
#[cfg(target_os = "linux")]
pub fn wayland_renderer_factory() -> RendererFactory<VulkanRenderer> {
    Box::new(|handle, size| match handle {
        SurfaceHandle::Wayland { display, surface } => {
            if display.is_null() || surface.is_null() {
                return Err(PlatformError::SurfaceLost(String::from(
                    "Wayland surface pointers are null",
                )));
            }
            // Safety: `HostEngine` drops `VulkanRenderer` before `WaylandWindow` and
            // `WaylandPlatform`, keeping both Wayland pointers valid for the renderer's lifetime.
            unsafe { VulkanRenderer::new_wayland(display, surface, size) }
        }
        SurfaceHandle::Headless { .. } => VulkanRenderer::new_headless(),
        other => Err(PlatformError::Unsupported(format!(
            "Wayland renderer factory does not support surface handle {other:?}"
        ))),
    })
}

/// Builds a lazy [`D3D11Renderer`] factory for Win32 `HWND` surfaces (falling back to offscreen
/// Direct3D 11 for headless surface handles).
///
/// Safety invariant for callers: the owning host MUST drop the created [`D3D11Renderer`] strictly
/// before dropping the `Win32Window` and `WindowsPlatform` (guaranteed by [`HostEngine`] and
/// [`ShutdownResources`]).
#[cfg(target_os = "windows")]
pub fn windows_renderer_factory() -> RendererFactory<D3D11Renderer> {
    Box::new(|handle, size| match handle {
        SurfaceHandle::Win32 { window_handle, .. } => {
            if window_handle.is_null() {
                return Err(PlatformError::SurfaceLost(String::from(
                    "Win32 HWND pointer is null",
                )));
            }
            // Safety: `HostEngine` drops `D3D11Renderer` before `Win32Window` and
            // `WindowsPlatform`, keeping `HWND` valid for the renderer's lifetime.
            unsafe { D3D11Renderer::new_hwnd(window_handle, size) }
        }
        SurfaceHandle::Headless { .. } => D3D11Renderer::new_offscreen(),
        other => Err(PlatformError::Unsupported(format!(
            "Windows renderer factory does not support surface handle {other:?}"
        ))),
    })
}

/// Builds a lazy [`MetalRenderer`] factory for macOS AppKit `CAMetalLayer*` surfaces (falling back
/// to offscreen Metal for headless surface handles).
///
/// Safety invariant for callers: the owning host MUST drop the created [`MetalRenderer`] strictly
/// before dropping the `MacWindow` and `MacPlatform` (guaranteed by [`HostEngine`] and
/// [`ShutdownResources`]).
#[cfg(target_os = "macos")]
pub fn macos_renderer_factory() -> RendererFactory<MetalRenderer> {
    Box::new(|handle, size| match handle {
        SurfaceHandle::AppKit { metal_layer, .. } => {
            if metal_layer.is_null() {
                return Err(PlatformError::SurfaceLost(String::from(
                    "macOS CAMetalLayer pointer is null",
                )));
            }
            // Safety: `HostEngine` drops `MetalRenderer` before `MacWindow` and `MacPlatform`,
            // and `MetalRenderer::new_layer` retains the `CAMetalLayer`.
            unsafe { MetalRenderer::new_layer(metal_layer, size) }
        }
        SurfaceHandle::Headless { .. } => MetalRenderer::new_offscreen(),
        other => Err(PlatformError::Unsupported(format!(
            "macOS renderer factory does not support surface handle {other:?}"
        ))),
    })
}

/// Builds a lazy [`VulkanRenderer`] factory for Android `ANativeWindow*` surfaces (falling back to
/// headless Vulkan for headless surface handles).
///
/// Safety invariant for callers: the owning host MUST drop the created [`VulkanRenderer`]
/// synchronously on [`WindowEvent::RendererReset`] (before `ANativeWindow_release`) and strictly
/// before dropping the `AndroidWindow` and `AndroidPlatform` (guaranteed by [`HostEngine`] and
/// [`ShutdownResources`]).
#[cfg(target_os = "android")]
pub fn android_renderer_factory() -> RendererFactory<VulkanRenderer> {
    Box::new(|handle, size| match handle {
        SurfaceHandle::AndroidNativeWindow { native_window } => {
            if native_window.is_null() {
                return Err(PlatformError::SurfaceLost(String::from(
                    "Android ANativeWindow pointer is null",
                )));
            }
            // Safety: `HostEngine` drops `VulkanRenderer` synchronously on
            // `WindowEvent::RendererReset` (before `on_surface_destroyed` releases
            // `ANativeWindow*`) and strictly before dropping `AndroidWindow` and
            // `AndroidPlatform`.
            unsafe { VulkanRenderer::new_for_surface_handle(handle, size) }
        }
        SurfaceHandle::Headless { .. } => VulkanRenderer::new_headless(),
        other => Err(PlatformError::Unsupported(format!(
            "Android renderer factory does not support surface handle {other:?}"
        ))),
    })
}

/// Builds a lazy [`IosMetalRenderer`] factory for iOS UIKit `CAMetalLayer*` surfaces (falling back
/// to offscreen Metal for headless surface handles).
///
/// Safety invariant for callers: the owning host MUST drop the created [`IosMetalRenderer`]
/// strictly before dropping the `IosWindow` and `IosPlatform` (guaranteed by [`HostEngine`] and
/// [`ShutdownResources`]).
#[cfg(target_os = "ios")]
pub fn ios_renderer_factory() -> RendererFactory<IosMetalRenderer> {
    Box::new(|handle, size| match handle {
        SurfaceHandle::UiKit { metal_layer, .. } => {
            if metal_layer.is_null() {
                return Err(PlatformError::SurfaceLost(String::from(
                    "iOS CAMetalLayer pointer is null",
                )));
            }
            // Safety: `HostEngine` drops `IosMetalRenderer` before `IosWindow` and `IosPlatform`,
            // `metal_layer` is a live `CAMetalLayer*` verified non-null above, and
            // `IosMetalRenderer::new_layer` retains the `CAMetalLayer`.
            let transparent = unsafe { IosMetalRenderer::layer_is_transparent(metal_layer) };
            unsafe { IosMetalRenderer::new_layer(metal_layer, size, transparent) }
        }
        SurfaceHandle::Headless { .. } => IosMetalRenderer::new_offscreen(),
        other => Err(PlatformError::Unsupported(format!(
            "iOS renderer factory does not support surface handle {other:?}"
        ))),
    })
}

/// Connects native platform services (portal/appearance, accessibility, typography, imaging, and
/// effects). On Linux, XDG Portal setting changes post into `inbox_for_portal` once initialized,
/// with `dark_override` winning over desktop dark-mode changes. On non-Linux targets, appearance
/// changes arrive directly as [`WindowEvent::Appearance`] events from the native window shell.
///
/// When `storage_directory` is `Some(directory)`, persistent [`cuju_services::FileKvStorage`] is
/// opened under `<directory>/<app_id>/kv.bin` on all platforms (required for persistence on Android
/// using `Context.getFilesDir()`).
pub fn connect_desktop_services(
    app_id: &str,
    title: &str,
    dark_override: Option<bool>,
    storage_directory: Option<&Path>,
    waker: Arc<dyn PlatformWaker>,
    inbox_for_portal: Arc<Mutex<Option<HostAsyncInbox>>>,
) -> ServicesBridge {
    #[cfg(target_os = "linux")]
    {
        ServicesBridge::new_desktop_with_storage(
            app_id,
            title,
            storage_directory,
            waker,
            move |change| {
                if let Ok(guard) = inbox_for_portal.lock()
                    && let Some(ref inbox) = *guard
                    && let Ok(mut queue) = inbox.lock()
                {
                    queue.push_back(match change {
                        PortalChange::Appearance(appearance) => {
                            HostAsyncMessage::AppearanceChanged(with_forced_dark(
                                appearance,
                                dark_override,
                            ))
                        }
                        PortalChange::Fonts => HostAsyncMessage::DesktopFontsChanged,
                    });
                }
            },
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (dark_override, inbox_for_portal);
        ServicesBridge::new_native_with_storage(app_id, title, storage_directory, waker)
    }
}

/// Closes deferred popups and runs [`DeferredPlatformOp`]s against `platform` strictly outside any
/// `RefCell` borrow of [`HostEngine`], returning any resulting [`InputEvent::ClipboardData`] events
/// to enqueue back into the engine.
pub fn execute_deferred_platform_ops<P: Platform>(
    platform: &mut P,
    popups_to_close: Vec<Box<dyn PlatformPopup>>,
    operations: Vec<DeferredPlatformOp>,
    log_prefix: &str,
) -> Vec<InputEvent> {
    // Close and drop popups strictly after releasing `RefMut` so synchronous popup close
    // callbacks can never trigger re-entrant `BorrowMutError`.
    for mut popup in popups_to_close {
        popup.close();
        drop(popup);
    }

    let mut clipboard_inputs = Vec::new();
    for operation in operations {
        match operation {
            DeferredPlatformOp::SetClipboard(text) => {
                if let Some(clipboard) = platform.clipboard()
                    && let Err(error) = clipboard.set_text(&text)
                {
                    eprintln!("{log_prefix}: clipboard set_text failed: {error}");
                }
            }
            DeferredPlatformOp::RequestClipboard => {
                let text = if let Some(clipboard) = platform.clipboard() {
                    match clipboard.get_text() {
                        Ok(Some(clipboard_text)) => clipboard_text,
                        Ok(None) => String::new(),
                        Err(error) => {
                            eprintln!("{log_prefix}: clipboard get_text failed: {error}");
                            String::new()
                        }
                    }
                } else {
                    String::new()
                };
                clipboard_inputs.push(InputEvent::ClipboardData { text });
            }
            DeferredPlatformOp::Quit => {
                platform.quit();
            }
        }
    }
    clipboard_inputs
}

/// Lazily constructs a renderer once the window has a non-zero surface size.
pub fn ensure_renderer_for<W: HostWindow, R: Renderer>(
    renderer: &mut Option<R>,
    window: Option<&W>,
    surface_size: SurfaceSize,
    renderer_factory: &mut Option<RendererFactory<R>>,
    pending_renderer_resize: &mut bool,
) -> Result<bool, PlatformError> {
    if renderer.is_some() {
        return Ok(true);
    }
    let Some(window) = window else {
        return Ok(false);
    };
    if surface_size.width == 0 || surface_size.height == 0 {
        return Ok(false);
    }
    let handle = window.surface_handle();
    if matches!(
        handle,
        SurfaceHandle::AndroidNativeWindow { native_window } if native_window.is_null()
    ) {
        return Ok(false);
    }
    let Some(factory) = renderer_factory.as_mut() else {
        return Ok(false);
    };
    *renderer = Some(factory(handle, surface_size)?);
    *pending_renderer_resize = false;
    Ok(true)
}

/// Applies the desktop's current system font families to `glyph_atlas`; returns whether they changed.
pub fn apply_desktop_fonts_to(services: &ServicesBridge, glyph_atlas: &mut GlyphAtlas) -> bool {
    let families = services.desktop_font_families();
    glyph_atlas.set_system_fonts(
        families.ui.as_deref().unwrap_or_default(),
        families.monospace.as_deref().unwrap_or_default(),
    )
}

/// Uploads a decoded raster/SVG image into `renderer` and registers its texture ID.
pub fn upload_decoded_image_to<R: Renderer>(
    renderer: Option<&mut R>,
    image_textures: &mut HashSet<u32>,
    request_id: u32,
    image: DecodedImage,
    log_prefix: &str,
) -> InputEvent {
    let Some(renderer) = renderer else {
        return InputEvent::ImageDecoded {
            request_id,
            bitmap_id: 0,
            width: image.width,
            height: image.height,
            ok: false,
        };
    };
    let size = SurfaceSize {
        width: image.width,
        height: image.height,
    };
    let texture_id = match renderer.create_texture(size, image.format, false) {
        Ok(id) => id,
        Err(error) => {
            eprintln!("{log_prefix}: create_texture for image {request_id} failed: {error}");
            return InputEvent::ImageDecoded {
                request_id,
                bitmap_id: 0,
                width: image.width,
                height: image.height,
                ok: false,
            };
        }
    };
    if let Err(error) =
        renderer.update_texture(texture_id, 0, 0, image.width, image.height, &image.pixels)
    {
        eprintln!("{log_prefix}: update_texture for image {request_id} failed: {error}");
        let _ = renderer.destroy_texture(texture_id);
        return InputEvent::ImageDecoded {
            request_id,
            bitmap_id: 0,
            width: image.width,
            height: image.height,
            ok: false,
        };
    }
    image_textures.insert(texture_id.0);
    InputEvent::ImageDecoded {
        request_id,
        bitmap_id: texture_id.0,
        width: image.width,
        height: image.height,
        ok: true,
    }
}

/// Releases an app-owned decoded image texture; non-app texture IDs are ignored.
pub fn release_image_from<R: Renderer>(
    renderer: Option<&mut R>,
    image_textures: &mut HashSet<u32>,
    bitmap_id: u32,
    log_prefix: &str,
) {
    if image_textures.remove(&bitmap_id)
        && let Some(renderer) = renderer
        && let Err(error) = renderer.destroy_texture(TextureId(bitmap_id))
    {
        eprintln!("{log_prefix}: releasing image {bitmap_id} failed: {error}");
    }
}

/// Performs CSD resize-edge/corner hit testing when custom title bar is active and resizable.
pub fn hit_test_csd_frame(
    title_bar: TitleBarStyle,
    resizable: bool,
    window_state: WindowState,
    surface_size: SurfaceSize,
    scale_factor: f32,
    x: f32,
    y: f32,
) -> FrameHit {
    if title_bar != TitleBarStyle::Custom
        || !resizable
        || matches!(
            window_state,
            WindowState::Maximized | WindowState::Fullscreen
        )
    {
        return FrameHit::Client;
    }
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let width = surface_size.width as f32 / scale;
    let height = surface_size.height as f32 / scale;
    classify_csd_frame_hit(x, y, width, height)
}

/// Options controlling [`AppHost`] runtime flags and rendering behavior.
#[derive(Clone, Debug)]
pub struct AppHostOptions {
    pub base_render_mode: RenderMode,
    pub disable_memo: bool,
    pub disable_patch: bool,
    pub strict_render_mode_flags: bool,
    pub offscreen_render: bool,
    pub performance_hud: bool,
    pub initial_title: String,
}

impl Default for AppHostOptions {
    fn default() -> Self {
        Self {
            base_render_mode: RenderMode::GpuScene,
            disable_memo: false,
            disable_patch: false,
            strict_render_mode_flags: false,
            offscreen_render: false,
            performance_hud: false,
            initial_title: String::from("Cuju"),
        }
    }
}

/// Push-driven runner core combining the shared [`HostEngine`] with `CleverApp` execution,
/// trap recovery, and legacy `renderMode` flag negotiation.
///
/// `engine` is declared first so its drop-ordered platform resources tear down cleanly.
struct HostCore<W: HostWindow, R: Renderer> {
    engine: HostEngine<W, R>,
    app: CleverApp,
    trapped_answers: TrappedAnswers,
    strict_render_mode_flags: bool,
    high_flags_accepted: bool,
    legacy_render_mode_only: bool,
    last_render_mode_bits_sent: Option<u32>,
    trap_recoveries: u64,
    last_header: Option<FrameHeader>,
}

impl<W: HostWindow, R: Renderer> HostCore<W, R> {
    fn compute_render_mode_bits(&self, base_mode: RenderMode) -> u32 {
        self.engine.compute_render_mode_bits(
            base_mode,
            self.legacy_render_mode_only && !self.strict_render_mode_flags,
        )
    }
}

#[cfg(test)]
mod fingerprint_tests {
    use super::*;

    #[test]
    fn scene_fingerprint_resists_bit63_pair_flips_and_tail_changes() {
        let size = SurfaceSize {
            width: 800,
            height: 600,
        };
        let clear = [0.0, 0.0, 0.0, 1.0];

        // Flip bit 63 in two consecutive 64-bit words (would cancel in unfinalized FNV-1a).
        let mut first_bytes = vec![0u8; 24];
        first_bytes[0..8].copy_from_slice(&0x1234_5678_9abc_def0u64.to_le_bytes());
        first_bytes[8..16].copy_from_slice(&0x0fed_cba9_8765_4321u64.to_le_bytes());
        first_bytes[16..24].copy_from_slice(&0x0011_2233_4455_6677u64.to_le_bytes());
        let mut second_bytes = first_bytes.clone();
        second_bytes[7] ^= 0x80;
        second_bytes[15] ^= 0x80;

        let first_fingerprint = SceneFingerprint::new(&first_bytes, clear, size);
        let second_fingerprint = SceneFingerprint::new(&second_bytes, clear, size);
        assert_ne!(
            first_fingerprint, second_fingerprint,
            "bit-63 pair flip must not cancel in SceneFingerprint"
        );

        // Zero-word bit-63 pair flip.
        let zeros = [0u8; 16];
        let mut flipped_zeros = [0u8; 16];
        flipped_zeros[7] = 0x80;
        flipped_zeros[15] = 0x80;
        assert_ne!(
            SceneFingerprint::new(&zeros, clear, size),
            SceneFingerprint::new(&flipped_zeros, clear, size),
        );

        // Tail-byte high-bit flip.
        let tail_original = [1u8, 2, 3, 4, 5, 6, 7, 8, 0x00, 0x00, 0x01];
        let tail_flipped = [1u8, 2, 3, 4, 5, 6, 7, 8, 0x80, 0x80, 0x01];
        assert_ne!(
            SceneFingerprint::new(&tail_original, clear, size),
            SceneFingerprint::new(&tail_flipped, clear, size),
        );
    }
}

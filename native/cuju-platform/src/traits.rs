//! OS-independent trait contracts for windowing, rendering, typography, imaging, and accessibility.

use std::sync::Arc;
use std::time::Duration;

use crate::protocol::{A11yDiffOp, InputEvent, PaintOp};
use crate::scene::SceneData;
use crate::types::{
    CursorShape, DecodedImage, FrameHit, GlyphBitmap, MaterialSupport, NativeTextFieldState,
    PlatformError, PopupPlacement, PopupRequest, ShapedGlyph, SurfaceHandle, SystemAppearance,
    TextInputRect, TextMetrics, TextureFormat, TextureId, WindowActionKind, WindowConfig,
    WindowEvent, WindowMaterial, WindowState,
};
use crate::{PlatformCaps, SurfaceSize};

/// Thread-safe handle for posting closures and waking a running [`Platform`] event loop from
/// background threads (such as async image decoders or D-Bus portals) while [`Platform::run`]
/// holds `&mut self`.
pub trait PlatformWaker: Send + Sync {
    /// Queues a closure to execute on the UI thread at the event loop's next opportunity.
    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError>;

    /// Wakes the platform event loop if it is currently blocked waiting for OS events.
    fn wake(&self) -> Result<(), PlatformError>;
}

/// Operating system / headless platform event loop and window factory.
pub trait Platform {
    /// Concrete window handle returned by [`Platform::create_window`].
    type Window: PlatformWindow;

    /// Reports the features supported by this platform backend.
    fn capabilities(&self) -> PlatformCaps;

    /// Creates a new top-level window wired to `events`.
    fn create_window(
        &mut self,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
    ) -> Result<Self::Window, PlatformError>;

    /// Returns the current system appearance preferences.
    fn appearance(&self) -> SystemAppearance;

    /// Returns a cloneable, thread-safe [`PlatformWaker`] for posting tasks and waking the event
    /// loop from background threads while [`Platform::run`] is executing.
    fn waker(&self) -> Arc<dyn PlatformWaker>;

    /// Queues a closure to execute on the UI thread at the event loop's next opportunity.
    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError>;

    /// Runs the platform event loop until [`Platform::quit`] is requested.
    fn run(&mut self) -> Result<(), PlatformError>;

    /// Requests the event loop to exit.
    fn quit(&mut self);

    /// Returns the platform clipboard interface, if available.
    fn clipboard(&mut self) -> Option<&mut dyn Clipboard> {
        None
    }
}

/// Native or headless window surface controlled by the runner/host.
pub trait PlatformWindow {
    /// Unique identifier for this window within its platform instance.
    fn id(&self) -> u64;

    /// Native surface handle (Wayland or Headless) for renderer attachment.
    fn surface_handle(&self) -> SurfaceHandle;

    /// Physical drawable surface dimensions in device pixels.
    fn surface_size(&self) -> SurfaceSize;

    /// Current display scale factor (device pixels per logical pixel).
    fn scale_factor(&self) -> f32;

    /// Whether the window currently holds keyboard focus.
    fn is_focused(&self) -> bool {
        true
    }

    /// Current window presentation state.
    fn state(&self) -> WindowState {
        WindowState::Normal
    }

    /// Schedules a frame callback at the next display refresh.
    fn request_frame(&mut self);

    /// Schedules a frame callback no earlier than `delay`.
    fn request_frame_after(&mut self, delay: Duration) {
        let _ = delay;
        self.request_frame();
    }

    /// Closes and tears down the window.
    fn close(&mut self);

    /// Updates the window title text.
    fn set_title(&mut self, title: &str);

    /// Updates the pointer cursor shape while hovering this window.
    fn set_cursor(&mut self, shape: CursorShape);

    /// Updates IME active status and caret rectangle in logical coordinates.
    fn set_ime_state(&mut self, rectangle: TextInputRect);

    /// Requests a transition to `state` (maximized, minimized, fullscreen, normal).
    fn set_state(&mut self, state: WindowState) {
        let _ = state;
    }

    /// Sets minimum and maximum logical content dimensions (`None` clears a bound).
    fn set_size_limits(&mut self, minimum: Option<SurfaceSize>, maximum: Option<SurfaceSize>) {
        let _ = (minimum, maximum);
    }

    /// Hints whether the window frame/decorations should follow dark theme styling.
    fn set_appearance(&mut self, dark: bool) {
        let _ = dark;
    }

    /// Queries compositor/OS support for `material`.
    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        let _ = material;
        MaterialSupport::None
    }

    /// Applies or clears a window backdrop material.
    fn set_window_material(&mut self, material: WindowMaterial, blur_radius: f32) {
        let _ = (material, blur_radius);
    }

    /// Performs an interactive or state window management action (drag, resize, close, etc.).
    fn perform_window_action(&mut self, action: WindowActionKind, edge_flags: u8) {
        let _ = (action, edge_flags);
    }

    /// Opens an owned popup surface anchored to this window.
    fn create_popup(
        &mut self,
        popup_id: u64,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
    ) -> Result<Box<dyn PlatformPopup>, PlatformError> {
        let _ = (popup_id, request, events);
        Err(PlatformError::Unsupported(String::from(
            "popups are not supported on this backend",
        )))
    }
}

/// Owned popup surface anchored to a parent window without stealing keyboard focus.
pub trait PlatformPopup: PlatformWindow {
    /// Core-assigned popup identifier.
    fn popup_id(&self) -> u64;

    /// Current resolved bounds and anchor side relative to the parent window.
    fn placement(&self) -> PopupPlacement;

    /// Repositions or resizes the popup using updated placement constraints.
    fn reposition(&mut self, request: &PopupRequest) -> Result<(), PlatformError>;
}

/// Callback receiver driven by a [`Platform`] for window lifecycle and input events.
pub trait WindowEvents {
    /// Delivers a window or input event for `window_id`.
    fn on_event(&mut self, window_id: u64, event: WindowEvent);

    /// Performs custom title bar / client-side decoration hit testing at logical coordinates `(x, y)`.
    fn hit_test_frame(&self, window_id: u64, x: f32, y: f32) -> FrameHit {
        let _ = (window_id, x, y);
        FrameHit::Client
    }
}

/// GPU or CPU scene renderer consuming decoded [`SceneData`].
pub trait Renderer {
    /// Maximum texture width or height supported by the device.
    fn max_texture_size(&self) -> u32;

    /// Whether [`Renderer::create_texture`] accepts `mipmapped = true`.
    fn supports_mipmaps(&self) -> bool {
        false
    }

    /// Notifies the renderer that the target surface dimensions changed.
    fn resize(&mut self, size: SurfaceSize) -> Result<(), PlatformError>;

    /// Renders `scene` over `clear_rgba` (straight `[r, g, b, a]` in `0.0..=1.0`) and presents it.
    fn render(&mut self, scene: &SceneData, clear_rgba: [f32; 4]) -> Result<(), PlatformError>;

    /// Renders `scene` into an offscreen target of `size` and reads back premultiplied RGBA8 pixels.
    fn render_to_pixels(
        &mut self,
        scene: &SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError>;

    /// Allocates a renderer-owned texture with uninitialized contents.
    fn create_texture(
        &mut self,
        size: SurfaceSize,
        format: TextureFormat,
        mipmapped: bool,
    ) -> Result<TextureId, PlatformError>;

    /// Updates a sub-rectangle of `texture` from tightly packed rows in `pixels`.
    fn update_texture(
        &mut self,
        texture: TextureId,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), PlatformError>;

    /// Releases a previously created texture.
    fn destroy_texture(&mut self, texture: TextureId) -> Result<(), PlatformError>;
}

/// Retained semantic command sink consuming [`PaintOp`] streams (used by DOM/test recorders).
pub trait PaintSink {
    /// Maximum supported image dimension in pixels.
    fn max_image_size(&self) -> u32;

    /// Applies an ordered slice of semantic paint operations.
    fn apply_ops(&mut self, operations: &[PaintOp]) -> Result<(), PlatformError>;

    /// Clears all retained node state held by the sink.
    fn reset(&mut self) -> Result<(), PlatformError>;
}

/// Platform-native text field synchronized via [`PaintOp::PlaceTextField`].
pub trait NativeTextField {
    /// Core-assigned text field identifier.
    fn field_id(&self) -> u64;

    /// Updates styling, geometry, and editing flags.
    fn update(&mut self, state: &NativeTextFieldState);

    /// Replaces the text content programmatically without echoing a user edit event.
    fn set_text(&mut self, text: &str);

    /// Sets the selection / caret range in byte or code-unit offsets defined by the core.
    fn set_selection(&mut self, start: u32, end: u32);

    /// Gives or removes keyboard focus from the native field.
    fn set_focused(&mut self, focused: bool);
}

/// Font resolution, text shaping, and glyph rasterization service.
pub trait TextSystem {
    /// Resolves a font family name, weight (`100..=900`), and italic flag to a `font_id`.
    fn resolve_font(
        &mut self,
        family: &str,
        weight: u16,
        italic: bool,
    ) -> Result<u32, PlatformError>;

    /// Returns scaled font metrics in pixels for `font_id` at `size_pixels`.
    fn font_metrics(&self, font_id: u32, size_pixels: f32) -> Result<TextMetrics, PlatformError>;

    /// Shapes UTF-8 `text` into positioned glyphs using `font_id` at `size_pixels`.
    fn shape_text(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        text: &str,
    ) -> Result<Vec<ShapedGlyph>, PlatformError>;

    /// Rasterizes a single glyph into an `Alpha8` mask or `Rgba8Premultiplied` bitmap.
    fn rasterize_glyph(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        glyph_id: u32,
    ) -> Result<GlyphBitmap, PlatformError>;
}

/// Raster image and SVG decoding service.
pub trait ImageDecoder {
    /// Decodes a raster image (PNG, JPEG, WebP, GIF, etc.) into premultiplied RGBA8 pixels.
    fn decode_raster(&self, data: &[u8]) -> Result<DecodedImage, PlatformError>;

    /// Rasterizes an SVG/SVGZ document to `width_pixels` x `height_pixels` premultiplied RGBA8 pixels.
    fn decode_svg(
        &self,
        svg_bytes: &[u8],
        width_pixels: u32,
        height_pixels: u32,
    ) -> Result<DecodedImage, PlatformError>;
}

/// System or test-harness UTF-8 text clipboard.
pub trait Clipboard {
    /// Reads plain UTF-8 text from the clipboard, returning `None` when empty or non-text.
    fn get_text(&mut self) -> Result<Option<String>, PlatformError>;

    /// Writes plain UTF-8 text to the clipboard.
    fn set_text(&mut self, text: &str) -> Result<(), PlatformError>;
}

/// Bridge forwarding incremental accessibility tree diffs to assistive technologies.
pub trait AccessibilityBridge {
    /// Applies a batch of incremental [`A11yDiffOp`] updates.
    fn apply_diff(&mut self, operations: &[A11yDiffOp]) -> Result<(), PlatformError>;

    /// Drains any pending accessibility actions triggered by assistive technologies.
    fn poll_actions(&mut self) -> Vec<InputEvent>;
}

//! OS-independent strong-typed domain types, window events, and resource descriptors.

use core::ffi::c_void;
use std::fmt;

use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};

use crate::SurfaceSize;
use crate::protocol::InputEvent;

/// Standard cursor shapes requested by the core UI.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorShape {
    #[default]
    Default = 0,
    Pointer = 1,
    Text = 2,
    Crosshair = 3,
    Move = 4,
    Grab = 5,
    Grabbing = 6,
    Wait = 7,
    Progress = 8,
    NotAllowed = 9,
    ResizeN = 10,
    ResizeS = 11,
    ResizeE = 12,
    ResizeW = 13,
    ResizeNe = 14,
    ResizeNw = 15,
    ResizeSe = 16,
    ResizeSw = 17,
    ResizeEw = 18,
    ResizeNs = 19,
    ResizeNesw = 20,
    ResizeNwse = 21,
    Hidden = 22,
}

impl CursorShape {
    /// Converts a wire `u32` cursor code into `CursorShape`, defaulting to `None` when unknown.
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Default),
            1 => Some(Self::Pointer),
            2 => Some(Self::Text),
            3 => Some(Self::Crosshair),
            4 => Some(Self::Move),
            5 => Some(Self::Grab),
            6 => Some(Self::Grabbing),
            7 => Some(Self::Wait),
            8 => Some(Self::Progress),
            9 => Some(Self::NotAllowed),
            10 => Some(Self::ResizeN),
            11 => Some(Self::ResizeS),
            12 => Some(Self::ResizeE),
            13 => Some(Self::ResizeW),
            14 => Some(Self::ResizeNe),
            15 => Some(Self::ResizeNw),
            16 => Some(Self::ResizeSe),
            17 => Some(Self::ResizeSw),
            18 => Some(Self::ResizeEw),
            19 => Some(Self::ResizeNs),
            20 => Some(Self::ResizeNesw),
            21 => Some(Self::ResizeNwse),
            22 => Some(Self::Hidden),
            _ => None,
        }
    }

    /// Returns the wire `u32` identifier.
    pub const fn as_u32(self) -> u32 {
        self as u32
    }
}

/// Pixel storage format of a renderer texture or decoded image.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextureFormat {
    /// Single 8-bit coverage channel (glyph masks).
    Alpha8 = 0,
    /// Straight-alpha RGBA8.
    Rgba8 = 1,
    /// Premultiplied-alpha RGBA8 (sampled by `PolySprite`).
    #[default]
    Rgba8Premultiplied = 2,
}

/// Opaque handle to a GPU or software renderer texture (`0` is invalid).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Pod, Zeroable)]
pub struct TextureId(pub u32);

impl TextureId {
    /// Sentinel representing no texture.
    pub const INVALID: Self = Self(0);

    /// Returns `true` when the identifier is non-zero.
    pub const fn is_valid(self) -> bool {
        self.0 != 0
    }
}

/// Window backdrop material requested from the compositor/OS.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowMaterial {
    #[default]
    None = 0,
    Blur = 1,
    Acrylic = 2,
    Mica = 3,
    MicaAlt = 4,
    Vibrancy = 5,
}

impl WindowMaterial {
    /// Converts a wire `u32` material identifier.
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::None),
            1 => Some(Self::Blur),
            2 => Some(Self::Acrylic),
            3 => Some(Self::Mica),
            4 => Some(Self::MicaAlt),
            5 => Some(Self::Vibrancy),
            _ => None,
        }
    }

    /// Returns the wire `u32` identifier.
    pub const fn as_u32(self) -> u32 {
        self as u32
    }
}

/// Level of backdrop material support reported by the windowing backend.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaterialSupport {
    #[default]
    None = 0,
    Blur = 1,
    Full = 2,
}

/// Side of an anchor rectangle where a popup prefers to open.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PopupSide {
    #[default]
    Below = 0,
    Above = 1,
    Left = 2,
    Right = 3,
}

impl PopupSide {
    /// Converts a wire `u32` side code into `PopupSide`.
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Below),
            1 => Some(Self::Above),
            2 => Some(Self::Left),
            3 => Some(Self::Right),
            _ => None,
        }
    }

    /// Returns the wire `u32` identifier.
    pub const fn as_u32(self) -> u32 {
        self as u32
    }
}

/// Alignment of a popup along the anchored side.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PopupAlignment {
    #[default]
    Leading = 0,
    Center = 1,
    Trailing = 2,
}

impl PopupAlignment {
    /// Converts a wire `u32` alignment code into `PopupAlignment`.
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Leading),
            1 => Some(Self::Center),
            2 => Some(Self::Trailing),
            _ => None,
        }
    }

    /// Returns the wire `u32` identifier.
    pub const fn as_u32(self) -> u32 {
        self as u32
    }
}

/// Low-bit mask extracting [`PopupSide`] (bits `0..=1`) from `PlatformCmd::OpenPopup.placement`.
pub const POPUP_PLACEMENT_SIDE_MASK: u32 = 0b11;

/// Bit shift of [`PopupAlignment`] (bits `2..=3`) inside `PlatformCmd::OpenPopup.placement`.
pub const POPUP_PLACEMENT_ALIGN_SHIFT: u32 = 2;

/// Mask applied after shifting by [`POPUP_PLACEMENT_ALIGN_SHIFT`] to extract [`PopupAlignment`].
pub const POPUP_PLACEMENT_ALIGN_MASK: u32 = 0b11;

/// Wire flag bit (`1 << 4` = `16`) in `PlatformCmd::OpenPopup.placement` enabling light dismiss.
pub const POPUP_FLAG_LIGHT_DISMISS: u32 = 1 << 4;

/// Wire flag bit (`1 << 5` = `32`) in `PlatformCmd::OpenPopup.placement` marking the surface opaque.
pub const POPUP_FLAG_OPAQUE: u32 = 1 << 5;

/// Bit shift of [`PopupAdjustments`] (bits `8..=10`) inside `PlatformCmd::OpenPopup.placement`.
pub const POPUP_PLACEMENT_ADJUSTMENTS_SHIFT: u32 = 8;

/// Mask applied after shifting by [`POPUP_PLACEMENT_ADJUSTMENTS_SHIFT`] to extract [`PopupAdjustments`].
pub const POPUP_PLACEMENT_ADJUSTMENTS_MASK: u32 = 0b111;

bitflags! {
    /// Adjustments a compositor or windowing backend may apply to keep a popup on screen.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct PopupAdjustments: u8 {
        const NONE   = 0;
        const FLIP   = 1 << 0;
        const SLIDE  = 1 << 1;
        const SHRINK = 1 << 2;
        const ALL    = Self::FLIP.bits() | Self::SLIDE.bits() | Self::SHRINK.bits();
    }
}

/// Placement parameters for creating or repositioning a popup surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupRequest {
    /// Anchor rectangle `[x, y, width, height]` in logical owner coordinates.
    pub anchor: [f32; 4],
    /// Requested content size `[width, height]` in logical pixels.
    pub size: [f32; 2],
    pub side: PopupSide,
    pub alignment: PopupAlignment,
    pub gap: f32,
    pub offset: [f32; 2],
    pub margin: f32,
    pub adjustments: PopupAdjustments,
    pub opaque: bool,
    pub light_dismiss: bool,
}

impl Default for PopupRequest {
    fn default() -> Self {
        Self {
            anchor: [0.0; 4],
            size: [0.0; 2],
            side: PopupSide::Below,
            alignment: PopupAlignment::Leading,
            gap: 0.0,
            offset: [0.0; 2],
            margin: 0.0,
            adjustments: PopupAdjustments::ALL,
            opaque: false,
            light_dismiss: false,
        }
    }
}

/// Resolved placement of a popup after compositor constraints.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PopupPlacement {
    /// Content bounds `[x, y, width, height]` relative to the owner surface.
    pub bounds: [f32; 4],
    pub side: PopupSide,
}

/// Top-level window state.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowState {
    #[default]
    Normal = 0,
    Minimized = 1,
    Maximized = 2,
    Fullscreen = 3,
}

/// Title bar drawing responsibility.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TitleBarStyle {
    #[default]
    System = 0,
    Custom = 1,
}

/// Result of hit-testing a custom title bar / client-side decoration point.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FrameHit {
    #[default]
    Client = 0,
    Caption = 1,
    Close = 2,
    Maximize = 3,
    Minimize = 4,
    ResizeN = 5,
    ResizeS = 6,
    ResizeE = 7,
    ResizeW = 8,
    ResizeNe = 9,
    ResizeNw = 10,
    ResizeSe = 11,
    ResizeSw = 12,
}

/// Window management action requested by the core UI (`PlatformCmd::WindowAction`).
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowActionKind {
    Close = 0,
    Minimize = 1,
    Maximize = 2,
    Restore = 3,
    BeginDrag = 4,
    BeginResize = 5,
    SetFullscreen = 6,
    UnsetFullscreen = 7,
}

impl WindowActionKind {
    /// Converts a wire `u32` action code.
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Close),
            1 => Some(Self::Minimize),
            2 => Some(Self::Maximize),
            3 => Some(Self::Restore),
            4 => Some(Self::BeginDrag),
            5 => Some(Self::BeginResize),
            6 => Some(Self::SetFullscreen),
            7 => Some(Self::UnsetFullscreen),
            _ => None,
        }
    }
}

bitflags! {
    /// Keyboard modifier bitmask shared across input events.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct KeyModifiers: u32 {
        const SHIFT     = 1 << 0;
        const CONTROL   = 1 << 1;
        const ALT       = 1 << 2;
        const META      = 1 << 3;
        const CAPS_LOCK = 1 << 4;
        const NUM_LOCK  = 1 << 5;
    }
}

/// Pointer button identifier.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PointerButton {
    #[default]
    None = 0,
    Primary = 1,
    Secondary = 2,
    Middle = 3,
}

impl PointerButton {
    /// Converts a wire `u32` button identifier.
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::None),
            1 => Some(Self::Primary),
            2 => Some(Self::Secondary),
            3 => Some(Self::Middle),
            _ => None,
        }
    }
}

/// OS appearance preferences reported by the platform.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SystemAppearance {
    pub dark: bool,
    pub high_contrast: bool,
    pub reduced_motion: bool,
    pub accent_rgba8: u32,
}

/// Configuration passed when creating a top-level window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowConfig {
    pub title: String,
    pub app_id: String,
    pub size: SurfaceSize,
    pub minimum_size: Option<SurfaceSize>,
    pub maximum_size: Option<SurfaceSize>,
    pub state: WindowState,
    pub title_bar: TitleBarStyle,
    pub material: WindowMaterial,
    pub always_on_top: bool,
    pub resizable: bool,
    pub visible: bool,
    pub decorated: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: String::from("Cuju"),
            app_id: String::from("org.cuju.App"),
            size: SurfaceSize {
                width: 800,
                height: 600,
            },
            minimum_size: None,
            maximum_size: None,
            state: WindowState::Normal,
            title_bar: TitleBarStyle::System,
            material: WindowMaterial::None,
            always_on_top: false,
            resizable: true,
            visible: true,
            decorated: true,
        }
    }
}

/// High-level window/platform lifecycle and input event delivered to [`crate::WindowEvents`].
#[derive(Clone, Debug, PartialEq)]
pub enum WindowEvent {
    Frame {
        timestamp_milliseconds: u64,
    },
    Resize {
        width_pixels: u32,
        height_pixels: u32,
        scale: f32,
    },
    PointerMove {
        x: f32,
        y: f32,
        modifiers: KeyModifiers,
    },
    PointerDown {
        x: f32,
        y: f32,
        button: PointerButton,
        click_count: u32,
        modifiers: KeyModifiers,
    },
    PointerUp {
        x: f32,
        y: f32,
        button: PointerButton,
        modifiers: KeyModifiers,
    },
    PointerLeave,
    PointerCancel,
    Scroll {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        modifiers: KeyModifiers,
    },
    KeyDown {
        key_code: u32,
        modifiers: KeyModifiers,
        repeat: bool,
    },
    KeyUp {
        key_code: u32,
        modifiers: KeyModifiers,
    },
    TextInput {
        text: String,
    },
    ImePreedit {
        cursor_start: u32,
        cursor_end: u32,
        text: String,
    },
    ImeDeleteSurrounding {
        before_bytes: u32,
        after_bytes: u32,
    },
    Focus {
        focused: bool,
    },
    Appearance(SystemAppearance),
    ClipboardData {
        text: String,
    },
    NativeTextFieldEvent {
        field_id: u64,
        kind: u32,
        selection_start: u32,
        selection_end: u32,
        text: String,
    },
    A11yAction {
        node_id: u64,
        action: u32,
        value: String,
    },
    CloseRequested,
    Closed,
    StateChanged(WindowState),
    RendererReset,
    MaterialSupportChanged(MaterialSupport),
    FileDialogResult {
        request_id: u32,
        accepted: bool,
        path: String,
    },
    ImageDecoded {
        request_id: u32,
        bitmap_id: u32,
        width: u32,
        height: u32,
        ok: bool,
    },
}

impl WindowEvent {
    /// Converts this host event into the wire `InputEvent` sent to Clever, if applicable.
    pub fn to_input_event(&self) -> Option<InputEvent> {
        match self {
            Self::PointerMove { .. }
            | Self::PointerDown { .. }
            | Self::PointerUp { .. }
            | Self::PointerLeave
            | Self::PointerCancel
            | Self::Scroll { .. } => self.pointer_input_event(),
            Self::KeyDown { .. }
            | Self::KeyUp { .. }
            | Self::TextInput { .. }
            | Self::ImePreedit { .. }
            | Self::ImeDeleteSurrounding { .. }
            | Self::ClipboardData { .. }
            | Self::NativeTextFieldEvent { .. } => self.text_input_event(),
            Self::Frame { .. }
            | Self::Resize { .. }
            | Self::Focus { .. }
            | Self::Appearance(_)
            | Self::A11yAction { .. }
            | Self::CloseRequested
            | Self::FileDialogResult { .. }
            | Self::ImageDecoded { .. } => self.host_input_event(),
            Self::Closed
            | Self::StateChanged(_)
            | Self::RendererReset
            | Self::MaterialSupportChanged(_) => None,
        }
    }

    /// Pointer and scroll events, with button and modifiers lowered to wire integers.
    fn pointer_input_event(&self) -> Option<InputEvent> {
        match self {
            Self::PointerMove { x, y, modifiers } => Some(InputEvent::PointerMove {
                x: *x,
                y: *y,
                modifiers: modifiers.bits(),
            }),
            Self::PointerDown {
                x,
                y,
                button,
                click_count,
                modifiers,
            } => Some(InputEvent::PointerDown {
                x: *x,
                y: *y,
                button: *button as u32,
                click_count: *click_count,
                modifiers: modifiers.bits(),
            }),
            Self::PointerUp {
                x,
                y,
                button,
                modifiers,
            } => Some(InputEvent::PointerUp {
                x: *x,
                y: *y,
                button: *button as u32,
                modifiers: modifiers.bits(),
            }),
            Self::PointerLeave => Some(InputEvent::PointerLeave),
            Self::PointerCancel => Some(InputEvent::PointerCancel),
            Self::Scroll {
                x,
                y,
                dx,
                dy,
                modifiers,
            } => Some(InputEvent::Scroll {
                x: *x,
                y: *y,
                dx: *dx,
                dy: *dy,
                modifiers: modifiers.bits(),
            }),
            _ => None,
        }
    }

    /// Keyboard, text, IME, clipboard, and native text-field events.
    fn text_input_event(&self) -> Option<InputEvent> {
        match self {
            Self::KeyDown {
                key_code,
                modifiers,
                repeat,
            } => Some(InputEvent::KeyDown {
                key_code: *key_code,
                modifiers: modifiers.bits(),
                repeat: *repeat,
            }),
            Self::KeyUp {
                key_code,
                modifiers,
            } => Some(InputEvent::KeyUp {
                key_code: *key_code,
                modifiers: modifiers.bits(),
            }),
            Self::TextInput { text } => Some(InputEvent::TextInput { text: text.clone() }),
            Self::ImePreedit {
                cursor_start,
                cursor_end,
                text,
            } => Some(InputEvent::ImePreedit {
                cursor_start: *cursor_start,
                cursor_end: *cursor_end,
                text: text.clone(),
            }),
            Self::ImeDeleteSurrounding {
                before_bytes,
                after_bytes,
            } => Some(InputEvent::ImeDeleteSurrounding {
                before_bytes: *before_bytes,
                after_bytes: *after_bytes,
            }),
            Self::ClipboardData { text } => Some(InputEvent::ClipboardData { text: text.clone() }),
            Self::NativeTextFieldEvent {
                field_id,
                kind,
                selection_start,
                selection_end,
                text,
            } => Some(InputEvent::NativeTextFieldEvent {
                field_id: *field_id,
                kind: *kind,
                selection_start: *selection_start,
                selection_end: *selection_end,
                text: text.clone(),
            }),
            _ => None,
        }
    }

    /// Frame, window, accessibility, and async-result events.
    fn host_input_event(&self) -> Option<InputEvent> {
        match self {
            Self::Frame {
                timestamp_milliseconds,
            } => Some(InputEvent::Tick {
                timestamp_milliseconds: *timestamp_milliseconds,
            }),
            Self::Resize {
                width_pixels,
                height_pixels,
                scale,
            } => Some(InputEvent::Resize {
                width_pixels: *width_pixels,
                height_pixels: *height_pixels,
                scale: *scale,
            }),
            Self::Focus { focused } => Some(InputEvent::Focus { focused: *focused }),
            Self::Appearance(appearance) => Some(InputEvent::Appearance {
                dark: appearance.dark,
                high_contrast: appearance.high_contrast,
                reduced_motion: appearance.reduced_motion,
                accent_rgba8: appearance.accent_rgba8,
            }),
            Self::A11yAction {
                node_id,
                action,
                value,
            } => Some(InputEvent::A11yAction {
                node_id: *node_id,
                action: *action,
                value: value.clone(),
            }),
            Self::CloseRequested => Some(InputEvent::CloseRequested),
            Self::FileDialogResult {
                request_id,
                accepted,
                path,
            } => Some(InputEvent::FileDialogResult {
                request_id: *request_id,
                accepted: *accepted,
                path: path.clone(),
            }),
            Self::ImageDecoded {
                request_id,
                bitmap_id,
                width,
                height,
                ok,
            } => Some(InputEvent::ImageDecoded {
                request_id: *request_id,
                bitmap_id: *bitmap_id,
                width: *width,
                height: *height,
                ok: *ok,
            }),
            _ => None,
        }
    }
}

/// Errors produced by platform, renderer, typography, or decoding backends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlatformError {
    /// Requested capability or feature is unavailable on this backend.
    Unsupported(String),
    /// Backend failed to initialize or establish a connection.
    InitializationFailed(String),
    /// Surface creation, configuration, or presentation failed.
    SurfaceLost(String),
    /// Invalid resource handle or parameter passed to a backend.
    InvalidArgument(String),
    /// Image, font, or asset decoding failed.
    DecodeFailed(String),
    /// Underlying OS/driver operation failed.
    Backend(String),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(message) => {
                write!(formatter, "unsupported platform operation: {message}")
            }
            Self::InitializationFailed(message) => {
                write!(formatter, "platform initialization failed: {message}")
            }
            Self::SurfaceLost(message) => write!(formatter, "platform surface lost: {message}"),
            Self::InvalidArgument(message) => {
                write!(formatter, "invalid platform argument: {message}")
            }
            Self::DecodeFailed(message) => write!(formatter, "decode failed: {message}"),
            Self::Backend(message) => write!(formatter, "platform backend error: {message}"),
        }
    }
}

impl std::error::Error for PlatformError {}

/// Opaque native surface handle exposed by a [`crate::PlatformWindow`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceHandle {
    /// Native Wayland `wl_display*` and `wl_surface*` pointers.
    Wayland {
        display: *mut c_void,
        surface: *mut c_void,
    },
    /// Native Win32 `HWND` (`window_handle`) and `HINSTANCE` (`instance_handle`) handles.
    Win32 {
        window_handle: *mut c_void,
        instance_handle: *mut c_void,
    },
    /// Native macOS AppKit `NSView*` (`ns_view`) and `CAMetalLayer*` (`metal_layer`) pointers.
    AppKit {
        ns_view: *mut c_void,
        metal_layer: *mut c_void,
    },
    /// Native Android `ANativeWindow*` (`native_window`) pointer.
    AndroidNativeWindow {
        native_window: *mut c_void,
    },
    /// Native iOS / iPadOS UIKit `UIView*` (`ui_view`) and `CAMetalLayer*` (`metal_layer`) pointers.
    UiKit {
        ui_view: *mut c_void,
        metal_layer: *mut c_void,
    },
    /// Offscreen/headless test surface with physical pixel dimensions.
    Headless { size: SurfaceSize },
}

/// IME caret/composition rectangle reported to the platform window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextInputRect {
    pub enabled: bool,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// State synchronized to a host-native text field in PaintSink mode.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NativeTextFieldState {
    pub field_id: u64,
    pub bounds: [f32; 4],
    pub field_flags: u32,
    pub selection_start: u32,
    pub selection_end: u32,
    pub font_size: f32,
    pub text_color_rgba8: u32,
    pub text: String,
}

/// Scaled font metrics returned by a [`crate::TextSystem`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    pub x_height: f32,
    pub cap_height: f32,
    pub units_per_em: u32,
}

/// Monospace cell widths of the host's fonts, in 1/1000 em: narrow and wide (CJK) cells of the
/// regular and bold faces, and the emoji cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MonoAdvances {
    pub regular: u32,
    pub regular_wide: u32,
    pub bold: u32,
    pub bold_wide: u32,
    pub emoji: u32,
}

/// Positioned glyph produced by text shaping.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShapedGlyph {
    pub glyph_id: u32,
    pub cluster: u32,
    pub x_offset: f32,
    pub y_offset: f32,
    pub x_advance: f32,
    pub y_advance: f32,
}

/// Rasterized glyph mask or color bitmap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlyphBitmap {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub format: TextureFormat,
    pub pixels: Vec<u8>,
}

/// Decoded raster image or rasterized SVG ready for texture upload.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
    pub pixels: Vec<u8>,
}

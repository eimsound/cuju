//! Native macOS platform shell for Cuju: AppKit windowing, CoreText typography, ImageIO raster
//! decoding, VoiceOver/AccessKit accessibility, and Metal 2.3+ rendering via [`cuju_metal`].
//!
//! Zero `winit`, zero `wgpu`, zero X11/XCB, zero `tokio`, and zero runtime `naga` (build-time
//! WGSL-to-MSL translation and Metal rendering are shared with `cuju-ios` inside `cuju-metal`).
//!
//! Core geometry, traffic-light titlebar layout, `CAMetalLayer` drawable damage tracking,
//! key/cursor/material mappings, C ABI struct layouts, and build-time MSL validation compile
//! unconditionally on all host targets so CI can test them on Linux x86_64 alongside
//! cross-checking the `#[cfg(target_os = "macos")]` Apple OS bindings on `aarch64-apple-darwin`.

pub mod abi;
pub mod accessibility;
pub mod geometry;
pub mod keys;

pub use cuju_metal::damage;
pub use cuju_metal::shaders;

#[cfg(target_os = "macos")]
pub mod imaging;
#[cfg(target_os = "macos")]
pub use cuju_metal::renderer as metal;
#[cfg(target_os = "macos")]
pub mod objc;
#[cfg(target_os = "macos")]
pub mod platform;
#[cfg(target_os = "macos")]
pub mod text;
#[cfg(target_os = "macos")]
pub mod window;

pub use abi::{
    CFRange, CGAffineTransform, CGFloat, CGPoint, CGRect, CGSize, MTLClearColor, MTLOrigin,
    MTLRegion, MTLScissorRect, MTLSize, MTLViewport, NSEdgeInsets, NSRange,
};
pub use damage::{
    DAMAGE_HISTORY_LEN, DamageHistory, DamagePlan, DrawableDamageTracker, DrawableKey,
    MAX_DAMAGE_PERCENT, MAX_DAMAGE_RECTS, PxRect,
};
pub use geometry::{
    ResolvedPopupGeometry, TrafficLightLayout, appkit_rect_to_top_left, caret_rect_to_appkit,
    clamp_scale_factor, flip_point_y, logical_to_physical_size, resolve_popup_placement,
    screen_rect_to_top_left, snap_to_device_pixel, top_left_rect_to_appkit,
    top_left_rect_to_screen,
};
pub use keys::{
    MacCursorRecipe, MacMaterialRecipe, ModifierKeyTransition, cursor_selector_name, kvk,
    mac_keycode_to_cuju, map_cursor_shape, map_window_material, translate_flags_changed,
    translate_modifiers, utf16_index_to_utf8_byte, utf16_to_utf8_table, vk,
};
pub use shaders::{
    BlurUniforms, CompositeUniforms, DrawBatch, ENTRY_POINTS, FRAMES_IN_FLIGHT, FrameBufferLayout,
    GENERATED_METALLIB, GENERATED_MSL, GPU_STRUCT_SIZES, LayerPlan, MAX_BLUR_TAPS,
    METAL_BUFFER_ALIGNMENT, MIN_FRAME_BUFFER_BYTES, MslBufferSizes, PathCoverageDraw,
    PreparedScene, PrimitiveKind, QuadDrawMode, Uniforms, align_up_256, bindings, classify_quad,
    compute_blur_taps, premultiply_rgba8_into,
};

pub use accessibility::{MacAccessibilityBridge, ns_accessibility_role_name};
#[cfg(target_os = "macos")]
pub use cuju_metal::MetalRenderer;
#[cfg(target_os = "macos")]
pub use imaging::ImageIoDecoder;
#[cfg(target_os = "macos")]
pub use platform::{MacClipboard, MacPlatform, MacWaker, open_url, read_system_appearance};
#[cfg(target_os = "macos")]
pub use text::CoreTextSystem;
#[cfg(target_os = "macos")]
pub use window::{MacPopup, MacWindow};

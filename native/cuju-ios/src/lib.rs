//! Pure native iOS / iPadOS UIKit + QuartzCore + CoreText + ImageIO platform shell for Cuju,
//! sharing Metal 2.3+ rendering and build-time WGSL-to-MSL translation with `cuju-macos` via
//! [`cuju_metal`].
//!
//! Zero `winit`, zero `wgpu`, zero X11/XCB, zero `tokio`, and zero runtime `naga`.

pub mod abi;
pub mod input;
pub mod layout;

pub use cuju_metal::damage;
pub use cuju_metal::shaders;

#[cfg(target_os = "ios")]
pub mod accessibility;
#[cfg(target_os = "ios")]
pub mod imaging;
#[cfg(target_os = "ios")]
pub mod metal;
#[cfg(target_os = "ios")]
pub mod objc;
#[cfg(target_os = "ios")]
pub mod platform;
#[cfg(target_os = "ios")]
pub mod text;
#[cfg(target_os = "ios")]
pub mod window;

pub use abi::{
    CFRange, CGAffineTransform, CGFloat, CGPoint, CGRect, CGSize, MTLClearColor, MTLOrigin,
    MTLRegion, MTLScissorRect, MTLSize, MTLViewport, NSRange, UIEdgeInsets,
};
pub use damage::{
    DAMAGE_HISTORY_LEN, DamageHistory, DamagePlan, DrawableDamageTracker, DrawableKey,
    MAX_DAMAGE_PERCENT, MAX_DAMAGE_RECTS, PxRect,
};
pub use input::{
    MultiTouchTracker, TouchKind, TouchPhase, TouchSample, TranslatedUiKey, hid,
    hid_usage_to_keycode, translate_ui_key, uikey_modifier_flags_to_cuju, utf8_byte_to_utf16_index,
    utf16_index_to_utf8_byte, utf16_to_utf8_table, vk,
};
pub use layout::{
    DYNAMIC_TYPE_DEFAULT_BODY_PT, IosBackdropEffect, IosMaterialRecipe, KeyboardAvoidanceState,
    SCREEN_EDGE_GAP, SafeAreaInsets, SceneLifecycleState, SceneRecord, SceneRegistryState,
    compute_ios_popup_placement, dynamic_type_text_scale, resolve_window_material,
};
pub use shaders::{
    BUFFER_ALIGNMENT, BUFFER_INDEX_BLUR_UNIFORMS, BUFFER_INDEX_CLIPS,
    BUFFER_INDEX_COMPOSITE_UNIFORMS, BUFFER_INDEX_COMPOSITES, BUFFER_INDEX_MONO_SPRITES,
    BUFFER_INDEX_PATH_VERTICES, BUFFER_INDEX_PATHS, BUFFER_INDEX_POLY_SPRITES, BUFFER_INDEX_QUADS,
    BUFFER_INDEX_SHADOWS, BUFFER_INDEX_SIZES, BUFFER_INDEX_UNDERLINES, BUFFER_INDEX_UNIFORMS,
    BlurUniforms, CompositeUniforms, DrawBatch, ENTRY_POINTS, FRAMES_IN_FLIGHT, FrameBufferLayout,
    GENERATED_METALLIB, GENERATED_MSL, LayerPlan, MAX_BLUR_TAPS, MslBufferSizes, PathCoverageDraw,
    PreparedScene, PrimitiveKind, SAMPLER_INDEX_LINEAR, TARGET_GRANULARITY, TARGET_IDLE_FRAMES,
    TEXTURE_INDEX_BACKDROP, TEXTURE_INDEX_BOUND, TEXTURE_INDEX_PATH_COVERAGE,
    TEXTURE_INDEX_PATH_PICTURES, Uniforms, align_target_dim, align_up, align_up_256,
    compute_blur_taps, premultiply_rgba8_into,
};

#[cfg(target_os = "ios")]
pub use accessibility::IosAccessibilityBridge;
#[cfg(target_os = "ios")]
pub use imaging::ImageIoDecoder;
#[cfg(target_os = "ios")]
pub use metal::IosMetalRenderer;
#[cfg(target_os = "ios")]
pub use platform::{IosClipboard, IosPlatform, IosWaker, open_url_on_main_thread};
#[cfg(target_os = "ios")]
pub use text::CoreTextSystem;
#[cfg(target_os = "ios")]
pub use window::{IosPopup, IosWindow};

/// Platform ABI version marker confirming `cuju-platform` linkage.
pub const IOS_BACKEND_VERSION: u32 = cuju_platform::PLATFORM_ABI_VERSION;

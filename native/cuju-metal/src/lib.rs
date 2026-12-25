//! Shared Apple Metal 2.3+ renderer, build-time WGSL-to-MSL shader pipeline, CoreGraphics/Metal
//! C ABI types, Objective-C runtime bridge, and drawable damage planning for `cuju-macos` and
//! `cuju-ios`.
//!
//! Zero `winit`, zero `wgpu`, zero X11/XCB, zero `tokio`, and zero runtime `naga` (`naga` runs
//! strictly at build time in `build.rs` to translate `shaders/wgsl/cuju.wgsl` + `storage.wgsl`
//! into Metal Shading Language).

pub mod abi;
pub mod damage;
pub mod shaders;

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod objc;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod renderer;

pub use abi::{
    CFRange, CGAffineTransform, CGFloat, CGPoint, CGRect, CGSize, MTLClearColor, MTLOrigin,
    MTLRegion, MTLScissorRect, MTLSize, MTLViewport, NSRange,
};
pub use damage::{
    DAMAGE_HISTORY_LEN, DamageHistory, DamagePlan, DrawableDamageTracker, DrawableKey,
    MAX_DAMAGE_PERCENT, MAX_DAMAGE_RECTS, PxRect,
};
pub use shaders::{
    BUFFER_ALIGNMENT, BUFFER_INDEX_BLUR_UNIFORMS, BUFFER_INDEX_CLIPS,
    BUFFER_INDEX_COMPOSITE_UNIFORMS, BUFFER_INDEX_COMPOSITES, BUFFER_INDEX_MONO_SPRITES,
    BUFFER_INDEX_PATH_VERTICES, BUFFER_INDEX_PATHS, BUFFER_INDEX_POLY_SPRITES, BUFFER_INDEX_QUADS,
    BUFFER_INDEX_SHADOWS, BUFFER_INDEX_SIZES, BUFFER_INDEX_UNDERLINES, BUFFER_INDEX_UNIFORMS,
    BlurUniforms, CompositeUniforms, DrawBatch, ENTRY_POINTS, FRAMES_IN_FLIGHT, FrameBufferLayout,
    GENERATED_METALLIB, GENERATED_MSL, GPU_STRUCT_SIZES, LayerPlan, MAX_BLUR_TAPS,
    METAL_BUFFER_ALIGNMENT, MIN_BUFFER_CAPACITY, MIN_FRAME_BUFFER_BYTES, MslBufferSizes,
    PathCoverageDraw, PreparedScene, PrimitiveKind, QuadDrawMode, SAMPLER_INDEX_LINEAR,
    STAGING_ALIGNMENT, TARGET_GRANULARITY, TARGET_IDLE_FRAMES, TEXTURE_INDEX_BACKDROP,
    TEXTURE_INDEX_BOUND, TEXTURE_INDEX_PATH_COVERAGE, TEXTURE_INDEX_PATH_PICTURES, Uniforms,
    align_target_dim, align_up, align_up_256, bindings, classify_quad, compute_blur_taps,
    premultiply_rgba8_into,
};

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use renderer::MetalRenderer;

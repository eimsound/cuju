//! Pure native Vulkan renderer crate with build-time WGSL-to-SPIR-V compilation.
//!
//! Zero `wgpu`, zero `winit`, zero X11, and zero runtime `naga`.
//!
//! # `PathFill` CPU-to-GPU pipeline
//! [`cuju_platform::SceneData`] stores flat 56-byte wire [`cuju_platform::PathFill`] records and
//! [`cuju_platform::PathVertex`] vertices:
//! - [`cuju_platform::PathFill::vertex_start`] holds the starting vertex index into `path_vertices`.
//! - [`cuju_platform::PathFill::vertex_count`] holds the vertex count (rounded down to a multiple of 3).
//! - [`cuju_platform::PathFill::fill_rule`] bit [`PATH_FILL_RULE_EVEN_ODD`] selects the even-odd
//!   fill rule (default `0` uses non-zero winding).
//! - [`cuju_platform::PathVertex`] `(x, y)` coordinates are relative to `PathFill::bounds.xy`.
//!
//! During scene preparation, the renderer shelf-packs 4x MSAA coverage regions and transforms the
//! read-only wire `PathFill` records into 64-byte [`GpuPathFill`] SSBO entries matching WGSL
//! `struct PathFill` in `shaders/wgsl/cuju.wgsl`.

mod batch;
mod clever_ffi;
mod context;
mod damage;
mod loader;
mod pipelines;
mod renderer;
mod swapchain;

pub use batch::PATH_FILL_RULE_EVEN_ODD;
pub use cuju_platform::GpuPathFill;
pub use renderer::{
    ChromaLocation, ExternalHardwareBuffer, ExternalHardwareBufferDescription, VulkanRenderer,
    YcbcrColorModel, YcbcrRange, choose_ycbcr_chroma_filter, choose_ycbcr_sampler_filter,
    external_buffer_requires_ycbcr, resolve_external_hardware_buffer_format,
    validate_external_hardware_buffer_dimensions,
};

/// SPIR-V binary compiled at build time from `shaders/wgsl/cuju.wgsl` + `storage.wgsl`.
pub const CUJU_SHADER_SPV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cuju.spv"));

/// Official SPIR-V little-endian magic number.
pub const SPIRV_MAGIC: u32 = 0x0723_0203;

#[cfg(test)]
mod tests;

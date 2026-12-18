// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `TARGET_GRANULARITY`, `acquire_pooled_target`, and `release_pooled_targets` port
// the 64px-granularity pooled offscreen target rounding, clamping, first-unused exact-size reuse,
// and end-of-frame release logic from `SoftwareRenderer.AcquireTarget` / `ReleaseTargets` in
// `src/Fuju.Testing/Rendering/SoftwareRenderer.cs` of Fuju (https://github.com/eimsound/Fuju;
// Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"), modified (translated from C# to Rust by
// the Cuju contributors) and remaining under the Apache License, Version 2.0
// (`LICENSES/Apache-2.0.txt`). Other code in this file is offered under the MIT License.
//
// "line-for-line WGSL-equivalent" below means that this renderer reproduces the shading of
// `shaders/wgsl/cuju.wgsl`, a file derived from Fuju under the Apache License, Version 2.0. The
// per-pixel math, CPU 4x MSAA rasterizer, blur planning, and path packing live in the Clever files
// of `native/cuju-testing/clever/src/software_renderer/`; those files, together with `composite.rs`
// and `frame.rs` in this directory, name their translated or ported functions in their own headers,
// and those portions remain under Apache-2.0. See `NOTICE` and sections 1.1 and 1.5 of
// `THIRD-PARTY-NOTICES.md`.

//! Line-for-line WGSL-equivalent CPU [`cuju_platform::Renderer`] matching `shaders/wgsl/cuju.wgsl`
//! and `cuju-vulkan` draw ordering, 4x MSAA path coverage, separable Gaussian backdrop blur,
//! gamma-space premultiplied blending, and damage-rect incremental redraw.
//!
//! All rasterization, SDF math, blending, path MSAA, blur, damage planning, and scene batching
//! execute in CleverLang (`native/cuju-testing/clever/src/software_renderer/*.clvr`) directly
//! over zero-copy slices of Rust-owned buffers.

mod api;
mod composite;
mod frame;
pub(crate) mod geometry;
pub(crate) mod scene;
mod target;
mod texture;

use cuju_platform::{PlatformError, SurfaceSize};

use crate::clever_ffi::SwPassInfo;
use crate::software_renderer::geometry::{PxRect, round_up_granularity};
use crate::software_renderer::scene::PreparedScene;
use crate::software_renderer::target::Target;
use crate::software_renderer::texture::TextureEntry;

pub use cuju_platform::PATH_FILL_RULE_EVEN_ODD;
const TARGET_GRANULARITY: u32 = 64;

#[derive(Clone, Copy)]
struct PassInfo {
    origin_x: f32,
    origin_y: f32,
    width: u32,
    height: u32,
    bounds: PxRect,
    scissor: PxRect,
}

impl PassInfo {
    #[inline]
    fn to_ffi(self) -> SwPassInfo {
        SwPassInfo {
            originXBits: self.origin_x.to_bits(),
            originYBits: self.origin_y.to_bits(),
            width: self.width,
            height: self.height,
            boundsX: self.bounds.x,
            boundsY: self.bounds.y,
            boundsWidth: self.bounds.width,
            boundsHeight: self.bounds.height,
            scissorX: self.scissor.x,
            scissorY: self.scissor.y,
            scissorWidth: self.scissor.width,
            scissorHeight: self.scissor.height,
        }
    }
}

/// CPU reference renderer implementing [`cuju_platform::Renderer`] with mathematical parity to
/// `shaders/wgsl/cuju.wgsl` and `cuju-vulkan`.
pub struct SoftwareRenderer {
    max_texture_size: u32,
    surface_size: SurfaceSize,
    surface: Target,
    offscreen: Target,

    // Incremental redraw state
    has_frame: bool,
    last_rendered_size: SurfaceSize,
    last_clear_rgba: Option<[f32; 4]>,
    render_count: u64,
    partial_render_count: u64,

    // Textures (slot 0 reserved for TextureId::INVALID)
    textures: Vec<Option<TextureEntry>>,
    free_texture_ids: Vec<u32>,

    // Pooled offscreen targets for layers & backdrop blur
    pool: Vec<Target>,
    layer_targets: Vec<Option<usize>>,
    #[cfg(test)]
    backdrop_blur_count: u64,

    // Path 4x MSAA coverage buffer & winding scratch (passed zero-copy to Clever)
    path_coverage: Vec<u8>,
    path_winding: Vec<u32>,

    // Scratch buffers
    prepared: PreparedScene,
    scratch_damage: Vec<PxRect>,
}

impl Default for SoftwareRenderer {
    fn default() -> Self {
        Self::new(8192)
    }
}

impl SoftwareRenderer {
    /// Creates a new CPU software renderer reporting `max_texture_size`.
    pub fn new(max_texture_size: u32) -> Self {
        Self {
            max_texture_size: max_texture_size.max(1),
            surface_size: SurfaceSize {
                width: 0,
                height: 0,
            },
            surface: Target::default(),
            offscreen: Target::default(),
            has_frame: false,
            last_rendered_size: SurfaceSize {
                width: 0,
                height: 0,
            },
            last_clear_rgba: None,
            render_count: 0,
            partial_render_count: 0,
            textures: vec![None],
            free_texture_ids: Vec::new(),
            pool: Vec::new(),
            layer_targets: Vec::new(),
            #[cfg(test)]
            backdrop_blur_count: 0,
            path_coverage: Vec::new(),
            path_winding: Vec::new(),
            prepared: PreparedScene::default(),
            scratch_damage: Vec::new(),
        }
    }

    /// Current surface size configured via [`Renderer::resize`].
    ///
    /// [`Renderer::resize`]: cuju_platform::Renderer::resize
    pub const fn surface_size(&self) -> SurfaceSize {
        self.surface_size
    }

    /// Total frames rendered via [`Renderer::render`] or [`Self::render_incremental`].
    ///
    /// [`Renderer::render`]: cuju_platform::Renderer::render
    pub const fn render_count(&self) -> u64 {
        self.render_count
    }

    /// Number of frames executed via partial damage-rect redraw in [`Self::render_incremental`].
    pub const fn partial_render_count(&self) -> u64 {
        self.partial_render_count
    }

    #[cfg(test)]
    pub(crate) const fn backdrop_blur_count(&self) -> u64 {
        self.backdrop_blur_count
    }

    #[cfg(test)]
    pub(crate) fn pool_len(&self) -> usize {
        self.pool.len()
    }

    /// Whether a frame has been rendered at the current surface size.
    pub const fn has_frame(&self) -> bool {
        self.has_frame
    }

    /// Direct view of the persistent surface premultiplied RGBA8 pixels.
    pub fn surface_pixels(&self) -> &[u8] {
        let length = (self.surface_size.width as usize) * (self.surface_size.height as usize) * 4;
        &self.surface.pixels[..length.min(self.surface.pixels.len())]
    }

    /// Returns an owned copy of the persistent surface premultiplied RGBA8 pixels.
    pub fn capture_frame(&self) -> Result<Vec<u8>, PlatformError> {
        if !self.has_frame {
            return Err(PlatformError::InvalidArgument(String::from(
                "no frame has been rendered at the current surface size",
            )));
        }
        Ok(self.surface_pixels().to_vec())
    }

    /// Resets incremental redraw history so the next [`Self::render_incremental`] does a full redraw.
    pub fn reset_incremental(&mut self) {
        self.has_frame = false;
        self.last_clear_rgba = None;
    }

    fn acquire_pooled_target(&mut self, width: u32, height: u32) -> usize {
        let aligned_width =
            round_up_granularity(width, TARGET_GRANULARITY).min(self.max_texture_size);
        let aligned_height =
            round_up_granularity(height, TARGET_GRANULARITY).min(self.max_texture_size);
        for (i, target) in self.pool.iter_mut().enumerate() {
            if !target.in_use && target.width == aligned_width && target.height == aligned_height {
                target.in_use = true;
                return i;
            }
        }
        let mut target = Target {
            in_use: true,
            ..Default::default()
        };
        target.ensure(aligned_width, aligned_height);
        self.pool.push(target);
        self.pool.len() - 1
    }

    fn release_pooled_targets(&mut self) {
        for target in &mut self.pool {
            target.in_use = false;
        }
    }
}

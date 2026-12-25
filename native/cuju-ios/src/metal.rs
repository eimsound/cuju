//! Thin iOS / iPadOS wrapper over the shared [`cuju_metal::MetalRenderer`].

use core::ffi::c_void;

use cuju_metal::MetalRenderer;
use cuju_platform::{PlatformError, Renderer, SceneData, SurfaceSize, TextureFormat, TextureId};

/// Native iOS / iPadOS Metal renderer backed by [`cuju_metal::MetalRenderer`].
pub struct IosMetalRenderer {
    inner: MetalRenderer,
}

impl IosMetalRenderer {
    /// Creates an offscreen-only Metal renderer supporting [`Renderer::render_to_pixels`] and all
    /// texture operations without a `CAMetalLayer`.
    pub fn new_offscreen() -> Result<Self, PlatformError> {
        Ok(Self {
            inner: MetalRenderer::new_offscreen()?,
        })
    }

    /// Returns whether a UIKit `CAMetalLayer*` is currently configured as non-opaque (transparent),
    /// reflecting the owning window's active backdrop material and transparency configuration.
    ///
    /// # Safety
    /// `metal_layer` must be null or a valid live `CAMetalLayer*` pointer.
    pub unsafe fn layer_is_transparent(metal_layer: *mut c_void) -> bool {
        unsafe { MetalRenderer::layer_is_transparent(metal_layer) }
    }

    /// Creates a Metal renderer targeting a UIKit `CAMetalLayer*`.
    ///
    /// # Safety
    /// `metal_layer` must be a valid live `CAMetalLayer*` pointer.
    pub unsafe fn new_layer(
        metal_layer: *mut c_void,
        size: SurfaceSize,
        transparent: bool,
    ) -> Result<Self, PlatformError> {
        Ok(Self {
            inner: unsafe {
                MetalRenderer::new_layer_with_transparency(metal_layer, size, transparent)?
            },
        })
    }

    /// Returns whether opt-in preserved-drawable partial redraw is currently enabled.
    pub const fn preserved_drawable_redraw(&self) -> bool {
        self.inner.preserved_drawable_redraw()
    }

    /// Enables or disables opt-in preserved-drawable partial redraw (disabled by default for
    /// safety because `CAMetalLayer.nextDrawable` does not guarantee preserved contents).
    pub fn set_preserved_drawable_redraw(&mut self, enabled: bool) {
        self.inner.set_preserved_drawable_redraw(enabled);
    }
}

impl Renderer for IosMetalRenderer {
    fn max_texture_size(&self) -> u32 {
        self.inner.max_texture_size()
    }

    fn supports_mipmaps(&self) -> bool {
        self.inner.supports_mipmaps()
    }

    fn resize(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
        self.inner.resize(size)
    }

    fn render(&mut self, scene: &SceneData, clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        self.inner.render(scene, clear_rgba)
    }

    fn render_to_pixels(
        &mut self,
        scene: &SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        self.inner
            .render_to_pixels(scene, size, clear_rgba, output_rgba_premultiplied)
    }

    fn create_texture(
        &mut self,
        size: SurfaceSize,
        format: TextureFormat,
        mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        self.inner.create_texture(size, format, mipmapped)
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
            .update_texture(texture, x, y, width, height, pixels)
    }

    fn destroy_texture(&mut self, texture: TextureId) -> Result<(), PlatformError> {
        self.inner.destroy_texture(texture)
    }
}

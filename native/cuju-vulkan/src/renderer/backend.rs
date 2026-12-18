//! [`cuju_platform::Renderer`] implementation forwarding to the presentation, readback, and texture
//! modules.

use cuju_platform::{PlatformError, Renderer, SceneData, SurfaceSize, TextureFormat, TextureId};

use super::VulkanRenderer;
use super::textures::TextureRegion;

impl Renderer for VulkanRenderer {
    fn max_texture_size(&self) -> u32 {
        self.context.max_texture_size
    }

    fn supports_mipmaps(&self) -> bool {
        true
    }

    fn resize(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
        self.resize_surface(size)
    }

    fn render(&mut self, scene: &SceneData, clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        self.present_scene(scene, clear_rgba)
    }

    fn render_to_pixels(
        &mut self,
        scene: &SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        self.render_full_offscreen(scene, size, clear_rgba, output_rgba_premultiplied)
    }

    fn create_texture(
        &mut self,
        size: SurfaceSize,
        format: TextureFormat,
        mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        self.create_sampled_texture(size, format, mipmapped)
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
        let region = TextureRegion {
            x,
            y,
            width,
            height,
        };
        self.upload_texture_region(texture, region, pixels)
    }

    fn destroy_texture(&mut self, texture: TextureId) -> Result<(), PlatformError> {
        self.destroy_sampled_texture(texture)
    }
}

//! `cuju_platform::Renderer` implementation: resize, render, and texture management.

use cuju_platform::{PlatformError, Renderer, SceneData, SurfaceSize, TextureFormat, TextureId};

use crate::clever_ffi;
use crate::software_renderer::SoftwareRenderer;
use crate::software_renderer::frame::premultiply_rgba;
use crate::software_renderer::texture::TextureEntry;

impl Renderer for SoftwareRenderer {
    fn max_texture_size(&self) -> u32 {
        self.max_texture_size
    }

    fn supports_mipmaps(&self) -> bool {
        false
    }

    fn resize(&mut self, size: SurfaceSize) -> Result<(), PlatformError> {
        if size.width > self.max_texture_size || size.height > self.max_texture_size {
            return Err(PlatformError::InvalidArgument(format!(
                "surface size {}x{} exceeds max_texture_size {}",
                size.width, size.height, self.max_texture_size
            )));
        }
        (size.width as usize)
            .checked_mul(size.height as usize)
            .and_then(|pixel_count| pixel_count.checked_mul(4))
            .ok_or_else(|| {
                PlatformError::InvalidArgument(format!(
                    "surface size {}x{} byte length overflow",
                    size.width, size.height
                ))
            })?;
        if size != self.surface_size {
            self.surface_size = size;
            self.has_frame = false;
            self.last_clear_rgba = None;
        }
        Ok(())
    }

    fn render(&mut self, scene: &SceneData, clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        let size = self.surface_size;
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        self.surface.ensure(size.width, size.height);
        self.prepared.prepare(scene, size, self.max_texture_size);

        let clear = premultiply_rgba(clear_rgba);
        let mut target = std::mem::take(&mut self.surface);
        self.draw_prepared(&mut target, size, clear, None);
        self.surface = target;

        self.has_frame = true;
        self.last_rendered_size = size;
        self.last_clear_rgba = Some(clear_rgba);
        self.render_count += 1;
        Ok(())
    }

    fn render_to_pixels(
        &mut self,
        scene: &SceneData,
        size: SurfaceSize,
        clear_rgba: [f32; 4],
        output_premultiplied_rgba: &mut [u8],
    ) -> Result<(), PlatformError> {
        if size.width == 0
            || size.height == 0
            || size.width > self.max_texture_size
            || size.height > self.max_texture_size
        {
            return Err(PlatformError::InvalidArgument(format!(
                "offscreen size {}x{} must be within 1..={}",
                size.width, size.height, self.max_texture_size
            )));
        }
        let needed = (size.width as usize)
            .checked_mul(size.height as usize)
            .and_then(|pixel_count| pixel_count.checked_mul(4))
            .ok_or_else(|| {
                PlatformError::InvalidArgument(String::from("offscreen pixel byte count overflow"))
            })?;
        if output_premultiplied_rgba.len() < needed {
            return Err(PlatformError::InvalidArgument(format!(
                "output buffer too small: got {}, need {needed}",
                output_premultiplied_rgba.len()
            )));
        }

        self.offscreen.ensure(size.width, size.height);
        self.prepared.prepare(scene, size, self.max_texture_size);

        let clear = premultiply_rgba(clear_rgba);
        let mut target = std::mem::take(&mut self.offscreen);
        self.draw_prepared(&mut target, size, clear, None);
        output_premultiplied_rgba[..needed].copy_from_slice(&target.pixels[..needed]);
        self.offscreen = target;
        Ok(())
    }

    fn create_texture(
        &mut self,
        size: SurfaceSize,
        format: TextureFormat,
        _mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        if size.width == 0
            || size.height == 0
            || size.width > self.max_texture_size
            || size.height > self.max_texture_size
        {
            return Err(PlatformError::InvalidArgument(format!(
                "texture size {}x{} must be within 1..={}",
                size.width, size.height, self.max_texture_size
            )));
        }
        let bytes_per_pixel = match format {
            TextureFormat::Alpha8 => 1u32,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => 4u32,
        };
        let total = (size.width as usize)
            .checked_mul(size.height as usize)
            .and_then(|pixel_count| pixel_count.checked_mul(bytes_per_pixel as usize))
            .ok_or_else(|| {
                PlatformError::InvalidArgument(String::from("texture byte size overflow"))
            })?;
        let entry = TextureEntry {
            width: size.width,
            height: size.height,
            format,
            bytes_per_pixel,
            data: vec![0u8; total],
        };
        let id = if let Some(free) = self.free_texture_ids.pop() {
            self.textures[free as usize] = Some(entry);
            free
        } else {
            let next = u32::try_from(self.textures.len()).map_err(|_| {
                PlatformError::Backend(String::from("texture ID space exhausted"))
            })?;
            self.textures.push(Some(entry));
            next
        };
        Ok(TextureId(id))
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
        let entry = self
            .textures
            .get_mut(texture.0 as usize)
            .and_then(|slot| slot.as_mut())
            .ok_or_else(|| {
                PlatformError::InvalidArgument(format!("invalid TextureId({})", texture.0))
            })?;
        if width == 0 || height == 0 {
            return Ok(());
        }
        if x.checked_add(width).is_none_or(|end| end > entry.width)
            || y.checked_add(height).is_none_or(|end| end > entry.height)
        {
            return Err(PlatformError::InvalidArgument(format!(
                "update rect ({x},{y},{width}x{height}) exceeds texture {}x{}",
                entry.width, entry.height
            )));
        }
        let bytes_per_pixel = entry.bytes_per_pixel as usize;
        let row_bytes = (width as usize).checked_mul(bytes_per_pixel).ok_or_else(|| {
            PlatformError::InvalidArgument(String::from("row byte count overflow"))
        })?;
        let needed = row_bytes.checked_mul(height as usize).ok_or_else(|| {
            PlatformError::InvalidArgument(String::from("pixel byte count overflow"))
        })?;
        if pixels.len() < needed {
            return Err(PlatformError::InvalidArgument(format!(
                "pixel slice too small: got {}, need {needed}",
                pixels.len()
            )));
        }

        if entry.format == TextureFormat::Rgba8 {
            // Premultiply straight-alpha RGBA8 on upload in Clever, matching `cuju-vulkan`.
            clever_ffi::sw_texture_upload_premul(
                &pixels[..needed],
                &mut entry.data,
                entry.width,
                x,
                y,
                width,
                height,
            );
        } else {
            let destination_stride = (entry.width as usize) * bytes_per_pixel;
            for row in 0..height as usize {
                let source_row = &pixels[row * row_bytes..(row + 1) * row_bytes];
                let destination_offset =
                    (y as usize + row) * destination_stride + (x as usize) * bytes_per_pixel;
                entry.data[destination_offset..destination_offset + row_bytes]
                    .copy_from_slice(source_row);
            }
        }
        Ok(())
    }

    fn destroy_texture(&mut self, texture: TextureId) -> Result<(), PlatformError> {
        let index = texture.0 as usize;
        if index == 0 || index >= self.textures.len() || self.textures[index].is_none() {
            return Err(PlatformError::InvalidArgument(format!(
                "invalid or already destroyed TextureId({})",
                texture.0
            )));
        }
        self.textures[index] = None;
        self.free_texture_ids.push(texture.0);
        Ok(())
    }
}

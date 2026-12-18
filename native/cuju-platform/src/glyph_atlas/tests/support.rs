//! Mock renderer, mock text system, and virtual text run fixtures.

use std::collections::HashMap;

use crate::SurfaceSize;
use crate::scene::{
    MonoSprite, SceneData, VIRTUAL_FONT_TEX_BOLD, VIRTUAL_FONT_TEX_MONO_BOLD,
    VIRTUAL_FONT_TEX_MONO_REGULAR, VIRTUAL_FONT_TEX_REGULAR,
};
use crate::traits::{Renderer, TextSystem};
use crate::types::{
    GlyphBitmap, PlatformError, ShapedGlyph, TextMetrics, TextureFormat, TextureId,
};

pub(super) struct MockTex {
    pub(super) width: u32,
    pub(super) height: u32,
    format: TextureFormat,
    pub(super) pixels: Vec<u8>,
}

pub(super) struct MockRenderer {
    maximum_texture_size: u32,
    next_id: u32,
    pub(super) textures: HashMap<u32, MockTex>,
    /// Makes `update_texture` fail.
    pub(super) fail_updates: bool,
}

impl MockRenderer {
    pub(super) fn new(maximum_texture_size: u32) -> Self {
        Self {
            maximum_texture_size,
            next_id: 1,
            textures: HashMap::new(),
            fail_updates: false,
        }
    }
}

impl Renderer for MockRenderer {
    fn max_texture_size(&self) -> u32 {
        self.maximum_texture_size
    }

    fn resize(&mut self, _size: SurfaceSize) -> Result<(), PlatformError> {
        Ok(())
    }

    fn render(&mut self, _scene: &SceneData, _clear_rgba: [f32; 4]) -> Result<(), PlatformError> {
        Ok(())
    }

    fn render_to_pixels(
        &mut self,
        _scene: &SceneData,
        _size: SurfaceSize,
        _clear_rgba: [f32; 4],
        _output_rgba_premultiplied: &mut [u8],
    ) -> Result<(), PlatformError> {
        Ok(())
    }

    fn create_texture(
        &mut self,
        size: SurfaceSize,
        format: TextureFormat,
        _mipmapped: bool,
    ) -> Result<TextureId, PlatformError> {
        let bytes_per_pixel = match format {
            TextureFormat::Alpha8 => 1usize,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => 4usize,
        };
        let id = self.next_id;
        self.next_id += 1;
        // Fill with sentinel 0xCC to prove GlyphAtlas explicitly zero-clears fresh pages!
        self.textures.insert(
            id,
            MockTex {
                width: size.width,
                height: size.height,
                format,
                pixels: vec![
                    0xCC;
                    (size.width as usize) * (size.height as usize) * bytes_per_pixel
                ],
            },
        );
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
        if self.fail_updates {
            return Err(PlatformError::Backend(String::from(
                "injected upload failure",
            )));
        }
        let target_texture = self
            .textures
            .get_mut(&texture.0)
            .ok_or_else(|| PlatformError::InvalidArgument(format!("bad tex {}", texture.0)))?;
        let bytes_per_pixel = match target_texture.format {
            TextureFormat::Alpha8 => 1usize,
            TextureFormat::Rgba8 | TextureFormat::Rgba8Premultiplied => 4usize,
        };
        assert!(x + width <= target_texture.width);
        assert!(y + height <= target_texture.height);
        for row in 0..height {
            let source_offset = (row as usize) * (width as usize) * bytes_per_pixel;
            let destination_offset = (((y + row) as usize) * (target_texture.width as usize)
                + (x as usize))
                * bytes_per_pixel;
            let row_length = (width as usize) * bytes_per_pixel;
            target_texture.pixels[destination_offset..destination_offset + row_length]
                .copy_from_slice(&pixels[source_offset..source_offset + row_length]);
        }
        Ok(())
    }

    fn destroy_texture(&mut self, texture: TextureId) -> Result<(), PlatformError> {
        self.textures.remove(&texture.0);
        Ok(())
    }
}

pub(super) struct MockTextSystem {
    pub(super) shaped_inputs: Vec<(u32, f32, String)>,
    pub(super) resolve_queries: Vec<(String, u16, bool)>,
    pub(super) failing_families: Vec<String>,
    pub(super) reject_comma_lists: bool,
    pub(super) rasterize_calls: usize,
    /// Shapes text in place of the mock font where it returns glyphs, positioned in em.
    pub(super) shaper: fn(u32, &str) -> Option<Vec<ShapedGlyph>>,
}

impl MockTextSystem {
    pub(super) fn new() -> Self {
        Self {
            shaped_inputs: Vec::new(),
            resolve_queries: Vec::new(),
            failing_families: Vec::new(),
            reject_comma_lists: false,
            rasterize_calls: 0,
            shaper: |_, _| None,
        }
    }
}

impl TextSystem for MockTextSystem {
    fn resolve_font(
        &mut self,
        family: &str,
        weight: u16,
        italic: bool,
    ) -> Result<u32, PlatformError> {
        self.resolve_queries
            .push((family.to_owned(), weight, italic));
        if self.reject_comma_lists && family.contains(',') {
            return Err(PlatformError::DecodeFailed(format!(
                "mock does not accept comma-separated list '{family}'"
            )));
        }
        let bold_offset = if weight >= 600 { 10 } else { 0 };
        for raw_part in family.split(',') {
            let family_name = raw_part.trim();
            if self
                .failing_families
                .iter()
                .any(|failing| failing == family_name)
            {
                continue;
            }
            let base = match family_name {
                "" => 10,
                "monospace" => 30,
                "Inter" => 50,
                "JetBrains Mono" => 70,
                _ => 90,
            };
            return Ok(base + bold_offset);
        }
        Err(PlatformError::DecodeFailed(format!(
            "mock missing font family '{family}'"
        )))
    }

    fn font_metrics(&self, _font_id: u32, size_pixels: f32) -> Result<TextMetrics, PlatformError> {
        Ok(TextMetrics {
            ascent: size_pixels * 0.8,
            descent: size_pixels * 0.25,
            line_gap: 0.0,
            x_height: size_pixels * 0.5,
            cap_height: size_pixels * 0.72,
            units_per_em: 1000,
        })
    }

    fn shape_text(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        text: &str,
    ) -> Result<Vec<ShapedGlyph>, PlatformError> {
        self.shaped_inputs
            .push((font_id, size_pixels, text.to_owned()));
        if let Some(mut glyphs) = (self.shaper)(font_id, text) {
            for glyph in &mut glyphs {
                glyph.x_offset *= size_pixels;
                glyph.y_offset *= size_pixels;
                glyph.x_advance *= size_pixels;
            }
            return Ok(glyphs);
        }
        Ok(text
            .char_indices()
            .map(|(index, character)| {
                let advance = if character as u32 >= 0x2E80 {
                    size_pixels
                } else {
                    size_pixels * 0.55
                };
                ShapedGlyph {
                    glyph_id: character as u32,
                    cluster: index as u32,
                    x_offset: 0.0,
                    y_offset: 0.0,
                    x_advance: advance,
                    y_advance: 0.0,
                }
            })
            .collect())
    }

    fn rasterize_glyph(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        glyph_id: u32,
    ) -> Result<GlyphBitmap, PlatformError> {
        self.rasterize_calls += 1;
        if glyph_id == ' ' as u32 {
            return Ok(GlyphBitmap {
                width: 0,
                height: 0,
                left: 0,
                top: 0,
                format: TextureFormat::Alpha8,
                pixels: Vec::new(),
            });
        }
        // Color emoji codepoints (e.g. 🚀 U+1F680) emit Rgba8Premultiplied bitmaps.
        if glyph_id >= 0x1F300 {
            let side = size_pixels.round().max(4.0) as u32;
            let mut pixels = vec![0u8; (side * side * 4) as usize];
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.copy_from_slice(&[200, 120, 40, 255]);
            }
            return Ok(GlyphBitmap {
                width: side,
                height: side,
                left: 0,
                top: (side as i32) - 2,
                format: TextureFormat::Rgba8Premultiplied,
                pixels,
            });
        }
        // Tall descender glyph 'g' extends below em-box to exercise damage rect expansion.
        let is_descender = glyph_id == 'g' as u32;
        let width = if glyph_id >= 0x2E80 {
            (size_pixels * 0.85).round().max(4.0) as u32
        } else {
            (size_pixels * 0.5).round().max(3.0) as u32
        };
        let height = if is_descender {
            (size_pixels * 1.1).round().max(6.0) as u32
        } else {
            (size_pixels * 0.72).round().max(4.0) as u32
        };
        let coverage = if font_id == 20 { 255 } else { 200 };
        Ok(GlyphBitmap {
            width,
            height,
            left: 0,
            top: if is_descender {
                (size_pixels * 0.65).round() as i32
            } else {
                height as i32
            },
            format: TextureFormat::Alpha8,
            pixels: vec![coverage; (width * height) as usize],
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_virtual_run_tex(
    scene: &mut SceneData,
    order: u32,
    clip: u32,
    x: f32,
    y: f32,
    text: &str,
    size_pixels: f32,
    scale: f32,
    texture_id: u32,
    color: [f32; 4],
) {
    let mut glyph_x = x;
    for (index, character) in text.chars().enumerate() {
        let cell_width = if character as u32 >= 0x2E80 {
            size_pixels
        } else {
            size_pixels * 0.6
        };
        scene.monochrome_sprites.push(MonoSprite {
            order: order + index as u32,
            clip,
            texture_id,
            layer: 0,
            bounds: [glyph_x, y, cell_width, size_pixels],
            color,
            source: [
                character as u32 as f32,
                size_pixels * scale,
                0.0,
                if index == 0 { 0.0 } else { 1.0 },
            ],
        });
        glyph_x += cell_width;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_virtual_run(
    scene: &mut SceneData,
    order: u32,
    clip: u32,
    x: f32,
    y: f32,
    text: &str,
    size_pixels: f32,
    scale: f32,
    bold: bool,
    color: [f32; 4],
) {
    let texture_id = if bold {
        VIRTUAL_FONT_TEX_BOLD
    } else {
        VIRTUAL_FONT_TEX_REGULAR
    };
    emit_virtual_run_tex(
        scene,
        order,
        clip,
        x,
        y,
        text,
        size_pixels,
        scale,
        texture_id,
        color,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_virtual_mono_run(
    scene: &mut SceneData,
    order: u32,
    clip: u32,
    x: f32,
    y: f32,
    text: &str,
    size_pixels: f32,
    scale: f32,
    bold: bool,
    color: [f32; 4],
) {
    let texture_id = if bold {
        VIRTUAL_FONT_TEX_MONO_BOLD
    } else {
        VIRTUAL_FONT_TEX_MONO_REGULAR
    };
    emit_virtual_run_tex(
        scene,
        order,
        clip,
        x,
        y,
        text,
        size_pixels,
        scale,
        texture_id,
        color,
    );
}

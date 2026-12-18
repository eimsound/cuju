//! Outline (`tiny-skia`) and embedded bitmap glyph rasterization.

use cuju_platform::{GlyphBitmap, PlatformError, TextureFormat};
use skrifa::{DrawMemory, GlyphId, PathSink, ScalerFont};
use skrifa::font::Font;
use skrifa::font::glyph::bitmap::{BitmapGlyph, Origin as BitmapOrigin, Pixels as BitmapPixels};

use crate::imaging::{decode_png, validate_rgba8_dimensions};

fn empty_alpha8_glyph() -> GlyphBitmap {
    GlyphBitmap {
        width: 0,
        height: 0,
        left: 0,
        top: 0,
        format: TextureFormat::Alpha8,
        pixels: Vec::new(),
    }
}

/// Rasterizes a monochrome outline glyph using `skrifa::ScalerFont` -> `tiny_skia::Mask`.
pub(super) fn rasterize_outline_glyph(
    font: &Font,
    glyph_id: GlyphId,
    size_pixels: f32,
) -> Result<GlyphBitmap, PlatformError> {
    let scaler = ScalerFont::force_unhinted(font.clone(), Some(size_pixels));
    let Some(outline) = scaler.outline(glyph_id) else {
        return Ok(empty_alpha8_glyph());
    };

    let mut sink = TinySkiaPathSink::default();
    outline.draw(DrawMemory::Scratch, &mut sink).map_err(|error| {
        PlatformError::DecodeFailed(format!("failed to extract glyph outline: {error}"))
    })?;

    let Some(path) = sink.builder.finish() else {
        return Ok(empty_alpha8_glyph());
    };

    let bounds = path.bounds();
    let minimum_x = bounds.left();
    let maximum_x = bounds.right();
    let minimum_y = bounds.top();
    let maximum_y = bounds.bottom();
    if !minimum_x.is_finite()
        || !maximum_x.is_finite()
        || !minimum_y.is_finite()
        || !maximum_y.is_finite()
    {
        return Ok(empty_alpha8_glyph());
    }

    let left = minimum_x.floor() as i32;
    let top = maximum_y.ceil() as i32;
    let width = (maximum_x.ceil() as i32).saturating_sub(left).max(0) as u32;
    let height = top.saturating_sub(minimum_y.floor() as i32).max(0) as u32;
    if width == 0 || height == 0 {
        return Ok(empty_alpha8_glyph());
    }

    let Some(mut mask) = tiny_skia::Mask::new(width, height) else {
        return Ok(empty_alpha8_glyph());
    };
    let transform =
        tiny_skia::Transform::from_row(1.0, 0.0, 0.0, -1.0, -(left as f32), top as f32);
    mask.fill_path(&path, tiny_skia::FillRule::Winding, true, transform);

    Ok(GlyphBitmap {
        width,
        height,
        left,
        top,
        format: TextureFormat::Alpha8,
        pixels: mask.take(),
    })
}

/// Decodes and scales an embedded color bitmap glyph (`CBDT` or `sbix`) into premultiplied RGBA8.
pub(super) fn rasterize_bitmap_glyph(
    font: &Font,
    bitmap: &BitmapGlyph<'_>,
    size_pixels: f32,
) -> Result<Option<GlyphBitmap>, PlatformError> {
    let units_per_em = f32::from(font.units_per_em().max(1));
    let strike_pixels_per_em_x = f32::from(bitmap.ppem_x().max(1));
    let strike_pixels_per_em_y = f32::from(bitmap.ppem_y().max(1));
    let scale_x = size_pixels / strike_pixels_per_em_x;
    let scale_y = size_pixels / strike_pixels_per_em_y;

    let (source_width, source_height, source_rgba) = match bitmap.pixels() {
        BitmapPixels::Png(png_bytes) => {
            let decoded = decode_png(png_bytes)?;
            (decoded.width, decoded.height, decoded.pixels)
        }
        BitmapPixels::Bgra(bgra) => {
            let width = bgra.width();
            let height = bgra.height();
            let _ = validate_rgba8_dimensions(width, height)?;
            let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for pixel in bgra.data().as_chunks::<4>().0 {
                // CBDT/sbix BGRA is already premultiplied; swap B and R to RGBA.
                rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
            (width, height, rgba)
        }
        BitmapPixels::Mask(_) => return Ok(None),
    };

    if source_width == 0 || source_height == 0 {
        return Ok(None);
    }

    let outer_x = bitmap.x_bearing() as f32 * (size_pixels / units_per_em);
    let outer_y = bitmap.y_bearing() as f32 * (size_pixels / units_per_em);
    let left = (outer_x + bitmap.inner_x_bearing() as f32 * scale_x).round() as i32;
    let inner_top = match bitmap.origin() {
        BitmapOrigin::TopLeft => bitmap.inner_y_bearing(),
        BitmapOrigin::BottomLeft => bitmap.inner_y_bearing() + source_height as i32,
    };
    let top = (outer_y + inner_top as f32 * scale_y).round() as i32;

    let destination_width = ((source_width as f32) * scale_x)
        .round()
        .clamp(1.0, 2048.0) as u32;
    let destination_height = ((source_height as f32) * scale_y)
        .round()
        .clamp(1.0, 2048.0) as u32;

    if destination_width == source_width && destination_height == source_height {
        return Ok(Some(GlyphBitmap {
            width: source_width,
            height: source_height,
            left,
            top,
            format: TextureFormat::Rgba8Premultiplied,
            pixels: source_rgba,
        }));
    }

    let Some(source_pixmap) = tiny_skia::Pixmap::from_vec(
        source_rgba,
        tiny_skia::IntSize::from_wh(source_width, source_height).ok_or_else(|| {
            PlatformError::DecodeFailed(String::from("invalid bitmap glyph source dimensions"))
        })?,
    ) else {
        return Ok(None);
    };
    let Some(mut destination_pixmap) =
        tiny_skia::Pixmap::new(destination_width, destination_height)
    else {
        return Ok(None);
    };

    let blit_scale_x = (destination_width as f32) / (source_width as f32);
    let blit_scale_y = (destination_height as f32) / (source_height as f32);
    let paint = tiny_skia::PixmapPaint {
        opacity: 1.0,
        blend_mode: tiny_skia::BlendMode::Source,
        quality: tiny_skia::FilterQuality::Bilinear,
    };
    destination_pixmap.draw_pixmap(
        0,
        0,
        source_pixmap.as_ref(),
        &paint,
        tiny_skia::Transform::from_scale(blit_scale_x, blit_scale_y),
        None,
    );

    Ok(Some(GlyphBitmap {
        width: destination_width,
        height: destination_height,
        left,
        top,
        format: TextureFormat::Rgba8Premultiplied,
        pixels: destination_pixmap.take(),
    }))
}

#[derive(Default)]
pub(super) struct TinySkiaPathSink {
    pub(super) builder: tiny_skia::PathBuilder,
}

impl PathSink for TinySkiaPathSink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, control_x: f32, control_y: f32, x: f32, y: f32) {
        self.builder.quad_to(control_x, control_y, x, y);
    }

    fn curve_to(
        &mut self,
        first_control_x: f32,
        first_control_y: f32,
        second_control_x: f32,
        second_control_y: f32,
        x: f32,
        y: f32,
    ) {
        self.builder.cubic_to(
            first_control_x,
            first_control_y,
            second_control_x,
            second_control_y,
            x,
            y,
        );
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

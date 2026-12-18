//! COLR color glyph rasterization through a tiny-skia paint sink.

use cuju_platform::{GlyphBitmap, PlatformError, TextureFormat};
use skrifa::{DrawMemory, GlyphId, ScalerFont};
use skrifa::font::Font;
use skrifa::font::glyph::color::{
    Brush as ColrBrush, Color as CpalColor, CompositeMode, Extend, PaintSink as ColrPaintSink,
};

use super::raster::TinySkiaPathSink;

/// Paints a `COLR` v0/v1 vector color glyph onto a `tiny_skia::Pixmap` (`Rgba8Premultiplied`).
pub(super) fn rasterize_colr_glyph(
    font: &Font,
    color_glyph: &skrifa::font::glyph::color::ColorGlyph<'_>,
    size_pixels: f32,
) -> Result<Option<GlyphBitmap>, PlatformError> {
    let Ok(extents) = color_glyph.extents() else {
        return Ok(None);
    };
    if !extents.x_bearing.is_finite()
        || !extents.y_bearing.is_finite()
        || !extents.width.is_finite()
        || !extents.height.is_finite()
        || extents.width <= 0.0
        || extents.height <= 0.0
    {
        return Ok(None);
    }

    let units_per_em = f32::from(font.units_per_em().max(1));
    let scale = size_pixels / units_per_em;

    let minimum_x = extents.x_bearing * scale;
    let maximum_x = (extents.x_bearing + extents.width) * scale;
    let maximum_y = extents.y_bearing * scale;
    let minimum_y = (extents.y_bearing - extents.height) * scale;

    if !minimum_x.is_finite()
        || !maximum_x.is_finite()
        || !maximum_y.is_finite()
        || !minimum_y.is_finite()
    {
        return Ok(None);
    }

    let left = minimum_x.floor() as i32;
    let top = maximum_y.ceil() as i32;
    let width = (maximum_x.ceil() as i32).saturating_sub(left).clamp(1, 2048) as u32;
    let height = top.saturating_sub(minimum_y.floor() as i32).clamp(1, 2048) as u32;

    let Some(pixmap) = tiny_skia::Pixmap::new(width, height) else {
        return Ok(None);
    };

    let palette: Vec<CpalColor> = font
        .palettes()
        .get(0)
        .map(|palette| palette.colors().to_vec())
        .unwrap_or_default();

    let base_transform =
        tiny_skia::Transform::from_row(scale, 0.0, 0.0, -scale, -(left as f32), top as f32);

    let mut painter = TinySkiaColrSink {
        font,
        palette,
        transforms: vec![base_transform],
        clips: Vec::new(),
        layers: vec![pixmap],
        layer_modes: Vec::new(),
    };

    if color_glyph.paint(&mut painter).is_err() {
        return Ok(None);
    }

    let final_pixmap = painter.layers.remove(0);
    // Ensure premultiplied RGBA8 (tiny-skia already stores premultiplied RGBA8).
    let pixels = final_pixmap.take();
    // Guard against completely transparent/empty paint graphs so outline fallback can still run.
    if !pixels.iter().any(|&byte| byte != 0) {
        return Ok(None);
    }

    Ok(Some(GlyphBitmap {
        width,
        height,
        left,
        top,
        format: TextureFormat::Rgba8Premultiplied,
        pixels,
    }))
}

struct TinySkiaColrSink<'a> {
    font: &'a Font,
    palette: Vec<CpalColor>,
    transforms: Vec<tiny_skia::Transform>,
    clips: Vec<Option<tiny_skia::Mask>>,
    layers: Vec<tiny_skia::Pixmap>,
    layer_modes: Vec<CompositeMode>,
}

impl TinySkiaColrSink<'_> {
    fn current_transform(&self) -> tiny_skia::Transform {
        *self.transforms.last().unwrap_or(&tiny_skia::Transform::identity())
    }

    fn current_pixmap_mut(&mut self) -> &mut tiny_skia::Pixmap {
        self.layers
            .last_mut()
            .expect("COLR layer stack is never empty")
    }

    fn resolve_color(&self, palette_index: u16, alpha_multiplier: f32) -> tiny_skia::Color {
        let (r, g, b, a) = if palette_index == 0xFFFF {
            // Foreground color default: opaque white/black; use opaque white so tinting works or dark.
            (255u8, 255u8, 255u8, 255u8)
        } else if let Some(color) = self.palette.get(palette_index as usize) {
            (color.red, color.green, color.blue, color.alpha)
        } else {
            (0, 0, 0, 255)
        };
        let alpha = ((f32::from(a) / 255.0) * alpha_multiplier).clamp(0.0, 1.0);
        tiny_skia::Color::from_rgba(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            alpha,
        )
        .unwrap_or(tiny_skia::Color::BLACK)
    }

    fn glyph_path(&self, glyph: GlyphId) -> Option<tiny_skia::Path> {
        let scaler = ScalerFont::force_unhinted(self.font.clone(), None);
        let outline = scaler.outline(glyph)?;
        let mut sink = TinySkiaPathSink::default();
        outline.draw(DrawMemory::Scratch, &mut sink).ok()?;
        sink.builder.finish()
    }

    fn make_paint(
        &self,
        brush: &ColrBrush<'_>,
        brush_transform: tiny_skia::Transform,
    ) -> Option<tiny_skia::Paint<'static>> {
        let mut paint = tiny_skia::Paint {
            anti_alias: true,
            ..Default::default()
        };
        match brush {
            ColrBrush::Solid {
                palette_index,
                alpha,
            } => {
                paint.set_color(self.resolve_color(*palette_index, *alpha));
                Some(paint)
            }
            ColrBrush::LinearGradient {
                p0: start_point,
                p1: end_point,
                color_stops,
                extend,
            } => {
                let stops: Vec<tiny_skia::GradientStop> = color_stops
                    .iter()
                    .map(|stop| {
                        tiny_skia::GradientStop::new(
                            stop.offset.clamp(0.0, 1.0),
                            self.resolve_color(stop.palette_index, stop.alpha),
                        )
                    })
                    .collect();
                if stops.is_empty() {
                    return None;
                }
                let shader = tiny_skia::LinearGradient::new(
                    tiny_skia::Point::from_xy(start_point.x, start_point.y),
                    tiny_skia::Point::from_xy(end_point.x, end_point.y),
                    stops,
                    convert_spread(*extend),
                    brush_transform,
                )?;
                paint.shader = shader;
                Some(paint)
            }
            ColrBrush::RadialGradient {
                c0: start_center,
                r0: start_radius,
                c1: end_center,
                r1: end_radius,
                color_stops,
                extend,
            } => {
                let stops: Vec<tiny_skia::GradientStop> = color_stops
                    .iter()
                    .map(|stop| {
                        tiny_skia::GradientStop::new(
                            stop.offset.clamp(0.0, 1.0),
                            self.resolve_color(stop.palette_index, stop.alpha),
                        )
                    })
                    .collect();
                if stops.is_empty() || (*start_radius <= 0.0 && *end_radius <= 0.0) {
                    return None;
                }
                let shader = tiny_skia::RadialGradient::new(
                    tiny_skia::Point::from_xy(start_center.x, start_center.y),
                    start_radius.max(0.0),
                    tiny_skia::Point::from_xy(end_center.x, end_center.y),
                    end_radius.max(0.0),
                    stops,
                    convert_spread(*extend),
                    brush_transform,
                )?;
                paint.shader = shader;
                Some(paint)
            }
            ColrBrush::SweepGradient { color_stops, .. } => {
                let first = color_stops.first()?;
                paint.set_color(self.resolve_color(first.palette_index, first.alpha));
                Some(paint)
            }
        }
    }
}

impl ColrPaintSink for TinySkiaColrSink<'_> {
    fn push_transform(&mut self, matrix: skrifa::raw::types::Matrix<f32>) {
        let next = tiny_skia::Transform::from_row(
            matrix.xx, matrix.yx, matrix.xy, matrix.yy, matrix.dx, matrix.dy,
        );
        let combined = self.current_transform().pre_concat(next);
        self.transforms.push(combined);
    }

    fn pop_transform(&mut self) {
        if self.transforms.len() > 1 {
            self.transforms.pop();
        }
    }

    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let width = self.layers[0].width();
        let height = self.layers[0].height();
        let transform = self.current_transform();
        let mask = if let Some(path) = self.glyph_path(glyph) {
            if let Some(Some(previous)) = self.clips.last() {
                let mut combined = previous.clone();
                combined.intersect_path(&path, tiny_skia::FillRule::Winding, true, transform);
                Some(combined)
            } else {
                let mut mask = tiny_skia::Mask::new(width, height);
                if let Some(mask_reference) = mask.as_mut() {
                    mask_reference.fill_path(&path, tiny_skia::FillRule::Winding, true, transform);
                }
                mask
            }
        } else {
            tiny_skia::Mask::new(width, height)
        };
        self.clips.push(mask);
    }

    fn push_clip_box(&mut self, clip_box: skrifa::raw::types::BoundingBox<f32>) {
        let width = self.layers[0].width();
        let height = self.layers[0].height();
        let transform = self.current_transform();
        let mask = if let Some(rectangle) = tiny_skia::Rect::from_ltrb(
            clip_box.x_min,
            clip_box.y_min,
            clip_box.x_max,
            clip_box.y_max,
        ) {
            let path = tiny_skia::PathBuilder::from_rect(rectangle);
            if let Some(Some(previous)) = self.clips.last() {
                let mut combined = previous.clone();
                combined.intersect_path(&path, tiny_skia::FillRule::Winding, true, transform);
                Some(combined)
            } else {
                let mut mask = tiny_skia::Mask::new(width, height);
                if let Some(mask_reference) = mask.as_mut() {
                    mask_reference.fill_path(&path, tiny_skia::FillRule::Winding, true, transform);
                }
                mask
            }
        } else {
            tiny_skia::Mask::new(width, height)
        };
        self.clips.push(mask);
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: ColrBrush<'_>) {
        let transform = self.current_transform();
        let Some(paint) = self.make_paint(&brush, transform) else {
            return;
        };
        let width = self.layers[0].width() as f32;
        let height = self.layers[0].height() as f32;
        let Some(rectangle) = tiny_skia::Rect::from_xywh(0.0, 0.0, width, height) else {
            return;
        };
        let clip_mask = self.clips.last().and_then(|clip| clip.as_ref());
        let pixmap = self.layers.last_mut().expect("layer exists");
        pixmap.fill_rect(
            rectangle,
            &paint,
            tiny_skia::Transform::identity(),
            clip_mask,
        );
    }

    fn push_layer(&mut self, composite_mode: CompositeMode) {
        let width = self.layers[0].width();
        let height = self.layers[0].height();
        if let Some(layer) = tiny_skia::Pixmap::new(width, height) {
            self.layers.push(layer);
            self.layer_modes.push(composite_mode);
        }
    }

    fn pop_layer(&mut self) {
        if self.layers.len() <= 1 {
            return;
        }
        let Some(top_layer) = self.layers.pop() else {
            return;
        };
        let mode = self.layer_modes.pop().unwrap_or(CompositeMode::SrcOver);
        let paint = tiny_skia::PixmapPaint {
            opacity: 1.0,
            blend_mode: convert_composite_mode(mode),
            quality: tiny_skia::FilterQuality::Nearest,
        };
        let destination = self.current_pixmap_mut();
        destination.draw_pixmap(
            0,
            0,
            top_layer.as_ref(),
            &paint,
            tiny_skia::Transform::identity(),
            None,
        );
    }
}

fn convert_spread(extend: Extend) -> tiny_skia::SpreadMode {
    match extend {
        Extend::Pad => tiny_skia::SpreadMode::Pad,
        Extend::Repeat => tiny_skia::SpreadMode::Repeat,
        Extend::Reflect => tiny_skia::SpreadMode::Reflect,
        _ => tiny_skia::SpreadMode::Pad,
    }
}

fn convert_composite_mode(mode: CompositeMode) -> tiny_skia::BlendMode {
    match mode {
        CompositeMode::Clear => tiny_skia::BlendMode::Clear,
        CompositeMode::Src => tiny_skia::BlendMode::Source,
        CompositeMode::Dest => tiny_skia::BlendMode::Destination,
        CompositeMode::SrcOver => tiny_skia::BlendMode::SourceOver,
        CompositeMode::DestOver => tiny_skia::BlendMode::DestinationOver,
        CompositeMode::SrcIn => tiny_skia::BlendMode::SourceIn,
        CompositeMode::DestIn => tiny_skia::BlendMode::DestinationIn,
        CompositeMode::SrcOut => tiny_skia::BlendMode::SourceOut,
        CompositeMode::DestOut => tiny_skia::BlendMode::DestinationOut,
        CompositeMode::SrcAtop => tiny_skia::BlendMode::SourceAtop,
        CompositeMode::DestAtop => tiny_skia::BlendMode::DestinationAtop,
        CompositeMode::Xor => tiny_skia::BlendMode::Xor,
        CompositeMode::Plus => tiny_skia::BlendMode::Plus,
        CompositeMode::Screen => tiny_skia::BlendMode::Screen,
        CompositeMode::Overlay => tiny_skia::BlendMode::Overlay,
        CompositeMode::Darken => tiny_skia::BlendMode::Darken,
        CompositeMode::Lighten => tiny_skia::BlendMode::Lighten,
        CompositeMode::ColorDodge => tiny_skia::BlendMode::ColorDodge,
        CompositeMode::ColorBurn => tiny_skia::BlendMode::ColorBurn,
        CompositeMode::HardLight => tiny_skia::BlendMode::HardLight,
        CompositeMode::SoftLight => tiny_skia::BlendMode::SoftLight,
        CompositeMode::Difference => tiny_skia::BlendMode::Difference,
        CompositeMode::Exclusion => tiny_skia::BlendMode::Exclusion,
        CompositeMode::Multiply => tiny_skia::BlendMode::Multiply,
        CompositeMode::HslHue => tiny_skia::BlendMode::Hue,
        CompositeMode::HslSaturation => tiny_skia::BlendMode::Saturation,
        CompositeMode::HslColor => tiny_skia::BlendMode::Color,
        CompositeMode::HslLuminosity => tiny_skia::BlendMode::Luminosity,
        _ => tiny_skia::BlendMode::SourceOver,
    }
}

//! Deterministic monospace `TextSystem` with a built-in 5x7 ASCII font.
//!
//! Pure font resolution, metrics validation/computation, UTF-8 run shaping, and 5x7 bitmap
//! glyph rasterization live in `native/cuju-testing/clever/src/headless/text_system.clvr`.

use cuju_platform::{
    GlyphBitmap, PlatformError, ShapedGlyph, TextMetrics, TextSystem, TextureFormat,
};

use crate::clever_ffi;

const TS_GLYPH_OK: u32 = 0;
const TS_GLYPH_INVALID_SIZE: u32 = 1;

/// Deterministic fixed-width bitmap [`cuju_platform::TextSystem`] for repeatable headless tests
/// with zero OS font dependencies.
#[derive(Clone, Debug, Default)]
pub struct MonospaceTextSystem {
    resolve_calls: usize,
    shape_calls: usize,
    rasterize_calls: usize,
}

impl MonospaceTextSystem {
    /// Font ID for regular monospace glyphs.
    pub const FONT_REGULAR: u32 = 1;
    /// Font ID for bold monospace glyphs (`weight >= 600`).
    pub const FONT_BOLD: u32 = 2;
    /// Font ID for wide (1.0x em advance) glyphs (`family == "wide"`).
    pub const FONT_WIDE: u32 = 3;
    /// Font ID for italic monospace glyphs.
    pub const FONT_ITALIC: u32 = 4;

    /// Creates a new deterministic monospace text system.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of [`TextSystem::resolve_font`] calls.
    pub const fn resolve_calls(&self) -> usize {
        self.resolve_calls
    }

    /// Number of [`TextSystem::shape_text`] calls.
    pub const fn shape_calls(&self) -> usize {
        self.shape_calls
    }

    /// Number of [`TextSystem::rasterize_glyph`] calls.
    pub const fn rasterize_calls(&self) -> usize {
        self.rasterize_calls
    }

    /// Maximum supported font size in pixels (matching `cuju-services`).
    pub const MAX_FONT_SIZE_PX: f32 = 4096.0;

    fn invalid_font_size_err(size_pixels: f32) -> PlatformError {
        PlatformError::InvalidArgument(format!(
            "font size_px must be finite and in (0, {}], got {size_pixels}",
            Self::MAX_FONT_SIZE_PX
        ))
    }
}

impl TextSystem for MonospaceTextSystem {
    fn resolve_font(
        &mut self,
        family: &str,
        weight: u16,
        italic: bool,
    ) -> Result<u32, PlatformError> {
        self.resolve_calls += 1;
        Ok(clever_ffi::hl_ts_resolve_font(
            family.as_bytes(),
            weight,
            italic,
        ))
    }

    fn font_metrics(&self, font_id: u32, size_pixels: f32) -> Result<TextMetrics, PlatformError> {
        let result = clever_ffi::hl_ts_font_metrics(font_id, size_pixels);
        if result.valid == 0 {
            return Err(Self::invalid_font_size_err(size_pixels));
        }
        Ok(TextMetrics {
            ascent: f32::from_bits(result.ascentBits),
            descent: f32::from_bits(result.descentBits),
            line_gap: f32::from_bits(result.lineGapBits),
            x_height: f32::from_bits(result.xHeightBits),
            cap_height: f32::from_bits(result.capHeightBits),
            units_per_em: result.unitsPerEm,
        })
    }

    fn shape_text(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        text: &str,
    ) -> Result<Vec<ShapedGlyph>, PlatformError> {
        let max_glyphs = text.len();
        let word_capacity = max_glyphs.checked_mul(6).ok_or_else(|| {
            PlatformError::InvalidArgument(String::from("text length overflows shaping buffer"))
        })?;
        let mut output_words = vec![0u32; word_capacity];
        let result =
            clever_ffi::hl_ts_shape_run(font_id, size_pixels, text.as_bytes(), &mut output_words);
        if result.valid == 0 {
            return Err(Self::invalid_font_size_err(size_pixels));
        }
        self.shape_calls += 1;

        let count = (result.glyphCount as usize).min(max_glyphs);
        let mut output = Vec::with_capacity(count);
        for i in 0..count {
            let base = i * 6;
            output.push(ShapedGlyph {
                glyph_id: output_words[base],
                cluster: output_words[base + 1],
                x_offset: f32::from_bits(output_words[base + 2]),
                y_offset: f32::from_bits(output_words[base + 3]),
                x_advance: f32::from_bits(output_words[base + 4]),
                y_advance: f32::from_bits(output_words[base + 5]),
            });
        }
        Ok(output)
    }

    fn rasterize_glyph(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        glyph_id: u32,
    ) -> Result<GlyphBitmap, PlatformError> {
        let plan = clever_ffi::hl_ts_plan_glyph(font_id, size_pixels, glyph_id);
        if plan.status == TS_GLYPH_INVALID_SIZE {
            return Err(Self::invalid_font_size_err(size_pixels));
        }
        self.rasterize_calls += 1;

        if plan.status != TS_GLYPH_OK {
            return Err(PlatformError::InvalidArgument(format!(
                "glyph bitmap dimensions {}x{} overflow",
                plan.width, plan.height
            )));
        }

        if plan.width == 0 || plan.height == 0 {
            return Ok(GlyphBitmap {
                width: 0,
                height: 0,
                left: 0,
                top: 0,
                format: TextureFormat::Alpha8,
                pixels: Vec::new(),
            });
        }

        let byte_length = usize::try_from(plan.byteLength).map_err(|_| {
            PlatformError::InvalidArgument(format!(
                "glyph bitmap dimensions {}x{} overflow",
                plan.width, plan.height
            ))
        })?;
        let mut pixels = vec![0u8; byte_length];
        clever_ffi::hl_ts_rasterize_glyph(glyph_id, plan.width, plan.height, &mut pixels);

        Ok(GlyphBitmap {
            width: plan.width,
            height: plan.height,
            left: plan.left,
            top: plan.top,
            format: TextureFormat::Alpha8,
            pixels,
        })
    }
}

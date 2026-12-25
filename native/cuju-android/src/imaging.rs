//! Android raster image (PNG, JPEG, WebP, GIF) and SVG/SVGZ decoder implementing
//! [`cuju_platform::ImageDecoder`] using workspace pure-Rust codecs.

use std::io::Cursor;
use std::num::NonZeroU64;
use std::sync::{Arc, OnceLock};

use cuju_platform::{DecodedImage, ImageDecoder, PlatformError, TextureFormat};
use image_webp::WebPDecoder;
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// Maximum accepted image width or height in pixels.
pub const MAX_IMAGE_DIMENSION: u32 = 16_384;

/// Maximum accepted pixel count (64 MP -> 256 MiB RGBA8) to guard against decompression bombs.
pub const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;

/// Maximum decoded byte buffer budget passed to underlying decoders.
const MAX_DECODE_BYTES: usize = 256 * 1024 * 1024;

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Android raster image and SVG/SVGZ decoder implementing [`cuju_platform::ImageDecoder`].
#[derive(Debug, Default)]
pub struct AndroidImageDecoder {
    svg_font_database: OnceLock<Arc<resvg::usvg::fontdb::Database>>,
}

impl AndroidImageDecoder {
    /// Creates a new image decoder with a lazily loaded Android SVG font database.
    pub fn new() -> Self {
        Self::default()
    }

    fn font_database(&self) -> Arc<resvg::usvg::fontdb::Database> {
        Arc::clone(self.svg_font_database.get_or_init(|| {
            let mut font_database = resvg::usvg::fontdb::Database::new();
            font_database.load_fonts_dir("/system/fonts");
            Arc::new(font_database)
        }))
    }
}

impl ImageDecoder for AndroidImageDecoder {
    fn decode_raster(&self, data: &[u8]) -> Result<DecodedImage, PlatformError> {
        decode_raster_bytes(data)
    }

    fn decode_svg(
        &self,
        svg_bytes: &[u8],
        width_pixels: u32,
        height_pixels: u32,
    ) -> Result<DecodedImage, PlatformError> {
        decode_svg_with_fontdb(svg_bytes, width_pixels, height_pixels, self.font_database())
    }
}

/// Validates image dimensions and returns the exact RGBA8 byte length (`width * height * 4`).
pub(crate) fn validate_rgba8_dimensions(width: u32, height: u32) -> Result<usize, PlatformError> {
    if width == 0 || height == 0 {
        return Err(PlatformError::InvalidArgument(format!(
            "image dimensions must be non-zero, got {width}x{height}"
        )));
    }
    if width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(PlatformError::DecodeFailed(format!(
            "image dimensions {width}x{height} exceed maximum {MAX_IMAGE_DIMENSION}"
        )));
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or_else(|| PlatformError::DecodeFailed(String::from("image pixel count overflow")))?;
    if pixels > MAX_IMAGE_PIXELS {
        return Err(PlatformError::DecodeFailed(format!(
            "image pixel count {pixels} exceeds limit {MAX_IMAGE_PIXELS}"
        )));
    }
    pixels
        .checked_mul(4)
        .and_then(|byte_count| usize::try_from(byte_count).ok())
        .ok_or_else(|| PlatformError::DecodeFailed(String::from("image byte length overflow")))
}

/// Premultiplies one straight color `channel` by `alpha` with exact rounding.
#[inline]
pub fn premultiply_channel(channel: u8, alpha: u8) -> u8 {
    ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8
}

/// Converts a straight-alpha RGBA8 buffer into premultiplied RGBA8 in place.
pub fn premultiply_rgba8_in_place(rgba: &mut [u8]) {
    for pixels in rgba.as_chunks_mut::<4>().0 {
        let alpha = pixels[3];
        if alpha == 255 {
            continue;
        }
        if alpha == 0 {
            pixels[0] = 0;
            pixels[1] = 0;
            pixels[2] = 0;
        } else {
            pixels[0] = premultiply_channel(pixels[0], alpha);
            pixels[1] = premultiply_channel(pixels[1], alpha);
            pixels[2] = premultiply_channel(pixels[2], alpha);
        }
    }
}

/// Decodes PNG, JPEG, WebP, or GIF (first frame) into premultiplied RGBA8.
pub fn decode_raster_bytes(data: &[u8]) -> Result<DecodedImage, PlatformError> {
    if data.is_empty() {
        return Err(PlatformError::DecodeFailed(String::from(
            "cannot decode empty image buffer",
        )));
    }
    if data.starts_with(&PNG_MAGIC) {
        decode_png(data)
    } else if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        decode_jpeg(data)
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        decode_webp(data)
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        decode_gif(data)
    } else {
        Err(PlatformError::DecodeFailed(String::from(
            "unrecognized raster image magic header",
        )))
    }
}

/// Decodes a PNG image into premultiplied RGBA8.
pub(crate) fn decode_png(data: &[u8]) -> Result<DecodedImage, PlatformError> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    decoder.set_limits(png::Limits {
        bytes: MAX_DECODE_BYTES,
    });

    let mut reader = decoder
        .read_info()
        .map_err(|error| PlatformError::DecodeFailed(format!("PNG header error: {error}")))?;
    let image_information = reader.info();
    let width = image_information.width;
    let height = image_information.height;
    let rgba_byte_length = validate_rgba8_dimensions(width, height)?;

    let raw_byte_length = reader
        .output_buffer_size()
        .ok_or_else(|| PlatformError::DecodeFailed(String::from("PNG output size overflow")))?;
    if raw_byte_length > MAX_DECODE_BYTES {
        return Err(PlatformError::DecodeFailed(format!(
            "PNG decoded size {raw_byte_length} exceeds limit"
        )));
    }

    let mut raw = vec![0u8; raw_byte_length];
    let frame = reader
        .next_frame(&mut raw)
        .map_err(|error| PlatformError::DecodeFailed(format!("PNG frame decode error: {error}")))?;
    let bytes = &raw[..frame.buffer_size()];
    let pixel_count = (width as usize) * (height as usize);

    let pixels = match frame.color_type {
        png::ColorType::Rgba => {
            if bytes.len() < rgba_byte_length {
                return Err(PlatformError::DecodeFailed(String::from(
                    "PNG RGBA buffer shorter than image dimensions",
                )));
            }
            let mut output = bytes[..rgba_byte_length].to_vec();
            premultiply_rgba8_in_place(&mut output);
            output
        }
        png::ColorType::Rgb => {
            let needed = pixel_count * 3;
            if bytes.len() < needed {
                return Err(PlatformError::DecodeFailed(String::from(
                    "PNG RGB buffer shorter than image dimensions",
                )));
            }
            let mut output = Vec::with_capacity(rgba_byte_length);
            for rgb in bytes[..needed].as_chunks::<3>().0 {
                output.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
            output
        }
        png::ColorType::GrayscaleAlpha => {
            let needed = pixel_count * 2;
            if bytes.len() < needed {
                return Err(PlatformError::DecodeFailed(String::from(
                    "PNG LA8 buffer shorter than image dimensions",
                )));
            }
            let mut output = Vec::with_capacity(rgba_byte_length);
            for luma_alpha in bytes[..needed].as_chunks::<2>().0 {
                let pixel = premultiply_channel(luma_alpha[0], luma_alpha[1]);
                output.extend_from_slice(&[pixel, pixel, pixel, luma_alpha[1]]);
            }
            output
        }
        png::ColorType::Grayscale => {
            if bytes.len() < pixel_count {
                return Err(PlatformError::DecodeFailed(String::from(
                    "PNG L8 buffer shorter than image dimensions",
                )));
            }
            let mut output = Vec::with_capacity(rgba_byte_length);
            for &luma in &bytes[..pixel_count] {
                output.extend_from_slice(&[luma, luma, luma, 255]);
            }
            output
        }
        png::ColorType::Indexed => {
            return Err(PlatformError::DecodeFailed(String::from(
                "PNG indexed format was not expanded",
            )));
        }
    };

    Ok(DecodedImage {
        width,
        height,
        format: TextureFormat::Rgba8Premultiplied,
        pixels,
    })
}

/// Decodes a JPEG image via `zune-jpeg` into premultiplied RGBA8 (alpha = 255).
fn decode_jpeg(data: &[u8]) -> Result<DecodedImage, PlatformError> {
    let options = DecoderOptions::new_fast()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(MAX_IMAGE_DIMENSION as usize)
        .set_max_height(MAX_IMAGE_DIMENSION as usize);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options);
    decoder
        .decode_headers()
        .map_err(|error| PlatformError::DecodeFailed(format!("JPEG header error: {error:?}")))?;
    let (width_usize, height_usize) = decoder
        .dimensions()
        .ok_or_else(|| PlatformError::DecodeFailed(String::from("JPEG missing dimensions")))?;
    let width = u32::try_from(width_usize)
        .map_err(|_| PlatformError::DecodeFailed(String::from("JPEG width overflow")))?;
    let height = u32::try_from(height_usize)
        .map_err(|_| PlatformError::DecodeFailed(String::from("JPEG height overflow")))?;
    let rgba_byte_length = validate_rgba8_dimensions(width, height)?;

    let output_size = decoder.output_buffer_size().ok_or_else(|| {
        PlatformError::DecodeFailed(String::from("JPEG output buffer size unavailable"))
    })?;
    if output_size != rgba_byte_length {
        return Err(PlatformError::DecodeFailed(format!(
            "JPEG output buffer size mismatch: expected {rgba_byte_length}, got {output_size}"
        )));
    }

    let mut pixels = vec![0u8; rgba_byte_length];
    decoder
        .decode_into(&mut pixels)
        .map_err(|error| PlatformError::DecodeFailed(format!("JPEG decode error: {error:?}")))?;

    Ok(DecodedImage {
        width,
        height,
        format: TextureFormat::Rgba8Premultiplied,
        pixels,
    })
}

/// Decodes a WebP image via `image-webp` into premultiplied RGBA8.
fn decode_webp(data: &[u8]) -> Result<DecodedImage, PlatformError> {
    let mut decoder = WebPDecoder::new(Cursor::new(data))
        .map_err(|error| PlatformError::DecodeFailed(format!("WebP header error: {error}")))?;
    let (width, height) = decoder.dimensions();
    let rgba_byte_length = validate_rgba8_dimensions(width, height)?;

    let has_alpha = decoder.has_alpha();
    let expected_raw_byte_length = if has_alpha {
        rgba_byte_length
    } else {
        (width as usize) * (height as usize) * 3
    };
    let declared_size = decoder.output_buffer_size().ok_or_else(|| {
        PlatformError::DecodeFailed(String::from("WebP output buffer size overflow"))
    })?;
    if declared_size != expected_raw_byte_length || declared_size > MAX_DECODE_BYTES {
        return Err(PlatformError::DecodeFailed(format!(
            "WebP output size {declared_size} invalid (expected {expected_raw_byte_length})"
        )));
    }

    let mut raw = vec![0u8; expected_raw_byte_length];
    decoder
        .read_image(&mut raw)
        .map_err(|error| PlatformError::DecodeFailed(format!("WebP decode error: {error}")))?;

    let pixels = if has_alpha {
        premultiply_rgba8_in_place(&mut raw);
        raw
    } else {
        let mut output = Vec::with_capacity(rgba_byte_length);
        for rgb in raw.as_chunks::<3>().0 {
            output.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        output
    };

    Ok(DecodedImage {
        width,
        height,
        format: TextureFormat::Rgba8Premultiplied,
        pixels,
    })
}

/// Decodes the first frame of a GIF image into premultiplied RGBA8.
fn decode_gif(data: &[u8]) -> Result<DecodedImage, PlatformError> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    if let Some(limit) = NonZeroU64::new(MAX_DECODE_BYTES as u64) {
        options.set_memory_limit(gif::MemoryLimit::Bytes(limit));
    }

    let mut decoder = options
        .read_info(Cursor::new(data))
        .map_err(|error| PlatformError::DecodeFailed(format!("GIF header error: {error}")))?;
    let canvas_width = u32::from(decoder.width());
    let canvas_height = u32::from(decoder.height());
    let rgba_byte_length = validate_rgba8_dimensions(canvas_width, canvas_height)?;

    let frame = decoder
        .read_next_frame()
        .map_err(|error| PlatformError::DecodeFailed(format!("GIF frame decode error: {error}")))?
        .ok_or_else(|| PlatformError::DecodeFailed(String::from("GIF contains no frames")))?;

    let frame_width = usize::from(frame.width);
    let frame_height = usize::from(frame.height);
    let expected_frame_byte_length = frame_width
        .checked_mul(frame_height)
        .and_then(|pixel_count| pixel_count.checked_mul(4))
        .ok_or_else(|| PlatformError::DecodeFailed(String::from("GIF frame size overflow")))?;
    if frame.buffer.len() < expected_frame_byte_length {
        return Err(PlatformError::DecodeFailed(String::from(
            "GIF frame buffer truncated",
        )));
    }

    let mut pixels = vec![0u8; rgba_byte_length];
    let left = usize::from(frame.left);
    let top = usize::from(frame.top);
    let canvas_width_usize = canvas_width as usize;
    let canvas_height_usize = canvas_height as usize;

    for row in 0..frame_height {
        let destination_y = top + row;
        if destination_y >= canvas_height_usize {
            break;
        }
        let maximum_columns = canvas_width_usize.saturating_sub(left).min(frame_width);
        if maximum_columns == 0 {
            continue;
        }
        let source_start = row * frame_width * 4;
        let destination_start = (destination_y * canvas_width_usize + left) * 4;
        pixels[destination_start..destination_start + maximum_columns * 4]
            .copy_from_slice(&frame.buffer[source_start..source_start + maximum_columns * 4]);
    }

    premultiply_rgba8_in_place(&mut pixels);
    Ok(DecodedImage {
        width: canvas_width,
        height: canvas_height,
        format: TextureFormat::Rgba8Premultiplied,
        pixels,
    })
}

/// Parses an SVG/SVGZ document and rasterizes it to `(width_pixels, height_pixels)` premultiplied
/// RGBA8, blocking all local filesystem and external URL `<image href="..."/>` references while
/// preserving bounded inline `data:` image decoding and `<text>` shaping.
pub fn decode_svg_with_fontdb(
    svg_bytes: &[u8],
    width_pixels: u32,
    height_pixels: u32,
    font_database: Arc<resvg::usvg::fontdb::Database>,
) -> Result<DecodedImage, PlatformError> {
    if svg_bytes.is_empty() {
        return Err(PlatformError::DecodeFailed(String::from(
            "cannot decode empty SVG buffer",
        )));
    }
    let _ = validate_rgba8_dimensions(width_pixels, height_pixels)?;

    let default_data_resolver = resvg::usvg::ImageHrefResolver::default_data_resolver();
    let options = resvg::usvg::Options {
        fontdb: font_database,
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: Box::new(move |mime, data, opts| {
                if data.len() > MAX_DECODE_BYTES {
                    return None;
                }
                default_data_resolver(mime, data, opts)
            }),
            resolve_string: Box::new(|_href, _opts| None),
        },
        ..Default::default()
    };

    let tree = resvg::usvg::Tree::from_data(svg_bytes, &options)
        .map_err(|error| PlatformError::DecodeFailed(format!("SVG parse error: {error}")))?;
    let size = tree.size();
    let source_width = size.width();
    let source_height = size.height();
    if !source_width.is_finite()
        || !source_height.is_finite()
        || source_width <= 0.0
        || source_height <= 0.0
    {
        return Err(PlatformError::DecodeFailed(format!(
            "SVG has invalid root dimensions: {source_width}x{source_height}"
        )));
    }

    let mut pixmap = tiny_skia::Pixmap::new(width_pixels, height_pixels).ok_or_else(|| {
        PlatformError::DecodeFailed(format!(
            "failed to allocate {width_pixels}x{height_pixels} SVG pixmap"
        ))
    })?;
    let scale_x = (width_pixels as f32) / source_width;
    let scale_y = (height_pixels as f32) / source_height;
    let transform = tiny_skia::Transform::from_scale(scale_x, scale_y);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    Ok(DecodedImage {
        width: width_pixels,
        height: height_pixels,
        format: TextureFormat::Rgba8Premultiplied,
        pixels: pixmap.take(),
    })
}

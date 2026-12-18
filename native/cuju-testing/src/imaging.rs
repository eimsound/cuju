//! PPM and PNG image export utilities and pixel-by-pixel image comparison reports.

use std::fmt;
use std::fs;
use std::path::Path;

use cuju_platform::PlatformError;

use crate::clever_ffi;

/// Details of the first pixel exceeding the channel difference tolerance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelMismatch {
    pub x: u32,
    pub y: u32,
    pub expected_rgba: [u8; 4],
    pub actual_rgba: [u8; 4],
    pub channel_difference: u8,
}

/// Detailed report produced by [`compare_images`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageDiffReport {
    pub width: u32,
    pub height: u32,
    pub tolerance: u8,
    pub max_channel_difference: u8,
    pub mismatched_pixels: usize,
    pub first_mismatch: Option<PixelMismatch>,
    /// Visual diff RGBA8 buffer (present when mismatches exist or explicitly requested).
    pub difference_rgba: Option<Vec<u8>>,
}

impl ImageDiffReport {
    /// Returns `true` when zero pixels exceeded `tolerance` on any RGBA channel.
    pub const fn is_match(&self) -> bool {
        self.mismatched_pixels == 0
    }

    /// Formats a human-readable diagnostic summary suitable for test assertion failures.
    pub fn describe(&self) -> String {
        if self.mismatched_pixels == 0 {
            format!(
                "{}x{} images match within tolerance {} (max_channel_diff={})",
                self.width, self.height, self.tolerance, self.max_channel_difference
            )
        } else if let Some(first) = self.first_mismatch {
            format!(
                "{}x{} images differ: {} mismatched pixels > tolerance {} (max_channel_diff={}); \
                 first mismatch at ({}, {}): expected {:?}, actual {:?} (diff={})",
                self.width,
                self.height,
                self.mismatched_pixels,
                self.tolerance,
                self.max_channel_difference,
                first.x,
                first.y,
                first.expected_rgba,
                first.actual_rgba,
                first.channel_difference,
            )
        } else {
            format!(
                "{}x{} images differ: {} mismatched pixels > tolerance {} (max_channel_diff={})",
                self.width,
                self.height,
                self.mismatched_pixels,
                self.tolerance,
                self.max_channel_difference
            )
        }
    }
}

impl fmt::Display for ImageDiffReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.describe())
    }
}

fn validate_rgba_buffer(
    width: u32,
    height: u32,
    rgba: &[u8],
    label: &str,
) -> Result<usize, PlatformError> {
    let plan = clever_ffi::img_plan_ppm(width, height, rgba.len() as u64);
    match plan.status {
        0 => usize::try_from(plan.rgbaLength).map_err(|_| {
            PlatformError::InvalidArgument(format!("{label}: image byte length overflow"))
        }),
        1 => Err(PlatformError::InvalidArgument(format!(
            "{label}: image dimensions must be non-zero, got {width}x{height}"
        ))),
        2 => Err(PlatformError::InvalidArgument(format!(
            "{label}: image byte length overflow"
        ))),
        3 => Err(PlatformError::InvalidArgument(format!(
            "{label}: buffer too small: got {} bytes, need {} for {width}x{height} RGBA8",
            rgba.len(),
            plan.rgbaLength
        ))),
        _ => Err(PlatformError::InvalidArgument(format!(
            "{label}: invalid RGBA buffer"
        ))),
    }
}

/// Encodes premultiplied RGBA8 pixels into a binary PPM (`P6`) byte vector (RGB channels).
pub fn encode_ppm(
    width: u32,
    height: u32,
    premultiplied_rgba: &[u8],
) -> Result<Vec<u8>, PlatformError> {
    let plan = clever_ffi::img_plan_ppm(width, height, premultiplied_rgba.len() as u64);
    if plan.status != 0 {
        let _ = validate_rgba_buffer(width, height, premultiplied_rgba, "encode_ppm")?;
    }
    let total_length = usize::try_from(plan.totalLength).map_err(|_| {
        PlatformError::InvalidArgument(String::from("encode_ppm: image byte length overflow"))
    })?;
    let mut output = vec![0u8; total_length];
    let written = clever_ffi::img_encode_ppm(width, height, premultiplied_rgba, &mut output);
    if written as usize != total_length {
        return Err(PlatformError::InvalidArgument(String::from(
            "encode_ppm: failed to encode PPM payload",
        )));
    }
    Ok(output)
}

/// Decodes a binary PPM (`P6`, maxval 255) byte slice into `(width, height, rgba_bytes)` with
/// opaque alpha (`255`).
pub fn decode_ppm(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), PlatformError> {
    let header = clever_ffi::img_parse_ppm_header(bytes);
    match header.status {
        0 => {}
        1 => {
            return Err(PlatformError::DecodeFailed(String::from(
                "decode_ppm: expected binary PPM P6 magic header",
            )));
        }
        2 => {
            return Err(PlatformError::DecodeFailed(String::from(
                "decode_ppm: malformed PPM P6 header",
            )));
        }
        3 => {
            return Err(PlatformError::DecodeFailed(format!(
                "decode_ppm: unsupported PPM maxval {} (only 255 is supported)",
                header.maximumValue
            )));
        }
        4 => {
            return Err(PlatformError::DecodeFailed(format!(
                "decode_ppm: image dimensions must be non-zero, got {}x{}",
                header.width, header.height
            )));
        }
        5 => {
            return Err(PlatformError::DecodeFailed(String::from(
                "decode_ppm: image byte length overflow",
            )));
        }
        6 => {
            return Err(PlatformError::DecodeFailed(format!(
                "decode_ppm: truncated PPM pixel data for {}x{} image",
                header.width, header.height
            )));
        }
        _ => {
            return Err(PlatformError::DecodeFailed(String::from(
                "decode_ppm: invalid PPM input",
            )));
        }
    }
    let rgba_length = usize::try_from(header.rgbaLength).map_err(|_| {
        PlatformError::DecodeFailed(String::from("decode_ppm: image byte length overflow"))
    })?;
    let mut rgba = vec![0u8; rgba_length];
    let status = clever_ffi::img_decode_ppm(bytes, &mut rgba);
    if status != 0 {
        return Err(PlatformError::DecodeFailed(format!(
            "decode_ppm: decode failed with status {status}"
        )));
    }
    Ok((header.width, header.height, rgba))
}

/// Writes premultiplied RGBA8 pixels to disk as a binary PPM (`P6`) image.
pub fn write_ppm(
    path: impl AsRef<Path>,
    width: u32,
    height: u32,
    premultiplied_rgba: &[u8],
) -> Result<(), PlatformError> {
    let bytes = encode_ppm(width, height, premultiplied_rgba)?;
    write_bytes_with_parents(path.as_ref(), &bytes)
}

/// Encodes premultiplied RGBA8 pixels into PNG bytes using the `png` crate.
pub fn encode_png(
    width: u32,
    height: u32,
    premultiplied_rgba: &[u8],
) -> Result<Vec<u8>, PlatformError> {
    let rgba_length = validate_rgba_buffer(width, height, premultiplied_rgba, "encode_png")?;
    let mut output = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut output, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|error| PlatformError::Backend(format!("PNG header encode failed: {error}")))?;
        writer
            .write_image_data(&premultiplied_rgba[..rgba_length])
            .map_err(|error| PlatformError::Backend(format!("PNG data encode failed: {error}")))?;
    }
    Ok(output)
}

/// Writes premultiplied RGBA8 pixels to disk as a PNG image.
pub fn write_png(
    path: impl AsRef<Path>,
    width: u32,
    height: u32,
    premultiplied_rgba: &[u8],
) -> Result<(), PlatformError> {
    let bytes = encode_png(width, height, premultiplied_rgba)?;
    write_bytes_with_parents(path.as_ref(), &bytes)
}

/// Decodes an RGBA8 PNG byte slice into `(width, height, rgba_bytes)`.
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), PlatformError> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|error| PlatformError::DecodeFailed(format!("PNG info decode failed: {error}")))?;
    let buffer_size = reader.output_buffer_size().ok_or_else(|| {
        PlatformError::DecodeFailed(String::from("PNG output buffer size unavailable"))
    })?;
    let mut buffer = vec![0u8; buffer_size];
    let png_header = reader
        .next_frame(&mut buffer)
        .map_err(|error| PlatformError::DecodeFailed(format!("PNG frame decode failed: {error}")))?;
    let raw = &buffer[..png_header.buffer_size()];
    let rgba = match png_header.color_type {
        png::ColorType::Rgba => raw.to_vec(),
        png::ColorType::Rgb => {
            let mut output =
                Vec::with_capacity((png_header.width as usize) * (png_header.height as usize) * 4);
            for rgb in raw.as_chunks::<3>().0 {
                output.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
            output
        }
        png::ColorType::GrayscaleAlpha => {
            let mut output =
                Vec::with_capacity((png_header.width as usize) * (png_header.height as usize) * 4);
            for grayscale_alpha in raw.as_chunks::<2>().0 {
                output.extend_from_slice(&[
                    grayscale_alpha[0],
                    grayscale_alpha[0],
                    grayscale_alpha[0],
                    grayscale_alpha[1],
                ]);
            }
            output
        }
        png::ColorType::Grayscale => {
            let mut output =
                Vec::with_capacity((png_header.width as usize) * (png_header.height as usize) * 4);
            for &luminance in raw {
                output.extend_from_slice(&[luminance, luminance, luminance, 255]);
            }
            output
        }
        other => {
            return Err(PlatformError::DecodeFailed(format!(
                "unsupported PNG color type {other:?}"
            )));
        }
    };
    Ok((png_header.width, png_header.height, rgba))
}

/// Reads a PNG file from disk into `(width, height, rgba_bytes)`.
pub fn read_png(path: impl AsRef<Path>) -> Result<(u32, u32, Vec<u8>), PlatformError> {
    let bytes = fs::read(path.as_ref())
        .map_err(|error| PlatformError::Backend(format!("failed to read PNG file: {error}")))?;
    decode_png(&bytes)
}

/// Generates a visual diff RGBA8 buffer: matching pixels appear as faded grayscale of `expected`,
/// while pixels exceeding `max_channel_tolerance` are highlighted in bright red proportional to error.
pub fn build_diff_rgba(
    expected: &[u8],
    actual: &[u8],
    width: u32,
    height: u32,
    max_channel_tolerance: u8,
) -> Vec<u8> {
    let Some(pixel_count) = (width as usize).checked_mul(height as usize) else {
        return Vec::new();
    };
    let Some(byte_length) = pixel_count.checked_mul(4) else {
        return Vec::new();
    };
    if expected.len() < byte_length || actual.len() < byte_length {
        return Vec::new();
    }
    if byte_length == 0 {
        return Vec::new();
    }
    let mut difference = vec![0u8; byte_length];
    let status = clever_ffi::img_build_diff_rgba(
        expected,
        actual,
        &mut difference,
        width,
        height,
        max_channel_tolerance,
    );
    if status != 0 {
        return Vec::new();
    }
    difference
}

/// Compares two `width x height` RGBA8 buffers per channel against `max_channel_tolerance`.
///
/// Whenever one or more pixels exceed `max_channel_tolerance`, `difference_rgba` is populated with a
/// visual diff buffer highlighting mismatched pixels.
pub fn compare_images(
    expected: &[u8],
    actual: &[u8],
    width: u32,
    height: u32,
    max_channel_tolerance: u8,
) -> ImageDiffReport {
    let pixel_count = (width as usize).saturating_mul(height as usize);
    let byte_length = pixel_count.saturating_mul(4);
    assert!(
        expected.len() >= byte_length,
        "expected buffer too small: got {}, need {byte_length} for {width}x{height} RGBA8",
        expected.len()
    );
    assert!(
        actual.len() >= byte_length,
        "actual buffer too small: got {}, need {byte_length} for {width}x{height} RGBA8",
        actual.len()
    );

    let result =
        clever_ffi::img_compare_rgba(expected, actual, width, height, max_channel_tolerance);
    let mismatched_pixels = result.mismatchedPixels as usize;
    let first_mismatch = if result.hasFirstMismatch != 0 {
        Some(PixelMismatch {
            x: result.firstX,
            y: result.firstY,
            expected_rgba: result.firstExpectedRgba.to_le_bytes(),
            actual_rgba: result.firstActualRgba.to_le_bytes(),
            channel_difference: result.firstChannelDifference as u8,
        })
    } else {
        None
    };

    let difference_rgba = if mismatched_pixels > 0 {
        Some(build_diff_rgba(
            expected,
            actual,
            width,
            height,
            max_channel_tolerance,
        ))
    } else {
        None
    };

    ImageDiffReport {
        width,
        height,
        tolerance: max_channel_tolerance,
        max_channel_difference: result.maxChannelDifference as u8,
        mismatched_pixels,
        first_mismatch,
        difference_rgba,
    }
}

fn write_bytes_with_parents(path: &Path, bytes: &[u8]) -> Result<(), PlatformError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| {
            PlatformError::Backend(format!(
                "failed to create directory {}: {error}",
                parent.display()
            ))
        })?;
    }
    fs::write(path, bytes).map_err(|error| {
        PlatformError::Backend(format!("failed to write {}: {error}", path.display()))
    })
}

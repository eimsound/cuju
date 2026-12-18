//! iOS / iPadOS ImageIO raster decoder + `resvg`/`tiny-skia` SVG decoder implementing
//! [`cuju_platform::ImageDecoder`].

use core::ffi::c_void;
use core::ptr;
use std::sync::{Arc, OnceLock};

use cuju_platform::{DecodedImage, ImageDecoder, PlatformError, TextureFormat};

use crate::abi::{CGRect, core_text, image_io};
use crate::objc::AutoreleasePool;

const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFAllocatorNull: *const c_void;
    static kCFBooleanTrue: *const c_void;
    static kCFBooleanFalse: *const c_void;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;

    fn CFRelease(cf: *const c_void);
    fn CFDataCreateWithBytesNoCopy(
        allocator: *const c_void,
        bytes: *const u8,
        length: isize,
        bytes_deallocator: *const c_void,
    ) -> *const c_void;
    fn CFNumberCreate(
        allocator: *const c_void,
        the_type: isize,
        value_ptr: *const c_void,
    ) -> *const c_void;
    fn CFNumberGetValue(
        number: *const c_void,
        the_type: isize,
        value_ptr: *mut c_void,
    ) -> bool;
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *const c_void;
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: *const c_void;

    fn CGColorSpaceCreateWithName(name: *const c_void) -> *const c_void;
    fn CGColorSpaceRelease(space: *const c_void);
    fn CGImageGetWidth(image: *const c_void) -> usize;
    fn CGImageGetHeight(image: *const c_void) -> usize;
    fn CGImageRelease(image: *const c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGContextSetBlendMode(ctx: *mut c_void, mode: i32);
    fn CGContextSetInterpolationQuality(ctx: *mut c_void, quality: i32);
    fn CGContextDrawImage(ctx: *mut c_void, rect: CGRect, image: *const c_void);
    fn CGContextRelease(ctx: *mut c_void);
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    static kCGImageSourceShouldCache: *const c_void;
    static kCGImageSourceShouldCacheImmediately: *const c_void;
    static kCGImageSourceCreateThumbnailFromImageAlways: *const c_void;
    static kCGImageSourceCreateThumbnailWithTransform: *const c_void;
    static kCGImageSourceThumbnailMaxPixelSize: *const c_void;
    static kCGImagePropertyPixelWidth: *const c_void;
    static kCGImagePropertyPixelHeight: *const c_void;

    fn CGImageSourceCreateWithData(data: *const c_void, options: *const c_void) -> *const c_void;
    fn CGImageSourceGetCount(src: *const c_void) -> usize;
    fn CGImageSourceGetStatusAtIndex(src: *const c_void, index: usize) -> i32;
    fn CGImageSourceCopyPropertiesAtIndex(
        src: *const c_void,
        index: usize,
        options: *const c_void,
    ) -> *const c_void;
    fn CGImageSourceCreateThumbnailAtIndex(
        src: *const c_void,
        index: usize,
        options: *const c_void,
    ) -> *const c_void;
    fn CGImageSourceCreateImageAtIndex(
        src: *const c_void,
        index: usize,
        options: *const c_void,
    ) -> *const c_void;
}

/// RAII CoreFoundation reference guard (`CFRelease` on drop).
struct CfGuard(*const c_void);

impl Drop for CfGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

/// iOS / iPadOS image decoder backed by ImageIO (`CGImageSource*`) for raster formats
/// (PNG, JPEG, HEIF/HEIC, WebP, GIF, BMP, TIFF, AVIF) and `resvg`/`tiny-skia` for SVG/SVGZ.
#[derive(Debug, Default)]
pub struct ImageIoDecoder {
    svg_fontdb: OnceLock<Arc<resvg::usvg::fontdb::Database>>,
}

impl ImageIoDecoder {
    /// Creates a new stateless ImageIO + SVG decoder.
    pub fn new() -> Self {
        Self::default()
    }

    fn fontdb(&self) -> Arc<resvg::usvg::fontdb::Database> {
        Arc::clone(self.svg_fontdb.get_or_init(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        }))
    }
}

impl ImageDecoder for ImageIoDecoder {
    fn decode_raster(&self, data: &[u8]) -> Result<DecodedImage, PlatformError> {
        if data.is_empty() {
            return Err(PlatformError::DecodeFailed(String::from(
                "cannot decode empty image buffer",
            )));
        }

        let _pool = AutoreleasePool::push();
        let cf_data = unsafe {
            CFDataCreateWithBytesNoCopy(
                ptr::null(),
                data.as_ptr(),
                data.len() as isize,
                kCFAllocatorNull,
            )
        };
        if cf_data.is_null() {
            return Err(PlatformError::DecodeFailed(String::from(
                "CFDataCreateWithBytesNoCopy failed",
            )));
        }
        let _data_guard = CfGuard(cf_data);

        let src_keys = unsafe { [kCGImageSourceShouldCache] };
        let src_vals = unsafe { [kCFBooleanFalse] };
        let src_opts = unsafe {
            CFDictionaryCreate(
                ptr::null(),
                src_keys.as_ptr(),
                src_vals.as_ptr(),
                1,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        };
        let _opts_guard = CfGuard(src_opts);

        let source = unsafe { CGImageSourceCreateWithData(cf_data, src_opts) };
        if source.is_null() {
            return Err(PlatformError::DecodeFailed(String::from(
                "CGImageSourceCreateWithData returned null",
            )));
        }
        let _src_guard = CfGuard(source);

        if unsafe { CGImageSourceGetCount(source) } == 0 {
            return Err(PlatformError::DecodeFailed(String::from(
                "ImageIO source contains zero frames",
            )));
        }
        let status = unsafe { CGImageSourceGetStatusAtIndex(source, 0) };
        if status != image_io::CG_IMAGE_STATUS_COMPLETE {
            return Err(PlatformError::DecodeFailed(format!(
                "ImageIO frame 0 status incomplete ({status})"
            )));
        }

        let max_dim = if let Some((w, h)) = read_header_dimensions(source) {
            let _ = validate_rgba8_dimensions(w, h)?;
            Some(w.max(h) as i32)
        } else {
            None
        };
        let cg_image = create_oriented_cg_image(source, max_dim).ok_or_else(|| {
            PlatformError::DecodeFailed(String::from("ImageIO failed to decode CGImage"))
        })?;

        let result = draw_cg_image_to_premul_srgb(cg_image);
        unsafe { CGImageRelease(cg_image) };
        result
    }

    fn decode_svg(
        &self,
        svg_bytes: &[u8],
        width_pixels: u32,
        height_pixels: u32,
    ) -> Result<DecodedImage, PlatformError> {
        if svg_bytes.is_empty() {
            return Err(PlatformError::DecodeFailed(String::from(
                "cannot decode empty SVG buffer",
            )));
        }
        let _ = validate_rgba8_dimensions(width_pixels, height_pixels)?;

        let options = resvg::usvg::Options {
            fontdb: self.fontdb(),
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
        let transform = tiny_skia::Transform::from_scale(
            width_pixels as f32 / source_width,
            height_pixels as f32 / source_height,
        );
        resvg::render(&tree, transform, &mut pixmap.as_mut());

        Ok(DecodedImage {
            width: width_pixels,
            height: height_pixels,
            format: TextureFormat::Rgba8Premultiplied,
            pixels: pixmap.take(),
        })
    }
}

fn read_header_dimensions(source: *const c_void) -> Option<(u32, u32)> {
    let props = unsafe { CGImageSourceCopyPropertiesAtIndex(source, 0, ptr::null()) };
    if props.is_null() {
        return None;
    }
    let _guard = CfGuard(props);
    let read_dim = |key: *const c_void| -> Option<u32> {
        let num = unsafe { CFDictionaryGetValue(props, key) };
        if num.is_null() {
            return None;
        }
        let mut val: i64 = 0;
        let ok = unsafe {
            CFNumberGetValue(
                num,
                core_text::CF_NUMBER_SINT64_TYPE,
                (&raw mut val).cast::<c_void>(),
            )
        };
        if !ok {
            return None;
        }
        if val <= 0 {
            Some(0)
        } else {
            Some(u32::try_from(val).unwrap_or(u32::MAX))
        }
    };
    let w = read_dim(unsafe { kCGImagePropertyPixelWidth })?;
    let h = read_dim(unsafe { kCGImagePropertyPixelHeight })?;
    Some((w, h))
}

/// Decodes frame 0 with EXIF orientation applied via `CGImageSourceCreateThumbnailAtIndex`,
/// falling back cleanly to `CGImageSourceCreateImageAtIndex` when thumbnail creation returns null.
fn create_oriented_cg_image(source: *const c_void, max_dim: Option<i32>) -> Option<*const c_void> {
    let max_px = max_dim.unwrap_or(MAX_IMAGE_DIMENSION as i32);
    let cf_max = unsafe {
        CFNumberCreate(
            ptr::null(),
            core_text::CF_NUMBER_SINT32_TYPE,
            (&raw const max_px).cast::<c_void>(),
        )
    };
    if !cf_max.is_null() {
        let _max_guard = CfGuard(cf_max);
        let keys = unsafe {
            [
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceShouldCacheImmediately,
                kCGImageSourceThumbnailMaxPixelSize,
            ]
        };
        let vals = unsafe { [kCFBooleanTrue, kCFBooleanTrue, kCFBooleanTrue, cf_max] };
        let thumb_opts = unsafe {
            CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                keys.len() as isize,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        };
        if !thumb_opts.is_null() {
            let _opt_guard = CfGuard(thumb_opts);
            let thumb = unsafe { CGImageSourceCreateThumbnailAtIndex(source, 0, thumb_opts) };
            if !thumb.is_null() {
                return Some(thumb);
            }
        }
    }

    // Fallback when ImageIO declines thumbnail generation (e.g. certain single-frame/exotic formats).
    let direct = unsafe { CGImageSourceCreateImageAtIndex(source, 0, ptr::null()) };
    if direct.is_null() {
        None
    } else {
        Some(direct)
    }
}

fn draw_cg_image_to_premul_srgb(cg_image: *const c_void) -> Result<DecodedImage, PlatformError> {
    let w_usize = unsafe { CGImageGetWidth(cg_image) };
    let h_usize = unsafe { CGImageGetHeight(cg_image) };
    let width = u32::try_from(w_usize)
        .map_err(|_| PlatformError::DecodeFailed(String::from("image width overflow")))?;
    let height = u32::try_from(h_usize)
        .map_err(|_| PlatformError::DecodeFailed(String::from("image height overflow")))?;
    let byte_len = validate_rgba8_dimensions(width, height)?;

    let space = unsafe { CGColorSpaceCreateWithName(kCGColorSpaceSRGB) };
    if space.is_null() {
        return Err(PlatformError::DecodeFailed(String::from(
            "CGColorSpaceCreateWithName(kCGColorSpaceSRGB) failed",
        )));
    }

    let mut pixels = vec![0u8; byte_len];
    let bitmap_info =
        image_io::CG_IMAGE_ALPHA_PREMULTIPLIED_LAST | image_io::CG_BITMAP_BYTE_ORDER_32_BIG;
    let ctx = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast::<c_void>(),
            width as usize,
            height as usize,
            8,
            (width as usize) * 4,
            space,
            bitmap_info,
        )
    };
    unsafe { CGColorSpaceRelease(space) };

    if ctx.is_null() {
        return Err(PlatformError::DecodeFailed(String::from(
            "CGBitmapContextCreate failed",
        )));
    }

    unsafe {
        CGContextSetBlendMode(ctx, image_io::CG_BLEND_MODE_COPY);
        CGContextSetInterpolationQuality(ctx, image_io::CG_INTERPOLATION_HIGH);
        CGContextDrawImage(
            ctx,
            CGRect::new(0.0, 0.0, f64::from(width), f64::from(height)),
            cg_image,
        );
        CGContextRelease(ctx);
    }

    Ok(DecodedImage {
        width,
        height,
        format: TextureFormat::Rgba8Premultiplied,
        pixels,
    })
}

fn validate_rgba8_dimensions(width: u32, height: u32) -> Result<usize, PlatformError> {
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
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| PlatformError::DecodeFailed(String::from("image byte length overflow")))
}

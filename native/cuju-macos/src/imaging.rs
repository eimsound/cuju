//! Native macOS ImageIO raster decoder + `resvg`/`tiny-skia` SVG decoder implementing
//! [`cuju_platform::ImageDecoder`].
//!
//! Raster images (PNG, JPEG, WebP, GIF, HEIF, AVIF, TIFF, BMP) are decoded through ImageIO
//! (`CGImageSourceCreateWithData` → `CGImageSourceCreateThumbnailAtIndex` with transform enabled
//! so EXIF orientation is applied automatically, falling back to `CGImageSourceCreateImageAtIndex`)
//! and drawn into an sRGB premultiplied `RGBA8` `CGBitmapContext`.

use core::ffi::c_void;
use core::ptr;
use std::sync::{Arc, OnceLock};

use cuju_platform::{DecodedImage, ImageDecoder, PlatformError, TextureFormat};

use crate::abi::CGRect;
use crate::abi::core_frameworks;
use crate::objc::AutoreleasePool;

/// Maximum accepted image width or height in pixels.
pub const MAX_IMAGE_DIMENSION: u32 = 16_384;

/// Maximum accepted pixel count (64 MP -> 256 MiB RGBA8) guarding against decompression bombs.
pub const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFDataRef = *const c_void;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFNumberRef = *const c_void;
type CGImageSourceRef = *const c_void;
type CGImageRef = *const c_void;
type CGColorSpaceRef = *const c_void;
type CGContextRef = *const c_void;

unsafe extern "C" {
    static kCFAllocatorNull: CFAllocatorRef;
    static kCFBooleanTrue: CFTypeRef;
    static kCFBooleanFalse: CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;

    static kCGColorSpaceSRGB: CFStringRef;
    static kCGImageSourceShouldCache: CFStringRef;
    static kCGImageSourceShouldCacheImmediately: CFStringRef;
    static kCGImageSourceCreateThumbnailFromImageAlways: CFStringRef;
    static kCGImageSourceCreateThumbnailWithTransform: CFStringRef;
    static kCGImageSourceThumbnailMaxPixelSize: CFStringRef;
    static kCGImagePropertyPixelWidth: CFStringRef;
    static kCGImagePropertyPixelHeight: CFStringRef;
    static kCGImagePropertyOrientation: CFStringRef;

    fn CFRelease(object: CFTypeRef);
    fn CFDataCreateWithBytesNoCopy(
        allocator: CFAllocatorRef,
        bytes: *const u8,
        length: isize,
        bytes_deallocator: CFAllocatorRef,
    ) -> CFDataRef;
    fn CFNumberCreate(
        allocator: CFAllocatorRef,
        number_type: isize,
        value_pointer: *const c_void,
    ) -> CFNumberRef;
    fn CFNumberGetValue(number: CFNumberRef, number_type: isize, value_pointer: *mut c_void) -> u8;
    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        value_count: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    fn CFDictionaryGetValue(dictionary: CFDictionaryRef, key: *const c_void) -> *const c_void;

    fn CGImageSourceCreateWithData(data: CFDataRef, options: CFDictionaryRef) -> CGImageSourceRef;
    fn CGImageSourceGetCount(source: CGImageSourceRef) -> usize;
    fn CGImageSourceGetStatusAtIndex(source: CGImageSourceRef, index: usize) -> i32;
    fn CGImageSourceCopyPropertiesAtIndex(
        source: CGImageSourceRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> CFDictionaryRef;
    fn CGImageSourceCreateThumbnailAtIndex(
        source: CGImageSourceRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> CGImageRef;
    fn CGImageSourceCreateImageAtIndex(
        source: CGImageSourceRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> CGImageRef;

    fn CGImageGetWidth(image: CGImageRef) -> usize;
    fn CGImageGetHeight(image: CGImageRef) -> usize;
    fn CGImageRelease(image: CGImageRef);

    fn CGColorSpaceCreateWithName(name: CFStringRef) -> CGColorSpaceRef;
    fn CGColorSpaceRelease(space: CGColorSpaceRef);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CGColorSpaceRef,
        bitmap_info: u32,
    ) -> CGContextRef;
    fn CGContextDrawImage(context: CGContextRef, rectangle: CGRect, image: CGImageRef);
    fn CGContextRelease(context: CGContextRef);
}

/// Native macOS ImageIO raster + `resvg`/`tiny-skia` SVG image decoder.
#[derive(Debug, Default)]
pub struct ImageIoDecoder {
    svg_font_database: OnceLock<Arc<resvg::usvg::fontdb::Database>>,
}

impl ImageIoDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn font_database(&self) -> Arc<resvg::usvg::fontdb::Database> {
        Arc::clone(self.svg_font_database.get_or_init(|| {
            let mut database = resvg::usvg::fontdb::Database::new();
            database.load_system_fonts();
            Arc::new(database)
        }))
    }
}

fn validate_dimensions(width: u32, height: u32) -> Result<usize, PlatformError> {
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
    let bytes = pixels
        .checked_mul(4)
        .and_then(|byte_count| usize::try_from(byte_count).ok())
        .ok_or_else(|| PlatformError::DecodeFailed(String::from("image byte length overflow")))?;
    Ok(bytes)
}

unsafe fn dictionary_get_i32(dictionary: CFDictionaryRef, key: CFStringRef, default: i32) -> i32 {
    if dictionary.is_null() {
        return default;
    }
    let value = unsafe { CFDictionaryGetValue(dictionary, key) };
    if value.is_null() {
        return default;
    }
    let mut result = default;
    if unsafe {
        CFNumberGetValue(
            value,
            core_frameworks::CF_NUMBER_SINT32_TYPE,
            (&raw mut result).cast::<c_void>(),
        ) != 0
    } {
        result
    } else {
        default
    }
}

impl ImageDecoder for ImageIoDecoder {
    fn decode_raster(&self, data: &[u8]) -> Result<DecodedImage, PlatformError> {
        if data.is_empty() {
            return Err(PlatformError::DecodeFailed(String::from(
                "cannot decode empty image buffer",
            )));
        }
        let _pool = AutoreleasePool::new();

        unsafe {
            let cf_data = CFDataCreateWithBytesNoCopy(
                ptr::null(),
                data.as_ptr(),
                data.len() as isize,
                kCFAllocatorNull,
            );
            if cf_data.is_null() {
                return Err(PlatformError::DecodeFailed(String::from(
                    "CFDataCreateWithBytesNoCopy failed",
                )));
            }

            let cache_key = kCGImageSourceShouldCache;
            let cache_value = kCFBooleanFalse;
            let source_options = CFDictionaryCreate(
                ptr::null(),
                &cache_key,
                &cache_value,
                1,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            );
            let source = CGImageSourceCreateWithData(cf_data, source_options);
            if !source_options.is_null() {
                CFRelease(source_options);
            }
            CFRelease(cf_data);

            if source.is_null() {
                return Err(PlatformError::DecodeFailed(String::from(
                    "CGImageSourceCreateWithData returned null",
                )));
            }

            if CGImageSourceGetCount(source) == 0 {
                CFRelease(source);
                return Err(PlatformError::DecodeFailed(String::from(
                    "image source contains no frames",
                )));
            }
            let status = CGImageSourceGetStatusAtIndex(source, 0);
            if status != core_frameworks::CG_IMAGE_STATUS_COMPLETE {
                CFRelease(source);
                return Err(PlatformError::DecodeFailed(format!(
                    "image data is incomplete or damaged (status={status})"
                )));
            }

            // Read dimensions + EXIF orientation before full decode to guard against bombs.
            let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, ptr::null());
            let mut property_width = dictionary_get_i32(properties, kCGImagePropertyPixelWidth, 0);
            let mut property_height =
                dictionary_get_i32(properties, kCGImagePropertyPixelHeight, 0);
            let orientation = dictionary_get_i32(properties, kCGImagePropertyOrientation, 1);
            if !properties.is_null() {
                CFRelease(properties);
            }
            if (5..=8).contains(&orientation) {
                core::mem::swap(&mut property_width, &mut property_height);
            }
            if property_width > 0
                && property_height > 0
                && let Err(error) =
                    validate_dimensions(property_width as u32, property_height as u32)
            {
                CFRelease(source);
                return Err(error);
            }

            // Use thumbnail creation with transform when EXIF orientation != 1 so ImageIO applies
            // the upright transform cleanly, falling back to `CGImageSourceCreateImageAtIndex` if
            // thumbnail generation returns null or orientation == 1.
            let mut image: CGImageRef =
                if orientation != 1 && property_width > 0 && property_height > 0 {
                    let max_side = property_width.max(property_height);
                    let max_size_number = CFNumberCreate(
                        ptr::null(),
                        core_frameworks::CF_NUMBER_SINT32_TYPE,
                        (&raw const max_side).cast::<c_void>(),
                    );
                    let keys = [
                        kCGImageSourceCreateThumbnailFromImageAlways,
                        kCGImageSourceCreateThumbnailWithTransform,
                        kCGImageSourceShouldCacheImmediately,
                        kCGImageSourceThumbnailMaxPixelSize,
                    ];
                    let values = [
                        kCFBooleanTrue,
                        kCFBooleanTrue,
                        kCFBooleanTrue,
                        max_size_number,
                    ];
                    let thumbnail_options = CFDictionaryCreate(
                        ptr::null(),
                        keys.as_ptr(),
                        values.as_ptr(),
                        4,
                        &raw const kCFTypeDictionaryKeyCallBacks,
                        &raw const kCFTypeDictionaryValueCallBacks,
                    );
                    let thumbnail =
                        CGImageSourceCreateThumbnailAtIndex(source, 0, thumbnail_options);
                    if !thumbnail_options.is_null() {
                        CFRelease(thumbnail_options);
                    }
                    if !max_size_number.is_null() {
                        CFRelease(max_size_number);
                    }
                    thumbnail
                } else {
                    ptr::null()
                };
            if image.is_null() {
                image = CGImageSourceCreateImageAtIndex(source, 0, ptr::null());
            }
            CFRelease(source);

            if image.is_null() {
                return Err(PlatformError::DecodeFailed(String::from(
                    "ImageIO failed to decode CGImage",
                )));
            }

            let width = CGImageGetWidth(image) as u32;
            let height = CGImageGetHeight(image) as u32;
            let byte_length = match validate_dimensions(width, height) {
                Ok(length) => length,
                Err(error) => {
                    CGImageRelease(image);
                    return Err(error);
                }
            };

            let srgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            if srgb.is_null() {
                CGImageRelease(image);
                return Err(PlatformError::DecodeFailed(String::from(
                    "CGColorSpaceCreateWithName(kCGColorSpaceSRGB) failed",
                )));
            }

            let mut pixels = vec![0u8; byte_length];
            let stride = (width as usize) * 4;
            let context = CGBitmapContextCreate(
                pixels.as_mut_ptr().cast::<c_void>(),
                width as usize,
                height as usize,
                8,
                stride,
                srgb,
                core_frameworks::CG_BITMAP_RGBA8_PREMUL,
            );
            CGColorSpaceRelease(srgb);
            if context.is_null() {
                CGImageRelease(image);
                return Err(PlatformError::DecodeFailed(String::from(
                    "CGBitmapContextCreate failed for decoded CGImage",
                )));
            }

            CGContextDrawImage(
                context,
                CGRect::new(0.0, 0.0, f64::from(width), f64::from(height)),
                image,
            );
            CGContextRelease(context);
            CGImageRelease(image);

            Ok(DecodedImage {
                width,
                height,
                format: TextureFormat::Rgba8Premultiplied,
                pixels,
            })
        }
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
        let _ = validate_dimensions(width_pixels, height_pixels)?;

        let options = resvg::usvg::Options {
            fontdb: self.font_database(),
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
            (width_pixels as f32) / source_width,
            (height_pixels as f32) / source_height,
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

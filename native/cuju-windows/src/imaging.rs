//! Windows Imaging Component (`IWICImagingFactory`) raster decoder and `resvg`/`tiny-skia`
//! SVG rasterizer implementing [`cuju_platform::ImageDecoder`].

#![cfg(target_os = "windows")]

use core::ffi::c_void;
use std::sync::{Arc, OnceLock};

use cuju_platform::{DecodedImage, ImageDecoder, PlatformError, TextureFormat};

use crate::abi::{GUID, HRESULT, WICRect, iid, vtable_slot};
use crate::com::{ComPtr, check_hr, vtable_entry};

const CLSCTX_INPROC_SERVER: u32 = 1;
const WIC_DECODE_METADATA_CACHE_ON_DEMAND: i32 = 0;
const WIC_BITMAP_DITHER_TYPE_NONE: i32 = 0;
const WIC_BITMAP_PALETTE_TYPE_CUSTOM: i32 = 0;
const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;
const MAX_DECODE_BYTES: usize = 256 * 1024 * 1024;

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoCreateInstance(
        rclsid: *const GUID,
        p_unk_outer: *mut c_void,
        dw_cls_context: u32,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT;
    fn CoIncrementMTAUsage(p_cookie: *mut isize) -> HRESULT;
}

/// Native Windows raster (WIC) + SVG (`resvg`/`tiny-skia`) image decoder.
pub struct WicImageDecoder {
    svg_fontdb: OnceLock<Arc<resvg::usvg::fontdb::Database>>,
}

impl Default for WicImageDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl WicImageDecoder {
    /// Creates a new `WicImageDecoder` and ensures the process MTA is alive for worker threads.
    pub fn new() -> Self {
        let mut cookie: isize = 0;
        let _ = unsafe { CoIncrementMTAUsage(&mut cookie) };
        Self {
            svg_fontdb: OnceLock::new(),
        }
    }

    fn fontdb(&self) -> Arc<resvg::usvg::fontdb::Database> {
        Arc::clone(self.svg_fontdb.get_or_init(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        }))
    }

    fn create_factory() -> Result<ComPtr, PlatformError> {
        let mut raw: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            CoCreateInstance(
                &iid::CLSID_WICIMAGINGFACTORY2,
                core::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &iid::IWICIMAGINGFACTORY,
                &mut raw,
            )
        };
        check_hr("CoCreateInstance(CLSID_WICImagingFactory2)", hr)?;
        unsafe { ComPtr::from_raw(raw) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("IWICImagingFactory was null"))
        })
    }
}

impl ImageDecoder for WicImageDecoder {
    fn decode_raster(&self, data: &[u8]) -> Result<DecodedImage, PlatformError> {
        if data.is_empty() {
            return Err(PlatformError::DecodeFailed(String::from(
                "cannot decode empty raster image buffer",
            )));
        }
        let byte_len = u32::try_from(data.len()).map_err(|_| {
            PlatformError::DecodeFailed(String::from("image buffer exceeds 4 GiB WIC limit"))
        })?;

        let factory = Self::create_factory()?;

        // 1. Create IWICStream and bind to `data` in memory.
        let mut stream_raw: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    factory.as_ptr(),
                    vtable_slot::IWIC_FACTORY_CREATE_STREAM,
                ));
            f(factory.as_ptr(), &mut stream_raw)
        };
        check_hr("IWICImagingFactory::CreateStream", hr)?;
        let stream: ComPtr = unsafe { ComPtr::from_raw(stream_raw) }.ok_or_else(|| {
            PlatformError::DecodeFailed(String::from("IWICStream pointer was null"))
        })?;

        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const u8, u32) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    stream.as_ptr(),
                    vtable_slot::IWIC_STREAM_INITIALIZE_FROM_MEMORY,
                ));
            f(stream.as_ptr(), data.as_ptr(), byte_len)
        };
        check_hr("IWICStream::InitializeFromMemory", hr)?;

        // 2. Create decoder from stream.
        let mut decoder_raw: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *const GUID,
                i32,
                *mut *mut c_void,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                factory.as_ptr(),
                vtable_slot::IWIC_FACTORY_CREATE_DECODER_FROM_STREAM,
            ));
            f(
                factory.as_ptr(),
                stream.as_ptr(),
                core::ptr::null(),
                WIC_DECODE_METADATA_CACHE_ON_DEMAND,
                &mut decoder_raw,
            )
        };
        check_hr("IWICImagingFactory::CreateDecoderFromStream", hr)?;
        let decoder: ComPtr = unsafe { ComPtr::from_raw(decoder_raw) }.ok_or_else(|| {
            PlatformError::DecodeFailed(String::from("IWICBitmapDecoder pointer was null"))
        })?;

        // 3. Get frame 0.
        let mut frame_raw: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    decoder.as_ptr(),
                    vtable_slot::IWIC_DECODER_GET_FRAME,
                ));
            f(decoder.as_ptr(), 0, &mut frame_raw)
        };
        check_hr("IWICBitmapDecoder::GetFrame(0)", hr)?;
        let frame: ComPtr = unsafe { ComPtr::from_raw(frame_raw) }.ok_or_else(|| {
            PlatformError::DecodeFailed(String::from("IWICBitmapFrameDecode pointer was null"))
        })?;

        // 4. Query dimensions and guard against decompression bombs.
        let mut width: u32 = 0;
        let mut height: u32 = 0;
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    frame.as_ptr(),
                    vtable_slot::IWIC_BITMAP_SOURCE_GET_SIZE,
                ));
            f(frame.as_ptr(), &mut width, &mut height)
        };
        check_hr("IWICBitmapSource::GetSize", hr)?;
        let rgba_len = validate_dimensions(width, height)?;

        // 5. Convert to GUID_WICPixelFormat32bppPBGRA and swizzle B <-> R to premultiplied RGBA8.
        let mut conv_raw: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    factory.as_ptr(),
                    vtable_slot::IWIC_FACTORY_CREATE_FORMAT_CONVERTER,
                ));
            f(factory.as_ptr(), &mut conv_raw)
        };
        check_hr("IWICImagingFactory::CreateFormatConverter", hr)?;
        let converter: ComPtr = unsafe { ComPtr::from_raw(conv_raw) }.ok_or_else(|| {
            PlatformError::DecodeFailed(String::from("IWICFormatConverter pointer was null"))
        })?;

        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *const GUID,
                i32,
                *mut c_void,
                f64,
                i32,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                converter.as_ptr(),
                vtable_slot::IWIC_FORMAT_CONVERTER_INITIALIZE,
            ));
            f(
                converter.as_ptr(),
                frame.as_ptr(),
                &iid::GUID_WICPIXELFORMAT32BPPPBGRA,
                WIC_BITMAP_DITHER_TYPE_NONE,
                core::ptr::null_mut(),
                0.0,
                WIC_BITMAP_PALETTE_TYPE_CUSTOM,
            )
        };
        check_hr("IWICFormatConverter::Initialize(32bppPBGRA)", hr)?;

        let stride = width
            .checked_mul(4)
            .ok_or_else(|| PlatformError::DecodeFailed(String::from("WIC stride overflow")))?;
        let buf_size = u32::try_from(rgba_len)
            .map_err(|_| PlatformError::DecodeFailed(String::from("WIC buffer length overflow")))?;
        let mut pixels = vec![0u8; rgba_len];
        let copy_rect = WICRect {
            x: 0,
            y: 0,
            width: width as i32,
            height: height as i32,
        };
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *const WICRect,
                u32,
                u32,
                *mut u8,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                converter.as_ptr(),
                vtable_slot::IWIC_BITMAP_SOURCE_COPY_PIXELS,
            ));
            f(
                converter.as_ptr(),
                &copy_rect,
                stride,
                buf_size,
                pixels.as_mut_ptr(),
            )
        };
        check_hr("IWICBitmapSource::CopyPixels", hr)?;

        // Swizzle premultiplied BGRA8 -> premultiplied RGBA8 in place.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }

        Ok(DecodedImage {
            width,
            height,
            format: TextureFormat::Rgba8Premultiplied,
            pixels,
        })
    }

    fn decode_svg(
        &self,
        svg_bytes: &[u8],
        width_pixels: u32,
        height_pixels: u32,
    ) -> Result<DecodedImage, PlatformError> {
        decode_svg_with_fontdb(svg_bytes, width_pixels, height_pixels, self.fontdb())
    }
}

/// Parses an SVG/SVGZ document and rasterizes it to `(width_pixels, height_pixels)` premultiplied
/// RGBA8, blocking all local filesystem, UNC, and external URL `<image href="..."/>` references
/// while preserving bounded inline `data:` image decoding and `<text>` shaping.
fn decode_svg_with_fontdb(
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
    let _ = validate_dimensions(width_pixels, height_pixels)?;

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
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale_x, scale_y),
        &mut pixmap.as_mut(),
    );

    Ok(DecodedImage {
        width: width_pixels,
        height: height_pixels,
        format: TextureFormat::Rgba8Premultiplied,
        pixels: pixmap.take(),
    })
}

fn validate_dimensions(width: u32, height: u32) -> Result<usize, PlatformError> {
    if width == 0 || height == 0 {
        return Err(PlatformError::InvalidArgument(format!(
            "image dimensions must be non-zero, got {width}x{height}"
        )));
    }
    if width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(PlatformError::DecodeFailed(format!(
            "image dimensions {width}x{height} exceed limit {MAX_IMAGE_DIMENSION}"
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

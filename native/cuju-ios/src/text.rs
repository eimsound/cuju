//! iOS / iPadOS typography service backed by CoreText (`CTFont*`, `CTLine*`, `CTRun*`) and
//! CoreGraphics bitmap rasterization implementing [`cuju_platform::TextSystem`].

use core::ffi::c_void;
use core::ptr;
use std::collections::HashMap;

use cuju_platform::{
    GlyphBitmap, PlatformError, ShapedGlyph, TextMetrics, TextSystem, TextureFormat,
};

use crate::abi::{CGAffineTransform, CGFloat, CGPoint, CGRect, CGSize, CFRange, core_text, image_io};
use crate::input::utf16_to_utf8_table;
use crate::objc::AutoreleasePool;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;

    fn CFRetain(cf: *const c_void) -> *const c_void;
    fn CFRelease(cf: *const c_void);
    fn CFEqual(cf1: *const c_void, cf2: *const c_void) -> bool;
    fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        num_bytes: isize,
        encoding: u32,
        is_external_representation: bool,
    ) -> *const c_void;
    fn CFNumberCreate(
        allocator: *const c_void,
        the_type: isize,
        value_ptr: *const c_void,
    ) -> *const c_void;
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *const c_void;
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFArrayGetCount(the_array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(the_array: *const c_void, idx: isize) -> *const c_void;
    fn CFAttributedStringCreate(
        alloc: *const c_void,
        str_ref: *const c_void,
        attributes: *const c_void,
    ) -> *const c_void;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: *const c_void;

    fn CGColorSpaceCreateWithName(name: *const c_void) -> *const c_void;
    fn CGColorSpaceRelease(space: *const c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGContextSetAllowsAntialiasing(ctx: *mut c_void, allows: bool);
    fn CGContextSetShouldAntialias(ctx: *mut c_void, should: bool);
    fn CGContextSetAllowsFontSmoothing(ctx: *mut c_void, allows: bool);
    fn CGContextSetShouldSmoothFonts(ctx: *mut c_void, should: bool);
    fn CGContextSetAllowsFontSubpixelPositioning(ctx: *mut c_void, allows: bool);
    fn CGContextSetShouldSubpixelPositionFonts(ctx: *mut c_void, should: bool);
    fn CGContextSetRGBFillColor(ctx: *mut c_void, r: CGFloat, g: CGFloat, b: CGFloat, a: CGFloat);
    fn CGContextRelease(ctx: *mut c_void);
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontAttributeName: *const c_void;
    static kCTFontFamilyNameAttribute: *const c_void;
    static kCTFontTraitsAttribute: *const c_void;
    static kCTFontWeightTrait: *const c_void;
    static kCTFontSymbolicTrait: *const c_void;

    fn CTFontCreateUIFontForLanguage(
        ui_type: u32,
        size: CGFloat,
        language: *const c_void,
    ) -> *const c_void;
    fn CTFontCreateWithFontDescriptor(
        descriptor: *const c_void,
        size: CGFloat,
        matrix: *const CGAffineTransform,
    ) -> *const c_void;
    fn CTFontCreateCopyWithSymbolicTraits(
        font: *const c_void,
        size: CGFloat,
        matrix: *const CGAffineTransform,
        sym_trait_value: u32,
        sym_trait_mask: u32,
    ) -> *const c_void;
    fn CTFontCreateCopyWithAttributes(
        font: *const c_void,
        size: CGFloat,
        matrix: *const CGAffineTransform,
        attributes: *const c_void,
    ) -> *const c_void;
    fn CTFontDescriptorCreateWithAttributes(attributes: *const c_void) -> *const c_void;
    fn CTFontCopyFontDescriptor(font: *const c_void) -> *const c_void;
    fn CTFontGetSymbolicTraits(font: *const c_void) -> u32;
    fn CTFontGetAscent(font: *const c_void) -> CGFloat;
    fn CTFontGetDescent(font: *const c_void) -> CGFloat;
    fn CTFontGetLeading(font: *const c_void) -> CGFloat;
    fn CTFontGetXHeight(font: *const c_void) -> CGFloat;
    fn CTFontGetCapHeight(font: *const c_void) -> CGFloat;
    fn CTFontGetUnitsPerEm(font: *const c_void) -> u32;
    fn CTFontGetBoundingRectsForGlyphs(
        font: *const c_void,
        orientation: u32,
        glyphs: *const u16,
        bounding_rects: *mut CGRect,
        count: isize,
    ) -> CGRect;
    fn CTFontDrawGlyphs(
        font: *const c_void,
        glyphs: *const u16,
        positions: *const CGPoint,
        count: usize,
        context: *mut c_void,
    );

    fn CTLineCreateWithAttributedString(attr_string: *const c_void) -> *const c_void;
    fn CTLineGetGlyphRuns(line: *const c_void) -> *const c_void;

    fn CTRunGetGlyphCount(run: *const c_void) -> isize;
    fn CTRunGetAttributes(run: *const c_void) -> *const c_void;
    fn CTRunGetGlyphs(run: *const c_void, range: CFRange, buffer: *mut u16);
    fn CTRunGetPositions(run: *const c_void, range: CFRange, buffer: *mut CGPoint);
    fn CTRunGetAdvances(run: *const c_void, range: CFRange, buffer: *mut CGSize);
    fn CTRunGetStringIndices(run: *const c_void, range: CFRange, buffer: *mut isize);
}

/// Owned CoreFoundation handle (`CFRelease` on drop).
struct CfHandle(*const c_void);

impl CfHandle {
    unsafe fn from_owned(ptr: *const c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }

    unsafe fn from_retained(ptr: *const c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            let r = unsafe { CFRetain(ptr) };
            if r.is_null() { None } else { Some(Self(r)) }
        }
    }

    const fn as_ptr(&self) -> *const c_void {
        self.0
    }
}

impl Drop for CfHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
            self.0 = ptr::null();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ResolveKey {
    family: String,
    weight: u16,
    italic: bool,
}

struct FontFace {
    descriptor: CfHandle,
    base_font: CfHandle,
    is_color: bool,
}

/// CoreText typography service implementing [`cuju_platform::TextSystem`].
///
/// Fallback faces selected by CoreText during shaping (for CJK, emoji, symbols, etc.) are
/// registered in the face table and encoded in the upper 16 bits of [`ShapedGlyph::glyph_id`]
/// (`0` for the primary face), allowing [`TextSystem::rasterize_glyph`] to render any shaped
/// glyph with its exact face and color format (`Alpha8` or `Rgba8Premultiplied`).
pub struct CoreTextSystem {
    faces: Vec<FontFace>,
    resolve_cache: HashMap<ResolveKey, u32>,
    sized_fonts: HashMap<(u32, u32), CfHandle>,
    srgb_space: *const c_void,
}

impl CoreTextSystem {
    /// Initializes CoreText and registers the default San Francisco system UI font at `font_id = 0`.
    pub fn new() -> Result<Self, PlatformError> {
        let _pool = AutoreleasePool::push();
        let srgb_space = unsafe { CGColorSpaceCreateWithName(kCGColorSpaceSRGB) };
        if srgb_space.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "CGColorSpaceCreateWithName(kCGColorSpaceSRGB) failed",
            )));
        }

        let mut system = Self {
            faces: Vec::new(),
            resolve_cache: HashMap::new(),
            sized_fonts: HashMap::new(),
            srgb_space,
        };
        // Ensure font_id 0 is always the regular system font.
        let _ = system.resolve_font("", 400, false)?;
        Ok(system)
    }

    fn sized_font(&mut self, face_id: u32, size_pixels: f32) -> Result<*const c_void, PlatformError> {
        validate_size_pixels(size_pixels)?;
        let key = (face_id, size_pixels.to_bits());
        if let Some(cached) = self.sized_fonts.get(&key) {
            return Ok(cached.as_ptr());
        }
        let face = self.faces.get(face_id as usize).ok_or_else(|| {
            PlatformError::InvalidArgument(format!("unknown CoreText font_id {face_id}"))
        })?;
        let ct_font = unsafe {
            CTFontCreateWithFontDescriptor(
                face.descriptor.as_ptr(),
                f64::from(size_pixels),
                ptr::null(),
            )
        };
        let handle = unsafe { CfHandle::from_owned(ct_font) }.ok_or_else(|| {
            PlatformError::Backend(format!(
                "CTFontCreateWithFontDescriptor failed for font_id {face_id} at {size_pixels}px"
            ))
        })?;
        let raw = handle.as_ptr();
        self.sized_fonts.insert(key, handle);
        Ok(raw)
    }

    fn register_or_find_run_face(&mut self, run_font: *const c_void) -> u32 {
        let desc = unsafe { CTFontCopyFontDescriptor(run_font) };
        let Some(desc_handle) = (unsafe { CfHandle::from_owned(desc) }) else {
            return 0;
        };
        for (idx, face) in self.faces.iter().enumerate() {
            if unsafe { CFEqual(face.descriptor.as_ptr(), desc_handle.as_ptr()) } {
                return idx as u32;
            }
        }
        let traits = unsafe { CTFontGetSymbolicTraits(run_font) };
        let is_color = (traits & core_text::CT_FONT_TRAIT_COLOR_GLYPHS) != 0;
        let Some(base_font) = (unsafe { CfHandle::from_retained(run_font) }) else {
            return 0;
        };
        let id = self.faces.len() as u32;
        self.faces.push(FontFace {
            descriptor: desc_handle,
            base_font,
            is_color,
        });
        id
    }
}

impl Drop for CoreTextSystem {
    fn drop(&mut self) {
        self.sized_fonts.clear();
        self.faces.clear();
        if !self.srgb_space.is_null() {
            unsafe { CGColorSpaceRelease(self.srgb_space) };
            self.srgb_space = ptr::null();
        }
    }
}

impl TextSystem for CoreTextSystem {
    fn resolve_font(&mut self, family: &str, weight: u16, italic: bool) -> Result<u32, PlatformError> {
        let norm_weight = if weight == 0 {
            400
        } else {
            weight.clamp(100, 900)
        };
        let key = ResolveKey {
            family: family.trim().to_owned(),
            weight: norm_weight,
            italic,
        };
        if let Some(&id) = self.resolve_cache.get(&key) {
            return Ok(id);
        }

        let _pool = AutoreleasePool::push();
        let ct_font = create_ct_font(&key.family, norm_weight, italic).ok_or_else(|| {
            PlatformError::Backend(format!(
                "CoreText failed to resolve font family={:?} weight={} italic={}",
                key.family, norm_weight, italic
            ))
        })?;
        let desc = unsafe { CTFontCopyFontDescriptor(ct_font.as_ptr()) };
        let desc_handle = unsafe { CfHandle::from_owned(desc) }.ok_or_else(|| {
            PlatformError::Backend(String::from("CTFontCopyFontDescriptor returned null"))
        })?;
        let traits = unsafe { CTFontGetSymbolicTraits(ct_font.as_ptr()) };
        let is_color = (traits & core_text::CT_FONT_TRAIT_COLOR_GLYPHS) != 0;

        let id = self.faces.len() as u32;
        self.faces.push(FontFace {
            descriptor: desc_handle,
            base_font: ct_font,
            is_color,
        });
        self.resolve_cache.insert(key, id);
        Ok(id)
    }

    fn font_metrics(&self, font_id: u32, size_pixels: f32) -> Result<TextMetrics, PlatformError> {
        validate_size_pixels(size_pixels)?;
        let face = self.faces.get(font_id as usize).ok_or_else(|| {
            PlatformError::InvalidArgument(format!("unknown CoreText font_id {font_id}"))
        })?;

        let _pool = AutoreleasePool::push();
        let ct_font = unsafe {
            CTFontCreateWithFontDescriptor(
                face.descriptor.as_ptr(),
                f64::from(size_pixels),
                ptr::null(),
            )
        };
        let handle = unsafe { CfHandle::from_owned(ct_font) }.unwrap_or_else(|| {
            // Fallback to scaled metrics from base font if descriptor copy fails.
            unsafe { CfHandle::from_retained(face.base_font.as_ptr()) }
                .expect("base font must be valid")
        });

        let raw = handle.as_ptr();
        let ascent = unsafe { CTFontGetAscent(raw) } as f32;
        let descent = unsafe { CTFontGetDescent(raw) } as f32;
        let line_gap = (unsafe { CTFontGetLeading(raw) } as f32).max(0.0);
        let x_height = unsafe { CTFontGetXHeight(raw) } as f32;
        let cap_height = unsafe { CTFontGetCapHeight(raw) } as f32;
        let units_per_em = unsafe { CTFontGetUnitsPerEm(raw) };

        Ok(TextMetrics {
            ascent,
            descent,
            line_gap,
            x_height,
            cap_height,
            units_per_em,
        })
    }

    fn shape_text(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        text: &str,
    ) -> Result<Vec<ShapedGlyph>, PlatformError> {
        validate_size_pixels(size_pixels)?;
        if text.is_empty() {
            return Ok(Vec::new());
        }

        let _pool = AutoreleasePool::push();
        let font_ptr = self.sized_font(font_id, size_pixels)?;
        let cf_str = unsafe {
            CFStringCreateWithBytes(
                ptr::null(),
                text.as_ptr(),
                text.len() as isize,
                core_text::CF_STRING_ENCODING_UTF8,
                false,
            )
        };
        let str_guard = unsafe { CfHandle::from_owned(cf_str) }.ok_or_else(|| {
            PlatformError::Backend(String::from("CFStringCreateWithBytes failed"))
        })?;

        let keys = unsafe { [kCTFontAttributeName] };
        let vals = [font_ptr];
        let attrs = unsafe {
            CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                1,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        };
        let attrs_guard = unsafe { CfHandle::from_owned(attrs) }.ok_or_else(|| {
            PlatformError::Backend(String::from("CFDictionaryCreate failed"))
        })?;

        let attr_str =
            unsafe { CFAttributedStringCreate(ptr::null(), str_guard.as_ptr(), attrs_guard.as_ptr()) };
        let attr_guard = unsafe { CfHandle::from_owned(attr_str) }.ok_or_else(|| {
            PlatformError::Backend(String::from("CFAttributedStringCreate failed"))
        })?;

        let line = unsafe { CTLineCreateWithAttributedString(attr_guard.as_ptr()) };
        let Some(line_guard) = (unsafe { CfHandle::from_owned(line) }) else {
            return Ok(Vec::new());
        };

        // O(N) single-pass UTF-16 code unit -> UTF-8 byte offset lookup table.
        let utf16_table = utf16_to_utf8_table(text);
        let max_utf16 = utf16_table.len().saturating_sub(1);

        let runs = unsafe { CTLineGetGlyphRuns(line_guard.as_ptr()) };
        if runs.is_null() {
            return Ok(Vec::new());
        }
        let run_count = unsafe { CFArrayGetCount(runs) };
        let mut out = Vec::new();
        let mut pen_x = 0.0f64;

        let mut glyphs_buf: Vec<u16> = Vec::new();
        let mut positions_buf: Vec<CGPoint> = Vec::new();
        let mut advances_buf: Vec<CGSize> = Vec::new();
        let mut indices_buf: Vec<isize> = Vec::new();

        for r in 0..run_count {
            let run = unsafe { CFArrayGetValueAtIndex(runs, r) };
            if run.is_null() {
                continue;
            }
            let count = unsafe { CTRunGetGlyphCount(run) };
            if count <= 0 {
                continue;
            }
            let n = count as usize;

            let run_attrs = unsafe { CTRunGetAttributes(run) };
            let run_font = if run_attrs.is_null() {
                font_ptr
            } else {
                let f = unsafe { CFDictionaryGetValue(run_attrs, kCTFontAttributeName) };
                if f.is_null() { font_ptr } else { f }
            };

            let resolved_face = if run_font == font_ptr
                || unsafe { CFEqual(run_font, font_ptr) }
            {
                font_id
            } else {
                self.register_or_find_run_face(run_font)
            };
            let face_prefix = if resolved_face == font_id {
                0u32
            } else {
                (resolved_face + 1) << 16
            };

            glyphs_buf.resize(n, 0);
            positions_buf.resize(n, CGPoint::ZERO);
            advances_buf.resize(n, CGSize::ZERO);
            indices_buf.resize(n, 0);

            let range = CFRange::new(0, count);
            unsafe {
                CTRunGetGlyphs(run, range, glyphs_buf.as_mut_ptr());
                CTRunGetPositions(run, range, positions_buf.as_mut_ptr());
                CTRunGetAdvances(run, range, advances_buf.as_mut_ptr());
                CTRunGetStringIndices(run, range, indices_buf.as_mut_ptr());
            }

            for i in 0..n {
                let raw_gid = u32::from(glyphs_buf[i]);
                let encoded_gid = face_prefix | raw_gid;
                let utf16_idx = (indices_buf[i].max(0) as usize).min(max_utf16);
                let cluster = utf16_table[utf16_idx] as u32;

                // CoreText coordinates are Y-up (matching Cuju `ShapedGlyph::{y_offset, y_advance}`).
                let x_offset = (positions_buf[i].x - pen_x) as f32;
                let y_offset = positions_buf[i].y as f32;
                let x_advance = advances_buf[i].width as f32;
                let y_advance = advances_buf[i].height as f32;
                pen_x += advances_buf[i].width;

                out.push(ShapedGlyph {
                    glyph_id: encoded_gid,
                    cluster,
                    x_offset,
                    y_offset,
                    x_advance,
                    y_advance,
                });
            }
        }

        Ok(out)
    }

    fn rasterize_glyph(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        glyph_id: u32,
    ) -> Result<GlyphBitmap, PlatformError> {
        validate_size_pixels(size_pixels)?;
        let _pool = AutoreleasePool::push();

        let fallback_tag = glyph_id >> 16;
        let raw_glyph = (glyph_id & 0xFFFF) as u16;
        let target_face_id = if fallback_tag == 0 {
            font_id
        } else {
            fallback_tag - 1
        };

        let is_color = self
            .faces
            .get(target_face_id as usize)
            .ok_or_else(|| {
                PlatformError::InvalidArgument(format!("unknown CoreText font_id {target_face_id}"))
            })?
            .is_color;
        let font_ptr = self.sized_font(target_face_id, size_pixels)?;

        let mut bbox = CGRect::ZERO;
        unsafe {
            CTFontGetBoundingRectsForGlyphs(
                font_ptr,
                core_text::CT_FONT_ORIENTATION_DEFAULT,
                &raw const raw_glyph,
                &raw mut bbox,
                1,
            );
        }

        if !bbox.size.width.is_finite()
            || !bbox.size.height.is_finite()
            || bbox.size.width <= 0.0
            || bbox.size.height <= 0.0
        {
            return Ok(GlyphBitmap {
                width: 0,
                height: 0,
                left: 0,
                top: 0,
                format: if is_color {
                    TextureFormat::Rgba8Premultiplied
                } else {
                    TextureFormat::Alpha8
                },
                pixels: Vec::new(),
            });
        }

        // Pad 1px around bounding box so anti-aliased fringes are never clipped.
        let min_x = bbox.origin.x.floor() as i32 - 1;
        let min_y = bbox.origin.y.floor() as i32 - 1;
        let max_x = (bbox.origin.x + bbox.size.width).ceil() as i32 + 1;
        let max_y = (bbox.origin.y + bbox.size.height).ceil() as i32 + 1;

        let width = (max_x - min_x).clamp(1, 2048) as u32;
        let height = (max_y - min_y).clamp(1, 2048) as u32;

        // CoreGraphics origin is bottom-left (Y-up); positive-above-baseline `top = max_y` matches
        // `cuju_platform::GlyphAtlas` (`dst_y = baseline_y - glyph.y_offset - cached.top`).
        let draw_pos = CGPoint::new(-f64::from(min_x), -f64::from(min_y));

        if is_color {
            let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
            let bitmap_info =
                image_io::CG_IMAGE_ALPHA_PREMULTIPLIED_LAST | image_io::CG_BITMAP_BYTE_ORDER_32_BIG;
            let ctx = unsafe {
                CGBitmapContextCreate(
                    pixels.as_mut_ptr().cast::<c_void>(),
                    width as usize,
                    height as usize,
                    8,
                    (width as usize) * 4,
                    self.srgb_space,
                    bitmap_info,
                )
            };
            if ctx.is_null() {
                return Err(PlatformError::Backend(String::from(
                    "CGBitmapContextCreate failed for color glyph",
                )));
            }
            unsafe {
                CGContextSetAllowsAntialiasing(ctx, true);
                CGContextSetShouldAntialias(ctx, true);
                CTFontDrawGlyphs(font_ptr, &raw const raw_glyph, &raw const draw_pos, 1, ctx);
                CGContextRelease(ctx);
            }
            Ok(GlyphBitmap {
                width,
                height,
                left: min_x,
                top: max_y,
                format: TextureFormat::Rgba8Premultiplied,
                pixels,
            })
        } else {
            let mut pixels = vec![0u8; (width as usize) * (height as usize)];
            let ctx = unsafe {
                CGBitmapContextCreate(
                    pixels.as_mut_ptr().cast::<c_void>(),
                    width as usize,
                    height as usize,
                    8,
                    width as usize,
                    ptr::null(),
                    image_io::CG_IMAGE_ALPHA_ONLY,
                )
            };
            if ctx.is_null() {
                return Err(PlatformError::Backend(String::from(
                    "CGBitmapContextCreate failed for alpha glyph",
                )));
            }
            unsafe {
                CGContextSetAllowsAntialiasing(ctx, true);
                CGContextSetShouldAntialias(ctx, true);
                CGContextSetAllowsFontSmoothing(ctx, false);
                CGContextSetShouldSmoothFonts(ctx, false);
                CGContextSetAllowsFontSubpixelPositioning(ctx, true);
                CGContextSetShouldSubpixelPositionFonts(ctx, true);
                CGContextSetRGBFillColor(ctx, 1.0, 1.0, 1.0, 1.0);
                CTFontDrawGlyphs(font_ptr, &raw const raw_glyph, &raw const draw_pos, 1, ctx);
                CGContextRelease(ctx);
            }
            Ok(GlyphBitmap {
                width,
                height,
                left: min_x,
                top: max_y,
                format: TextureFormat::Alpha8,
                pixels,
            })
        }
    }
}

fn validate_size_pixels(size_pixels: f32) -> Result<(), PlatformError> {
    if !size_pixels.is_finite() || size_pixels <= 0.0 || size_pixels > 4096.0 {
        return Err(PlatformError::InvalidArgument(format!(
            "font size must be finite and in (0, 4096], got {size_pixels}"
        )));
    }
    Ok(())
}

/// Maps CSS font weight (`100..=900`) to CoreText normalized weight trait (`-1.0..=1.0`).
fn css_weight_to_ct_trait(weight: u16) -> f64 {
    match weight {
        0..=149 => -0.8,
        150..=249 => -0.6,
        250..=349 => -0.4,
        350..=449 => 0.0,
        450..=549 => 0.23,
        550..=649 => 0.3,
        650..=749 => 0.4,
        750..=849 => 0.56,
        _ => 0.62,
    }
}

fn create_ct_font(family: &str, weight: u16, italic: bool) -> Option<CfHandle> {
    let ct_weight = css_weight_to_ct_trait(weight);
    let sym_traits: u32 = if italic {
        core_text::CT_FONT_TRAIT_ITALIC
    } else {
        0
    } | if weight >= 650 {
        core_text::CT_FONT_TRAIT_BOLD
    } else {
        0
    };

    let cf_weight = unsafe {
        CFNumberCreate(
            ptr::null(),
            core_text::CF_NUMBER_FLOAT64_TYPE,
            (&raw const ct_weight).cast::<c_void>(),
        )
    };
    let cf_sym = unsafe {
        CFNumberCreate(
            ptr::null(),
            core_text::CF_NUMBER_SINT32_TYPE,
            (&raw const sym_traits).cast::<c_void>(),
        )
    };
    let _w_guard = unsafe { CfHandle::from_owned(cf_weight) };
    let _s_guard = unsafe { CfHandle::from_owned(cf_sym) };

    let traits_dict = if !cf_weight.is_null() && !cf_sym.is_null() {
        let t_keys = unsafe { [kCTFontWeightTrait, kCTFontSymbolicTrait] };
        let t_vals = [cf_weight, cf_sym];
        let dict = unsafe {
            CFDictionaryCreate(
                ptr::null(),
                t_keys.as_ptr(),
                t_vals.as_ptr(),
                2,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        };
        unsafe { CfHandle::from_owned(dict) }
    } else {
        None
    };

    // Named family lookup via CTFontDescriptor
    if !family.is_empty() && !family.eq_ignore_ascii_case("system-ui") {
        let cf_fam = unsafe {
            CFStringCreateWithBytes(
                ptr::null(),
                family.as_ptr(),
                family.len() as isize,
                core_text::CF_STRING_ENCODING_UTF8,
                false,
            )
        };
        if let Some(fam_guard) = unsafe { CfHandle::from_owned(cf_fam) } {
            let desc = if let Some(ref tdict) = traits_dict {
                let keys = unsafe { [kCTFontFamilyNameAttribute, kCTFontTraitsAttribute] };
                let vals = [fam_guard.as_ptr(), tdict.as_ptr()];
                let attrs = unsafe {
                    CFDictionaryCreate(
                        ptr::null(),
                        keys.as_ptr(),
                        vals.as_ptr(),
                        2,
                        &raw const kCFTypeDictionaryKeyCallBacks,
                        &raw const kCFTypeDictionaryValueCallBacks,
                    )
                };
                if let Some(a_guard) = unsafe { CfHandle::from_owned(attrs) } {
                    unsafe { CfHandle::from_owned(CTFontDescriptorCreateWithAttributes(a_guard.as_ptr())) }
                } else {
                    None
                }
            } else {
                let keys = unsafe { [kCTFontFamilyNameAttribute] };
                let vals = [fam_guard.as_ptr()];
                let attrs = unsafe {
                    CFDictionaryCreate(
                        ptr::null(),
                        keys.as_ptr(),
                        vals.as_ptr(),
                        1,
                        &raw const kCFTypeDictionaryKeyCallBacks,
                        &raw const kCFTypeDictionaryValueCallBacks,
                    )
                };
                if let Some(a_guard) = unsafe { CfHandle::from_owned(attrs) } {
                    unsafe { CfHandle::from_owned(CTFontDescriptorCreateWithAttributes(a_guard.as_ptr())) }
                } else {
                    None
                }
            };

            if let Some(d) = desc {
                let font = unsafe { CTFontCreateWithFontDescriptor(d.as_ptr(), 16.0, ptr::null()) };
                if let Some(handle) = unsafe { CfHandle::from_owned(font) } {
                    return Some(handle);
                }
            }
        }
    }

    // Default / fallback: system UI font (San Francisco) with requested weight & italic traits.
    let base = unsafe {
        CTFontCreateUIFontForLanguage(core_text::CT_FONT_UI_FONT_SYSTEM, 16.0, ptr::null())
    };
    let mut handle = unsafe { CfHandle::from_owned(base) }?;

    if let Some(ref tdict) = traits_dict {
        let keys = unsafe { [kCTFontTraitsAttribute] };
        let vals = [tdict.as_ptr()];
        let attrs = unsafe {
            CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                1,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        };
        if let Some(a_guard) = unsafe { CfHandle::from_owned(attrs) }
            && let Some(desc) =
                unsafe { CfHandle::from_owned(CTFontDescriptorCreateWithAttributes(a_guard.as_ptr())) }
        {
            let weighted =
                unsafe { CTFontCreateCopyWithAttributes(handle.as_ptr(), 16.0, ptr::null(), desc.as_ptr()) };
            if let Some(w_handle) = unsafe { CfHandle::from_owned(weighted) } {
                handle = w_handle;
            }
        }
    }

    if italic {
        let sloped = unsafe {
            CTFontCreateCopyWithSymbolicTraits(
                handle.as_ptr(),
                16.0,
                ptr::null(),
                core_text::CT_FONT_TRAIT_ITALIC,
                core_text::CT_FONT_TRAIT_ITALIC,
            )
        };
        if let Some(s_handle) = unsafe { CfHandle::from_owned(sloped) } {
            handle = s_handle;
        }
    }

    Some(handle)
}

//! Native macOS CoreText + CoreGraphics typography backend implementing [`cuju_platform::TextSystem`].
//!
//! Uses direct pure-Rust C ABI declarations for CoreFoundation, CoreGraphics, and CoreText:
//! - Font resolution via `CTFontCreateUIFontForLanguage`, `CTFontCreateWithName`, and
//!   `CTFontCreateWithFontDescriptor` (with italic/bold symbolic trait matching).
//! - Shaping via `CTLineCreateWithAttributedString`, `CTLineGetGlyphRuns`, `CTRunGetGlyphs`,
//!   `CTRunGetPositions`, `CTRunGetAdvances`, and `CTRunGetStringIndices`, mapping UTF-16
//!   indices back to UTF-8 byte clusters and tracking CoreText fallback faces seamlessly.
//! - Glyph rasterization via `CTFontDrawGlyphs` into an `Alpha8` `CGBitmapContext` for
//!   monochrome outlines and an sRGB `Rgba8Premultiplied` `CGBitmapContext` for color emoji
//!   (`kCTFontTraitColorGlyphs`).

use core::ffi::c_void;
use core::ptr;
use std::collections::HashMap;

use cuju_platform::{
    GlyphBitmap, PlatformError, ShapedGlyph, TextMetrics, TextSystem, TextureFormat,
};

use crate::abi::core_frameworks;
use crate::abi::{CFRange, CGFloat, CGPoint, CGRect};
use crate::objc::AutoreleasePool;

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFAttributedStringRef = *const c_void;
type CFArrayRef = *const c_void;
type CFNumberRef = *const c_void;
type CTFontRef = *const c_void;
type CTFontDescriptorRef = *const c_void;
type CTLineRef = *const c_void;
type CTRunRef = *const c_void;
type CGColorSpaceRef = *const c_void;
type CGContextRef = *const c_void;

unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    static kCTFontAttributeName: CFStringRef;
    static kCTFontFamilyNameAttribute: CFStringRef;
    static kCTFontTraitsAttribute: CFStringRef;
    static kCTFontWeightTrait: CFStringRef;
    static kCTFontSymbolicTrait: CFStringRef;
    static kCGColorSpaceSRGB: CFStringRef;

    fn CFRetain(object: CFTypeRef) -> CFTypeRef;
    fn CFRelease(object: CFTypeRef);
    fn CFStringCreateWithBytes(
        allocator: CFAllocatorRef,
        bytes: *const u8,
        byte_count: isize,
        encoding: u32,
        is_external_representation: u8,
    ) -> CFStringRef;
    fn CFNumberCreate(
        allocator: CFAllocatorRef,
        number_type: isize,
        value_pointer: *const c_void,
    ) -> CFNumberRef;
    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        value_count: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    fn CFDictionaryGetValue(dictionary: CFDictionaryRef, key: *const c_void) -> *const c_void;
    fn CFAttributedStringCreate(
        allocator: CFAllocatorRef,
        string: CFStringRef,
        attributes: CFDictionaryRef,
    ) -> CFAttributedStringRef;
    fn CFArrayGetCount(array: CFArrayRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: isize) -> *const c_void;

    fn CTFontCreateUIFontForLanguage(
        ui_type: u32,
        size: CGFloat,
        language: CFStringRef,
    ) -> CTFontRef;
    fn CTFontCreateWithName(name: CFStringRef, size: CGFloat, matrix: *const c_void) -> CTFontRef;
    fn CTFontDescriptorCreateWithAttributes(attributes: CFDictionaryRef) -> CTFontDescriptorRef;
    fn CTFontCreateWithFontDescriptor(
        descriptor: CTFontDescriptorRef,
        size: CGFloat,
        matrix: *const c_void,
    ) -> CTFontRef;
    fn CTFontCreateCopyWithAttributes(
        font: CTFontRef,
        size: CGFloat,
        matrix: *const c_void,
        attributes: CTFontDescriptorRef,
    ) -> CTFontRef;
    fn CTFontCreateCopyWithSymbolicTraits(
        font: CTFontRef,
        size: CGFloat,
        matrix: *const c_void,
        symbolic_trait_value: u32,
        symbolic_trait_mask: u32,
    ) -> CTFontRef;

    fn CTFontGetAscent(font: CTFontRef) -> CGFloat;
    fn CTFontGetDescent(font: CTFontRef) -> CGFloat;
    fn CTFontGetLeading(font: CTFontRef) -> CGFloat;
    fn CTFontGetXHeight(font: CTFontRef) -> CGFloat;
    fn CTFontGetCapHeight(font: CTFontRef) -> CGFloat;
    fn CTFontGetUnitsPerEm(font: CTFontRef) -> u32;
    fn CTFontGetSymbolicTraits(font: CTFontRef) -> u32;
    fn CTFontCopyPostScriptName(font: CTFontRef) -> CFStringRef;
    fn CFEqual(first: CFTypeRef, second: CFTypeRef) -> u8;

    fn CTLineCreateWithAttributedString(attributed_string: CFAttributedStringRef) -> CTLineRef;
    fn CTLineGetGlyphRuns(line: CTLineRef) -> CFArrayRef;

    fn CTRunGetGlyphCount(run: CTRunRef) -> isize;
    fn CTRunGetAttributes(run: CTRunRef) -> CFDictionaryRef;
    fn CTRunGetGlyphs(run: CTRunRef, range: CFRange, buffer: *mut u16);
    fn CTRunGetPositions(run: CTRunRef, range: CFRange, buffer: *mut CGPoint);
    fn CTRunGetAdvances(run: CTRunRef, range: CFRange, buffer: *mut crate::abi::CGSize);
    fn CTRunGetStringIndices(run: CTRunRef, range: CFRange, buffer: *mut isize);

    fn CTFontGetBoundingRectsForGlyphs(
        font: CTFontRef,
        orientation: u32,
        glyphs: *const u16,
        bounding_rectangles: *mut CGRect,
        count: isize,
    ) -> CGRect;
    fn CTFontDrawGlyphs(
        font: CTFontRef,
        glyphs: *const u16,
        positions: *const CGPoint,
        count: usize,
        context: CGContextRef,
    );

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
    fn CGContextRelease(context: CGContextRef);
    fn CGContextSetAllowsAntialiasing(context: CGContextRef, allows: bool);
    fn CGContextSetShouldAntialias(context: CGContextRef, should: bool);
    fn CGContextSetAllowsFontSmoothing(context: CGContextRef, allows: bool);
    fn CGContextSetShouldSmoothFonts(context: CGContextRef, should: bool);
    fn CGContextSetAllowsFontSubpixelPositioning(context: CGContextRef, allows: bool);
    fn CGContextSetShouldSubpixelPositionFonts(context: CGContextRef, should: bool);
    fn CGContextSetAllowsFontSubpixelQuantization(context: CGContextRef, allows: bool);
    fn CGContextSetShouldSubpixelQuantizeFonts(context: CGContextRef, should: bool);
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ResolveKey {
    family: String,
    weight: u16,
    italic: bool,
}

struct FontFace {
    base_font: CTFontRef,
    postscript_name: CFStringRef,
    is_color: bool,
}

impl Drop for FontFace {
    fn drop(&mut self) {
        unsafe {
            if !self.postscript_name.is_null() {
                CFRelease(self.postscript_name);
            }
            if !self.base_font.is_null() {
                CFRelease(self.base_font);
            }
        }
    }
}

/// CoreText typography engine implementing [`cuju_platform::TextSystem`].
///
/// Fallback faces chosen by CoreText during shaping are registered in the same face table, and
/// encoded into the upper 16 bits of [`ShapedGlyph::glyph_id`] (keeping primary-face glyph IDs
/// with upper 16 bits = `0`) so `rasterize_glyph(font_id, size_px, shaped.glyph_id)` rasterizes
/// both primary and fallback/emoji glyphs accurately.
pub struct CoreTextSystem {
    faces: Vec<FontFace>,
    resolve_cache: HashMap<ResolveKey, u32>,
    srgb_space: CGColorSpaceRef,
}

impl CoreTextSystem {
    /// Initializes CoreText with the macOS system interface font (San Francisco) as `font_id = 0`.
    pub fn new() -> Result<Self, PlatformError> {
        let _pool = AutoreleasePool::new();
        let system_font = unsafe {
            CTFontCreateUIFontForLanguage(core_frameworks::CT_FONT_UI_SYSTEM, 14.0, ptr::null())
        };
        if system_font.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "CTFontCreateUIFontForLanguage returned null",
            )));
        }
        let srgb_space = unsafe { CGColorSpaceCreateWithName(kCGColorSpaceSRGB) };
        if srgb_space.is_null() {
            unsafe { CFRelease(system_font) };
            return Err(PlatformError::InitializationFailed(String::from(
                "CGColorSpaceCreateWithName(kCGColorSpaceSRGB) returned null",
            )));
        }
        let system_face = unsafe { FontFace::from_owned_font(system_font) };
        Ok(Self {
            faces: vec![system_face],
            resolve_cache: HashMap::new(),
            srgb_space,
        })
    }

    fn validate_size(size_pixels: f32) -> Result<CGFloat, PlatformError> {
        if !size_pixels.is_finite() || size_pixels <= 0.0 || size_pixels > 4096.0 {
            return Err(PlatformError::InvalidArgument(format!(
                "font size must be finite and in (0, 4096], got {size_pixels}"
            )));
        }
        Ok(f64::from(size_pixels))
    }

    fn face_for_id(&self, font_id: u32) -> Result<&FontFace, PlatformError> {
        self.faces.get(font_id as usize).ok_or_else(|| {
            PlatformError::InvalidArgument(format!("unknown CoreText font_id {font_id}"))
        })
    }

    /// Registers a CoreText font (owned or borrowed) in `self.faces`, deduplicating by PostScript
    /// name so repeated shaping fallback runs share one face ID.
    unsafe fn intern_font(&mut self, font: CTFontRef) -> u32 {
        let postscript_name = unsafe { CTFontCopyPostScriptName(font) };
        if !postscript_name.is_null() {
            for (index, existing) in self.faces.iter().enumerate() {
                if !existing.postscript_name.is_null()
                    && unsafe { CFEqual(existing.postscript_name, postscript_name) != 0 }
                {
                    unsafe { CFRelease(postscript_name) };
                    return index as u32;
                }
            }
        }
        let retained = unsafe { CFRetain(font) };
        let traits = unsafe { CTFontGetSymbolicTraits(retained) };
        let is_color = (traits & core_frameworks::CT_FONT_TRAIT_COLOR_GLYPHS) != 0;
        let index = self.faces.len() as u32;
        self.faces.push(FontFace {
            base_font: retained,
            postscript_name,
            is_color,
        });
        index
    }
}

impl FontFace {
    unsafe fn from_owned_font(font: CTFontRef) -> Self {
        let postscript_name = unsafe { CTFontCopyPostScriptName(font) };
        let traits = unsafe { CTFontGetSymbolicTraits(font) };
        let is_color = (traits & core_frameworks::CT_FONT_TRAIT_COLOR_GLYPHS) != 0;
        Self {
            base_font: font,
            postscript_name,
            is_color,
        }
    }
}

impl Drop for CoreTextSystem {
    fn drop(&mut self) {
        self.faces.clear();
        if !self.srgb_space.is_null() {
            unsafe { CGColorSpaceRelease(self.srgb_space) };
            self.srgb_space = ptr::null();
        }
    }
}

/// Maps CSS font weight (`100..=900`, `0` -> `400`) to CoreText's `-1.0..=1.0` weight trait.
fn css_weight_to_core_text_trait(weight: u16) -> f64 {
    let clamped_weight = if weight == 0 {
        400.0
    } else {
        f64::from(weight.clamp(100, 900))
    };
    // Piecewise linear interpolation matching AppKit's NSFontWeight constants.
    if clamped_weight <= 400.0 {
        // 100 -> -0.8, 400 -> 0.0
        -0.8 + ((clamped_weight - 100.0) / 300.0) * 0.8
    } else {
        // 400 -> 0.0, 700 -> 0.4, 900 -> 0.62
        ((clamped_weight - 400.0) / 500.0) * 0.62
    }
}

unsafe fn cfstring_from_str(text: &str) -> CFStringRef {
    unsafe {
        CFStringCreateWithBytes(
            ptr::null(),
            text.as_ptr(),
            text.len() as isize,
            core_frameworks::CF_STRING_ENCODING_UTF8,
            0,
        )
    }
}

impl TextSystem for CoreTextSystem {
    fn resolve_font(
        &mut self,
        family: &str,
        weight: u16,
        italic: bool,
    ) -> Result<u32, PlatformError> {
        let _pool = AutoreleasePool::new();
        let normalized_weight = if weight == 0 {
            400
        } else {
            weight.clamp(100, 900)
        };
        let key = ResolveKey {
            family: family.trim().to_owned(),
            weight: normalized_weight,
            italic,
        };
        if let Some(&cached) = self.resolve_cache.get(&key) {
            return Ok(cached);
        }

        let core_text_weight = css_weight_to_core_text_trait(normalized_weight);

        let resolved_font = unsafe {
            let mut candidate: CTFontRef = ptr::null();

            if !key.family.is_empty()
                && !key.family.eq_ignore_ascii_case("system-ui")
                && !key.family.eq_ignore_ascii_case("-apple-system")
            {
                let family_cf_string = cfstring_from_str(&key.family);
                let weight_number = CFNumberCreate(
                    ptr::null(),
                    core_frameworks::CF_NUMBER_FLOAT64_TYPE,
                    (&raw const core_text_weight).cast::<c_void>(),
                );
                let mut trait_keys = [kCTFontWeightTrait, ptr::null()];
                let mut trait_values = [weight_number, ptr::null()];
                let mut trait_count: isize = 1;
                let symbolic_number = if italic {
                    let symbolic_traits: i32 = core_frameworks::CT_FONT_TRAIT_ITALIC as i32;
                    let number = CFNumberCreate(
                        ptr::null(),
                        core_frameworks::CF_NUMBER_SINT32_TYPE,
                        (&raw const symbolic_traits).cast::<c_void>(),
                    );
                    if !number.is_null() {
                        trait_keys[1] = kCTFontSymbolicTrait;
                        trait_values[1] = number;
                        trait_count = 2;
                    }
                    number
                } else {
                    ptr::null()
                };
                let traits_dictionary = CFDictionaryCreate(
                    ptr::null(),
                    trait_keys.as_ptr(),
                    trait_values.as_ptr(),
                    trait_count,
                    &raw const kCFTypeDictionaryKeyCallBacks,
                    &raw const kCFTypeDictionaryValueCallBacks,
                );
                let attribute_keys = [kCTFontFamilyNameAttribute, kCTFontTraitsAttribute];
                let attribute_values = [family_cf_string, traits_dictionary];
                let attributes = CFDictionaryCreate(
                    ptr::null(),
                    attribute_keys.as_ptr(),
                    attribute_values.as_ptr(),
                    2,
                    &raw const kCFTypeDictionaryKeyCallBacks,
                    &raw const kCFTypeDictionaryValueCallBacks,
                );
                let descriptor = CTFontDescriptorCreateWithAttributes(attributes);
                if !descriptor.is_null() {
                    candidate = CTFontCreateWithFontDescriptor(descriptor, 14.0, ptr::null());
                    CFRelease(descriptor);
                }
                if candidate.is_null() && !family_cf_string.is_null() {
                    candidate = CTFontCreateWithName(family_cf_string, 14.0, ptr::null());
                }
                if !attributes.is_null() {
                    CFRelease(attributes);
                }
                if !traits_dictionary.is_null() {
                    CFRelease(traits_dictionary);
                }
                if !symbolic_number.is_null() {
                    CFRelease(symbolic_number);
                }
                if !weight_number.is_null() {
                    CFRelease(weight_number);
                }
                if !family_cf_string.is_null() {
                    CFRelease(family_cf_string);
                }
            }

            if candidate.is_null() {
                candidate = CTFontCreateUIFontForLanguage(
                    core_frameworks::CT_FONT_UI_SYSTEM,
                    14.0,
                    ptr::null(),
                );
                let mut mask = 0u32;
                let mut value = 0u32;
                if normalized_weight >= 600 {
                    mask |= core_frameworks::CT_FONT_TRAIT_BOLD;
                    value |= core_frameworks::CT_FONT_TRAIT_BOLD;
                }
                if italic {
                    mask |= core_frameworks::CT_FONT_TRAIT_ITALIC;
                    value |= core_frameworks::CT_FONT_TRAIT_ITALIC;
                }
                if mask != 0 && !candidate.is_null() {
                    let styled = CTFontCreateCopyWithSymbolicTraits(
                        candidate,
                        14.0,
                        ptr::null(),
                        value,
                        mask,
                    );
                    if !styled.is_null() {
                        CFRelease(candidate);
                        candidate = styled;
                    }
                }
            }

            candidate
        };

        if resolved_font.is_null() {
            return Ok(0);
        }

        let id = unsafe { self.intern_font(resolved_font) };
        unsafe { CFRelease(resolved_font) };
        self.resolve_cache.insert(key, id);
        Ok(id)
    }

    fn font_metrics(&self, font_id: u32, size_pixels: f32) -> Result<TextMetrics, PlatformError> {
        let _pool = AutoreleasePool::new();
        let size = Self::validate_size(size_pixels)?;
        let face = self.face_for_id(font_id)?;

        unsafe {
            let sized =
                CTFontCreateCopyWithAttributes(face.base_font, size, ptr::null(), ptr::null());
            if sized.is_null() {
                return Err(PlatformError::Backend(String::from(
                    "CTFontCreateCopyWithAttributes returned null",
                )));
            }
            let metrics = TextMetrics {
                ascent: CTFontGetAscent(sized) as f32,
                descent: CTFontGetDescent(sized) as f32,
                line_gap: CTFontGetLeading(sized).max(0.0) as f32,
                x_height: CTFontGetXHeight(sized) as f32,
                cap_height: CTFontGetCapHeight(sized) as f32,
                units_per_em: CTFontGetUnitsPerEm(sized),
            };
            CFRelease(sized);
            Ok(metrics)
        }
    }

    fn shape_text(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        text: &str,
    ) -> Result<Vec<ShapedGlyph>, PlatformError> {
        let _pool = AutoreleasePool::new();
        let size = Self::validate_size(size_pixels)?;
        if text.is_empty() {
            return Ok(Vec::new());
        }
        let base_font = self.face_for_id(font_id)?.base_font;

        unsafe {
            let sized = CTFontCreateCopyWithAttributes(base_font, size, ptr::null(), ptr::null());
            if sized.is_null() {
                return Err(PlatformError::Backend(String::from(
                    "CTFontCreateCopyWithAttributes failed during shape_text",
                )));
            }
            let cf_string = cfstring_from_str(text);
            let key = kCTFontAttributeName;
            let value = sized;
            let attributes = CFDictionaryCreate(
                ptr::null(),
                &key,
                &value,
                1,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            );
            let attributed_string = CFAttributedStringCreate(ptr::null(), cf_string, attributes);
            let line = CTLineCreateWithAttributedString(attributed_string);

            let mut shaped_glyphs = Vec::new();
            if !line.is_null() {
                let utf16_to_utf8 = crate::keys::utf16_to_utf8_table(text);
                let runs = CTLineGetGlyphRuns(line);
                let run_count = CFArrayGetCount(runs);
                let mut pen_x = 0.0f64;

                for run_index in 0..run_count {
                    let run = CFArrayGetValueAtIndex(runs, run_index);
                    let count = CTRunGetGlyphCount(run);
                    if count <= 0 {
                        continue;
                    }
                    let count_usize = count as usize;

                    let run_attributes = CTRunGetAttributes(run);
                    let run_font = if !run_attributes.is_null() {
                        CFDictionaryGetValue(run_attributes, kCTFontAttributeName)
                    } else {
                        sized
                    };
                    let run_face_id = if run_font.is_null() || run_font == sized {
                        font_id
                    } else {
                        self.intern_font(run_font)
                    };
                    let face_tag = if run_face_id == font_id {
                        0u32
                    } else {
                        run_face_id.saturating_add(1) << 16
                    };

                    let mut glyphs = vec![0u16; count_usize];
                    let mut positions = vec![CGPoint::ZERO; count_usize];
                    let mut advances = vec![crate::abi::CGSize::ZERO; count_usize];
                    let mut indices = vec![0isize; count_usize];

                    let range = CFRange::new(0, count);
                    CTRunGetGlyphs(run, range, glyphs.as_mut_ptr());
                    CTRunGetPositions(run, range, positions.as_mut_ptr());
                    CTRunGetAdvances(run, range, advances.as_mut_ptr());
                    CTRunGetStringIndices(run, range, indices.as_mut_ptr());

                    for glyph_index in 0..count_usize {
                        let utf16_index = indices[glyph_index].max(0) as usize;
                        let cluster = utf16_to_utf8
                            .get(utf16_index)
                            .copied()
                            .unwrap_or(text.len()) as u32;
                        let x_offset = (positions[glyph_index].x - pen_x) as f32;
                        let y_offset = positions[glyph_index].y as f32;
                        let x_advance = advances[glyph_index].width as f32;
                        let y_advance = advances[glyph_index].height as f32;
                        pen_x += advances[glyph_index].width;

                        shaped_glyphs.push(ShapedGlyph {
                            glyph_id: face_tag | u32::from(glyphs[glyph_index]),
                            cluster,
                            x_offset,
                            y_offset,
                            x_advance,
                            y_advance,
                        });
                    }
                }
            }

            if !line.is_null() {
                CFRelease(line);
            }
            if !attributed_string.is_null() {
                CFRelease(attributed_string);
            }
            if !attributes.is_null() {
                CFRelease(attributes);
            }
            if !cf_string.is_null() {
                CFRelease(cf_string);
            }
            CFRelease(sized);
            Ok(shaped_glyphs)
        }
    }

    fn rasterize_glyph(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        glyph_id: u32,
    ) -> Result<GlyphBitmap, PlatformError> {
        let _pool = AutoreleasePool::new();
        let size = Self::validate_size(size_pixels)?;

        // Decode optional fallback face encoded in upper 16 bits.
        let encoded_face = glyph_id >> 16;
        let actual_face_id = if encoded_face == 0 {
            font_id
        } else {
            encoded_face - 1
        };
        let raw_glyph = (glyph_id & 0xFFFF) as u16;
        let face = self.face_for_id(actual_face_id)?;
        let is_color = face.is_color;

        unsafe {
            let sized =
                CTFontCreateCopyWithAttributes(face.base_font, size, ptr::null(), ptr::null());
            if sized.is_null() {
                return Err(PlatformError::Backend(String::from(
                    "CTFontCreateCopyWithAttributes failed during rasterize_glyph",
                )));
            }

            let mut bounds = CGRect::ZERO;
            CTFontGetBoundingRectsForGlyphs(
                sized,
                core_frameworks::CT_FONT_ORIENTATION_HORIZONTAL,
                &raw_glyph,
                &mut bounds,
                1,
            );
            if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
                CFRelease(sized);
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

            let padding = 2i32;
            let left = (bounds.origin.x.floor() as i32) - padding;
            let right = ((bounds.origin.x + bounds.size.width).ceil() as i32) + padding;
            let bottom = (bounds.origin.y.floor() as i32) - padding;
            let top = ((bounds.origin.y + bounds.size.height).ceil() as i32) + padding;
            let width = (right - left).max(1) as usize;
            let height = (top - bottom).max(1) as usize;
            if width > 4096 || height > 4096 {
                CFRelease(sized);
                return Err(PlatformError::InvalidArgument(format!(
                    "glyph raster dimensions {width}x{height} exceed 4096"
                )));
            }

            let bytes_per_pixel = if is_color { 4usize } else { 1usize };
            let stride = width * bytes_per_pixel;
            let mut pixels = vec![0u8; stride * height];

            let context = CGBitmapContextCreate(
                pixels.as_mut_ptr().cast::<c_void>(),
                width,
                height,
                8,
                stride,
                if is_color {
                    self.srgb_space
                } else {
                    ptr::null()
                },
                if is_color {
                    core_frameworks::CG_BITMAP_RGBA8_PREMUL
                } else {
                    core_frameworks::CG_IMAGE_ALPHA_ONLY
                },
            );
            if context.is_null() {
                CFRelease(sized);
                return Err(PlatformError::Backend(String::from(
                    "CGBitmapContextCreate failed during rasterize_glyph",
                )));
            }

            CGContextSetAllowsAntialiasing(context, true);
            CGContextSetShouldAntialias(context, true);
            CGContextSetAllowsFontSmoothing(context, !is_color);
            CGContextSetShouldSmoothFonts(context, !is_color);
            CGContextSetAllowsFontSubpixelPositioning(context, true);
            CGContextSetShouldSubpixelPositionFonts(context, true);
            CGContextSetAllowsFontSubpixelQuantization(context, false);
            CGContextSetShouldSubpixelQuantizeFonts(context, false);

            let origin = CGPoint::new(-f64::from(left), -f64::from(bottom));
            CTFontDrawGlyphs(sized, &raw_glyph, &origin, 1, context);
            CGContextRelease(context);
            CFRelease(sized);

            Ok(GlyphBitmap {
                width: width as u32,
                height: height as u32,
                left,
                top,
                format: if is_color {
                    TextureFormat::Rgba8Premultiplied
                } else {
                    TextureFormat::Alpha8
                },
                pixels,
            })
        }
    }
}

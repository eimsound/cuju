//! DirectWrite (`dwrite.dll`) typography backend implementing [`cuju_platform::TextSystem`].
//!
//! Uses pure-Rust COM vtable dispatch over `IDWriteFactory` / `IDWriteFactory2` / `IDWriteFactory4`,
//! `IDWriteFontCollection`, `IDWriteFontFamily`, `IDWriteFont`, `IDWriteFontFace`,
//! `IDWriteFontFallback::MapCharacters` (system CJK/Emoji/script fallback), `IDWriteTextAnalyzer`
//! (OpenType script analysis, glyph shaping, and placement),
//! `IDWriteGlyphRunAnalysis::CreateAlphaTexture` (`Alpha8`), and
//! `IDWriteFactory4::TranslateColorGlyphRun` (layered COLR color emoji `Rgba8Premultiplied`).
//!
//! Fallback font faces are transparently encoded in the upper 16 bits of [`ShapedGlyph::glyph_id`]
//! (`0` = primary face, `1..=65535` = index into the fallback face pool), matching
//! `cuju-services::text`.

#![cfg(target_os = "windows")]

use core::ffi::c_void;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use cuju_platform::{
    GlyphBitmap, PlatformError, ShapedGlyph, TextMetrics, TextSystem, TextureFormat,
};

use crate::abi::{
    BOOL, D2D1_POINT_2F, DWRITE_COLOR_GLYPH_RUN1, DWRITE_FONT_METRICS, DWRITE_GLYPH_METRICS,
    DWRITE_GLYPH_OFFSET, DWRITE_GLYPH_RUN, DWRITE_MATRIX, DWRITE_SCRIPT_ANALYSIS, GUID, HRESULT,
    RECT, hresult, iid, vtable_slot,
};
use crate::com::{ComPtr, check_hr, to_wide_null, vtable_entry};

const DWRITE_FACTORY_TYPE_SHARED: i32 = 0;
const DWRITE_FONT_STRETCH_NORMAL: i32 = 5;
const DWRITE_FONT_STYLE_NORMAL: i32 = 0;
const DWRITE_FONT_STYLE_ITALIC: i32 = 2;
const DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC: i32 = 5;
const DWRITE_MEASURING_MODE_NATURAL: i32 = 0;
const DWRITE_TEXTURE_ALIASED_1X1: i32 = 0;
const DWRITE_TEXTURE_CLEARTYPE_3X1: i32 = 1;
const DWRITE_GLYPH_IMAGE_FORMATS_COLR: u32 = 0x04;
const DWRITE_GLYPH_IMAGE_FORMATS_TRUETYPE: u32 = 0x01;
const DWRITE_GLYPH_IMAGE_FORMATS_CFF: u32 = 0x02;

#[link(name = "dwrite")]
unsafe extern "system" {
    fn DWriteCreateFactory(
        factory_type: i32,
        iid: *const GUID,
        factory: *mut *mut c_void,
    ) -> HRESULT;
}

// ---- Minimal pure-Rust COM implementations of IDWriteTextAnalysisSource & Sink ----

#[repr(C)]
struct TextAnalysisSourceCom {
    vtbl: *const TextAnalysisSourceVtbl,
    ref_count: AtomicU32,
    text: Vec<u16>,
    locale: Vec<u16>,
}

#[repr(C)]
struct TextAnalysisSourceVtbl {
    query_interface: unsafe extern "system" fn(
        *mut TextAnalysisSourceCom,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut TextAnalysisSourceCom) -> u32,
    release: unsafe extern "system" fn(*mut TextAnalysisSourceCom) -> u32,
    get_text_at_position: unsafe extern "system" fn(
        *mut TextAnalysisSourceCom,
        u32,
        *mut *const u16,
        *mut u32,
    ) -> HRESULT,
    get_text_before_position: unsafe extern "system" fn(
        *mut TextAnalysisSourceCom,
        u32,
        *mut *const u16,
        *mut u32,
    ) -> HRESULT,
    get_paragraph_reading_direction: unsafe extern "system" fn(*mut TextAnalysisSourceCom) -> u32,
    get_locale_name: unsafe extern "system" fn(
        *mut TextAnalysisSourceCom,
        u32,
        *mut u32,
        *mut *const u16,
    ) -> HRESULT,
    get_number_substitution: unsafe extern "system" fn(
        *mut TextAnalysisSourceCom,
        u32,
        *mut u32,
        *mut *mut c_void,
    ) -> HRESULT,
}

static TEXT_ANALYSIS_SOURCE_VTBL: TextAnalysisSourceVtbl = TextAnalysisSourceVtbl {
    query_interface: tas_qi,
    add_ref: tas_add_ref,
    release: tas_release,
    get_text_at_position: tas_get_text_at_position,
    get_text_before_position: tas_get_text_before_position,
    get_paragraph_reading_direction: tas_get_paragraph_reading_direction,
    get_locale_name: tas_get_locale_name,
    get_number_substitution: tas_get_number_substitution,
};

unsafe extern "system" fn tas_qi(
    this: *mut TextAnalysisSourceCom,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return hresult::E_POINTER;
    }
    let id = unsafe { *riid };
    if id == iid::IUNKNOWN || id == iid::IDWRITETEXTANALYSISSOURCE {
        unsafe {
            *ppv = this as *mut c_void;
            tas_add_ref(this);
        }
        hresult::S_OK
    } else {
        unsafe { *ppv = core::ptr::null_mut() };
        hresult::E_NOINTERFACE
    }
}

unsafe extern "system" fn tas_add_ref(this: *mut TextAnalysisSourceCom) -> u32 {
    unsafe { (*this).ref_count.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn tas_release(this: *mut TextAnalysisSourceCom) -> u32 {
    let prev = unsafe { (*this).ref_count.fetch_sub(1, Ordering::Release) };
    if prev == 1 {
        core::sync::atomic::fence(Ordering::Acquire);
        unsafe { drop(Box::from_raw(this)) };
    }
    prev.saturating_sub(1)
}

unsafe extern "system" fn tas_get_text_at_position(
    this: *mut TextAnalysisSourceCom,
    text_position: u32,
    text_string: *mut *const u16,
    text_length: *mut u32,
) -> HRESULT {
    if text_string.is_null() || text_length.is_null() {
        return hresult::E_POINTER;
    }
    let src = unsafe { &*this };
    let position = text_position as usize;
    if position >= src.text.len() {
        unsafe {
            *text_string = core::ptr::null();
            *text_length = 0;
        }
    } else {
        unsafe {
            *text_string = src.text.as_ptr().add(position);
            *text_length = (src.text.len() - position) as u32;
        }
    }
    hresult::S_OK
}

unsafe extern "system" fn tas_get_text_before_position(
    this: *mut TextAnalysisSourceCom,
    text_position: u32,
    text_string: *mut *const u16,
    text_length: *mut u32,
) -> HRESULT {
    if text_string.is_null() || text_length.is_null() {
        return hresult::E_POINTER;
    }
    let src = unsafe { &*this };
    let position = text_position as usize;
    if position == 0 || position > src.text.len() {
        unsafe {
            *text_string = core::ptr::null();
            *text_length = 0;
        }
    } else {
        unsafe {
            *text_string = src.text.as_ptr();
            *text_length = position as u32;
        }
    }
    hresult::S_OK
}

unsafe extern "system" fn tas_get_paragraph_reading_direction(
    _this: *mut TextAnalysisSourceCom,
) -> u32 {
    0 // DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
}

unsafe extern "system" fn tas_get_locale_name(
    this: *mut TextAnalysisSourceCom,
    text_position: u32,
    text_length: *mut u32,
    locale_name: *mut *const u16,
) -> HRESULT {
    if text_length.is_null() || locale_name.is_null() {
        return hresult::E_POINTER;
    }
    let src = unsafe { &*this };
    unsafe {
        *text_length = (src.text.len() as u32).saturating_sub(text_position);
        *locale_name = src.locale.as_ptr();
    }
    hresult::S_OK
}

unsafe extern "system" fn tas_get_number_substitution(
    this: *mut TextAnalysisSourceCom,
    text_position: u32,
    text_length: *mut u32,
    number_substitution: *mut *mut c_void,
) -> HRESULT {
    if text_length.is_null() || number_substitution.is_null() {
        return hresult::E_POINTER;
    }
    let src = unsafe { &*this };
    unsafe {
        *text_length = (src.text.len() as u32).saturating_sub(text_position);
        *number_substitution = core::ptr::null_mut();
    }
    hresult::S_OK
}

fn create_text_analysis_source(text: Vec<u16>) -> ComPtr {
    let boxed = Box::new(TextAnalysisSourceCom {
        vtbl: &TEXT_ANALYSIS_SOURCE_VTBL,
        ref_count: AtomicU32::new(1),
        text,
        locale: vec![0u16], // invariant/system default locale ""
    });
    let raw = Box::into_raw(boxed) as *mut c_void;
    unsafe { ComPtr::from_raw(raw).expect("non-null Box pointer") }
}

#[repr(C)]
struct ScriptAnalysisSinkCom {
    vtbl: *const ScriptAnalysisSinkVtbl,
    ref_count: AtomicU32,
    runs: Vec<(u32, u32, DWRITE_SCRIPT_ANALYSIS)>,
}

#[repr(C)]
struct ScriptAnalysisSinkVtbl {
    query_interface: unsafe extern "system" fn(
        *mut ScriptAnalysisSinkCom,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut ScriptAnalysisSinkCom) -> u32,
    release: unsafe extern "system" fn(*mut ScriptAnalysisSinkCom) -> u32,
    set_script_analysis: unsafe extern "system" fn(
        *mut ScriptAnalysisSinkCom,
        u32,
        u32,
        *const DWRITE_SCRIPT_ANALYSIS,
    ) -> HRESULT,
    set_line_breakpoints:
        unsafe extern "system" fn(*mut ScriptAnalysisSinkCom, u32, u32, *const c_void) -> HRESULT,
    set_bidi_level:
        unsafe extern "system" fn(*mut ScriptAnalysisSinkCom, u32, u32, u8, u8) -> HRESULT,
    set_number_substitution:
        unsafe extern "system" fn(*mut ScriptAnalysisSinkCom, u32, u32, *mut c_void) -> HRESULT,
}

static SCRIPT_ANALYSIS_SINK_VTBL: ScriptAnalysisSinkVtbl = ScriptAnalysisSinkVtbl {
    query_interface: sink_qi,
    add_ref: sink_add_ref,
    release: sink_release,
    set_script_analysis: sink_set_script_analysis,
    set_line_breakpoints: sink_set_line_breakpoints,
    set_bidi_level: sink_set_bidi_level,
    set_number_substitution: sink_set_number_substitution,
};

unsafe extern "system" fn sink_qi(
    this: *mut ScriptAnalysisSinkCom,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return hresult::E_POINTER;
    }
    let id = unsafe { *riid };
    if id == iid::IUNKNOWN || id == iid::IDWRITETEXTANALYSISSINK {
        unsafe {
            *ppv = this as *mut c_void;
            sink_add_ref(this);
        }
        hresult::S_OK
    } else {
        unsafe { *ppv = core::ptr::null_mut() };
        hresult::E_NOINTERFACE
    }
}

unsafe extern "system" fn sink_add_ref(this: *mut ScriptAnalysisSinkCom) -> u32 {
    unsafe { (*this).ref_count.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn sink_release(this: *mut ScriptAnalysisSinkCom) -> u32 {
    let prev = unsafe { (*this).ref_count.fetch_sub(1, Ordering::Release) };
    if prev == 1 {
        core::sync::atomic::fence(Ordering::Acquire);
        unsafe { drop(Box::from_raw(this)) };
    }
    prev.saturating_sub(1)
}

unsafe extern "system" fn sink_set_script_analysis(
    this: *mut ScriptAnalysisSinkCom,
    text_position: u32,
    text_length: u32,
    script_analysis: *const DWRITE_SCRIPT_ANALYSIS,
) -> HRESULT {
    if !script_analysis.is_null() && text_length > 0 {
        let sa = unsafe { *script_analysis };
        unsafe { (*this).runs.push((text_position, text_length, sa)) };
    }
    hresult::S_OK
}

unsafe extern "system" fn sink_set_line_breakpoints(
    _this: *mut ScriptAnalysisSinkCom,
    _text_position: u32,
    _text_length: u32,
    _line_breakpoints: *const c_void,
) -> HRESULT {
    hresult::S_OK
}

unsafe extern "system" fn sink_set_bidi_level(
    _this: *mut ScriptAnalysisSinkCom,
    _text_position: u32,
    _text_length: u32,
    _explicit_level: u8,
    _resolved_level: u8,
) -> HRESULT {
    hresult::S_OK
}

unsafe extern "system" fn sink_set_number_substitution(
    _this: *mut ScriptAnalysisSinkCom,
    _text_position: u32,
    _text_length: u32,
    _number_substitution: *mut c_void,
) -> HRESULT {
    hresult::S_OK
}

struct LoadedFont {
    face: ComPtr,
    metrics: DWRITE_FONT_METRICS,
    family_wide: Vec<u16>,
    weight: i32,
    style: i32,
}

struct ShapingSegment<'a> {
    wide_units: &'a [u16],
    utf16_start: usize,
    utf16_to_utf8: &'a [u32],
    em_size: f32,
}

/// Native Windows DirectWrite text system implementing [`TextSystem`].
pub struct DirectWriteTextSystem {
    factory: ComPtr,
    factory4: Option<ComPtr>,
    font_fallback: Option<ComPtr>,
    text_analyzer: Option<ComPtr>,
    collection: ComPtr,
    fonts: Vec<LoadedFont>,
    cache: HashMap<(String, u16, bool), u32>,
    fallback_faces: Vec<ComPtr>,
    fallback_face_tags: HashMap<usize, u16>,
}

impl DirectWriteTextSystem {
    /// Initializes a shared `IDWriteFactory` (plus `IDWriteFactory2` system font fallback,
    /// `IDWriteTextAnalyzer` OpenType shaper, and `IDWriteFactory4` COLR color glyph translation)
    /// and loads the system font collection.
    pub fn new() -> Result<Self, PlatformError> {
        let mut raw_factory: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED,
                &iid::IDWRITEFACTORY,
                &mut raw_factory,
            )
        };
        check_hr("DWriteCreateFactory", hr)?;
        let factory = unsafe { ComPtr::from_raw(raw_factory) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("IDWriteFactory was null"))
        })?;
        let factory4 = factory.query_interface(&iid::IDWRITEFACTORY4).ok();

        let font_fallback = factory
            .query_interface::<c_void>(&iid::IDWRITEFACTORY2)
            .ok()
            .and_then(|factory2| {
                let mut raw_fb: *mut c_void = core::ptr::null_mut();
                let hr = unsafe {
                    let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                        core::mem::transmute(vtable_entry(
                            factory2.as_ptr(),
                            vtable_slot::IDWRITE_FACTORY2_GET_SYSTEM_FONT_FALLBACK,
                        ));
                    f(factory2.as_ptr(), &mut raw_fb)
                };
                if hr >= 0 {
                    unsafe { ComPtr::from_raw(raw_fb) }
                } else {
                    None
                }
            });

        let text_analyzer = {
            let mut raw_ta: *mut c_void = core::ptr::null_mut();
            let hr = unsafe {
                let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                    core::mem::transmute(vtable_entry(
                        factory.as_ptr(),
                        vtable_slot::IDWRITE_FACTORY_CREATE_TEXT_ANALYZER,
                    ));
                f(factory.as_ptr(), &mut raw_ta)
            };
            if hr >= 0 {
                unsafe { ComPtr::from_raw(raw_ta) }
            } else {
                None
            }
        };

        let mut raw_collection: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void, BOOL) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    factory.as_ptr(),
                    vtable_slot::IDWRITE_FACTORY_GET_SYSTEM_FONT_COLLECTION,
                ));
            f(factory.as_ptr(), &mut raw_collection, 0)
        };
        check_hr("IDWriteFactory::GetSystemFontCollection", hr)?;
        let collection = unsafe { ComPtr::from_raw(raw_collection) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("IDWriteFontCollection was null"))
        })?;

        Ok(Self {
            factory,
            factory4,
            font_fallback,
            text_analyzer,
            collection,
            fonts: Vec::new(),
            cache: HashMap::new(),
            fallback_faces: Vec::new(),
            fallback_face_tags: HashMap::new(),
        })
    }

    fn font(&self, font_id: u32) -> Result<&LoadedFont, PlatformError> {
        self.fonts.get(font_id as usize).ok_or_else(|| {
            PlatformError::InvalidArgument(format!("unknown DirectWrite font_id {font_id}"))
        })
    }

    fn register_fallback_face(&mut self, face: ComPtr) -> Option<u16> {
        let key = face.as_ptr() as usize;
        if let Some(&tag) = self.fallback_face_tags.get(&key) {
            return Some(tag);
        }
        if self.fallback_faces.len() >= usize::from(u16::MAX) {
            return None;
        }
        self.fallback_faces.push(face);
        let tag = self.fallback_faces.len() as u16; // 1-based tag (`0` reserved for primary face)
        self.fallback_face_tags.insert(key, tag);
        Some(tag)
    }

    fn create_glyph_run_analysis(
        &self,
        run: &DWRITE_GLYPH_RUN,
        baseline_x: f32,
        baseline_y: f32,
    ) -> Result<ComPtr, PlatformError> {
        let mut raw_analysis: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *const DWRITE_GLYPH_RUN,
                f32,
                *const DWRITE_MATRIX,
                i32,
                i32,
                f32,
                f32,
                *mut *mut c_void,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                self.factory.as_ptr(),
                vtable_slot::IDWRITE_FACTORY_CREATE_GLYPH_RUN_ANALYSIS,
            ));
            f(
                self.factory.as_ptr(),
                run as *const DWRITE_GLYPH_RUN,
                1.0,
                core::ptr::null(),
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                DWRITE_MEASURING_MODE_NATURAL,
                baseline_x,
                baseline_y,
                &mut raw_analysis,
            )
        };
        check_hr("IDWriteFactory::CreateGlyphRunAnalysis", hr)?;
        unsafe { ComPtr::from_raw(raw_analysis) }.ok_or_else(|| {
            PlatformError::Backend(String::from("IDWriteGlyphRunAnalysis pointer was null"))
        })
    }

    fn rasterize_alpha_run(
        &self,
        run: &DWRITE_GLYPH_RUN,
        baseline_x: f32,
        baseline_y: f32,
    ) -> Result<(RECT, Vec<u8>), PlatformError> {
        let analysis = self.create_glyph_run_analysis(run, baseline_x, baseline_y)?;
        let mut bounds = RECT::default();
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, i32, *mut RECT) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    analysis.as_ptr(),
                    vtable_slot::IDWRITE_GLYPH_RUN_ANALYSIS_GET_ALPHA_TEXTURE_BOUNDS,
                ));
            f(analysis.as_ptr(), DWRITE_TEXTURE_CLEARTYPE_3X1, &mut bounds)
        };
        let texture_type = if hr >= 0 {
            if bounds.is_empty() {
                return Ok((bounds, Vec::new()));
            }
            DWRITE_TEXTURE_CLEARTYPE_3X1
        } else {
            let hr_aliased = unsafe {
                let f: unsafe extern "system" fn(*mut c_void, i32, *mut RECT) -> HRESULT =
                    core::mem::transmute(vtable_entry(
                        analysis.as_ptr(),
                        vtable_slot::IDWRITE_GLYPH_RUN_ANALYSIS_GET_ALPHA_TEXTURE_BOUNDS,
                    ));
                f(analysis.as_ptr(), DWRITE_TEXTURE_ALIASED_1X1, &mut bounds)
            };
            check_hr("IDWriteGlyphRunAnalysis::GetAlphaTextureBounds", hr_aliased)?;
            if bounds.is_empty() {
                return Ok((bounds, Vec::new()));
            }
            DWRITE_TEXTURE_ALIASED_1X1
        };

        let w = bounds.width() as usize;
        let h = bounds.height() as usize;
        if w == 0 || h == 0 {
            return Ok((bounds, Vec::new()));
        }

        let channels = if texture_type == DWRITE_TEXTURE_CLEARTYPE_3X1 {
            3
        } else {
            1
        };
        let raw_len = w * h * channels;
        let mut raw = vec![0u8; raw_len];
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                i32,
                *const RECT,
                *mut u8,
                u32,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                analysis.as_ptr(),
                vtable_slot::IDWRITE_GLYPH_RUN_ANALYSIS_CREATE_ALPHA_TEXTURE,
            ));
            f(
                analysis.as_ptr(),
                texture_type,
                &bounds,
                raw.as_mut_ptr(),
                raw_len as u32,
            )
        };
        check_hr("IDWriteGlyphRunAnalysis::CreateAlphaTexture", hr)?;

        if channels == 1 {
            return Ok((bounds, raw));
        }

        // Convert 3x1 RGB subpixel coverage into smooth Alpha8 grayscale luminance coverage.
        let mut alpha = Vec::with_capacity(w * h);
        for rgb in raw.as_chunks::<3>().0 {
            let avg = ((u16::from(rgb[0]) + u16::from(rgb[1]) + u16::from(rgb[2]) + 1) / 3) as u8;
            alpha.push(avg);
        }
        Ok((bounds, alpha))
    }

    fn try_rasterize_color_glyph(
        &self,
        run: &DWRITE_GLYPH_RUN,
    ) -> Result<Option<GlyphBitmap>, PlatformError> {
        let Some(ref factory4) = self.factory4 else {
            return Ok(None);
        };
        let mut raw_enum: *mut c_void = core::ptr::null_mut();
        let desired_formats = DWRITE_GLYPH_IMAGE_FORMATS_COLR
            | DWRITE_GLYPH_IMAGE_FORMATS_TRUETYPE
            | DWRITE_GLYPH_IMAGE_FORMATS_CFF;
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                D2D1_POINT_2F,
                *const DWRITE_GLYPH_RUN,
                *const c_void,
                u32,
                i32,
                *const DWRITE_MATRIX,
                u32,
                *mut *mut c_void,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                factory4.as_ptr(),
                vtable_slot::IDWRITE_FACTORY4_TRANSLATE_COLOR_GLYPH_RUN,
            ));
            f(
                factory4.as_ptr(),
                D2D1_POINT_2F { x: 0.0, y: 0.0 },
                run as *const DWRITE_GLYPH_RUN,
                core::ptr::null(),
                desired_formats,
                DWRITE_MEASURING_MODE_NATURAL,
                core::ptr::null(),
                0,
                &mut raw_enum,
            )
        };
        if hr == hresult::DWRITE_E_NOCOLOR || hr < 0 {
            return Ok(None);
        }
        let Some(enumerator): Option<ComPtr> = (unsafe { ComPtr::from_raw(raw_enum) }) else {
            return Ok(None);
        };

        let mut layers: Vec<(RECT, Vec<u8>, [f32; 4])> = Vec::new();
        loop {
            let mut has_run: BOOL = 0;
            let hr = unsafe {
                let f: unsafe extern "system" fn(*mut c_void, *mut BOOL) -> HRESULT =
                    core::mem::transmute(vtable_entry(
                        enumerator.as_ptr(),
                        vtable_slot::IDWRITE_COLOR_ENUM_MOVE_NEXT,
                    ));
                f(enumerator.as_ptr(), &mut has_run)
            };
            if hr < 0 || has_run == 0 {
                break;
            }
            let mut run_ptr: *const DWRITE_COLOR_GLYPH_RUN1 = core::ptr::null();
            let hr = unsafe {
                let f: unsafe extern "system" fn(
                    *mut c_void,
                    *mut *const DWRITE_COLOR_GLYPH_RUN1,
                ) -> HRESULT = core::mem::transmute(vtable_entry(
                    enumerator.as_ptr(),
                    vtable_slot::IDWRITE_COLOR_ENUM1_GET_CURRENT_RUN,
                ));
                f(enumerator.as_ptr(), &mut run_ptr)
            };
            if hr < 0 || run_ptr.is_null() {
                break;
            }
            let layer = unsafe { &*run_ptr };
            let (rect, mask) = self.rasterize_alpha_run(
                &layer.glyph_run,
                layer.baseline_origin_x,
                layer.baseline_origin_y,
            )?;
            if !rect.is_empty() && !mask.is_empty() {
                let color = if layer.palette_index == 0xFFFF {
                    [1.0, 1.0, 1.0, 1.0]
                } else {
                    [
                        layer.run_color.r.clamp(0.0, 1.0),
                        layer.run_color.g.clamp(0.0, 1.0),
                        layer.run_color.b.clamp(0.0, 1.0),
                        layer.run_color.a.clamp(0.0, 1.0),
                    ]
                };
                layers.push((rect, mask, color));
            }
        }

        if layers.is_empty() {
            return Ok(None);
        }

        let left = layers.iter().map(|(r, _, _)| r.left).min().unwrap_or(0);
        let top = layers.iter().map(|(r, _, _)| r.top).min().unwrap_or(0);
        let right = layers.iter().map(|(r, _, _)| r.right).max().unwrap_or(left);
        let bottom = layers.iter().map(|(r, _, _)| r.bottom).max().unwrap_or(top);
        let width = (right - left).max(0) as u32;
        let height = (bottom - top).max(0) as u32;
        if width == 0 || height == 0 {
            return Ok(None);
        }

        let mut canvas = vec![0.0f32; (width as usize) * (height as usize) * 4];
        for (rect, mask, [cr, cg, cb, ca]) in &layers {
            let rw = rect.width() as usize;
            let rh = rect.height() as usize;
            let ox = (rect.left - left) as usize;
            let oy = (rect.top - top) as usize;
            for y in 0..rh {
                for x in 0..rw {
                    let cov = f32::from(mask[y * rw + x]) / 255.0;
                    let src_a = ca * cov;
                    if src_a <= 0.0 {
                        continue;
                    }
                    let dst_idx = ((oy + y) * (width as usize) + (ox + x)) * 4;
                    let inv = 1.0 - src_a;
                    canvas[dst_idx] = cr * src_a + canvas[dst_idx] * inv;
                    canvas[dst_idx + 1] = cg * src_a + canvas[dst_idx + 1] * inv;
                    canvas[dst_idx + 2] = cb * src_a + canvas[dst_idx + 2] * inv;
                    canvas[dst_idx + 3] = src_a + canvas[dst_idx + 3] * inv;
                }
            }
        }

        let pixels: Vec<u8> = canvas
            .iter()
            .map(|&v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();

        Ok(Some(GlyphBitmap {
            width,
            height,
            left,
            top: -top,
            format: TextureFormat::Rgba8Premultiplied,
            pixels,
        }))
    }

    fn analyze_scripts(
        &self,
        source: &ComPtr,
        wide_len: u32,
    ) -> Vec<(u32, u32, DWRITE_SCRIPT_ANALYSIS)> {
        let Some(ref analyzer) = self.text_analyzer else {
            return vec![(0, wide_len, DWRITE_SCRIPT_ANALYSIS::default())];
        };
        let sink_box = Box::new(ScriptAnalysisSinkCom {
            vtbl: &SCRIPT_ANALYSIS_SINK_VTBL,
            ref_count: AtomicU32::new(1),
            runs: Vec::new(),
        });
        let sink_raw = Box::into_raw(sink_box);
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                u32,
                u32,
                *mut c_void,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                analyzer.as_ptr(),
                vtable_slot::IDWRITE_TEXT_ANALYZER_ANALYZE_SCRIPT,
            ));
            f(
                analyzer.as_ptr(),
                source.as_ptr(),
                0,
                wide_len,
                sink_raw as *mut c_void,
            )
        };
        let runs = if hr >= 0 {
            unsafe { core::mem::take(&mut (*sink_raw).runs) }
        } else {
            Vec::new()
        };
        unsafe { sink_release(sink_raw) };

        if runs.is_empty() {
            vec![(0, wide_len, DWRITE_SCRIPT_ANALYSIS::default())]
        } else {
            runs
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_segment_with_analyzer(
        &self,
        analyzer: &ComPtr,
        face: &ComPtr,
        face_tag: u16,
        seg_wide: &[u16],
        seg_utf16_start: usize,
        utf16_to_utf8: &[u32],
        script: DWRITE_SCRIPT_ANALYSIS,
        em_size: f32,
        out: &mut Vec<ShapedGlyph>,
    ) -> Result<(), PlatformError> {
        let text_len = seg_wide.len();
        if text_len == 0 {
            return Ok(());
        }
        let locale = [0u16];
        let mut cluster_map = vec![0u16; text_len];
        let mut text_props = vec![0u16; text_len];
        let mut max_glyphs = (text_len * 3 / 2 + 16).max(16);
        let mut glyph_indices = vec![0u16; max_glyphs];
        let mut glyph_props = vec![0u16; max_glyphs];
        let mut actual_glyph_count = 0u32;

        let mut retries = 0u32;
        loop {
            let hr = unsafe {
                let f: unsafe extern "system" fn(
                    *mut c_void,
                    *const u16,
                    u32,
                    *mut c_void,
                    BOOL,
                    BOOL,
                    *const DWRITE_SCRIPT_ANALYSIS,
                    *const u16,
                    *mut c_void,
                    *const *const c_void,
                    *const u32,
                    u32,
                    u32,
                    *mut u16,
                    *mut u16,
                    *mut u16,
                    *mut u16,
                    *mut u32,
                ) -> HRESULT = core::mem::transmute(vtable_entry(
                    analyzer.as_ptr(),
                    vtable_slot::IDWRITE_TEXT_ANALYZER_GET_GLYPHS,
                ));
                f(
                    analyzer.as_ptr(),
                    seg_wide.as_ptr(),
                    text_len as u32,
                    face.as_ptr(),
                    0,
                    0,
                    &script,
                    locale.as_ptr(),
                    core::ptr::null_mut(),
                    core::ptr::null(),
                    core::ptr::null(),
                    0,
                    max_glyphs as u32,
                    cluster_map.as_mut_ptr(),
                    text_props.as_mut_ptr(),
                    glyph_indices.as_mut_ptr(),
                    glyph_props.as_mut_ptr(),
                    &mut actual_glyph_count,
                )
            };
            if hr == hresult::E_NOT_SUFFICIENT_BUFFER && retries < 4 {
                max_glyphs = (max_glyphs * 2).max(actual_glyph_count as usize + 16);
                glyph_indices.resize(max_glyphs, 0);
                glyph_props.resize(max_glyphs, 0);
                retries += 1;
                continue;
            }
            check_hr("IDWriteTextAnalyzer::GetGlyphs", hr)?;
            break;
        }

        let glyph_count = actual_glyph_count as usize;
        if glyph_count == 0 {
            return Ok(());
        }

        let mut advances = vec![0.0f32; glyph_count];
        let mut offsets = vec![DWRITE_GLYPH_OFFSET::default(); glyph_count];
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *const u16,
                *const u16,
                *const u16,
                u32,
                *const u16,
                *const u16,
                u32,
                *mut c_void,
                f32,
                BOOL,
                BOOL,
                *const DWRITE_SCRIPT_ANALYSIS,
                *const u16,
                *const *const c_void,
                *const u32,
                u32,
                *mut f32,
                *mut DWRITE_GLYPH_OFFSET,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                analyzer.as_ptr(),
                vtable_slot::IDWRITE_TEXT_ANALYZER_GET_GLYPH_PLACEMENTS,
            ));
            f(
                analyzer.as_ptr(),
                seg_wide.as_ptr(),
                cluster_map.as_ptr(),
                text_props.as_ptr(),
                text_len as u32,
                glyph_indices.as_ptr(),
                glyph_props.as_ptr(),
                glyph_count as u32,
                face.as_ptr(),
                em_size,
                0,
                0,
                &script,
                locale.as_ptr(),
                core::ptr::null(),
                core::ptr::null(),
                0,
                advances.as_mut_ptr(),
                offsets.as_mut_ptr(),
            )
        };
        check_hr("IDWriteTextAnalyzer::GetGlyphPlacements", hr)?;

        let mut glyph_utf16 = vec![usize::MAX; glyph_count];
        for (u, &g_start) in cluster_map.iter().enumerate() {
            let gs = g_start as usize;
            if gs < glyph_count && glyph_utf16[gs] == usize::MAX {
                glyph_utf16[gs] = u;
            }
        }
        let mut cur_u = 0usize;
        for slot in &mut glyph_utf16 {
            if *slot == usize::MAX {
                *slot = cur_u;
            } else {
                cur_u = *slot;
            }
        }

        let tag_hi = u32::from(face_tag) << 16;
        for i in 0..glyph_count {
            let utf16_idx = seg_utf16_start + glyph_utf16[i];
            let cluster = utf16_to_utf8.get(utf16_idx).copied().unwrap_or(0);
            out.push(ShapedGlyph {
                glyph_id: tag_hi | u32::from(glyph_indices[i]),
                cluster,
                x_offset: offsets[i].advance_offset,
                y_offset: offsets[i].ascender_offset,
                x_advance: advances[i],
                y_advance: 0.0,
            });
        }
        Ok(())
    }

    fn shape_segment_simple(
        &self,
        face: &ComPtr,
        face_tag: u16,
        segment: ShapingSegment<'_>,
        output: &mut Vec<ShapedGlyph>,
    ) -> Result<(), PlatformError> {
        let seg_wide = segment.wide_units;
        let seg_utf16_start = segment.utf16_start;
        let utf16_to_utf8 = segment.utf16_to_utf8;
        let em_size = segment.em_size;
        let mut codepoints = Vec::with_capacity(seg_wide.len());
        let mut clusters = Vec::with_capacity(seg_wide.len());
        let mut i = 0usize;
        while i < seg_wide.len() {
            let unit = seg_wide[i];
            let cluster = utf16_to_utf8.get(seg_utf16_start + i).copied().unwrap_or(0);
            if (0xD800..=0xDBFF).contains(&unit)
                && i + 1 < seg_wide.len()
                && (0xDC00..=0xDFFF).contains(&seg_wide[i + 1])
            {
                let hi = u32::from(unit - 0xD800);
                let lo = u32::from(seg_wide[i + 1] - 0xDC00);
                codepoints.push(0x10000 + ((hi << 10) | lo));
                clusters.push(cluster);
                i += 2;
            } else {
                codepoints.push(u32::from(unit));
                clusters.push(cluster);
                i += 1;
            }
        }
        if codepoints.is_empty() {
            return Ok(());
        }

        let count = codepoints.len();
        let mut glyph_indices = vec![0u16; count];
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const u32, u32, *mut u16) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    face.as_ptr(),
                    vtable_slot::IDWRITE_FONT_FACE_GET_GLYPH_INDICES,
                ));
            f(
                face.as_ptr(),
                codepoints.as_ptr(),
                count as u32,
                glyph_indices.as_mut_ptr(),
            )
        };
        check_hr("IDWriteFontFace::GetGlyphIndices", hr)?;

        let mut design_metrics = vec![DWRITE_GLYPH_METRICS::default(); count];
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *const u16,
                u32,
                *mut DWRITE_GLYPH_METRICS,
                BOOL,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                face.as_ptr(),
                vtable_slot::IDWRITE_FONT_FACE_GET_DESIGN_GLYPH_METRICS,
            ));
            f(
                face.as_ptr(),
                glyph_indices.as_ptr(),
                count as u32,
                design_metrics.as_mut_ptr(),
                0,
            )
        };
        check_hr("IDWriteFontFace::GetDesignGlyphMetrics", hr)?;

        let mut face_metrics = DWRITE_FONT_METRICS::default();
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut DWRITE_FONT_METRICS) =
                core::mem::transmute(vtable_entry(
                    face.as_ptr(),
                    vtable_slot::IDWRITE_FONT_FACE_GET_METRICS,
                ));
            f(face.as_ptr(), &mut face_metrics);
        }
        let scale = em_size / f32::from(face_metrics.design_units_per_em.max(1));
        let tag_hi = u32::from(face_tag) << 16;
        for index in 0..count {
            output.push(ShapedGlyph {
                glyph_id: tag_hi | u32::from(glyph_indices[index]),
                cluster: clusters[index],
                x_offset: 0.0,
                y_offset: 0.0,
                x_advance: (design_metrics[index].advance_width as f32) * scale,
                y_advance: 0.0,
            });
        }
        Ok(())
    }
}

impl TextSystem for DirectWriteTextSystem {
    fn resolve_font(
        &mut self,
        family: &str,
        weight: u16,
        italic: bool,
    ) -> Result<u32, PlatformError> {
        let normalized_family = if family.trim().is_empty() {
            "Segoe UI"
        } else {
            family.trim()
        };
        let clamped_weight = weight.clamp(100, 999);
        let key = (
            normalized_family.to_ascii_lowercase(),
            clamped_weight,
            italic,
        );
        if let Some(&id) = self.cache.get(&key) {
            return Ok(id);
        }

        let mut family_index: u32 = 0;
        let mut exists: BOOL = 0;
        let mut matched_family_name = "Segoe UI";
        let candidates = [normalized_family, "Segoe UI", "Arial"];
        for candidate in candidates {
            let wide = to_wide_null(candidate);
            let hr = unsafe {
                let f: unsafe extern "system" fn(
                    *mut c_void,
                    *const u16,
                    *mut u32,
                    *mut BOOL,
                ) -> HRESULT = core::mem::transmute(vtable_entry(
                    self.collection.as_ptr(),
                    vtable_slot::IDWRITE_FONT_COLLECTION_FIND_FAMILY_NAME,
                ));
                f(
                    self.collection.as_ptr(),
                    wide.as_ptr(),
                    &mut family_index,
                    &mut exists,
                )
            };
            if hr >= 0 && exists != 0 {
                matched_family_name = candidate;
                break;
            }
        }
        if exists == 0 {
            family_index = 0;
        }

        let mut raw_family: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    self.collection.as_ptr(),
                    vtable_slot::IDWRITE_FONT_COLLECTION_GET_FONT_FAMILY,
                ));
            f(self.collection.as_ptr(), family_index, &mut raw_family)
        };
        check_hr("IDWriteFontCollection::GetFontFamily", hr)?;
        let font_family: ComPtr = unsafe { ComPtr::from_raw(raw_family) }
            .ok_or_else(|| PlatformError::Backend(String::from("IDWriteFontFamily was null")))?;

        let style = if italic {
            DWRITE_FONT_STYLE_ITALIC
        } else {
            DWRITE_FONT_STYLE_NORMAL
        };
        let mut raw_font: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(
                *mut c_void,
                i32,
                i32,
                i32,
                *mut *mut c_void,
            ) -> HRESULT = core::mem::transmute(vtable_entry(
                font_family.as_ptr(),
                vtable_slot::IDWRITE_FONT_FAMILY_GET_FIRST_MATCHING_FONT,
            ));
            f(
                font_family.as_ptr(),
                i32::from(clamped_weight),
                DWRITE_FONT_STRETCH_NORMAL,
                style,
                &mut raw_font,
            )
        };
        check_hr("IDWriteFontFamily::GetFirstMatchingFont", hr)?;
        let font: ComPtr = unsafe { ComPtr::from_raw(raw_font) }
            .ok_or_else(|| PlatformError::Backend(String::from("IDWriteFont was null")))?;

        let mut raw_face: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(vtable_entry(
                    font.as_ptr(),
                    vtable_slot::IDWRITE_FONT_CREATE_FONT_FACE,
                ));
            f(font.as_ptr(), &mut raw_face)
        };
        check_hr("IDWriteFont::CreateFontFace", hr)?;
        let face = unsafe { ComPtr::from_raw(raw_face) }
            .ok_or_else(|| PlatformError::Backend(String::from("IDWriteFontFace was null")))?;

        let mut metrics = DWRITE_FONT_METRICS::default();
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut DWRITE_FONT_METRICS) =
                core::mem::transmute(vtable_entry(
                    face.as_ptr(),
                    vtable_slot::IDWRITE_FONT_FACE_GET_METRICS,
                ));
            f(face.as_ptr(), &mut metrics);
        }

        let id = self.fonts.len() as u32;
        self.fonts.push(LoadedFont {
            face,
            metrics,
            family_wide: to_wide_null(matched_family_name),
            weight: i32::from(clamped_weight),
            style,
        });
        self.cache.insert(key, id);
        Ok(id)
    }

    fn font_metrics(&self, font_id: u32, size_pixels: f32) -> Result<TextMetrics, PlatformError> {
        let font = self.font(font_id)?;
        let units_per_em = u32::from(font.metrics.design_units_per_em.max(1));
        let scale = size_pixels.max(1.0) / (units_per_em as f32);
        Ok(TextMetrics {
            ascent: f32::from(font.metrics.ascent) * scale,
            descent: f32::from(font.metrics.descent) * scale,
            line_gap: f32::from(font.metrics.line_gap) * scale,
            x_height: f32::from(font.metrics.x_height) * scale,
            cap_height: f32::from(font.metrics.cap_height) * scale,
            units_per_em,
        })
    }

    fn shape_text(
        &mut self,
        font_id: u32,
        size_pixels: f32,
        text: &str,
    ) -> Result<Vec<ShapedGlyph>, PlatformError> {
        let (primary_face, base_family_wide, base_weight, base_style) = {
            let font = self.font(font_id)?;
            (
                font.face.clone(),
                font.family_wide.clone(),
                font.weight,
                font.style,
            )
        };
        if text.is_empty() {
            return Ok(Vec::new());
        }

        // Convert UTF-8 to UTF-16 while preserving exact UTF-8 byte offsets for every code unit.
        let mut wide = Vec::with_capacity(text.len());
        let mut utf16_to_utf8 = Vec::with_capacity(text.len());
        let mut unit_buf = [0u16; 2];
        for (byte_idx, ch) in text.char_indices() {
            let encoded = ch.encode_utf16(&mut unit_buf);
            for &u in encoded.iter() {
                wide.push(u);
                utf16_to_utf8.push(byte_idx as u32);
            }
        }
        let wide_len = wide.len() as u32;
        let source = create_text_analysis_source(wide.clone());
        let script_runs = self.analyze_scripts(&source, wide_len);
        let base_em = size_pixels.max(1.0);
        let fallback_obj = self.font_fallback.clone();
        let analyzer_obj = self.text_analyzer.clone();
        let collection_ptr = self.collection.as_ptr();

        let mut out = Vec::with_capacity(wide.len());

        for (run_start, run_len, script_analysis) in script_runs {
            let run_end = (run_start + run_len).min(wide_len);
            let mut position = run_start;
            while position < run_end {
                let rem = run_end - position;
                let (seg_len, seg_face, face_tag, scale) = if let Some(ref fb) = fallback_obj {
                    let mut mapped_len: u32 = 0;
                    let mut raw_mapped_font: *mut c_void = core::ptr::null_mut();
                    let mut fb_scale: f32 = 1.0;
                    let hr = unsafe {
                        let f: unsafe extern "system" fn(
                            *mut c_void,
                            *mut c_void,
                            u32,
                            u32,
                            *mut c_void,
                            *const u16,
                            i32,
                            i32,
                            i32,
                            *mut u32,
                            *mut *mut c_void,
                            *mut f32,
                        ) -> HRESULT = core::mem::transmute(vtable_entry(
                            fb.as_ptr(),
                            vtable_slot::IDWRITE_FONT_FALLBACK_MAP_CHARACTERS,
                        ));
                        f(
                            fb.as_ptr(),
                            source.as_ptr(),
                            position,
                            rem,
                            collection_ptr,
                            base_family_wide.as_ptr(),
                            base_weight,
                            base_style,
                            DWRITE_FONT_STRETCH_NORMAL,
                            &mut mapped_len,
                            &mut raw_mapped_font,
                            &mut fb_scale,
                        )
                    };
                    let mapped_font: Option<ComPtr> = unsafe { ComPtr::from_raw(raw_mapped_font) };
                    if hr >= 0 && mapped_len > 0 {
                        let clamped_len = mapped_len.min(rem);
                        let effective_scale = if fb_scale.is_finite() && fb_scale > 0.0 {
                            fb_scale
                        } else {
                            1.0
                        };
                        if let Some(mfont) = mapped_font {
                            let mut raw_face: *mut c_void = core::ptr::null_mut();
                            let hr_face = unsafe {
                                let cf: unsafe extern "system" fn(
                                    *mut c_void,
                                    *mut *mut c_void,
                                )
                                    -> HRESULT = core::mem::transmute(vtable_entry(
                                    mfont.as_ptr(),
                                    vtable_slot::IDWRITE_FONT_CREATE_FONT_FACE,
                                ));
                                cf(mfont.as_ptr(), &mut raw_face)
                            };
                            if hr_face >= 0
                                && let Some(fb_face) = (unsafe { ComPtr::from_raw(raw_face) })
                            {
                                if fb_face.as_ptr() == primary_face.as_ptr() {
                                    (clamped_len, primary_face.clone(), 0u16, effective_scale)
                                } else if let Some(tag) =
                                    self.register_fallback_face(fb_face.clone())
                                {
                                    (clamped_len, fb_face, tag, effective_scale)
                                } else {
                                    (clamped_len, primary_face.clone(), 0u16, 1.0)
                                }
                            } else {
                                (clamped_len, primary_face.clone(), 0u16, 1.0)
                            }
                        } else {
                            (clamped_len, primary_face.clone(), 0u16, 1.0)
                        }
                    } else {
                        (rem, primary_face.clone(), 0u16, 1.0)
                    }
                } else {
                    (rem, primary_face.clone(), 0u16, 1.0)
                };

                let seg_slice = &wide[position as usize..(position + seg_len) as usize];
                let seg_em = (base_em * scale).max(1.0);
                let shaped = if let Some(ref analyzer) = analyzer_obj {
                    self.shape_segment_with_analyzer(
                        analyzer,
                        &seg_face,
                        face_tag,
                        seg_slice,
                        position as usize,
                        &utf16_to_utf8,
                        script_analysis,
                        seg_em,
                        &mut out,
                    )
                } else {
                    Err(PlatformError::Unsupported(String::new()))
                };
                if shaped.is_err() {
                    self.shape_segment_simple(
                        &seg_face,
                        face_tag,
                        ShapingSegment {
                            wide_units: seg_slice,
                            utf16_start: position as usize,
                            utf16_to_utf8: &utf16_to_utf8,
                            em_size: seg_em,
                        },
                        &mut out,
                    )?;
                }
                position += seg_len.max(1);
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
        let primary_face = self.font(font_id)?.face.clone();
        let face_tag = (glyph_id >> 16) as u16;
        let glyph_index = (glyph_id & 0xFFFF) as u16;
        let face_ptr = if face_tag == 0 {
            primary_face.as_ptr()
        } else {
            let index = (face_tag - 1) as usize;
            self.fallback_faces
                .get(index)
                .ok_or_else(|| {
                    PlatformError::InvalidArgument(format!(
                        "encoded DirectWrite fallback face index {face_tag} out of range"
                    ))
                })?
                .as_ptr()
        };

        let advance = 0.0f32;
        let offset = DWRITE_GLYPH_OFFSET::default();
        let run = DWRITE_GLYPH_RUN {
            font_face: face_ptr,
            font_em_size: size_pixels.max(1.0),
            glyph_count: 1,
            glyph_indices: &glyph_index,
            glyph_advances: &advance,
            glyph_offsets: &offset,
            is_sideways: 0,
            bidi_level: 0,
        };

        if let Some(color_bmp) = self.try_rasterize_color_glyph(&run)? {
            return Ok(color_bmp);
        }

        let (bounds, pixels) = self.rasterize_alpha_run(&run, 0.0, 0.0)?;
        Ok(GlyphBitmap {
            width: bounds.width() as u32,
            height: bounds.height() as u32,
            left: bounds.left,
            top: -bounds.top,
            format: TextureFormat::Alpha8,
            pixels,
        })
    }
}

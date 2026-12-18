//! Dynamic `libfontconfig.so.1` bindings via `libloading` for Linux font discovery and fallback.

use std::ffi::{CStr, CString, c_char, c_double, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use cuju_platform::PlatformError;
use libloading::Library;

const FC_MATCH_PATTERN: c_int = 0;
const FC_RESULT_MATCH: c_int = 0;
const FC_SLANT_ROMAN: c_int = 0;
const FC_SLANT_ITALIC: c_int = 100;

const PROP_FAMILY: &[u8] = b"family\0";
const PROP_WEIGHT: &[u8] = b"weight\0";
const PROP_SLANT: &[u8] = b"slant\0";
const PROP_FILE: &[u8] = b"file\0";
const PROP_INDEX: &[u8] = b"index\0";
const PROP_CHARSET: &[u8] = b"charset\0";
const PROP_LANG: &[u8] = b"lang\0";
const PROP_COLOR: &[u8] = b"color\0";
const PROP_SCALABLE: &[u8] = b"scalable\0";

#[repr(C)]
struct FcFontSet {
    nfont: c_int,
    sfont: c_int,
    fonts: *mut *mut c_void,
}

type FnInitLoadConfigAndFonts = unsafe extern "C" fn() -> *mut c_void;
type FnConfigDestroy = unsafe extern "C" fn(*mut c_void);
type FnPatternCreate = unsafe extern "C" fn() -> *mut c_void;
type FnPatternDestroy = unsafe extern "C" fn(*mut c_void);
type FnPatternAddString =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnPatternAddInteger = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_int;
type FnPatternAddDouble = unsafe extern "C" fn(*mut c_void, *const c_char, c_double) -> c_int;
type FnPatternAddBool = unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_int;
type FnPatternGetString =
    unsafe extern "C" fn(*const c_void, *const c_char, c_int, *mut *const c_char) -> c_int;
type FnPatternGetInteger =
    unsafe extern "C" fn(*const c_void, *const c_char, c_int, *mut c_int) -> c_int;
type FnPatternGetDouble =
    unsafe extern "C" fn(*const c_void, *const c_char, c_int, *mut c_double) -> c_int;
type FnPatternGetBool =
    unsafe extern "C" fn(*const c_void, *const c_char, c_int, *mut c_int) -> c_int;
type FnPatternGetCharSet =
    unsafe extern "C" fn(*const c_void, *const c_char, c_int, *mut *const c_void) -> c_int;
type FnConfigSubstitute = unsafe extern "C" fn(*mut c_void, *mut c_void, c_int) -> c_int;
type FnDefaultSubstitute = unsafe extern "C" fn(*mut c_void);
type FnFontMatch = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_int) -> *mut c_void;
type FnFontSort = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    c_int,
    *mut *mut c_void,
    *mut c_int,
) -> *mut FcFontSet;
type FnFontSetDestroy = unsafe extern "C" fn(*mut FcFontSet);
type FnCharSetHasChar = unsafe extern "C" fn(*const c_void, c_uint) -> c_int;
type FnWeightFromOpenTypeDouble = unsafe extern "C" fn(c_double) -> c_double;
type FnWeightToOpenTypeDouble = unsafe extern "C" fn(c_double) -> c_double;

struct FontconfigApi {
    _library: Library,
    initialize_load_config_and_fonts: FnInitLoadConfigAndFonts,
    config_destroy: FnConfigDestroy,
    pattern_create: FnPatternCreate,
    pattern_destroy: FnPatternDestroy,
    pattern_add_string: FnPatternAddString,
    pattern_add_integer: FnPatternAddInteger,
    pattern_add_double: FnPatternAddDouble,
    pattern_add_bool: FnPatternAddBool,
    pattern_get_string: FnPatternGetString,
    pattern_get_integer: FnPatternGetInteger,
    pattern_get_double: FnPatternGetDouble,
    pattern_get_bool: FnPatternGetBool,
    pattern_get_charset: FnPatternGetCharSet,
    config_substitute: FnConfigSubstitute,
    default_substitute: FnDefaultSubstitute,
    font_match: FnFontMatch,
    font_sort: FnFontSort,
    font_set_destroy: FnFontSetDestroy,
    charset_has_character: FnCharSetHasChar,
    weight_from_opentype_double: FnWeightFromOpenTypeDouble,
    weight_to_opentype_double: FnWeightToOpenTypeDouble,
}

// SAFETY: FontconfigApi stores only the loaded Library handle and immutable function pointers.
unsafe impl Send for FontconfigApi {}
unsafe impl Sync for FontconfigApi {}

impl FontconfigApi {
    fn load() -> Result<&'static Self, PlatformError> {
        static API: OnceLock<Result<FontconfigApi, String>> = OnceLock::new();
        let result = API.get_or_init(|| unsafe {
            let library = Library::new("libfontconfig.so.1")
                .or_else(|_| Library::new("libfontconfig.so"))
                .map_err(|error| format!("failed to load libfontconfig.so.1: {error}"))?;

            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    let symbol: libloading::Symbol<'_, $ty> = library
                        .get($name)
                        .map_err(|error| format!("missing fontconfig symbol {:?}: {error}", $name))?;
                    *symbol
                }};
            }

            let initialize_load_config_and_fonts =
                sym!(b"FcInitLoadConfigAndFonts\0", FnInitLoadConfigAndFonts);
            let config_destroy = sym!(b"FcConfigDestroy\0", FnConfigDestroy);
            let pattern_create = sym!(b"FcPatternCreate\0", FnPatternCreate);
            let pattern_destroy = sym!(b"FcPatternDestroy\0", FnPatternDestroy);
            let pattern_add_string = sym!(b"FcPatternAddString\0", FnPatternAddString);
            let pattern_add_integer = sym!(b"FcPatternAddInteger\0", FnPatternAddInteger);
            let pattern_add_double = sym!(b"FcPatternAddDouble\0", FnPatternAddDouble);
            let pattern_add_bool = sym!(b"FcPatternAddBool\0", FnPatternAddBool);
            let pattern_get_string = sym!(b"FcPatternGetString\0", FnPatternGetString);
            let pattern_get_integer = sym!(b"FcPatternGetInteger\0", FnPatternGetInteger);
            let pattern_get_double = sym!(b"FcPatternGetDouble\0", FnPatternGetDouble);
            let pattern_get_bool = sym!(b"FcPatternGetBool\0", FnPatternGetBool);
            let pattern_get_charset = sym!(b"FcPatternGetCharSet\0", FnPatternGetCharSet);
            let config_substitute = sym!(b"FcConfigSubstitute\0", FnConfigSubstitute);
            let default_substitute = sym!(b"FcDefaultSubstitute\0", FnDefaultSubstitute);
            let font_match = sym!(b"FcFontMatch\0", FnFontMatch);
            let font_sort = sym!(b"FcFontSort\0", FnFontSort);
            let font_set_destroy = sym!(b"FcFontSetDestroy\0", FnFontSetDestroy);
            let charset_has_character = sym!(b"FcCharSetHasChar\0", FnCharSetHasChar);
            let weight_from_opentype_double =
                sym!(b"FcWeightFromOpenTypeDouble\0", FnWeightFromOpenTypeDouble);
            let weight_to_opentype_double =
                sym!(b"FcWeightToOpenTypeDouble\0", FnWeightToOpenTypeDouble);

            Ok(FontconfigApi {
                _library: library,
                initialize_load_config_and_fonts,
                config_destroy,
                pattern_create,
                pattern_destroy,
                pattern_add_string,
                pattern_add_integer,
                pattern_add_double,
                pattern_add_bool,
                pattern_get_string,
                pattern_get_integer,
                pattern_get_double,
                pattern_get_bool,
                pattern_get_charset,
                config_substitute,
                default_substitute,
                font_match,
                font_sort,
                font_set_destroy,
                charset_has_character,
                weight_from_opentype_double,
                weight_to_opentype_double,
            })
        });

        result
            .as_ref()
            .map_err(|message| PlatformError::InitializationFailed(message.clone()))
    }
}

/// Metadata for a font face resolved through fontconfig.
#[derive(Clone, Debug, PartialEq)]
pub struct FontMatch {
    /// Filesystem path to the `.ttf`, `.otf`, or `.ttc` file.
    pub path: PathBuf,
    /// Face index inside a font collection (lower 16 bits of fontconfig's `FC_INDEX`).
    pub face_index: u32,
    /// Primary family name reported by fontconfig.
    pub family: String,
    /// Resolved OpenType weight (`100..=900`).
    pub weight: u16,
    /// Whether the matched face is italic or oblique.
    pub italic: bool,
    /// Whether fontconfig marks this face as a color font (e.g. CBDT/COLR/sbix).
    pub color: bool,
}

/// Wrapper around a raw `FcConfig*` owned by [`FcConfigInner`].
struct RawFcConfig(*mut c_void);

// SAFETY: `FcConfig*` created via `FcInitLoadConfigAndFonts` can be transferred across threads
// when all accesses (pattern substitution, matching, sorting, fallback destruction, and config
// destruction) are serialized by `FcConfigInner::raw`.
unsafe impl Send for RawFcConfig {}

/// Shared, reference-counted owner of an `FcConfig*` and its loaded [`FontconfigApi`].
///
/// Both [`FontconfigCatalog`] and every [`FallbackFontSet`] derived from it hold an
/// `Arc<FcConfigInner>`, guaranteeing that `FcConfigDestroy` runs only after every
/// `FcFontSet*` referencing its mmap cache pages has been destroyed.
struct FcConfigInner {
    api: &'static FontconfigApi,
    raw: Mutex<RawFcConfig>,
}

impl FcConfigInner {
    fn lock_raw(&self) -> MutexGuard<'_, RawFcConfig> {
        self.raw.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for FcConfigInner {
    fn drop(&mut self) {
        let raw = self.raw.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !raw.0.is_null() {
            // SAFETY: `raw.0` was created by `FcInitLoadConfigAndFonts` and this is the final
            // `Arc<FcConfigInner>`, so every derived `FallbackFontSet` has already been dropped.
            unsafe {
                (self.api.config_destroy)(raw.0);
            }
            raw.0 = ptr::null_mut();
        }
    }
}

/// Owned handle to a sorted fontconfig fallback set (`FcFontSet`).
pub struct FallbackFontSet {
    raw: *mut FcFontSet,
    // Declared after `raw` (and `Drop::drop` destroys `raw` first) so `FcFontSetDestroy`
    // always runs before `FcConfigDestroy` regardless of external drop order.
    config: Arc<FcConfigInner>,
}

// SAFETY: Each `FallbackFontSet` uniquely owns its `FcFontSet*`, keeps the backing `FcConfig*`
// alive through `Arc<FcConfigInner>`, and serializes fontconfig operations through its mutex.
unsafe impl Send for FallbackFontSet {}

impl FallbackFontSet {
    /// Number of candidate fonts in this fallback chain.
    pub fn len(&self) -> usize {
        if self.raw.is_null() {
            return 0;
        }
        // SAFETY: `raw` is a valid non-null `FcFontSet` owned by `self` and backed by `config`.
        unsafe {
            if (*self.raw).fonts.is_null() {
                return 0;
            }
            usize::try_from((*self.raw).nfont).unwrap_or(0)
        }
    }

    /// Returns `true` if no candidate fonts are present.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Checks fontconfig's cached charset for whether entry `index` covers Unicode scalar `character`.
    pub fn covers_char(&self, index: usize, character: char) -> bool {
        if index >= self.len() || self.raw.is_null() {
            return false;
        }
        let _guard = self.config.lock_raw();
        let api = self.config.api;
        // SAFETY: `index < self.len()`, `fonts` is non-null and points to `nfont` pattern pointers,
        // and `self.config` keeps the backing `FcConfig` cache alive.
        unsafe {
            let pattern = *(*self.raw).fonts.add(index);
            if pattern.is_null() {
                return false;
            }
            let mut charset: *const c_void = ptr::null();
            let result = (api.pattern_get_charset)(
                pattern,
                PROP_CHARSET.as_ptr().cast::<c_char>(),
                0,
                &mut charset,
            );
            if result != FC_RESULT_MATCH || charset.is_null() {
                return false;
            }
            (api.charset_has_character)(charset, character as u32) != 0
        }
    }

    /// Reads the [`FontMatch`] metadata of candidate `index`.
    pub fn get(&self, index: usize) -> Option<FontMatch> {
        if index >= self.len() || self.raw.is_null() {
            return None;
        }
        let _guard = self.config.lock_raw();
        // SAFETY: `index < self.len()`, `fonts` is non-null and points to `nfont` valid
        // `FcPattern*` entries, and `self.config` keeps the backing `FcConfig` cache alive.
        unsafe {
            let pattern = *(*self.raw).fonts.add(index);
            read_font_match(self.config.api, pattern)
        }
    }
}

impl Drop for FallbackFontSet {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            let _guard = self.config.lock_raw();
            // SAFETY: `raw` was returned by `FcFontSort`, uniquely owned by `self`, and
            // `self.config` guarantees `FcConfigDestroy` cannot run until after this returns.
            unsafe {
                (self.config.api.font_set_destroy)(self.raw);
            }
            self.raw = ptr::null_mut();
        }
    }
}

/// Owned `FcConfig` session used to resolve font families and sorted fallback chains.
pub struct FontconfigCatalog {
    config: Arc<FcConfigInner>,
}

impl FontconfigCatalog {
    /// Loads `libfontconfig.so.1` and initializes a private `FcConfig` with system fonts.
    pub fn open() -> Result<Self, PlatformError> {
        let api = FontconfigApi::load()?;
        // SAFETY: `FcInitLoadConfigAndFonts` returns a newly allocated `FcConfig*` or null.
        let config = unsafe { (api.initialize_load_config_and_fonts)() };
        if config.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "FcInitLoadConfigAndFonts returned null",
            )));
        }
        Ok(Self {
            config: Arc::new(FcConfigInner {
                api,
                raw: Mutex::new(RawFcConfig(config)),
            }),
        })
    }

    /// Resolves the best single system font matching `(family, weight, italic)`.
    pub fn match_font(
        &self,
        family: &str,
        weight: u16,
        italic: bool,
        prefer_color: bool,
    ) -> Result<FontMatch, PlatformError> {
        let api = self.config.api;
        let guard = self.config.lock_raw();
        let pattern = build_pattern(api, guard.0, family, weight, italic, None, prefer_color)?;
        let mut result: c_int = 0;
        // SAFETY: `guard.0` and `pattern` are valid non-null fontconfig pointers.
        let matched = unsafe { (api.font_match)(guard.0, pattern, &mut result) };
        unsafe { (api.pattern_destroy)(pattern) };
        if matched.is_null() {
            return Err(PlatformError::DecodeFailed(format!(
                "fontconfig found no match for family '{family}'"
            )));
        }
        // SAFETY: `matched` is a valid pattern returned by `FcFontMatch`.
        let parsed = unsafe { read_font_match(api, matched) };
        unsafe { (api.pattern_destroy)(matched) };
        parsed.ok_or_else(|| {
            PlatformError::DecodeFailed(format!(
                "fontconfig match for '{family}' had no readable font path"
            ))
        })
    }

    /// Whether a font of this family is installed under any of its names.
    pub fn has_family(&self, family: &str) -> bool {
        let api = self.config.api;
        let guard = self.config.lock_raw();
        let Ok(pattern) = build_pattern(api, guard.0, family, 400, false, None, false) else {
            return false;
        };
        let mut result: c_int = 0;
        // SAFETY: `guard.0` and `pattern` are valid non-null fontconfig pointers, and `matched` is a
        // pattern owned by this call.
        unsafe {
            let matched = (api.font_match)(guard.0, pattern, &mut result);
            (api.pattern_destroy)(pattern);
            if matched.is_null() {
                return false;
            }
            let found = pattern_has_family(api, matched, family);
            (api.pattern_destroy)(matched);
            found
        }
    }

    /// Produces a sorted fallback font chain for `(family, weight, italic, language, prefer_color)`.
    pub fn sort_fallback(
        &self,
        family: &str,
        weight: u16,
        italic: bool,
        language: Option<&str>,
        prefer_color: bool,
    ) -> Result<FallbackFontSet, PlatformError> {
        let api = self.config.api;
        let guard = self.config.lock_raw();
        let pattern = build_pattern(api, guard.0, family, weight, italic, language, prefer_color)?;
        let mut result: c_int = 0;
        // SAFETY: `guard.0` and `pattern` are valid; `trim = 1` trims redundant faces that add no coverage.
        let set = unsafe { (api.font_sort)(guard.0, pattern, 1, ptr::null_mut(), &mut result) };
        unsafe { (api.pattern_destroy)(pattern) };
        drop(guard);
        if set.is_null() {
            return Err(PlatformError::Backend(format!(
                "FcFontSort returned null for family '{family}'"
            )));
        }
        Ok(FallbackFontSet {
            raw: set,
            config: Arc::clone(&self.config),
        })
    }
}

fn build_pattern(
    api: &FontconfigApi,
    config: *mut c_void,
    family: &str,
    weight: u16,
    italic: bool,
    language: Option<&str>,
    prefer_color: bool,
) -> Result<*mut c_void, PlatformError> {
    // SAFETY: `FcPatternCreate` returns a fresh `FcPattern*` or null on OOM.
    let pattern = unsafe { (api.pattern_create)() };
    if pattern.is_null() {
        return Err(PlatformError::Backend(String::from(
            "FcPatternCreate returned null",
        )));
    }

    let mut added_family = false;
    for raw_part in family.split(',') {
        let part = raw_part
            .trim()
            .trim_matches(|character| character == '"' || character == '\'')
            .trim();
        if !part.is_empty()
            && let Ok(c_family) = CString::new(part)
        {
            unsafe {
                (api.pattern_add_string)(
                    pattern,
                    PROP_FAMILY.as_ptr().cast::<c_char>(),
                    c_family.as_ptr(),
                );
            }
            added_family = true;
        }
    }
    if !added_family
        && let Ok(c_family) = CString::new("sans-serif")
    {
        unsafe {
            (api.pattern_add_string)(
                pattern,
                PROP_FAMILY.as_ptr().cast::<c_char>(),
                c_family.as_ptr(),
            );
        }
    }

    let clamped_weight = f64::from(weight.clamp(100, 900));
    unsafe {
        let fontconfig_weight = (api.weight_from_opentype_double)(clamped_weight);
        (api.pattern_add_double)(
            pattern,
            PROP_WEIGHT.as_ptr().cast::<c_char>(),
            fontconfig_weight,
        );
        (api.pattern_add_integer)(
            pattern,
            PROP_SLANT.as_ptr().cast::<c_char>(),
            if italic {
                FC_SLANT_ITALIC
            } else {
                FC_SLANT_ROMAN
            },
        );
        if prefer_color {
            (api.pattern_add_bool)(pattern, PROP_COLOR.as_ptr().cast::<c_char>(), 1);
        } else {
            (api.pattern_add_bool)(pattern, PROP_SCALABLE.as_ptr().cast::<c_char>(), 1);
        }
        if let Some(language_tag) = language
            && let Ok(c_language) = CString::new(language_tag)
        {
            (api.pattern_add_string)(
                pattern,
                PROP_LANG.as_ptr().cast::<c_char>(),
                c_language.as_ptr(),
            );
        }
        (api.config_substitute)(config, pattern, FC_MATCH_PATTERN);
        (api.default_substitute)(pattern);
    }

    Ok(pattern)
}

/// Whether one of the pattern's family names is `family`.
unsafe fn pattern_has_family(api: &FontconfigApi, pattern: *const c_void, family: &str) -> bool {
    let mut index = 0;
    loop {
        let mut name: *const c_char = ptr::null();
        let result = unsafe {
            (api.pattern_get_string)(
                pattern,
                PROP_FAMILY.as_ptr().cast::<c_char>(),
                index,
                &mut name,
            )
        };
        if result != FC_RESULT_MATCH || name.is_null() {
            return false;
        }
        if unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .eq_ignore_ascii_case(family.trim())
        {
            return true;
        }
        index += 1;
    }
}

/// Reads `file`, `index`, `family`, `weight`, `slant`, and `color` from an `FcPattern`.
unsafe fn read_font_match(api: &FontconfigApi, pattern: *const c_void) -> Option<FontMatch> {
    if pattern.is_null() {
        return None;
    }

    let mut file_pointer: *const c_char = ptr::null();
    let result = unsafe {
        (api.pattern_get_string)(
            pattern,
            PROP_FILE.as_ptr().cast::<c_char>(),
            0,
            &mut file_pointer,
        )
    };
    if result != FC_RESULT_MATCH || file_pointer.is_null() {
        return None;
    }
    let path_string = unsafe { CStr::from_ptr(file_pointer) }.to_str().ok()?;
    if path_string.is_empty() {
        return None;
    }

    let mut index: c_int = 0;
    unsafe {
        (api.pattern_get_integer)(pattern, PROP_INDEX.as_ptr().cast::<c_char>(), 0, &mut index);
    }

    let mut slant: c_int = FC_SLANT_ROMAN;
    unsafe {
        (api.pattern_get_integer)(pattern, PROP_SLANT.as_ptr().cast::<c_char>(), 0, &mut slant);
    }

    let mut fontconfig_weight: c_double = 80.0;
    let opentype_weight = if unsafe {
        (api.pattern_get_double)(
            pattern,
            PROP_WEIGHT.as_ptr().cast::<c_char>(),
            0,
            &mut fontconfig_weight,
        )
    } == FC_RESULT_MATCH
    {
        unsafe { (api.weight_to_opentype_double)(fontconfig_weight) }
            .round()
            .clamp(100.0, 900.0) as u16
    } else {
        400
    };

    let mut color: c_int = 0;
    unsafe {
        (api.pattern_get_bool)(pattern, PROP_COLOR.as_ptr().cast::<c_char>(), 0, &mut color);
    }

    let mut family_pointer: *const c_char = ptr::null();
    let family = if unsafe {
        (api.pattern_get_string)(
            pattern,
            PROP_FAMILY.as_ptr().cast::<c_char>(),
            0,
            &mut family_pointer,
        )
    } == FC_RESULT_MATCH
        && !family_pointer.is_null()
    {
        unsafe { CStr::from_ptr(family_pointer) }
            .to_string_lossy()
            .into_owned()
    } else {
        String::new()
    };

    Some(FontMatch {
        path: PathBuf::from(path_string),
        face_index: (index.max(0) as u32) & 0xFFFF,
        family,
        weight: opentype_weight,
        italic: slant != FC_SLANT_ROMAN,
        color: color != 0,
    })
}

//! Pure-Rust Apple ARM64 iOS C ABI structs and UIKit / Metal / CoreText / ImageIO constants.
//!
//! Compiled on all host and target platforms with compile-time layout assertions so host tests
//! validate ABI compatibility with 64-bit iOS / iPadOS (`aarch64-apple-ios`).

/// CoreGraphics floating-point scalar (`double` on 64-bit Apple platforms).
pub type CGFloat = f64;

/// CoreGraphics 2D point (`CGPoint`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGPoint {
    pub x: CGFloat,
    pub y: CGFloat,
}

impl CGPoint {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: CGFloat, y: CGFloat) -> Self {
        Self { x, y }
    }
}

/// CoreGraphics 2D size (`CGSize`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGSize {
    pub width: CGFloat,
    pub height: CGFloat,
}

impl CGSize {
    pub const ZERO: Self = Self {
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(width: CGFloat, height: CGFloat) -> Self {
        Self { width, height }
    }
}

/// CoreGraphics rectangle (`CGRect`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

impl CGRect {
    pub const ZERO: Self = Self {
        origin: CGPoint::ZERO,
        size: CGSize::ZERO,
    };

    pub const fn new(x: CGFloat, y: CGFloat, width: CGFloat, height: CGFloat) -> Self {
        Self {
            origin: CGPoint::new(x, y),
            size: CGSize::new(width, height),
        }
    }
}

/// UIKit edge insets (`UIEdgeInsets`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UIEdgeInsets {
    pub top: CGFloat,
    pub left: CGFloat,
    pub bottom: CGFloat,
    pub right: CGFloat,
}

/// Metal RGBA clear color (`MTLClearColor`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MTLClearColor {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub alpha: f64,
}

impl MTLClearColor {
    pub const fn new(red: f64, green: f64, blue: f64, alpha: f64) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }
}

/// Metal scissor rectangle (`MTLScissorRect`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MTLScissorRect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// Metal 3D viewport (`MTLViewport`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MTLViewport {
    pub origin_x: f64,
    pub origin_y: f64,
    pub width: f64,
    pub height: f64,
    pub znear: f64,
    pub zfar: f64,
}

/// Metal 3D texel origin (`MTLOrigin`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MTLOrigin {
    pub x: usize,
    pub y: usize,
    pub z: usize,
}

/// Metal 3D extent (`MTLSize`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MTLSize {
    pub width: usize,
    pub height: usize,
    pub depth: usize,
}

/// Metal 3D texture region (`MTLRegion`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MTLRegion {
    pub origin: MTLOrigin,
    pub size: MTLSize,
}

impl MTLRegion {
    pub const fn make_2d(x: usize, y: usize, width: usize, height: usize) -> Self {
        Self {
            origin: MTLOrigin { x, y, z: 0 },
            size: MTLSize {
                width,
                height,
                depth: 1,
            },
        }
    }
}

/// CoreFoundation signed index range (`CFRange`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CFRange {
    pub location: isize,
    pub length: isize,
}

impl CFRange {
    pub const fn new(location: isize, length: isize) -> Self {
        Self { location, length }
    }
}

/// Foundation unsigned index range (`NSRange`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NSRange {
    pub location: usize,
    pub length: usize,
}

impl NSRange {
    pub const NOT_FOUND: usize = usize::MAX;

    pub const fn new(location: usize, length: usize) -> Self {
        Self { location, length }
    }
}

/// CoreGraphics 2D affine transform (`CGAffineTransform`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CGAffineTransform {
    pub a: CGFloat,
    pub b: CGFloat,
    pub c: CGFloat,
    pub d: CGFloat,
    pub tx: CGFloat,
    pub ty: CGFloat,
}

impl Default for CGAffineTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl CGAffineTransform {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };
}

// Compile-time ABI layout assertions for 64-bit targets (ARM64 iOS and x86_64/aarch64 Linux hosts).
#[cfg(target_pointer_width = "64")]
const _: () = {
    use core::mem::{align_of, offset_of, size_of};

    assert!(size_of::<CGFloat>() == 8);
    assert!(align_of::<CGFloat>() == 8);

    assert!(size_of::<CGPoint>() == 16);
    assert!(align_of::<CGPoint>() == 8);
    assert!(offset_of!(CGPoint, x) == 0);
    assert!(offset_of!(CGPoint, y) == 8);

    assert!(size_of::<CGSize>() == 16);
    assert!(align_of::<CGSize>() == 8);
    assert!(offset_of!(CGSize, width) == 0);
    assert!(offset_of!(CGSize, height) == 8);

    assert!(size_of::<CGRect>() == 32);
    assert!(align_of::<CGRect>() == 8);
    assert!(offset_of!(CGRect, origin) == 0);
    assert!(offset_of!(CGRect, size) == 16);

    assert!(size_of::<UIEdgeInsets>() == 32);
    assert!(align_of::<UIEdgeInsets>() == 8);
    assert!(offset_of!(UIEdgeInsets, top) == 0);
    assert!(offset_of!(UIEdgeInsets, left) == 8);
    assert!(offset_of!(UIEdgeInsets, bottom) == 16);
    assert!(offset_of!(UIEdgeInsets, right) == 24);

    assert!(size_of::<MTLClearColor>() == 32);
    assert!(align_of::<MTLClearColor>() == 8);

    assert!(size_of::<MTLScissorRect>() == 32);
    assert!(align_of::<MTLScissorRect>() == 8);

    assert!(size_of::<MTLViewport>() == 48);
    assert!(align_of::<MTLViewport>() == 8);

    assert!(size_of::<MTLOrigin>() == 24);
    assert!(align_of::<MTLOrigin>() == 8);

    assert!(size_of::<MTLSize>() == 24);
    assert!(align_of::<MTLSize>() == 8);

    assert!(size_of::<MTLRegion>() == 48);
    assert!(align_of::<MTLRegion>() == 8);
    assert!(offset_of!(MTLRegion, origin) == 0);
    assert!(offset_of!(MTLRegion, size) == 24);

    assert!(size_of::<CFRange>() == 16);
    assert!(align_of::<CFRange>() == 8);

    assert!(size_of::<NSRange>() == 16);
    assert!(align_of::<NSRange>() == 8);

    assert!(size_of::<CGAffineTransform>() == 48);
    assert!(align_of::<CGAffineTransform>() == 8);
    assert!(offset_of!(CGAffineTransform, tx) == 32);
    assert!(offset_of!(CGAffineTransform, ty) == 40);
};

/// Metal enumeration constants matching Apple iOS Metal headers.
pub mod mtl {
    pub const PIXEL_FORMAT_R8_UNORM: usize = 10;
    pub const PIXEL_FORMAT_RGBA8_UNORM: usize = 70;
    pub const PIXEL_FORMAT_BGRA8_UNORM: usize = 80;
    pub const PIXEL_FORMAT_STENCIL8: usize = 253;

    pub const TEXTURE_TYPE_2D: usize = 2;
    pub const TEXTURE_TYPE_2D_ARRAY: usize = 3;
    pub const TEXTURE_TYPE_2D_MULTISAMPLE: usize = 4;

    pub const BLEND_FACTOR_ZERO: usize = 0;
    pub const BLEND_FACTOR_ONE: usize = 1;
    pub const BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA: usize = 5;
    pub const BLEND_OPERATION_ADD: usize = 0;

    pub const COLOR_WRITE_MASK_NONE: usize = 0;
    pub const COLOR_WRITE_MASK_ALL: usize = 0xF;

    pub const COMPARE_FUNCTION_NOT_EQUAL: usize = 5;
    pub const COMPARE_FUNCTION_ALWAYS: usize = 7;

    pub const STENCIL_OP_KEEP: usize = 0;
    pub const STENCIL_OP_ZERO: usize = 1;
    pub const STENCIL_OP_INVERT: usize = 5;
    pub const STENCIL_OP_INCREMENT_WRAP: usize = 6;
    pub const STENCIL_OP_DECREMENT_WRAP: usize = 7;

    pub const PRIMITIVE_TYPE_TRIANGLE: usize = 3;
    pub const PRIMITIVE_TYPE_TRIANGLE_STRIP: usize = 4;

    pub const CULL_MODE_NONE: usize = 0;

    pub const LOAD_ACTION_DONT_CARE: usize = 0;
    pub const LOAD_ACTION_LOAD: usize = 1;
    pub const LOAD_ACTION_CLEAR: usize = 2;

    pub const STORE_ACTION_DONT_CARE: usize = 0;
    pub const STORE_ACTION_STORE: usize = 1;
    pub const STORE_ACTION_MULTISAMPLE_RESOLVE: usize = 2;

    pub const STORAGE_MODE_SHARED: usize = 0;
    pub const STORAGE_MODE_PRIVATE: usize = 2;

    pub const RESOURCE_STORAGE_MODE_SHARED: usize = STORAGE_MODE_SHARED << 4;
    pub const RESOURCE_SHARED_WRITE_COMBINED: usize = (STORAGE_MODE_SHARED << 4) | 1;

    pub const TEXTURE_USAGE_SHADER_READ: usize = 1;
    pub const TEXTURE_USAGE_RENDER_TARGET: usize = 4;

    pub const SAMPLER_MIN_MAG_FILTER_LINEAR: usize = 1;
    pub const SAMPLER_MIP_FILTER_LINEAR: usize = 2;
    pub const SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE: usize = 0;

    pub const VERTEX_FORMAT_FLOAT2: usize = 29;
    pub const VERTEX_STEP_FUNCTION_PER_VERTEX: usize = 1;

    pub const COMMAND_BUFFER_STATUS_COMPLETED: usize = 4;
    pub const COMMAND_BUFFER_STATUS_ERROR: usize = 5;

    pub const LANGUAGE_VERSION_2_3: usize = (2 << 16) | 3;
}

/// UIKit enumeration constants matching Apple iOS UIKit headers.
pub mod uikit {
    pub const USER_INTERFACE_STYLE_UNSPECIFIED: isize = 0;
    pub const USER_INTERFACE_STYLE_LIGHT: isize = 1;
    pub const USER_INTERFACE_STYLE_DARK: isize = 2;

    pub const ACCESSIBILITY_CONTRAST_UNSPECIFIED: isize = -1;
    pub const ACCESSIBILITY_CONTRAST_NORMAL: isize = 0;
    pub const ACCESSIBILITY_CONTRAST_HIGH: isize = 1;

    pub const BLUR_STYLE_EXTRA_LIGHT: isize = 0;
    pub const BLUR_STYLE_LIGHT: isize = 1;
    pub const BLUR_STYLE_DARK: isize = 2;
    pub const BLUR_STYLE_REGULAR: isize = 4;
    pub const BLUR_STYLE_PROMINENT: isize = 5;
    pub const BLUR_STYLE_SYSTEM_ULTRA_THIN_MATERIAL: isize = 6;
    pub const BLUR_STYLE_SYSTEM_THIN_MATERIAL: isize = 7;
    pub const BLUR_STYLE_SYSTEM_MATERIAL: isize = 8;
    pub const BLUR_STYLE_SYSTEM_THICK_MATERIAL: isize = 9;
    pub const BLUR_STYLE_SYSTEM_CHROME_MATERIAL: isize = 10;
    pub const BLUR_STYLE_SYSTEM_ULTRA_THIN_MATERIAL_LIGHT: isize = 11;
    pub const BLUR_STYLE_SYSTEM_THIN_MATERIAL_LIGHT: isize = 12;
    pub const BLUR_STYLE_SYSTEM_MATERIAL_LIGHT: isize = 13;
    pub const BLUR_STYLE_SYSTEM_THICK_MATERIAL_LIGHT: isize = 14;
    pub const BLUR_STYLE_SYSTEM_CHROME_MATERIAL_LIGHT: isize = 15;
    pub const BLUR_STYLE_SYSTEM_ULTRA_THIN_MATERIAL_DARK: isize = 16;
    pub const BLUR_STYLE_SYSTEM_THIN_MATERIAL_DARK: isize = 17;
    pub const BLUR_STYLE_SYSTEM_MATERIAL_DARK: isize = 18;
    pub const BLUR_STYLE_SYSTEM_THICK_MATERIAL_DARK: isize = 19;
    pub const BLUR_STYLE_SYSTEM_CHROME_MATERIAL_DARK: isize = 20;

    pub const GLASS_EFFECT_STYLE_REGULAR: isize = 0;
    pub const GLASS_EFFECT_STYLE_CLEAR: isize = 1;

    pub const TOUCH_PHASE_BEGAN: isize = 0;
    pub const TOUCH_PHASE_MOVED: isize = 1;
    pub const TOUCH_PHASE_STATIONARY: isize = 2;
    pub const TOUCH_PHASE_ENDED: isize = 3;
    pub const TOUCH_PHASE_CANCELLED: isize = 4;

    pub const TOUCH_TYPE_DIRECT: isize = 0;
    pub const TOUCH_TYPE_INDIRECT: isize = 1;
    pub const TOUCH_TYPE_PENCIL: isize = 2;
    pub const TOUCH_TYPE_INDIRECT_POINTER: isize = 3;

    pub const KEY_MODIFIER_ALPHA_SHIFT: u64 = 1 << 16;
    pub const KEY_MODIFIER_SHIFT: u64 = 1 << 17;
    pub const KEY_MODIFIER_CONTROL: u64 = 1 << 18;
    pub const KEY_MODIFIER_ALTERNATE: u64 = 1 << 19;
    pub const KEY_MODIFIER_COMMAND: u64 = 1 << 20;
    pub const KEY_MODIFIER_NUMERIC_PAD: u64 = 1 << 21;

    pub const SCENE_ACTIVATION_UNATTACHED: isize = -1;
    pub const SCENE_ACTIVATION_FOREGROUND_ACTIVE: isize = 0;
    pub const SCENE_ACTIVATION_FOREGROUND_INACTIVE: isize = 1;
    pub const SCENE_ACTIVATION_BACKGROUND: isize = 2;

    pub const VIEW_AUTORESIZING_NONE: usize = 0;
    pub const VIEW_AUTORESIZING_FLEXIBLE_WIDTH: usize = 1 << 1;
    pub const VIEW_AUTORESIZING_FLEXIBLE_HEIGHT: usize = 1 << 4;

    pub const A11Y_NOTIFICATION_SCREEN_CHANGED: u32 = 1000;
    pub const A11Y_NOTIFICATION_LAYOUT_CHANGED: u32 = 1001;
    pub const A11Y_NOTIFICATION_ANNOUNCEMENT: u32 = 1008;
    pub const A11Y_NOTIFICATION_PAGE_SCROLLED: u32 = 1009;

    pub const TEXT_LAYOUT_DIRECTION_RIGHT: isize = 2;
    pub const TEXT_LAYOUT_DIRECTION_LEFT: isize = 3;
    pub const TEXT_LAYOUT_DIRECTION_UP: isize = 4;
    pub const TEXT_LAYOUT_DIRECTION_DOWN: isize = 5;

    pub const WRITING_DIRECTION_NATURAL: isize = -1;
    pub const WRITING_DIRECTION_LEFT_TO_RIGHT: isize = 0;
    pub const WRITING_DIRECTION_RIGHT_TO_LEFT: isize = 1;

    pub const NS_ORDERED_ASCENDING: isize = -1;
    pub const NS_ORDERED_SAME: isize = 0;
    pub const NS_ORDERED_DESCENDING: isize = 1;
}

/// CoreFoundation & CoreText constants matching Apple iOS headers.
pub mod core_text {
    pub const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    pub const CF_NUMBER_SINT32_TYPE: isize = 3;
    pub const CF_NUMBER_SINT64_TYPE: isize = 4;
    pub const CF_NUMBER_FLOAT64_TYPE: isize = 13;
    pub const CF_NUMBER_CGFLOAT_TYPE: isize = 16;

    pub const CT_FONT_TRAIT_ITALIC: u32 = 1 << 0;
    pub const CT_FONT_TRAIT_BOLD: u32 = 1 << 1;
    pub const CT_FONT_TRAIT_COLOR_GLYPHS: u32 = 1 << 13;
    pub const CT_FONT_ORIENTATION_DEFAULT: u32 = 0;
    pub const CT_FONT_UI_FONT_SYSTEM: u32 = 2;
}

/// CoreGraphics & ImageIO constants matching Apple iOS headers.
pub mod image_io {
    pub const CG_IMAGE_ALPHA_PREMULTIPLIED_LAST: u32 = 1;
    pub const CG_IMAGE_ALPHA_ONLY: u32 = 7;
    pub const CG_BITMAP_BYTE_ORDER_32_BIG: u32 = 4 << 12;
    pub const CG_BLEND_MODE_COPY: i32 = 17;
    pub const CG_INTERPOLATION_HIGH: i32 = 3;
    pub const CG_IMAGE_STATUS_COMPLETE: i32 = 0;
}

#[cfg(test)]
mod tests {
    use core::mem::{align_of, size_of};

    use super::*;

    #[test]
    fn apple_arm64_abi_struct_sizes_and_alignments() {
        assert_eq!(size_of::<CGFloat>(), 8);
        assert_eq!(size_of::<CGPoint>(), 16);
        assert_eq!(size_of::<CGSize>(), 16);
        assert_eq!(size_of::<CGRect>(), 32);
        assert_eq!(size_of::<UIEdgeInsets>(), 32);
        assert_eq!(size_of::<MTLClearColor>(), 32);
        assert_eq!(size_of::<MTLScissorRect>(), 32);
        assert_eq!(size_of::<MTLViewport>(), 48);
        assert_eq!(size_of::<MTLOrigin>(), 24);
        assert_eq!(size_of::<MTLSize>(), 24);
        assert_eq!(size_of::<MTLRegion>(), 48);
        assert_eq!(size_of::<CFRange>(), 16);
        assert_eq!(size_of::<NSRange>(), 16);
        assert_eq!(size_of::<CGAffineTransform>(), 48);

        assert_eq!(align_of::<CGRect>(), 8);
        assert_eq!(align_of::<MTLRegion>(), 8);
        assert_eq!(align_of::<CGAffineTransform>(), 8);

        let r = MTLRegion::make_2d(4, 8, 64, 32);
        assert_eq!(r.origin, MTLOrigin { x: 4, y: 8, z: 0 });
        assert_eq!(
            r.size,
            MTLSize {
                width: 64,
                height: 32,
                depth: 1
            }
        );
        assert_eq!(CGAffineTransform::default(), CGAffineTransform::IDENTITY);
    }
}

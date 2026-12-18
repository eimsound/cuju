//! Pure-Rust C ABI structs and Apple OS constants for macOS ARM64 & x86_64.
//!
//! Compiled unconditionally on all targets so host unit tests verify struct layouts, sizes,
//! alignments, and enum bit values against Apple's headers without requiring Xcode.

use core::ffi::c_void;

/// `CGFloat`: 64-bit IEEE float on 64-bit Apple targets, 32-bit on 32-bit targets.
#[cfg(target_pointer_width = "64")]
pub type CGFloat = f64;
#[cfg(target_pointer_width = "32")]
pub type CGFloat = f32;

/// Opaque Objective-C object pointer (`id`).
pub type Id = *mut c_void;
/// Opaque Objective-C selector (`SEL`).
pub type Sel = *mut c_void;
/// Opaque Objective-C class (`Class`).
pub type Class = *mut c_void;
/// Objective-C `BOOL` (`signed char` / `bool` — 1 byte on both ARM64 and x86_64 macOS).
pub type ObjcBool = i8;
/// `NSInteger` (`long` on LP64 macOS).
pub type NSInteger = isize;
/// `NSUInteger` (`unsigned long` on LP64 macOS).
pub type NSUInteger = usize;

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

/// CoreGraphics 2D extent (`CGSize`).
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

/// CoreGraphics rectangle (`CGRect` / `NSRect`).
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
            origin: CGPoint { x, y },
            size: CGSize { width, height },
        }
    }
}

/// CoreGraphics 2D affine transform (`CGAffineTransform`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CGAffineTransform {
    pub a: CGFloat,
    pub b: CGFloat,
    pub c: CGFloat,
    pub d: CGFloat,
    pub tx: CGFloat,
    pub ty: CGFloat,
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

/// CoreFoundation integer range (`CFRange`).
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

/// Foundation unsigned range (`NSRange`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NSRange {
    pub location: NSUInteger,
    pub length: NSUInteger,
}

impl NSRange {
    pub const NOT_FOUND: NSUInteger = NSUInteger::MAX;

    pub const fn new(location: NSUInteger, length: NSUInteger) -> Self {
        Self { location, length }
    }

    pub const fn not_found() -> Self {
        Self {
            location: Self::NOT_FOUND,
            length: 0,
        }
    }
}

/// AppKit edge insets (`NSEdgeInsets`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NSEdgeInsets {
    pub top: CGFloat,
    pub left: CGFloat,
    pub bottom: CGFloat,
    pub right: CGFloat,
}

/// Metal clear color (`MTLClearColor`).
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

    pub fn from_rgba_f32(rgba: [f32; 4]) -> Self {
        Self {
            red: f64::from(rgba[0]),
            green: f64::from(rgba[1]),
            blue: f64::from(rgba[2]),
            alpha: f64::from(rgba[3]),
        }
    }
}

/// Metal scissor rectangle (`MTLScissorRect`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MTLScissorRect {
    pub x: NSUInteger,
    pub y: NSUInteger,
    pub width: NSUInteger,
    pub height: NSUInteger,
}

/// Metal 3D origin (`MTLOrigin`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MTLOrigin {
    pub x: NSUInteger,
    pub y: NSUInteger,
    pub z: NSUInteger,
}

/// Metal 3D size (`MTLSize`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MTLSize {
    pub width: NSUInteger,
    pub height: NSUInteger,
    pub depth: NSUInteger,
}

/// Metal 3D texture region (`MTLRegion`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MTLRegion {
    pub origin: MTLOrigin,
    pub size: MTLSize,
}

impl MTLRegion {
    pub const fn make_2d(
        x: NSUInteger,
        y: NSUInteger,
        width: NSUInteger,
        height: NSUInteger,
    ) -> Self {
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

/// Metal API enumeration constants matching `<Metal/Metal.h>`.
pub mod mtl {
    use super::NSUInteger;

    pub const PIXEL_FORMAT_R8_UNORM: NSUInteger = 10;
    pub const PIXEL_FORMAT_RGBA8_UNORM: NSUInteger = 70;
    pub const PIXEL_FORMAT_BGRA8_UNORM: NSUInteger = 80;
    pub const PIXEL_FORMAT_STENCIL8: NSUInteger = 253;

    pub const TEXTURE_TYPE_2D: NSUInteger = 2;
    pub const TEXTURE_TYPE_2D_ARRAY: NSUInteger = 3;
    pub const TEXTURE_TYPE_2D_MULTISAMPLE: NSUInteger = 4;

    pub const BLEND_FACTOR_ZERO: NSUInteger = 0;
    pub const BLEND_FACTOR_ONE: NSUInteger = 1;
    pub const BLEND_FACTOR_ONE_MINUS_SOURCE_COLOR: NSUInteger = 3;
    pub const BLEND_FACTOR_ONE_MINUS_SOURCE_ALPHA: NSUInteger = 5;

    pub const BLEND_OPERATION_ADD: NSUInteger = 0;

    pub const COLOR_WRITE_MASK_NONE: NSUInteger = 0;
    pub const COLOR_WRITE_MASK_ALL: NSUInteger = 0xF;

    pub const COMPARE_FUNCTION_NOT_EQUAL: NSUInteger = 5;
    pub const COMPARE_FUNCTION_ALWAYS: NSUInteger = 7;

    pub const STENCIL_OPERATION_KEEP: NSUInteger = 0;
    pub const STENCIL_OPERATION_ZERO: NSUInteger = 1;
    pub const STENCIL_OPERATION_INVERT: NSUInteger = 5;
    pub const STENCIL_OPERATION_INCREMENT_WRAP: NSUInteger = 6;
    pub const STENCIL_OPERATION_DECREMENT_WRAP: NSUInteger = 7;

    pub const PRIMITIVE_TYPE_TRIANGLE: NSUInteger = 3;
    pub const PRIMITIVE_TYPE_TRIANGLE_STRIP: NSUInteger = 4;

    pub const LOAD_ACTION_DONT_CARE: NSUInteger = 0;
    pub const LOAD_ACTION_LOAD: NSUInteger = 1;
    pub const LOAD_ACTION_CLEAR: NSUInteger = 2;

    pub const STORE_ACTION_DONT_CARE: NSUInteger = 0;
    pub const STORE_ACTION_STORE: NSUInteger = 1;
    pub const STORE_ACTION_MULTISAMPLE_RESOLVE: NSUInteger = 2;

    pub const STORAGE_MODE_SHARED: NSUInteger = 0;
    pub const STORAGE_MODE_PRIVATE: NSUInteger = 2;

    pub const RESOURCE_STORAGE_MODE_SHARED: NSUInteger = STORAGE_MODE_SHARED << 4;
    pub const RESOURCE_SHARED_WRITE_COMBINED: NSUInteger = (STORAGE_MODE_SHARED << 4) | 1;

    pub const TEXTURE_USAGE_SHADER_READ: NSUInteger = 1;
    pub const TEXTURE_USAGE_RENDER_TARGET: NSUInteger = 4;

    pub const SAMPLER_MIN_MAG_FILTER_LINEAR: NSUInteger = 1;
    pub const SAMPLER_MIP_FILTER_LINEAR: NSUInteger = 2;
    pub const SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE: NSUInteger = 0;

    pub const VERTEX_FORMAT_FLOAT2: NSUInteger = 29;
    pub const VERTEX_STEP_FUNCTION_PER_VERTEX: NSUInteger = 1;

    pub const COMMAND_BUFFER_STATUS_COMPLETED: NSUInteger = 4;
    pub const COMMAND_BUFFER_STATUS_ERROR: NSUInteger = 5;
}

/// AppKit & QuartzCore enumeration constants matching `<AppKit/AppKit.h>` and `<QuartzCore/QuartzCore.h>`.
pub mod appkit {
    use super::{NSInteger, NSUInteger};

    // NSWindowStyleMask
    pub const STYLE_MASK_BORDERLESS: NSUInteger = 0;
    pub const STYLE_MASK_TITLED: NSUInteger = 1 << 0;
    pub const STYLE_MASK_CLOSABLE: NSUInteger = 1 << 1;
    pub const STYLE_MASK_MINIATURIZABLE: NSUInteger = 1 << 2;
    pub const STYLE_MASK_RESIZABLE: NSUInteger = 1 << 3;
    pub const STYLE_MASK_NONACTIVATING_PANEL: NSUInteger = 1 << 7;
    pub const STYLE_MASK_FULL_SCREEN: NSUInteger = 1 << 14;
    pub const STYLE_MASK_FULL_SIZE_CONTENT_VIEW: NSUInteger = 1 << 15;

    // NSBackingStoreType
    pub const BACKING_STORE_BUFFERED: NSUInteger = 2;

    // NSApplicationActivationPolicy
    pub const ACTIVATION_POLICY_REGULAR: NSInteger = 0;

    // NSWindowButton
    pub const WINDOW_BUTTON_CLOSE: NSUInteger = 0;
    pub const WINDOW_BUTTON_MINIATURIZE: NSUInteger = 1;
    pub const WINDOW_BUTTON_ZOOM: NSUInteger = 2;

    // NSWindowTitleVisibility
    pub const WINDOW_TITLE_VISIBLE: NSInteger = 0;
    pub const WINDOW_TITLE_HIDDEN: NSInteger = 1;

    // NSWindowOrderingMode
    pub const WINDOW_ABOVE: NSInteger = 1;

    // NSWindowLevel
    pub const NORMAL_WINDOW_LEVEL: NSInteger = 0;
    pub const FLOATING_WINDOW_LEVEL: NSInteger = 3;

    // NSUserInterfaceLayoutDirection
    pub const LAYOUT_DIRECTION_LEFT_TO_RIGHT: NSInteger = 0;
    pub const LAYOUT_DIRECTION_RIGHT_TO_LEFT: NSInteger = 1;

    // NSTrackingAreaOptions
    pub const TRACKING_MOUSE_ENTERED_AND_EXITED: NSUInteger = 0x01;
    pub const TRACKING_MOUSE_MOVED: NSUInteger = 0x02;
    pub const TRACKING_ACTIVE_ALWAYS: NSUInteger = 0x80;
    pub const TRACKING_IN_VISIBLE_RECT: NSUInteger = 0x200;

    // NSViewAutoresizing
    pub const AUTORESIZING_WIDTH_SIZABLE: NSUInteger = 1 << 1;
    pub const AUTORESIZING_MIN_Y_MARGIN: NSUInteger = 1 << 3;
    pub const AUTORESIZING_HEIGHT_SIZABLE: NSUInteger = 1 << 4;

    // NSVisualEffectMaterial
    pub const VISUAL_EFFECT_MATERIAL_TITLEBAR: NSInteger = 3;
    pub const VISUAL_EFFECT_MATERIAL_MENU: NSInteger = 5;
    pub const VISUAL_EFFECT_MATERIAL_POPOVER: NSInteger = 6;
    pub const VISUAL_EFFECT_MATERIAL_SIDEBAR: NSInteger = 7;
    pub const VISUAL_EFFECT_MATERIAL_HUD_WINDOW: NSInteger = 13;
    pub const VISUAL_EFFECT_MATERIAL_UNDER_WINDOW_BACKGROUND: NSInteger = 21;
    pub const VISUAL_EFFECT_MATERIAL_UNDER_PAGE_BACKGROUND: NSInteger = 22;

    // NSVisualEffectBlendingMode
    pub const VISUAL_EFFECT_BLENDING_BEHIND_WINDOW: NSInteger = 0;
    pub const VISUAL_EFFECT_BLENDING_WITHIN_WINDOW: NSInteger = 1;

    // NSVisualEffectState
    pub const VISUAL_EFFECT_STATE_FOLLOWS_WINDOW_ACTIVE: NSInteger = 0;
    pub const VISUAL_EFFECT_STATE_ACTIVE: NSInteger = 1;

    // NSGlassEffectViewStyle (macOS 26+)
    pub const GLASS_EFFECT_STYLE_REGULAR: NSInteger = 0;
    pub const GLASS_EFFECT_STYLE_CLEAR: NSInteger = 1;

    // CACornerMask (bottom-up coordinates in CALayer)
    pub const CA_LAYER_MIN_X_MIN_Y_CORNER: NSUInteger = 1 << 0;
    pub const CA_LAYER_MAX_X_MIN_Y_CORNER: NSUInteger = 1 << 1;
    pub const CA_LAYER_MIN_X_MAX_Y_CORNER: NSUInteger = 1 << 2;
    pub const CA_LAYER_MAX_X_MAX_Y_CORNER: NSUInteger = 1 << 3;

    // NSEventModifierFlags
    pub const MOD_FLAG_CAPS_LOCK: NSUInteger = 1 << 16;
    pub const MOD_FLAG_SHIFT: NSUInteger = 1 << 17;
    pub const MOD_FLAG_CONTROL: NSUInteger = 1 << 18;
    pub const MOD_FLAG_OPTION: NSUInteger = 1 << 19;
    pub const MOD_FLAG_COMMAND: NSUInteger = 1 << 20;
    pub const MOD_FLAG_NUMERIC_PAD: NSUInteger = 1 << 21;
    pub const MOD_FLAG_FUNCTION: NSUInteger = 1 << 23;

    // IOKit device-dependent modifier bits (NX_DEVICE*KEYMASK)
    pub const DEVICE_LEFT_CONTROL: NSUInteger = 0x0001;
    pub const DEVICE_LEFT_SHIFT: NSUInteger = 0x0002;
    pub const DEVICE_RIGHT_SHIFT: NSUInteger = 0x0004;
    pub const DEVICE_LEFT_COMMAND: NSUInteger = 0x0008;
    pub const DEVICE_RIGHT_COMMAND: NSUInteger = 0x0010;
    pub const DEVICE_LEFT_OPTION: NSUInteger = 0x0020;
    pub const DEVICE_RIGHT_OPTION: NSUInteger = 0x0040;
    pub const DEVICE_RIGHT_CONTROL: NSUInteger = 0x2000;

    // NSCursor macOS 15 frame resize constants
    pub const FRAME_RESIZE_TOP: NSUInteger = 1 << 0;
    pub const FRAME_RESIZE_LEFT: NSUInteger = 1 << 1;
    pub const FRAME_RESIZE_BOTTOM: NSUInteger = 1 << 2;
    pub const FRAME_RESIZE_RIGHT: NSUInteger = 1 << 3;
    pub const FRAME_RESIZE_DIRECTIONS_ALL: NSUInteger = 0x3;

    // NSDragOperation
    pub const DRAG_OPERATION_NONE: NSUInteger = 0;
    pub const DRAG_OPERATION_COPY: NSUInteger = 1;

    // NSEventType
    pub const EVENT_TYPE_APPLICATION_DEFINED: NSUInteger = 15;
}

/// CoreFoundation, CoreGraphics, CoreText, and ImageIO constants.
pub mod core_frameworks {
    // CFStringEncoding
    pub const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    // CFNumberType
    pub const CF_NUMBER_SINT32_TYPE: isize = 3;
    pub const CF_NUMBER_FLOAT64_TYPE: isize = 6;

    // CGBitmapInfo / CGImageAlphaInfo
    pub const CG_IMAGE_ALPHA_PREMULTIPLIED_LAST: u32 = 1;
    pub const CG_IMAGE_ALPHA_ONLY: u32 = 7;
    pub const CG_BITMAP_BYTE_ORDER_32_BIG: u32 = 4 << 12;
    pub const CG_BITMAP_RGBA8_PREMUL: u32 =
        CG_IMAGE_ALPHA_PREMULTIPLIED_LAST | CG_BITMAP_BYTE_ORDER_32_BIG;

    // CTFontOrientation / CTFontSymbolicTraits
    pub const CT_FONT_ORIENTATION_HORIZONTAL: u32 = 1;
    pub const CT_FONT_TRAIT_ITALIC: u32 = 1 << 0;
    pub const CT_FONT_TRAIT_BOLD: u32 = 1 << 1;
    pub const CT_FONT_TRAIT_COLOR_GLYPHS: u32 = 1 << 13;

    // CTFontUIFontType
    pub const CT_FONT_UI_SYSTEM: u32 = 2;

    // CGImageSourceStatus
    pub const CG_IMAGE_STATUS_COMPLETE: i32 = 0;
}

// Compile-time ABI layout verification on 64-bit targets (Apple ARM64 & x86_64).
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

    assert!(size_of::<CGAffineTransform>() == 48);
    assert!(align_of::<CGAffineTransform>() == 8);

    assert!(size_of::<CFRange>() == 16);
    assert!(align_of::<CFRange>() == 8);
    assert!(size_of::<NSRange>() == 16);
    assert!(align_of::<NSRange>() == 8);

    assert!(size_of::<NSEdgeInsets>() == 32);
    assert!(align_of::<NSEdgeInsets>() == 8);
    assert!(offset_of!(NSEdgeInsets, top) == 0);
    assert!(offset_of!(NSEdgeInsets, left) == 8);
    assert!(offset_of!(NSEdgeInsets, bottom) == 16);
    assert!(offset_of!(NSEdgeInsets, right) == 24);

    assert!(size_of::<MTLClearColor>() == 32);
    assert!(align_of::<MTLClearColor>() == 8);

    assert!(size_of::<MTLScissorRect>() == 32);
    assert!(align_of::<MTLScissorRect>() == 8);

    assert!(size_of::<MTLOrigin>() == 24);
    assert!(align_of::<MTLOrigin>() == 8);

    assert!(size_of::<MTLSize>() == 24);
    assert!(align_of::<MTLSize>() == 8);

    assert!(size_of::<MTLRegion>() == 48);
    assert!(align_of::<MTLRegion>() == 8);
    assert!(offset_of!(MTLRegion, origin) == 0);
    assert!(offset_of!(MTLRegion, size) == 24);
};

#[cfg(test)]
mod tests {
    use core::mem::{align_of, size_of};

    use super::*;

    #[test]
    fn apple_64bit_abi_struct_sizes_and_alignments() {
        assert_eq!(size_of::<CGPoint>(), 16);
        assert_eq!(align_of::<CGPoint>(), 8);
        assert_eq!(size_of::<CGSize>(), 16);
        assert_eq!(align_of::<CGSize>(), 8);
        assert_eq!(size_of::<CGRect>(), 32);
        assert_eq!(align_of::<CGRect>(), 8);
        assert_eq!(size_of::<CGAffineTransform>(), 48);
        assert_eq!(size_of::<CFRange>(), 16);
        assert_eq!(size_of::<NSRange>(), 16);
        assert_eq!(size_of::<NSEdgeInsets>(), 32);
        assert_eq!(size_of::<MTLClearColor>(), 32);
        assert_eq!(size_of::<MTLScissorRect>(), 32);
        assert_eq!(size_of::<MTLOrigin>(), 24);
        assert_eq!(size_of::<MTLSize>(), 24);
        assert_eq!(size_of::<MTLRegion>(), 48);
    }

    #[test]
    fn metal_region_and_clear_color_helpers() {
        let region = MTLRegion::make_2d(4, 8, 64, 32);
        assert_eq!(region.origin, MTLOrigin { x: 4, y: 8, z: 0 });
        assert_eq!(
            region.size,
            MTLSize {
                width: 64,
                height: 32,
                depth: 1
            }
        );

        let clear = MTLClearColor::from_rgba_f32([0.25, 0.5, 0.75, 1.0]);
        assert!((clear.red - 0.25).abs() < 1e-6);
        assert!((clear.green - 0.5).abs() < 1e-6);
        assert!((clear.blue - 0.75).abs() < 1e-6);
        assert!((clear.alpha - 1.0).abs() < 1e-6);
    }
}

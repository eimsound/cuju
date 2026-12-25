//! Pure-Rust C ABI structs and Apple Metal / CoreGraphics / Foundation constants shared by
//! `cuju-macos` and `cuju-ios`.
//!
//! Compiled unconditionally on all targets so host unit tests validate struct sizes, alignments,
//! and field offsets against Apple's 64-bit ARM64 & x86_64 headers without requiring Xcode.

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
/// Opaque Objective-C method implementation pointer (`IMP`).
pub type Imp = *const c_void;
/// Opaque Objective-C protocol pointer (`Protocol *`).
pub type Protocol = *mut c_void;
/// Objective-C `BOOL` (`signed char` / 1-byte boolean on both ARM64 and x86_64 Apple ABIs).
pub type ObjcBool = i8;
/// `NSInteger` (`long` on LP64 Apple targets).
pub type NSInteger = isize;
/// `NSUInteger` (`unsigned long` on LP64 Apple targets).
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

/// CoreFoundation signed integer range (`CFRange`).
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

/// Foundation unsigned integer range (`NSRange`).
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
    pub x: NSUInteger,
    pub y: NSUInteger,
    pub z: NSUInteger,
}

/// Metal 3D extent (`MTLSize`).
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

    pub const STENCIL_OP_KEEP: NSUInteger = STENCIL_OPERATION_KEEP;
    pub const STENCIL_OP_ZERO: NSUInteger = STENCIL_OPERATION_ZERO;
    pub const STENCIL_OP_INVERT: NSUInteger = STENCIL_OPERATION_INVERT;
    pub const STENCIL_OP_INCREMENT_WRAP: NSUInteger = STENCIL_OPERATION_INCREMENT_WRAP;
    pub const STENCIL_OP_DECREMENT_WRAP: NSUInteger = STENCIL_OPERATION_DECREMENT_WRAP;

    pub const PRIMITIVE_TYPE_TRIANGLE: NSUInteger = 3;
    pub const PRIMITIVE_TYPE_TRIANGLE_STRIP: NSUInteger = 4;

    pub const CULL_MODE_NONE: NSUInteger = 0;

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

    pub const LANGUAGE_VERSION_2_3: NSUInteger = (2 << 16) | 3;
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
    assert!(offset_of!(CGAffineTransform, tx) == 32);
    assert!(offset_of!(CGAffineTransform, ty) == 40);

    assert!(size_of::<CFRange>() == 16);
    assert!(align_of::<CFRange>() == 8);
    assert!(size_of::<NSRange>() == 16);
    assert!(align_of::<NSRange>() == 8);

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
        assert_eq!(align_of::<CGAffineTransform>(), 8);
        assert_eq!(size_of::<CFRange>(), 16);
        assert_eq!(size_of::<NSRange>(), 16);
        assert_eq!(size_of::<MTLClearColor>(), 32);
        assert_eq!(size_of::<MTLScissorRect>(), 32);
        assert_eq!(size_of::<MTLViewport>(), 48);
        assert_eq!(size_of::<MTLOrigin>(), 24);
        assert_eq!(size_of::<MTLSize>(), 24);
        assert_eq!(size_of::<MTLRegion>(), 48);
        assert_eq!(CGAffineTransform::default(), CGAffineTransform::IDENTITY);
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

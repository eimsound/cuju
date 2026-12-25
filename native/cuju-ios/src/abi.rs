//! Pure-Rust Apple ARM64 iOS C ABI structs and UIKit / CoreText / ImageIO constants.
//!
//! Shared CoreGraphics / Foundation / Metal ABI definitions are re-exported from
//! [`cuju_metal::abi`]; UIKit-specific types and constants live here.

pub use cuju_metal::abi::*;

/// UIKit edge insets (`UIEdgeInsets`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UIEdgeInsets {
    pub top: CGFloat,
    pub left: CGFloat,
    pub bottom: CGFloat,
    pub right: CGFloat,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    use core::mem::{align_of, offset_of, size_of};

    assert!(size_of::<UIEdgeInsets>() == 32);
    assert!(align_of::<UIEdgeInsets>() == 8);
    assert!(offset_of!(UIEdgeInsets, top) == 0);
    assert!(offset_of!(UIEdgeInsets, left) == 8);
    assert!(offset_of!(UIEdgeInsets, bottom) == 16);
    assert!(offset_of!(UIEdgeInsets, right) == 24);
};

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
    fn uikit_edge_insets_layout() {
        assert_eq!(size_of::<UIEdgeInsets>(), 32);
        assert_eq!(align_of::<UIEdgeInsets>(), 8);
    }
}

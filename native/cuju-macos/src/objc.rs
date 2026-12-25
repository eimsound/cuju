//! macOS Objective-C runtime bridge re-exporting [`cuju_metal::objc`] plus AppKit-only helpers.

#![allow(dead_code, clippy::missing_safety_doc)]

use core::ffi::{CStr, c_void};
use core::mem::transmute;

pub use cuju_metal::objc::{
    AutoreleasePool, NIL, NO, NS_UTF8_STRING_ENCODING, OBJC_ASSOCIATION_ASSIGN, ObjectPtr,
    ObjcSuper, YES, class_addIvar, class_addMethod, class_addProtocol, class_getInstanceVariable,
    get_class, get_ivar_ptr, get_ivar_usize, get_protocol, ivar_getOffset, msg_bool, msg_bool_1,
    msg_bool_2, msg_f64, msg_id, msg_id_1, msg_id_2, msg_id_3, msg_id_4, msg_int,
    msg_metal_clear_color, msg_metal_copy_buffer_to_texture, msg_metal_copy_texture_to_buffer,
    msg_metal_draw_instanced, msg_metal_replace_region, msg_metal_replace_region_slice,
    msg_metal_scissor, msg_metal_viewport, msg_point, msg_point_2, msg_rect, msg_rect_1,
    msg_rect_2, msg_size, msg_u16, msg_uint, msg_void, msg_void_1, msg_void_2, msg_void_3,
    msg_void_4, nserror_description, nsstring_from_str, nsstring_len_utf16, nsstring_to_string,
    objc_allocateClassPair, objc_autoreleasePoolPop, objc_autoreleasePoolPush, objc_getClass,
    objc_getProtocol, objc_msgSend, objc_msgSendSuper, objc_registerClassPair, objc_release,
    objc_retain, object_getClass, release, responds_to_selector, retain, sel, sel_registerName,
    set_ivar_ptr, set_ivar_usize,
};

#[cfg(target_arch = "x86_64")]
pub use cuju_metal::objc::objc_msgSend_stret;

use crate::abi::{CGFloat, CGPoint, Class, Id, NSInteger, NSRange, NSUInteger, Sel};

/// macOS `ClassBuilder` wrapper preserving `(superclass_name, class_name)` argument order.
pub struct ClassBuilder(cuju_metal::objc::ClassBuilder);

impl ClassBuilder {
    pub fn new(superclass_name: &CStr, class_name: &CStr) -> Option<Self> {
        cuju_metal::objc::ClassBuilder::allocate(superclass_name, class_name).map(Self)
    }

    pub fn add_ivar_ptr(&mut self, name: &CStr) {
        let _ = self.0.add_ivar_ptr(name);
    }

    pub unsafe fn add_method(
        &mut self,
        selector: Sel,
        implementation: *const c_void,
        types: &CStr,
    ) {
        let _ = unsafe { self.0.add_method(selector, implementation, types) };
    }

    pub fn register(self) -> Class {
        self.0.register()
    }
}

/// Dispatches `+[NSEvent otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:]`.
#[inline]
#[allow(clippy::too_many_arguments)]
pub unsafe fn msg_ns_event_other(
    class: Id,
    selector: Sel,
    event_type: NSUInteger,
    location: CGPoint,
    modifier_flags: NSUInteger,
    timestamp: f64,
    window_number: NSInteger,
    context: Id,
    subtype: i16,
    data1: NSInteger,
    data2: NSInteger,
) -> Id {
    let send: unsafe extern "C" fn(
        Id,
        Sel,
        NSUInteger,
        CGPoint,
        NSUInteger,
        f64,
        NSInteger,
        Id,
        i16,
        NSInteger,
        NSInteger,
    ) -> Id = unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe {
        send(
            class,
            selector,
            event_type,
            location,
            modifier_flags,
            timestamp,
            window_number,
            context,
            subtype,
            data1,
            data2,
        )
    }
}

/// Creates an autoreleased `NSColor` in sRGB space.
pub unsafe fn nscolor_srgb(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) -> Id {
    let class = get_class(c"NSColor");
    if class.is_null() {
        return NIL;
    }
    unsafe {
        msg_id_4(
            class,
            sel(c"colorWithSRGBRed:green:blue:alpha:"),
            red,
            green,
            blue,
            alpha,
        )
    }
}

/// Returns an empty `NSRange` (`{0, 0}`).
pub const fn empty_ns_range() -> NSRange {
    NSRange::new(0, 0)
}

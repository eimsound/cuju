//! Typed `objc_msgSend` / `objc_msgSend_stret` dispatch trampolines across Apple ARM64 & x86_64.
//!
//! On Apple ARM64 (`aarch64`), `objc_msgSend` handles all struct and floating-point returns
//! directly. On `x86_64`, large struct returns (>16 bytes, such as `CGRect`) dispatch via
//! `objc_msgSend_stret`.

use core::ffi::c_void;
use core::mem::transmute;

use crate::abi::{
    CGPoint, CGRect, CGSize, Id, MTLClearColor, MTLOrigin, MTLRegion, MTLScissorRect, MTLSize,
    MTLViewport, NSInteger, NSUInteger, ObjcBool, Sel,
};
use crate::objc::objc_msgSend;
#[cfg(target_arch = "x86_64")]
use crate::objc::objc_msgSend_stret;

#[inline]
pub unsafe fn msg_id(object: Id, selector: Sel) -> Id {
    let send: unsafe extern "C" fn(Id, Sel) -> Id =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector) }
}

#[inline]
pub unsafe fn msg_id_1<A>(object: Id, selector: Sel, first: A) -> Id {
    let send: unsafe extern "C" fn(Id, Sel, A) -> Id =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first) }
}

#[inline]
pub unsafe fn msg_id_2<A, B>(object: Id, selector: Sel, first: A, second: B) -> Id {
    let send: unsafe extern "C" fn(Id, Sel, A, B) -> Id =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first, second) }
}

#[inline]
pub unsafe fn msg_id_3<A, B, C>(object: Id, selector: Sel, first: A, second: B, third: C) -> Id {
    let send: unsafe extern "C" fn(Id, Sel, A, B, C) -> Id =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first, second, third) }
}

#[inline]
pub unsafe fn msg_id_4<A, B, C, D>(
    object: Id,
    selector: Sel,
    first: A,
    second: B,
    third: C,
    fourth: D,
) -> Id {
    let send: unsafe extern "C" fn(Id, Sel, A, B, C, D) -> Id =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first, second, third, fourth) }
}

#[inline]
pub unsafe fn msg_void(object: Id, selector: Sel) {
    let send: unsafe extern "C" fn(Id, Sel) = unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector) }
}

#[inline]
pub unsafe fn msg_void_1<A>(object: Id, selector: Sel, first: A) {
    let send: unsafe extern "C" fn(Id, Sel, A) =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first) }
}

#[inline]
pub unsafe fn msg_void_2<A, B>(object: Id, selector: Sel, first: A, second: B) {
    let send: unsafe extern "C" fn(Id, Sel, A, B) =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first, second) }
}

#[inline]
pub unsafe fn msg_void_3<A, B, C>(object: Id, selector: Sel, first: A, second: B, third: C) {
    let send: unsafe extern "C" fn(Id, Sel, A, B, C) =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first, second, third) }
}

#[inline]
pub unsafe fn msg_void_4<A, B, C, D>(
    object: Id,
    selector: Sel,
    first: A,
    second: B,
    third: C,
    fourth: D,
) {
    let send: unsafe extern "C" fn(Id, Sel, A, B, C, D) =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first, second, third, fourth) }
}

#[inline]
pub unsafe fn msg_bool(object: Id, selector: Sel) -> bool {
    let send: unsafe extern "C" fn(Id, Sel) -> ObjcBool =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector) != 0 }
}

#[inline]
pub unsafe fn msg_bool_1<A>(object: Id, selector: Sel, first: A) -> bool {
    let send: unsafe extern "C" fn(Id, Sel, A) -> ObjcBool =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first) != 0 }
}

#[inline]
pub unsafe fn msg_bool_2<A, B>(object: Id, selector: Sel, first: A, second: B) -> bool {
    let send: unsafe extern "C" fn(Id, Sel, A, B) -> ObjcBool =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first, second) != 0 }
}

#[inline]
pub unsafe fn msg_int(object: Id, selector: Sel) -> NSInteger {
    let send: unsafe extern "C" fn(Id, Sel) -> NSInteger =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector) }
}

#[inline]
pub unsafe fn msg_uint(object: Id, selector: Sel) -> NSUInteger {
    let send: unsafe extern "C" fn(Id, Sel) -> NSUInteger =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector) }
}

#[inline]
pub unsafe fn msg_u16(object: Id, selector: Sel) -> u16 {
    let send: unsafe extern "C" fn(Id, Sel) -> u16 =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector) }
}

#[inline]
pub unsafe fn msg_f64(object: Id, selector: Sel) -> f64 {
    let send: unsafe extern "C" fn(Id, Sel) -> f64 =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector) }
}

#[inline]
pub unsafe fn msg_point(object: Id, selector: Sel) -> CGPoint {
    let send: unsafe extern "C" fn(Id, Sel) -> CGPoint =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector) }
}

#[inline]
pub unsafe fn msg_point_2<A, B>(object: Id, selector: Sel, first: A, second: B) -> CGPoint {
    let send: unsafe extern "C" fn(Id, Sel, A, B) -> CGPoint =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, first, second) }
}

#[inline]
pub unsafe fn msg_size(object: Id, selector: Sel) -> CGSize {
    let send: unsafe extern "C" fn(Id, Sel) -> CGSize =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector) }
}

#[inline]
pub unsafe fn msg_rect(object: Id, selector: Sel) -> CGRect {
    #[cfg(target_arch = "x86_64")]
    {
        let mut result = CGRect::ZERO;
        let send: unsafe extern "C" fn(*mut CGRect, Id, Sel) =
            unsafe { transmute(objc_msgSend_stret as *const c_void) };
        unsafe { send(&mut result, object, selector) };
        result
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let send: unsafe extern "C" fn(Id, Sel) -> CGRect =
            unsafe { transmute(objc_msgSend as *const c_void) };
        unsafe { send(object, selector) }
    }
}

#[inline]
pub unsafe fn msg_rect_1<A>(object: Id, selector: Sel, first: A) -> CGRect {
    #[cfg(target_arch = "x86_64")]
    {
        let mut result = CGRect::ZERO;
        let send: unsafe extern "C" fn(*mut CGRect, Id, Sel, A) =
            unsafe { transmute(objc_msgSend_stret as *const c_void) };
        unsafe { send(&mut result, object, selector, first) };
        result
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let send: unsafe extern "C" fn(Id, Sel, A) -> CGRect =
            unsafe { transmute(objc_msgSend as *const c_void) };
        unsafe { send(object, selector, first) }
    }
}

#[inline]
pub unsafe fn msg_rect_2<A, B>(object: Id, selector: Sel, first: A, second: B) -> CGRect {
    #[cfg(target_arch = "x86_64")]
    {
        let mut result = CGRect::ZERO;
        let send: unsafe extern "C" fn(*mut CGRect, Id, Sel, A, B) =
            unsafe { transmute(objc_msgSend_stret as *const c_void) };
        unsafe { send(&mut result, object, selector, first, second) };
        result
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let send: unsafe extern "C" fn(Id, Sel, A, B) -> CGRect =
            unsafe { transmute(objc_msgSend as *const c_void) };
        unsafe { send(object, selector, first, second) }
    }
}

// ---- Metal-specific multi-argument helpers ----

#[inline]
pub unsafe fn msg_metal_clear_color(object: Id, selector: Sel, color: MTLClearColor) {
    let send: unsafe extern "C" fn(Id, Sel, MTLClearColor) =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, color) }
}

#[inline]
pub unsafe fn msg_metal_scissor(object: Id, selector: Sel, scissor_rectangle: MTLScissorRect) {
    let send: unsafe extern "C" fn(Id, Sel, MTLScissorRect) =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, scissor_rectangle) }
}

#[inline]
pub unsafe fn msg_metal_viewport(object: Id, selector: Sel, viewport: MTLViewport) {
    let send: unsafe extern "C" fn(Id, Sel, MTLViewport) =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe { send(object, selector, viewport) }
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub unsafe fn msg_metal_draw_instanced(
    encoder: Id,
    selector: Sel,
    primitive_type: NSUInteger,
    vertex_start: NSUInteger,
    vertex_count: NSUInteger,
    instance_count: NSUInteger,
    base_instance: NSUInteger,
) {
    let send: unsafe extern "C" fn(
        Id,
        Sel,
        NSUInteger,
        NSUInteger,
        NSUInteger,
        NSUInteger,
        NSUInteger,
    ) = unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe {
        send(
            encoder,
            selector,
            primitive_type,
            vertex_start,
            vertex_count,
            instance_count,
            base_instance,
        );
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub unsafe fn msg_metal_copy_buffer_to_texture(
    encoder: Id,
    selector: Sel,
    source_buffer: Id,
    source_offset: NSUInteger,
    source_bytes_per_row: NSUInteger,
    source_bytes_per_image: NSUInteger,
    source_size: MTLSize,
    destination_texture: Id,
    destination_slice: NSUInteger,
    destination_level: NSUInteger,
    destination_origin: MTLOrigin,
) {
    let send: unsafe extern "C" fn(
        Id,
        Sel,
        Id,
        NSUInteger,
        NSUInteger,
        NSUInteger,
        MTLSize,
        Id,
        NSUInteger,
        NSUInteger,
        MTLOrigin,
    ) = unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe {
        send(
            encoder,
            selector,
            source_buffer,
            source_offset,
            source_bytes_per_row,
            source_bytes_per_image,
            source_size,
            destination_texture,
            destination_slice,
            destination_level,
            destination_origin,
        );
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub unsafe fn msg_metal_copy_texture_to_buffer(
    encoder: Id,
    selector: Sel,
    source_texture: Id,
    source_slice: NSUInteger,
    source_level: NSUInteger,
    source_origin: MTLOrigin,
    source_size: MTLSize,
    destination_buffer: Id,
    destination_offset: NSUInteger,
    destination_bytes_per_row: NSUInteger,
    destination_bytes_per_image: NSUInteger,
) {
    let send: unsafe extern "C" fn(
        Id,
        Sel,
        Id,
        NSUInteger,
        NSUInteger,
        MTLOrigin,
        MTLSize,
        Id,
        NSUInteger,
        NSUInteger,
        NSUInteger,
    ) = unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe {
        send(
            encoder,
            selector,
            source_texture,
            source_slice,
            source_level,
            source_origin,
            source_size,
            destination_buffer,
            destination_offset,
            destination_bytes_per_row,
            destination_bytes_per_image,
        );
    }
}

#[inline]
pub unsafe fn msg_metal_replace_region(
    texture: Id,
    selector: Sel,
    region: MTLRegion,
    mipmap_level: NSUInteger,
    bytes: *const c_void,
    bytes_per_row: NSUInteger,
) {
    let send: unsafe extern "C" fn(Id, Sel, MTLRegion, NSUInteger, *const c_void, NSUInteger) =
        unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe {
        send(
            texture,
            selector,
            region,
            mipmap_level,
            bytes,
            bytes_per_row,
        )
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub unsafe fn msg_metal_replace_region_slice(
    texture: Id,
    selector: Sel,
    region: MTLRegion,
    mipmap_level: NSUInteger,
    slice: NSUInteger,
    bytes: *const c_void,
    bytes_per_row: NSUInteger,
    bytes_per_image: NSUInteger,
) {
    let send: unsafe extern "C" fn(
        Id,
        Sel,
        MTLRegion,
        NSUInteger,
        NSUInteger,
        *const c_void,
        NSUInteger,
        NSUInteger,
    ) = unsafe { transmute(objc_msgSend as *const c_void) };
    unsafe {
        send(
            texture,
            selector,
            region,
            mipmap_level,
            slice,
            bytes,
            bytes_per_row,
            bytes_per_image,
        );
    }
}

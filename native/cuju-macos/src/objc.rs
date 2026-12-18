//! Pure-Rust Objective-C runtime (`libobjc`) FFI wrappers for macOS ARM64 & x86_64.
//!
//! Avoids external `objc2` crates by calling `objc_msgSend`, `objc_getClass`, `sel_registerName`,
//! `objc_allocateClassPair`, `class_addMethod`, `objc_registerClassPair`, and
//! `objc_autoreleasePoolPush`/`Pop` directly via `extern "C"`.
//!
//! ABI note: on Apple ARM64 (`aarch64`), `objc_msgSend` handles all struct and floating-point
//! returns directly (there is no `objc_msgSend_stret` or `objc_msgSend_fpret` on ARM64). On
//! x86_64, large struct returns (>16 bytes, such as `CGRect`) use `objc_msgSend_stret`, whereas
//! `f32`/`f64` returns live in `xmm0` and dispatch via standard `objc_msgSend` (`objc_msgSend_fpret`
//! is only for x87 `long double`).

#![allow(dead_code, clippy::missing_safety_doc)]

use core::ffi::{CStr, c_char, c_void};
use core::mem::transmute;
use core::ptr;

use crate::abi::{
    CGFloat, CGPoint, CGRect, CGSize, Class, Id, MTLClearColor, MTLOrigin, MTLRegion,
    MTLScissorRect, MTLSize, NSInteger, NSRange, NSUInteger, ObjcBool, Sel,
};

pub const NIL: Id = ptr::null_mut();
pub const YES: ObjcBool = 1;
pub const NO: ObjcBool = 0;

/// Association policy `OBJC_ASSOCIATION_ASSIGN` (0) for storing raw non-owning pointers.
pub const OBJC_ASSOCIATION_ASSIGN: NSUInteger = 0;

unsafe extern "C" {
    pub fn objc_getClass(name: *const c_char) -> Class;
    pub fn sel_registerName(name: *const c_char) -> Sel;
    pub fn objc_allocateClassPair(
        superclass: Class,
        name: *const c_char,
        extra_bytes: usize,
    ) -> Class;
    pub fn objc_registerClassPair(class: Class);
    pub fn class_addMethod(
        class: Class,
        name: Sel,
        implementation: *const c_void,
        types: *const c_char,
    ) -> ObjcBool;
    pub fn class_addIvar(
        class: Class,
        name: *const c_char,
        size: usize,
        alignment: u8,
        types: *const c_char,
    ) -> ObjcBool;
    pub fn class_getInstanceVariable(class: Class, name: *const c_char) -> *const c_void;
    pub fn ivar_getOffset(ivar: *const c_void) -> isize;
    pub fn object_getClass(object: Id) -> Class;
    pub fn objc_retain(object: Id) -> Id;
    pub fn objc_release(object: Id);
    pub fn objc_autoreleasePoolPush() -> *mut c_void;
    pub fn objc_autoreleasePoolPop(pool: *mut c_void);
    pub fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    pub fn objc_msgSend_stret();
}

/// RAII guard pushing and popping an Objective-C `@autoreleasepool`.
pub struct AutoreleasePool {
    token: *mut c_void,
}

impl AutoreleasePool {
    #[inline]
    pub fn new() -> Self {
        let token = unsafe { objc_autoreleasePoolPush() };
        Self { token }
    }
}

impl Default for AutoreleasePool {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AutoreleasePool {
    fn drop(&mut self) {
        if !self.token.is_null() {
            unsafe { objc_autoreleasePoolPop(self.token) };
            self.token = ptr::null_mut();
        }
    }
}

/// Owning RAII Objective-C object reference (`+1` retain count, released on `Drop`).
#[derive(Debug)]
pub struct ObjectPtr {
    raw: Id,
}

impl ObjectPtr {
    /// Takes ownership of an already-retained (`+1`) Objective-C object (e.g. `alloc`/`new`/`copy`).
    #[inline]
    pub unsafe fn from_owned(raw: Id) -> Option<Self> {
        if raw.is_null() {
            None
        } else {
            Some(Self { raw })
        }
    }

    /// Retains a borrowed or autoreleased Objective-C object (`+1`).
    #[inline]
    pub unsafe fn retain(raw: Id) -> Option<Self> {
        if raw.is_null() {
            None
        } else {
            let retained = unsafe { objc_retain(raw) };
            Some(Self { raw: retained })
        }
    }

    #[inline]
    pub fn as_ptr(&self) -> Id {
        self.raw
    }

    #[inline]
    pub fn into_raw(self) -> Id {
        let raw = self.raw;
        core::mem::forget(self);
        raw
    }
}

impl Clone for ObjectPtr {
    fn clone(&self) -> Self {
        let raw = unsafe { objc_retain(self.raw) };
        Self { raw }
    }
}

impl Drop for ObjectPtr {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { objc_release(self.raw) };
            self.raw = NIL;
        }
    }
}

/// Looks up an Objective-C class by NUL-terminated ASCII name (returns `NIL` if unavailable).
#[inline]
pub fn get_class(name: &CStr) -> Class {
    unsafe { objc_getClass(name.as_ptr()) }
}

/// Registers or looks up an Objective-C selector by NUL-terminated ASCII name.
#[inline]
pub fn sel(name: &CStr) -> Sel {
    unsafe { sel_registerName(name.as_ptr()) }
}

/// Retains `object` if non-null.
#[inline]
pub unsafe fn retain(object: Id) -> Id {
    if object.is_null() {
        NIL
    } else {
        unsafe { objc_retain(object) }
    }
}

/// Releases `object` if non-null.
#[inline]
pub unsafe fn release(object: Id) {
    if !object.is_null() {
        unsafe { objc_release(object) };
    }
}

/// Reads a pointer-sized instance variable (`ivar`) stored on a dynamically registered ObjC class.
#[inline]
pub unsafe fn get_ivar_ptr(object: Id, name: &CStr) -> *mut c_void {
    if object.is_null() {
        return ptr::null_mut();
    }
    let class = unsafe { object_getClass(object) };
    let ivar = unsafe { class_getInstanceVariable(class, name.as_ptr()) };
    if ivar.is_null() {
        return ptr::null_mut();
    }
    let offset = unsafe { ivar_getOffset(ivar) };
    let slot = unsafe { (object as *const u8).offset(offset) as *const *mut c_void };
    unsafe { *slot }
}

/// Writes a pointer-sized instance variable (`ivar`) stored on a dynamically registered ObjC class.
#[inline]
pub unsafe fn set_ivar_ptr(object: Id, name: &CStr, value: *mut c_void) {
    if object.is_null() {
        return;
    }
    let class = unsafe { object_getClass(object) };
    let ivar = unsafe { class_getInstanceVariable(class, name.as_ptr()) };
    if ivar.is_null() {
        return;
    }
    let offset = unsafe { ivar_getOffset(ivar) };
    let slot = unsafe { (object as *mut u8).offset(offset) as *mut *mut c_void };
    unsafe { *slot = value };
}

/// Helper for registering custom Objective-C subclasses (`CujuView`, `CujuWindowDelegate`, etc.).
pub struct ClassBuilder {
    class: Class,
}

impl ClassBuilder {
    pub fn new(superclass_name: &CStr, class_name: &CStr) -> Option<Self> {
        let existing = get_class(class_name);
        if !existing.is_null() {
            return None;
        }
        let superclass = get_class(superclass_name);
        if superclass.is_null() {
            return None;
        }
        let class = unsafe { objc_allocateClassPair(superclass, class_name.as_ptr(), 0) };
        if class.is_null() {
            None
        } else {
            Some(Self { class })
        }
    }

    pub fn add_ivar_ptr(&mut self, name: &CStr) {
        let align_log2 = core::mem::align_of::<*mut c_void>().trailing_zeros() as u8;
        unsafe {
            class_addIvar(
                self.class,
                name.as_ptr(),
                core::mem::size_of::<*mut c_void>(),
                align_log2,
                c"^v".as_ptr(),
            );
        }
    }

    pub unsafe fn add_method(
        &mut self,
        selector: Sel,
        implementation: *const c_void,
        types: &CStr,
    ) {
        unsafe {
            class_addMethod(self.class, selector, implementation, types.as_ptr());
        }
    }

    pub fn register(self) -> Class {
        unsafe { objc_registerClassPair(self.class) };
        self.class
    }
}

// ---- Typed `objc_msgSend` dispatch helpers ----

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

// Metal-specific multi-argument helpers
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

// ---- Foundation NSString & NSNumber helpers ----

/// Allocates an owned (`+1`) `NSString` from a UTF-8 Rust `&str`.
pub fn nsstring_from_str(text: &str) -> Option<ObjectPtr> {
    let class = get_class(c"NSString");
    if class.is_null() {
        return None;
    }
    unsafe {
        let allocated = msg_id(class, sel(c"alloc"));
        if allocated.is_null() {
            return None;
        }
        // NSUTF8StringEncoding = 4
        let object = msg_id_3(
            allocated,
            sel(c"initWithBytes:length:encoding:"),
            text.as_ptr() as *const c_void,
            text.len() as NSUInteger,
            4usize as NSUInteger,
        );
        ObjectPtr::from_owned(object)
    }
}

/// Converts a borrowed `NSString*` (or `NSAttributedString*` via `string`) into a Rust `String`.
pub unsafe fn nsstring_to_string(ns_string: Id) -> String {
    if ns_string.is_null() {
        return String::new();
    }
    let utf8_pointer = unsafe { msg_id(ns_string, sel(c"UTF8String")) as *const c_char };
    if utf8_pointer.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(utf8_pointer).to_string_lossy().into_owned() }
}

/// Helper to read `NSString` length in UTF-16 code units.
pub unsafe fn nsstring_len_utf16(ns_string: Id) -> usize {
    if ns_string.is_null() {
        0
    } else {
        unsafe { msg_uint(ns_string, sel(c"length")) }
    }
}

/// Helper to check whether `object` responds to `selector`.
pub unsafe fn responds_to_selector(object: Id, selector: Sel) -> bool {
    if object.is_null() {
        false
    } else {
        unsafe { msg_bool_1(object, sel(c"respondsToSelector:"), selector) }
    }
}

/// Helper to create an autoreleased `NSColor` in sRGB space.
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

/// Unused helper re-export so `NSRange` stays referenced cleanly in `objc.rs`.
pub const fn empty_ns_range() -> NSRange {
    NSRange::new(0, 0)
}

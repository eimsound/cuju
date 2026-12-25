//! Pure-Rust Objective-C runtime (`libobjc`) FFI bridge shared across Apple macOS (ARM64 & x86_64)
//! and iOS / iPadOS (ARM64 & Simulator).
//!
//! Calls `objc_msgSend`, `objc_msgSendSuper`, `objc_getClass`, `objc_getProtocol`,
//! `sel_registerName`, `objc_allocateClassPair`, `class_addMethod`, `class_addProtocol`,
//! `class_addIvar`, `objc_registerClassPair`, and `objc_autoreleasePoolPush`/`Pop` directly via
//! `extern "C"` without external `objc2` dependencies.

#![allow(dead_code, clippy::missing_safety_doc)]

mod msg;

use core::ffi::{CStr, c_char, c_void};
use core::mem::{align_of, size_of};
use core::ptr;

use crate::abi::{Class, Id, Imp, NSUInteger, ObjcBool, Protocol, Sel};

pub use msg::*;

/// Null Objective-C object (`nil`).
pub const NIL: Id = ptr::null_mut();
/// Objective-C `YES` (`1i8`).
pub const YES: ObjcBool = 1;
/// Objective-C `NO` (`0i8`).
pub const NO: ObjcBool = 0;
/// `NSUTF8StringEncoding`.
pub const NS_UTF8_STRING_ENCODING: NSUInteger = 4;
/// Association policy `OBJC_ASSOCIATION_ASSIGN` (0) for storing raw non-owning pointers.
pub const OBJC_ASSOCIATION_ASSIGN: NSUInteger = 0;

/// Objective-C `struct objc_super` descriptor passed to `objc_msgSendSuper`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ObjcSuper {
    pub receiver: Id,
    pub super_class: Class,
}

#[link(name = "objc")]
unsafe extern "C" {
    pub fn objc_getClass(name: *const c_char) -> Class;
    pub fn objc_getProtocol(name: *const c_char) -> Protocol;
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
        implementation: Imp,
        types: *const c_char,
    ) -> ObjcBool;
    pub fn class_addProtocol(class: Class, protocol: Protocol) -> ObjcBool;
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
    pub fn objc_msgSendSuper();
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

    /// Alias for [`Self::new`].
    #[inline]
    pub fn push() -> Self {
        Self::new()
    }
}

impl Default for AutoreleasePool {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AutoreleasePool {
    #[inline]
    fn drop(&mut self) {
        if !self.token.is_null() {
            unsafe { objc_autoreleasePoolPop(self.token) };
            self.token = ptr::null_mut();
        }
    }
}

/// Owning RAII Objective-C object reference (`+1` retain count, released on `Drop`).
#[derive(Debug, PartialEq, Eq)]
pub struct ObjectPtr {
    raw: Id,
}

impl ObjectPtr {
    /// Takes ownership of an already-retained (`+1`) Objective-C object (`alloc`, `new`, `copy`).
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
            if retained.is_null() {
                None
            } else {
                Some(Self { raw: retained })
            }
        }
    }

    /// Alias for [`Self::retain`].
    #[inline]
    pub unsafe fn from_retained(raw: Id) -> Option<Self> {
        unsafe { Self::retain(raw) }
    }

    #[inline]
    pub const fn as_ptr(&self) -> Id {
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
    #[inline]
    fn clone(&self) -> Self {
        let raw = unsafe { objc_retain(self.raw) };
        Self { raw }
    }
}

impl Drop for ObjectPtr {
    #[inline]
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

/// Looks up an Objective-C protocol by NUL-terminated ASCII name (returns null if unavailable).
#[inline]
pub fn get_protocol(name: &CStr) -> Protocol {
    unsafe { objc_getProtocol(name.as_ptr()) }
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
    if class.is_null() {
        return ptr::null_mut();
    }
    let ivar = unsafe { class_getInstanceVariable(class, name.as_ptr()) };
    if ivar.is_null() {
        return ptr::null_mut();
    }
    let offset = unsafe { ivar_getOffset(ivar) };
    let slot = unsafe { (object as *const u8).offset(offset) as *const *mut c_void };
    unsafe { ptr::read(slot) }
}

/// Writes a pointer-sized instance variable (`ivar`) stored on a dynamically registered ObjC class.
#[inline]
pub unsafe fn set_ivar_ptr(object: Id, name: &CStr, value: *mut c_void) {
    if object.is_null() {
        return;
    }
    let class = unsafe { object_getClass(object) };
    if class.is_null() {
        return;
    }
    let ivar = unsafe { class_getInstanceVariable(class, name.as_ptr()) };
    if ivar.is_null() {
        return;
    }
    let offset = unsafe { ivar_getOffset(ivar) };
    let slot = unsafe { (object as *mut u8).offset(offset) as *mut *mut c_void };
    unsafe { ptr::write(slot, value) };
}

/// Reads a `usize` ivar stored on a dynamically registered ObjC class (`0` if missing or null).
#[inline]
pub unsafe fn get_ivar_usize(object: Id, name: &CStr) -> usize {
    if object.is_null() {
        return 0;
    }
    let class = unsafe { object_getClass(object) };
    if class.is_null() {
        return 0;
    }
    let ivar = unsafe { class_getInstanceVariable(class, name.as_ptr()) };
    if ivar.is_null() {
        return 0;
    }
    let offset = unsafe { ivar_getOffset(ivar) };
    let slot = unsafe { (object as *const u8).offset(offset) as *const usize };
    unsafe { ptr::read(slot) }
}

/// Writes a `usize` ivar stored on a dynamically registered ObjC class.
#[inline]
pub unsafe fn set_ivar_usize(object: Id, name: &CStr, value: usize) {
    if object.is_null() {
        return;
    }
    let class = unsafe { object_getClass(object) };
    if class.is_null() {
        return;
    }
    let ivar = unsafe { class_getInstanceVariable(class, name.as_ptr()) };
    if ivar.is_null() {
        return;
    }
    let offset = unsafe { ivar_getOffset(ivar) };
    let slot = unsafe { (object as *mut u8).offset(offset) as *mut usize };
    unsafe { ptr::write(slot, value) };
}

/// Helper for registering custom Objective-C subclasses via `objc_allocateClassPair`.
pub struct ClassBuilder {
    class: Class,
}

impl ClassBuilder {
    /// Allocates a new subclass pair `(superclass_name, class_name)`, returning `None` if
    /// `class_name` already exists or `superclass_name` cannot be found.
    pub fn allocate(superclass_name: &CStr, class_name: &CStr) -> Option<Self> {
        if !get_class(class_name).is_null() {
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

    pub fn add_ivar_ptr(&mut self, name: &CStr) -> bool {
        let align_log2 = align_of::<*mut c_void>().trailing_zeros() as u8;
        unsafe {
            class_addIvar(
                self.class,
                name.as_ptr(),
                size_of::<*mut c_void>(),
                align_log2,
                c"^v".as_ptr(),
            ) != 0
        }
    }

    pub fn add_ivar_usize(&mut self, name: &CStr) -> bool {
        let align_log2 = align_of::<usize>().trailing_zeros() as u8;
        unsafe {
            class_addIvar(
                self.class,
                name.as_ptr(),
                size_of::<usize>(),
                align_log2,
                c"Q".as_ptr(),
            ) != 0
        }
    }

    pub unsafe fn add_method(
        &mut self,
        selector: Sel,
        implementation: Imp,
        types: &CStr,
    ) -> bool {
        unsafe { class_addMethod(self.class, selector, implementation, types.as_ptr()) != 0 }
    }

    pub unsafe fn add_class_method(
        &mut self,
        selector: Sel,
        implementation: Imp,
        types: &CStr,
    ) -> bool {
        let metaclass = unsafe { object_getClass(self.class) };
        if metaclass.is_null() {
            return false;
        }
        unsafe { class_addMethod(metaclass, selector, implementation, types.as_ptr()) != 0 }
    }

    pub fn add_protocol(&mut self, name: &CStr) -> bool {
        let protocol = get_protocol(name);
        if protocol.is_null() {
            return false;
        }
        unsafe { class_addProtocol(self.class, protocol) != 0 }
    }

    pub fn register(self) -> Class {
        unsafe { objc_registerClassPair(self.class) };
        self.class
    }
}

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
        let object = msg_id_3(
            allocated,
            sel(c"initWithBytes:length:encoding:"),
            text.as_ptr() as *const c_void,
            text.len() as NSUInteger,
            NS_UTF8_STRING_ENCODING,
        );
        ObjectPtr::from_owned(object)
    }
}

/// Converts a borrowed `NSString*` into an owned Rust `String`.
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

/// Reads `NSString` length in UTF-16 code units.
pub unsafe fn nsstring_len_utf16(ns_string: Id) -> usize {
    if ns_string.is_null() {
        0
    } else {
        unsafe { msg_uint(ns_string, sel(c"length")) }
    }
}

/// Extracts `localizedDescription` from an `NSError*` (or `"unknown error"` when null).
pub unsafe fn nserror_description(error: Id) -> String {
    if error.is_null() {
        return String::from("unknown error");
    }
    let description = unsafe { msg_id(error, sel(c"localizedDescription")) };
    let text = unsafe { nsstring_to_string(description) };
    if text.is_empty() {
        String::from("unknown error")
    } else {
        text
    }
}

/// Queries whether `object` responds to `selector`.
pub unsafe fn responds_to_selector(object: Id, selector: Sel) -> bool {
    if object.is_null() || selector.is_null() {
        false
    } else {
        unsafe { msg_bool_1(object, sel(c"respondsToSelector:"), selector) }
    }
}

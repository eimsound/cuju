//! Pure-Rust Objective-C runtime (`libobjc`) FFI helpers for ARM64 iOS / iPadOS.
//!
//! On `aarch64-apple-ios`, every Objective-C message send—including structs such as `CGRect`,
//! `UIEdgeInsets`, `MTLClearColor`, and `MTLRegion`—dispatches directly through `objc_msgSend`
//! (never `objc_msgSend_stret` or `objc_msgSend_fpret`).

use core::ffi::{CStr, c_char, c_void};
use core::mem::{align_of, size_of};
use core::ptr;

/// Raw Objective-C object pointer (`id`).
pub type Id = *mut c_void;
/// Raw Objective-C class pointer (`Class`).
pub type Class = *mut c_void;
/// Raw Objective-C selector pointer (`SEL`).
pub type Sel = *mut c_void;
/// Raw Objective-C method implementation pointer (`IMP`).
pub type Imp = *const c_void;
/// Raw Objective-C protocol pointer (`Protocol *`).
pub type Protocol = *mut c_void;

/// Objective-C `struct objc_super` descriptor passed to `objc_msgSendSuper`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ObjcSuper {
    pub receiver: Id,
    pub super_class: Class,
}

/// Null Objective-C object (`nil`).
pub const NIL: Id = ptr::null_mut();

/// Objective-C `BOOL` (`bool` / `i8` on ARM64 iOS).
pub type ObjCBool = bool;

pub const YES: ObjCBool = true;
pub const NO: ObjCBool = false;

/// `NSUTF8StringEncoding`.
pub const NS_UTF8_STRING_ENCODING: usize = 4;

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
    pub fn class_addMethod(cls: Class, name: Sel, imp: Imp, types: *const c_char) -> ObjCBool;
    pub fn class_addProtocol(cls: Class, protocol: Protocol) -> ObjCBool;
    pub fn class_addIvar(
        cls: Class,
        name: *const c_char,
        size: usize,
        alignment: u8,
        types: *const c_char,
    ) -> ObjCBool;
    pub fn class_getInstanceVariable(cls: Class, name: *const c_char) -> *const c_void;
    pub fn ivar_getOffset(ivar: *const c_void) -> isize;
    pub fn objc_registerClassPair(cls: Class);
    pub fn object_getClass(obj: Id) -> Class;
    pub fn objc_autoreleasePoolPush() -> *mut c_void;
    pub fn objc_autoreleasePoolPop(pool: *mut c_void);
    pub fn objc_retain(obj: Id) -> Id;
    pub fn objc_release(obj: Id);
    pub fn objc_msgSend();
    pub fn objc_msgSendSuper();
}

/// Returns the Objective-C `Class` for `name`, or `NIL` if unavailable on this iOS release.
#[inline]
pub fn get_class(name: &CStr) -> Class {
    unsafe { objc_getClass(name.as_ptr()) }
}

/// Returns the Objective-C `Protocol*` for `name`, or null if unavailable on this iOS release.
#[inline]
pub fn get_protocol(name: &CStr) -> Protocol {
    unsafe { objc_getProtocol(name.as_ptr()) }
}

/// Interns an Objective-C selector (`SEL`).
#[inline]
pub fn sel(name: &CStr) -> Sel {
    unsafe { sel_registerName(name.as_ptr()) }
}

/// Direct ARM64 `objc_msgSend` invocation helper.
///
/// # Safety
/// The caller must ensure `obj` responds to `sel` with the exact ABI signature matching
/// argument types and return type `R`.
macro_rules! msg_send {
    ($obj:expr, $sel:expr => $ret:ty) => {{
        let f: unsafe extern "C" fn($crate::objc::Id, $crate::objc::Sel) -> $ret =
            core::mem::transmute($crate::objc::objc_msgSend as *const core::ffi::c_void);
        f($obj, $sel)
    }};
    ($obj:expr, $sel:expr, $($arg:expr => $ty:ty),+ => $ret:ty) => {{
        let f: unsafe extern "C" fn($crate::objc::Id, $crate::objc::Sel, $($ty),+) -> $ret =
            core::mem::transmute($crate::objc::objc_msgSend as *const core::ffi::c_void);
        f($obj, $sel, $($arg),+)
    }};
}

pub(crate) use msg_send;

/// Direct ARM64 `objc_msgSendSuper` invocation helper for forwarding to superclass implementations.
///
/// # Safety
/// `sup` must point to a valid `ObjcSuper` whose `super_class` responds to `sel` with the exact
/// ABI signature matching argument types and return type `R`.
macro_rules! msg_send_super {
    ($sup:expr, $sel:expr => $ret:ty) => {{
        let f: unsafe extern "C" fn(*mut $crate::objc::ObjcSuper, $crate::objc::Sel) -> $ret =
            core::mem::transmute($crate::objc::objc_msgSendSuper as *const core::ffi::c_void);
        f($sup, $sel)
    }};
    ($sup:expr, $sel:expr, $($arg:expr => $ty:ty),+ => $ret:ty) => {{
        let f: unsafe extern "C" fn(*mut $crate::objc::ObjcSuper, $crate::objc::Sel, $($ty),+) -> $ret =
            core::mem::transmute($crate::objc::objc_msgSendSuper as *const core::ffi::c_void);
        f($sup, $sel, $($arg),+)
    }};
}

pub(crate) use msg_send_super;

/// RAII smart pointer owning a +1 retained Objective-C object (`objc_retain` / `objc_release`).
#[derive(Debug, PartialEq, Eq)]
pub struct ObjectPtr(Id);

impl ObjectPtr {
    /// Takes ownership of an already-owned (+1) Objective-C object (`alloc`, `new`, `copy`).
    ///
    /// # Safety
    /// `ptr` must be null or a valid +1 owned Objective-C object.
    #[inline]
    pub unsafe fn from_owned(ptr: Id) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }

    /// Retains a borrowed or autoreleased Objective-C object (+1).
    ///
    /// # Safety
    /// `ptr` must be null or a valid live Objective-C object.
    #[inline]
    pub unsafe fn from_retained(ptr: Id) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            let retained = unsafe { objc_retain(ptr) };
            if retained.is_null() {
                None
            } else {
                Some(Self(retained))
            }
        }
    }

    /// Returns the raw Objective-C `id` pointer without transferring ownership.
    #[inline]
    pub const fn as_ptr(&self) -> Id {
        self.0
    }
}

impl Clone for ObjectPtr {
    #[inline]
    fn clone(&self) -> Self {
        let retained = unsafe { objc_retain(self.0) };
        Self(retained)
    }
}

impl Drop for ObjectPtr {
    #[inline]
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { objc_release(self.0) };
            self.0 = NIL;
        }
    }
}

/// RAII wrapper around `objc_autoreleasePoolPush` / `objc_autoreleasePoolPop`.
pub struct AutoreleasePool(*mut c_void);

impl AutoreleasePool {
    #[inline]
    pub fn push() -> Self {
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Drop for AutoreleasePool {
    #[inline]
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { objc_autoreleasePoolPop(self.0) };
            self.0 = ptr::null_mut();
        }
    }
}

/// Safe builder for dynamically registering an Objective-C subclass via `objc_allocateClassPair`.
pub struct ClassBuilder {
    cls: Class,
}

impl ClassBuilder {
    /// Allocates a new subclass pair `(name, superclass)`, returning `None` if `name` already
    /// exists or `superclass` cannot be found.
    pub fn new(name: &CStr, superclass: &CStr) -> Option<Self> {
        if !get_class(name).is_null() {
            return None;
        }
        let super_cls = get_class(superclass);
        if super_cls.is_null() {
            return None;
        }
        let cls = unsafe { objc_allocateClassPair(super_cls, name.as_ptr(), 0) };
        if cls.is_null() {
            None
        } else {
            Some(Self { cls })
        }
    }

    /// Adds an instance method to the class under construction.
    ///
    /// # Safety
    /// `imp` must be an `extern "C"` function matching Objective-C type encoding `types`.
    pub unsafe fn add_method(&mut self, selector: Sel, imp: Imp, types: &CStr) -> bool {
        unsafe { class_addMethod(self.cls, selector, imp, types.as_ptr()) }
    }

    /// Adds a class method (`+`) to the metaclass under construction.
    ///
    /// # Safety
    /// `imp` must be an `extern "C"` function matching Objective-C type encoding `types`.
    pub unsafe fn add_class_method(&mut self, selector: Sel, imp: Imp, types: &CStr) -> bool {
        let meta = unsafe { object_getClass(self.cls) };
        if meta.is_null() {
            return false;
        }
        unsafe { class_addMethod(meta, selector, imp, types.as_ptr()) }
    }

    /// Attaches an Objective-C protocol conformance (`class_addProtocol`) to the class under
    /// construction.
    pub fn add_protocol(&mut self, name: &CStr) -> bool {
        let proto = get_protocol(name);
        if proto.is_null() {
            return false;
        }
        unsafe { class_addProtocol(self.cls, proto) }
    }

    /// Adds a `usize`-sized integer ivar (used to store a `u64` window ID without raw pointers).
    pub fn add_ivar_usize(&mut self, name: &CStr) -> bool {
        let align_shift = align_of::<usize>().trailing_zeros() as u8;
        unsafe {
            class_addIvar(
                self.cls,
                name.as_ptr(),
                size_of::<usize>(),
                align_shift,
                c"Q".as_ptr(),
            )
        }
    }

    /// Finalizes and registers the Objective-C class pair.
    pub fn register(self) -> Class {
        unsafe { objc_registerClassPair(self.cls) };
        self.cls
    }
}

/// Reads a `usize` ivar stored on an Objective-C instance (`0` if missing or null).
///
/// # Safety
/// `obj` must be null or a valid Objective-C object whose ivar `name` has `usize` layout.
pub unsafe fn get_ivar_usize(obj: Id, name: &CStr) -> usize {
    if obj.is_null() {
        return 0;
    }
    let cls = unsafe { object_getClass(obj) };
    if cls.is_null() {
        return 0;
    }
    let ivar = unsafe { class_getInstanceVariable(cls, name.as_ptr()) };
    if ivar.is_null() {
        return 0;
    }
    let offset = unsafe { ivar_getOffset(ivar) };
    let field_ptr = unsafe { (obj as *const u8).offset(offset) as *const usize };
    unsafe { ptr::read(field_ptr) }
}

/// Writes a `usize` ivar stored on an Objective-C instance.
///
/// # Safety
/// `obj` must be null or a valid Objective-C object whose ivar `name` has `usize` layout.
pub unsafe fn set_ivar_usize(obj: Id, name: &CStr, value: usize) {
    if obj.is_null() {
        return;
    }
    let cls = unsafe { object_getClass(obj) };
    if cls.is_null() {
        return;
    }
    let ivar = unsafe { class_getInstanceVariable(cls, name.as_ptr()) };
    if ivar.is_null() {
        return;
    }
    let offset = unsafe { ivar_getOffset(ivar) };
    let field_ptr = unsafe { (obj as *mut u8).offset(offset) as *mut usize };
    unsafe { ptr::write(field_ptr, value) };
}

/// Allocates an owned `NSString` from a Rust UTF-8 string slice.
pub fn nsstring_from_str(s: &str) -> Option<ObjectPtr> {
    let cls = get_class(c"NSString");
    if cls.is_null() {
        return None;
    }
    unsafe {
        let alloc = msg_send!(cls, sel(c"alloc") => Id);
        if alloc.is_null() {
            return None;
        }
        let ptr = msg_send!(
            alloc,
            sel(c"initWithBytes:length:encoding:"),
            s.as_ptr() as *const c_void => *const c_void,
            s.len() => usize,
            NS_UTF8_STRING_ENCODING => usize
            => Id
        );
        ObjectPtr::from_owned(ptr)
    }
}

/// Copies an `NSString*` into an owned Rust `String` (empty string when `obj` is null).
///
/// # Safety
/// `obj` must be null or a valid `NSString` instance.
pub unsafe fn nsstring_to_string(obj: Id) -> String {
    if obj.is_null() {
        return String::new();
    }
    let cptr = unsafe { msg_send!(obj, sel(c"UTF8String") => *const c_char) };
    if cptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(cptr) }
        .to_string_lossy()
        .into_owned()
}

/// Extracts `localizedDescription` from an `NSError*` (or `"unknown error"` when null).
///
/// # Safety
/// `err` must be null or a valid `NSError` instance.
pub unsafe fn nserror_description(err: Id) -> String {
    if err.is_null() {
        return String::from("unknown error");
    }
    let desc = unsafe { msg_send!(err, sel(c"localizedDescription") => Id) };
    let text = unsafe { nsstring_to_string(desc) };
    if text.is_empty() {
        String::from("unknown error")
    } else {
        text
    }
}

/// Queries whether an Objective-C object responds to `selector`.
///
/// # Safety
/// `obj` must be null or a valid Objective-C object.
pub unsafe fn responds_to_selector(obj: Id, selector: Sel) -> bool {
    if obj.is_null() || selector.is_null() {
        return false;
    }
    unsafe { msg_send!(obj, sel(c"respondsToSelector:"), selector => Sel => ObjCBool) }
}

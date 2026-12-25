//! iOS Objective-C runtime bridge re-exporting [`cuju_metal::objc`] plus ARM64 UIKit dispatch
//! macros (`msg_send!` / `msg_send_super!`) and iOS `ClassBuilder` wrapper.

#![allow(dead_code, clippy::missing_safety_doc)]

use core::ffi::CStr;

pub use cuju_metal::abi::{Class, Id, Imp, Protocol, Sel};
pub use cuju_metal::objc::{
    AutoreleasePool, NIL, NS_UTF8_STRING_ENCODING, ObjectPtr, ObjcSuper, class_addIvar,
    class_addMethod, class_addProtocol, class_getInstanceVariable, get_class, get_ivar_ptr,
    get_ivar_usize, get_protocol, ivar_getOffset, nserror_description, nsstring_from_str,
    nsstring_to_string, objc_allocateClassPair, objc_autoreleasePoolPop, objc_autoreleasePoolPush,
    objc_getClass, objc_getProtocol, objc_msgSend, objc_msgSendSuper, objc_registerClassPair,
    objc_release, objc_retain, object_getClass, release, responds_to_selector, retain, sel,
    sel_registerName, set_ivar_ptr, set_ivar_usize,
};

/// Objective-C `BOOL` (`bool` on ARM64 iOS).
pub type ObjCBool = bool;

pub const YES: ObjCBool = true;
pub const NO: ObjCBool = false;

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

/// iOS `ClassBuilder` wrapper preserving `(name, superclass)` argument order.
pub struct ClassBuilder(cuju_metal::objc::ClassBuilder);

impl ClassBuilder {
    pub fn new(name: &CStr, superclass: &CStr) -> Option<Self> {
        cuju_metal::objc::ClassBuilder::allocate(superclass, name).map(Self)
    }

    pub unsafe fn add_method(&mut self, selector: Sel, implementation: Imp, types: &CStr) -> bool {
        unsafe { self.0.add_method(selector, implementation, types) }
    }

    pub unsafe fn add_class_method(
        &mut self,
        selector: Sel,
        implementation: Imp,
        types: &CStr,
    ) -> bool {
        unsafe { self.0.add_class_method(selector, implementation, types) }
    }

    pub fn add_protocol(&mut self, name: &CStr) -> bool {
        self.0.add_protocol(name)
    }

    pub fn add_ivar_usize(&mut self, name: &CStr) -> bool {
        self.0.add_ivar_usize(name)
    }

    pub fn register(self) -> Class {
        self.0.register()
    }
}

//! Pure-Rust Android NDK, JNI, Vulkan Android surface/YCbCr, and Accessibility C ABI definitions.
//!
//! Zero external NDK/JNI crates: every struct layout, constant, and function pointer matches
//! Android NDK headers (`<android/native_window.h>`, `<android/looper.h>`,
//! `<android/choreographer.h>`, `<android/hardware_buffer.h>`, `<android/input.h>`,
//! `<android/keycodes.h>`, `<jni.h>`) with compile-time size/alignment assertions.

#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    dead_code
)]

use core::ffi::{c_int, c_long, c_void};
use core::mem::{align_of, size_of};

use ash::vk;

// ---- Opaque Android NDK handles ----

#[repr(C)]
pub struct ANativeWindow {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ALooper {
    _private: [u8; 0],
}

#[repr(C)]
pub struct AChoreographer {
    _private: [u8; 0],
}

#[repr(C)]
pub struct AHardwareBuffer {
    _private: [u8; 0],
}

/// `<android/rect.h>` `ARect`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ARect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl ARect {
    pub const fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub const fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }
}

/// `<android/hardware_buffer.h>` `AHardwareBuffer_Desc`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AHardwareBuffer_Desc {
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub format: u32,
    pub usage: u64,
    pub stride: u32,
    pub rfu0: u32,
    pub rfu1: u64,
}

// ---- AHardwareBuffer format & usage constants ----

pub const AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM: u32 = 1;
pub const AHARDWAREBUFFER_FORMAT_R8G8B8X8_UNORM: u32 = 2;
pub const AHARDWAREBUFFER_FORMAT_R8G8B8_UNORM: u32 = 3;
pub const AHARDWAREBUFFER_FORMAT_R5G6B5_UNORM: u32 = 4;
pub const AHARDWAREBUFFER_FORMAT_R16G16B16A16_FLOAT: u32 = 0x16;
pub const AHARDWAREBUFFER_FORMAT_R10G10B10A2_UNORM: u32 = 0x2B;
pub const AHARDWAREBUFFER_FORMAT_BLOB: u32 = 0x21;
pub const AHARDWAREBUFFER_FORMAT_IMPLEMENTATION_DEFINED: u32 = 0x22;
pub const AHARDWAREBUFFER_FORMAT_Y8Cb8Cr8_420: u32 = 0x23;
pub const AHARDWAREBUFFER_FORMAT_YV12: u32 = 0x3231_5659;

pub const AHARDWAREBUFFER_USAGE_CPU_READ_NEVER: u64 = 0;
pub const AHARDWAREBUFFER_USAGE_CPU_READ_RARELY: u64 = 1 << 1;
pub const AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN: u64 = 3;
pub const AHARDWAREBUFFER_USAGE_CPU_WRITE_NEVER: u64 = 0;
pub const AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE: u64 = 1 << 8;
pub const AHARDWAREBUFFER_USAGE_GPU_FRAMEBUFFER: u64 = 1 << 9;
pub const AHARDWAREBUFFER_USAGE_PROTECTED_CONTENT: u64 = 1 << 14;
pub const AHARDWAREBUFFER_USAGE_VIDEO_ENCODE: u64 = 1 << 16;

// ---- ANativeWindow frame-rate compatibility constants ----

pub const ANATIVEWINDOW_FRAME_RATE_COMPATIBILITY_DEFAULT: i8 = 0;
pub const ANATIVEWINDOW_FRAME_RATE_COMPATIBILITY_FIXED_SOURCE: i8 = 1;
pub const ANATIVEWINDOW_FRAME_RATE_COMPATIBILITY_AT_LEAST: i8 = 2;

// ---- ALooper & AChoreographer constants & callback types ----

pub const ALOOPER_PREPARE_ALLOW_NON_CALLBACKS: c_int = 1 << 0;

pub const ALOOPER_POLL_WAKE: c_int = -1;
pub const ALOOPER_POLL_CALLBACK: c_int = -2;
pub const ALOOPER_POLL_TIMEOUT: c_int = -3;
pub const ALOOPER_POLL_ERROR: c_int = -4;

pub const ALOOPER_EVENT_INPUT: c_int = 1 << 0;
pub const ALOOPER_EVENT_OUTPUT: c_int = 1 << 1;
pub const ALOOPER_EVENT_ERROR: c_int = 1 << 2;
pub const ALOOPER_EVENT_HANGUP: c_int = 1 << 3;
pub const ALOOPER_EVENT_INVALID: c_int = 1 << 4;

pub type ALooper_callbackFunc =
    Option<unsafe extern "C" fn(fd: c_int, events: c_int, data: *mut c_void) -> c_int>;
pub type AChoreographer_frameCallback =
    Option<unsafe extern "C" fn(frame_time_nanos: c_long, data: *mut c_void)>;
pub type AChoreographer_frameCallback64 =
    Option<unsafe extern "C" fn(frame_time_nanos: i64, data: *mut c_void)>;

// ---- JNI C ABI types & table indices (`<jni.h>`) ----

pub type jboolean = u8;
pub type jbyte = i8;
pub type jchar = u16;
pub type jshort = i16;
pub type jint = i32;
pub type jlong = i64;
pub type jfloat = f32;
pub type jdouble = f64;
pub type jsize = jint;

pub const JNI_FALSE: jboolean = 0;
pub const JNI_TRUE: jboolean = 1;
pub const JNI_OK: jint = 0;
pub const JNI_ERR: jint = -1;
pub const JNI_EDETACHED: jint = -2;
pub const JNI_EVERSION: jint = -3;
pub const JNI_VERSION_1_6: jint = 0x0001_0006;

#[repr(C)]
pub struct _jobject {
    _private: [u8; 0],
}
#[repr(C)]
pub struct _jmethodID {
    _private: [u8; 0],
}
#[repr(C)]
pub struct _jfieldID {
    _private: [u8; 0],
}

pub type jobject = *mut _jobject;
pub type jclass = jobject;
pub type jstring = jobject;
pub type jthrowable = jobject;
pub type jarray = jobject;
pub type jmethodID = *mut _jmethodID;
pub type jfieldID = *mut _jfieldID;

/// JNI `jvalue` union matching `<jni.h>`.
#[repr(C)]
#[derive(Clone, Copy)]
pub union jvalue {
    pub z: jboolean,
    pub b: jbyte,
    pub c: jchar,
    pub s: jshort,
    pub i: jint,
    pub j: jlong,
    pub f: jfloat,
    pub d: jdouble,
    pub l: jobject,
}

/// Raw `JNIEnv` handle (pointer to the `JNINativeInterface` vtable pointer, i.e., `const struct JNINativeInterface**`).
pub type JNIEnv = *const *const *const c_void;

/// Raw `JavaVM` handle (pointer to the `JNIInvokeInterface` vtable pointer, i.e., `const struct JNIInvokeInterface**`).
pub type JavaVM = *const *const *const c_void;

/// Standard `<jni.h>` vtable slot indices for `JNINativeInterface` and `JNIInvokeInterface`.
pub mod jni_slot {
    // JNIInvokeInterface slots
    pub const VM_DESTROY_JAVA_VM: usize = 3;
    pub const VM_ATTACH_CURRENT_THREAD: usize = 4;
    pub const VM_DETACH_CURRENT_THREAD: usize = 5;
    pub const VM_GET_ENV: usize = 6;

    // JNINativeInterface slots (JDK 1.6 / Android NDK `<jni.h>`)
    pub const ENV_FIND_CLASS: usize = 6;
    pub const ENV_EXCEPTION_CLEAR: usize = 17;
    pub const ENV_NEW_GLOBAL_REF: usize = 21;
    pub const ENV_DELETE_GLOBAL_REF: usize = 22;
    pub const ENV_DELETE_LOCAL_REF: usize = 23;
    pub const ENV_NEW_OBJECT_A: usize = 30;
    pub const ENV_GET_OBJECT_CLASS: usize = 31;
    pub const ENV_GET_METHOD_ID: usize = 33;
    pub const ENV_CALL_OBJECT_METHOD_A: usize = 36;
    pub const ENV_CALL_BOOLEAN_METHOD_A: usize = 39;
    pub const ENV_CALL_INT_METHOD_A: usize = 51;
    pub const ENV_CALL_VOID_METHOD_A: usize = 63;
    pub const ENV_GET_STATIC_METHOD_ID: usize = 113;
    pub const ENV_CALL_STATIC_OBJECT_METHOD_A: usize = 116;
    pub const ENV_CALL_STATIC_VOID_METHOD_A: usize = 143;
    pub const ENV_NEW_STRING: usize = 163;
    pub const ENV_GET_STRING_LENGTH: usize = 164;
    pub const ENV_GET_STRING_CHARS: usize = 165;
    pub const ENV_RELEASE_STRING_CHARS: usize = 166;
    pub const ENV_EXCEPTION_CHECK: usize = 228;
}

// ---- MotionEvent constants (`<android/input.h>`) ----

pub const AMOTION_EVENT_ACTION_MASK: i32 = 0xFF;
pub const AMOTION_EVENT_ACTION_POINTER_INDEX_MASK: i32 = 0xFF00;
pub const AMOTION_EVENT_ACTION_POINTER_INDEX_SHIFT: i32 = 8;

pub const AMOTION_EVENT_ACTION_DOWN: i32 = 0;
pub const AMOTION_EVENT_ACTION_UP: i32 = 1;
pub const AMOTION_EVENT_ACTION_MOVE: i32 = 2;
pub const AMOTION_EVENT_ACTION_CANCEL: i32 = 3;
pub const AMOTION_EVENT_ACTION_OUTSIDE: i32 = 4;
pub const AMOTION_EVENT_ACTION_POINTER_DOWN: i32 = 5;
pub const AMOTION_EVENT_ACTION_POINTER_UP: i32 = 6;
pub const AMOTION_EVENT_ACTION_HOVER_MOVE: i32 = 7;
pub const AMOTION_EVENT_ACTION_SCROLL: i32 = 8;
pub const AMOTION_EVENT_ACTION_HOVER_ENTER: i32 = 9;
pub const AMOTION_EVENT_ACTION_HOVER_EXIT: i32 = 10;
pub const AMOTION_EVENT_ACTION_BUTTON_PRESS: i32 = 11;
pub const AMOTION_EVENT_ACTION_BUTTON_RELEASE: i32 = 12;

pub const AMOTION_EVENT_AXIS_X: i32 = 0;
pub const AMOTION_EVENT_AXIS_Y: i32 = 1;
pub const AMOTION_EVENT_AXIS_PRESSURE: i32 = 2;
pub const AMOTION_EVENT_AXIS_SIZE: i32 = 3;
pub const AMOTION_EVENT_AXIS_VSCROLL: i32 = 9;
pub const AMOTION_EVENT_AXIS_HSCROLL: i32 = 10;

pub const AMOTION_EVENT_TOOL_TYPE_UNKNOWN: i32 = 0;
pub const AMOTION_EVENT_TOOL_TYPE_FINGER: i32 = 1;
pub const AMOTION_EVENT_TOOL_TYPE_STYLUS: i32 = 2;
pub const AMOTION_EVENT_TOOL_TYPE_MOUSE: i32 = 3;
pub const AMOTION_EVENT_TOOL_TYPE_ERASER: i32 = 4;

pub const AMOTION_EVENT_BUTTON_PRIMARY: i32 = 1 << 0;
pub const AMOTION_EVENT_BUTTON_SECONDARY: i32 = 1 << 1;
pub const AMOTION_EVENT_BUTTON_TERTIARY: i32 = 1 << 2;
pub const AMOTION_EVENT_BUTTON_BACK: i32 = 1 << 3;
pub const AMOTION_EVENT_BUTTON_FORWARD: i32 = 1 << 4;

// ---- Android key codes (`<android/keycodes.h>`) ----

pub const AKEYCODE_UNKNOWN: i32 = 0;
pub const AKEYCODE_HOME: i32 = 3;
pub const AKEYCODE_BACK: i32 = 4;
pub const AKEYCODE_0: i32 = 7;
pub const AKEYCODE_1: i32 = 8;
pub const AKEYCODE_2: i32 = 9;
pub const AKEYCODE_3: i32 = 10;
pub const AKEYCODE_4: i32 = 11;
pub const AKEYCODE_5: i32 = 12;
pub const AKEYCODE_6: i32 = 13;
pub const AKEYCODE_7: i32 = 14;
pub const AKEYCODE_8: i32 = 15;
pub const AKEYCODE_9: i32 = 16;
pub const AKEYCODE_DPAD_UP: i32 = 19;
pub const AKEYCODE_DPAD_DOWN: i32 = 20;
pub const AKEYCODE_DPAD_LEFT: i32 = 21;
pub const AKEYCODE_DPAD_RIGHT: i32 = 22;
pub const AKEYCODE_DPAD_CENTER: i32 = 23;
pub const AKEYCODE_VOLUME_UP: i32 = 24;
pub const AKEYCODE_VOLUME_DOWN: i32 = 25;
pub const AKEYCODE_POWER: i32 = 26;
pub const AKEYCODE_A: i32 = 29;
pub const AKEYCODE_Z: i32 = 54;
pub const AKEYCODE_COMMA: i32 = 55;
pub const AKEYCODE_PERIOD: i32 = 56;
pub const AKEYCODE_ALT_LEFT: i32 = 57;
pub const AKEYCODE_ALT_RIGHT: i32 = 58;
pub const AKEYCODE_SHIFT_LEFT: i32 = 59;
pub const AKEYCODE_SHIFT_RIGHT: i32 = 60;
pub const AKEYCODE_TAB: i32 = 61;
pub const AKEYCODE_SPACE: i32 = 62;
pub const AKEYCODE_ENTER: i32 = 66;
pub const AKEYCODE_DEL: i32 = 67;
pub const AKEYCODE_GRAVE: i32 = 68;
pub const AKEYCODE_MINUS: i32 = 69;
pub const AKEYCODE_EQUALS: i32 = 70;
pub const AKEYCODE_LEFT_BRACKET: i32 = 71;
pub const AKEYCODE_RIGHT_BRACKET: i32 = 72;
pub const AKEYCODE_BACKSLASH: i32 = 73;
pub const AKEYCODE_SEMICOLON: i32 = 74;
pub const AKEYCODE_APOSTROPHE: i32 = 75;
pub const AKEYCODE_SLASH: i32 = 76;
pub const AKEYCODE_MENU: i32 = 82;
pub const AKEYCODE_MEDIA_PLAY_PAUSE: i32 = 85;
pub const AKEYCODE_MEDIA_STOP: i32 = 86;
pub const AKEYCODE_MEDIA_NEXT: i32 = 87;
pub const AKEYCODE_MEDIA_PREVIOUS: i32 = 88;
pub const AKEYCODE_PAGE_UP: i32 = 92;
pub const AKEYCODE_PAGE_DOWN: i32 = 93;
pub const AKEYCODE_ESCAPE: i32 = 111;
pub const AKEYCODE_FORWARD_DEL: i32 = 112;
pub const AKEYCODE_CTRL_LEFT: i32 = 113;
pub const AKEYCODE_CTRL_RIGHT: i32 = 114;
pub const AKEYCODE_CAPS_LOCK: i32 = 115;
pub const AKEYCODE_SCROLL_LOCK: i32 = 116;
pub const AKEYCODE_META_LEFT: i32 = 117;
pub const AKEYCODE_META_RIGHT: i32 = 118;
pub const AKEYCODE_FUNCTION: i32 = 119;
pub const AKEYCODE_SYSRQ: i32 = 120;
pub const AKEYCODE_BREAK: i32 = 121;
pub const AKEYCODE_MOVE_HOME: i32 = 122;
pub const AKEYCODE_MOVE_END: i32 = 123;
pub const AKEYCODE_INSERT: i32 = 124;
pub const AKEYCODE_FORWARD: i32 = 125;
pub const AKEYCODE_F1: i32 = 131;
pub const AKEYCODE_F12: i32 = 142;
pub const AKEYCODE_NUM_LOCK: i32 = 143;
pub const AKEYCODE_NUMPAD_0: i32 = 144;
pub const AKEYCODE_NUMPAD_9: i32 = 153;
pub const AKEYCODE_NUMPAD_DIVIDE: i32 = 154;
pub const AKEYCODE_NUMPAD_MULTIPLY: i32 = 155;
pub const AKEYCODE_NUMPAD_SUBTRACT: i32 = 156;
pub const AKEYCODE_NUMPAD_ADD: i32 = 157;
pub const AKEYCODE_NUMPAD_DOT: i32 = 158;
pub const AKEYCODE_NUMPAD_COMMA: i32 = 159;
pub const AKEYCODE_NUMPAD_ENTER: i32 = 160;
pub const AKEYCODE_NUMPAD_EQUALS: i32 = 161;
pub const AKEYCODE_VOLUME_MUTE: i32 = 164;

// ---- Android meta modifier bitmask (`<android/input.h>`) ----

pub const AMETA_NONE: i32 = 0;
pub const AMETA_ALT_ON: i32 = 0x02;
pub const AMETA_ALT_LEFT_ON: i32 = 0x10;
pub const AMETA_ALT_RIGHT_ON: i32 = 0x20;
pub const AMETA_SHIFT_ON: i32 = 0x01;
pub const AMETA_SHIFT_LEFT_ON: i32 = 0x40;
pub const AMETA_SHIFT_RIGHT_ON: i32 = 0x80;
pub const AMETA_CTRL_ON: i32 = 0x1000;
pub const AMETA_CTRL_LEFT_ON: i32 = 0x2000;
pub const AMETA_CTRL_RIGHT_ON: i32 = 0x4000;
pub const AMETA_META_ON: i32 = 0x10000;
pub const AMETA_META_LEFT_ON: i32 = 0x20000;
pub const AMETA_META_RIGHT_ON: i32 = 0x40000;
pub const AMETA_CAPS_LOCK_ON: i32 = 0x10_0000;
pub const AMETA_NUM_LOCK_ON: i32 = 0x20_0000;
pub const AMETA_SCROLL_LOCK_ON: i32 = 0x40_0000;

// ---- Android AccessibilityEvent / AccessibilityNodeInfo action constants ----

pub const ACCESSIBILITY_HOST_VIEW_ID: i32 = -1;

pub const A11Y_EVENT_TYPE_VIEW_CLICKED: i32 = 0x0000_0001;
pub const A11Y_EVENT_TYPE_VIEW_FOCUSED: i32 = 0x0000_0008;
pub const A11Y_EVENT_TYPE_WINDOW_CONTENT_CHANGED: i32 = 0x0000_0800;
pub const A11Y_EVENT_TYPE_VIEW_ACCESSIBILITY_FOCUSED: i32 = 0x0000_8000;
pub const A11Y_EVENT_TYPE_VIEW_ACCESSIBILITY_FOCUS_CLEARED: i32 = 0x0001_0000;

pub const ANDROID_A11Y_ACTION_FOCUS: i32 = 0x0000_0001;
pub const ANDROID_A11Y_ACTION_CLEAR_FOCUS: i32 = 0x0000_0002;
pub const ANDROID_A11Y_ACTION_CLICK: i32 = 0x0000_0010;
pub const ANDROID_A11Y_ACTION_LONG_CLICK: i32 = 0x0000_0020;
pub const ANDROID_A11Y_ACTION_ACCESSIBILITY_FOCUS: i32 = 0x0000_0040;
pub const ANDROID_A11Y_ACTION_CLEAR_ACCESSIBILITY_FOCUS: i32 = 0x0000_0080;
pub const ANDROID_A11Y_ACTION_SCROLL_FORWARD: i32 = 0x0000_1000;
pub const ANDROID_A11Y_ACTION_SCROLL_BACKWARD: i32 = 0x0000_2000;
pub const ANDROID_A11Y_ACTION_EXPAND: i32 = 0x0004_0000;
pub const ANDROID_A11Y_ACTION_COLLAPSE: i32 = 0x0008_0000;
pub const ANDROID_A11Y_ACTION_SET_TEXT: i32 = 0x0020_0000;

// ---- Vulkan Android surface & YCbCr struct helpers ----

/// Constructs a `VkAndroidSurfaceCreateInfoKHR` targeting `window`.
pub fn vk_android_surface_create_info(
    window: *mut ANativeWindow,
) -> vk::AndroidSurfaceCreateInfoKHR<'static> {
    vk::AndroidSurfaceCreateInfoKHR::default().window(window.cast::<c_void>())
}

/// Constructs a `VkExternalFormatANDROID` descriptor for an opaque driver format.
pub fn vk_external_format_android(external_format: u64) -> vk::ExternalFormatANDROID<'static> {
    vk::ExternalFormatANDROID::default().external_format(external_format)
}

/// Constructs a `VkSamplerYcbcrConversionCreateInfo` from explicit format, model, range, and chroma settings.
pub fn vk_sampler_ycbcr_conversion_create_info(
    format: vk::Format,
    ycbcr_model: vk::SamplerYcbcrModelConversion,
    ycbcr_range: vk::SamplerYcbcrRange,
    x_chroma_offset: vk::ChromaLocation,
    y_chroma_offset: vk::ChromaLocation,
    chroma_filter: vk::Filter,
) -> vk::SamplerYcbcrConversionCreateInfo<'static> {
    vk::SamplerYcbcrConversionCreateInfo::default()
        .format(format)
        .ycbcr_model(ycbcr_model)
        .ycbcr_range(ycbcr_range)
        .components(vk::ComponentMapping::default())
        .x_chroma_offset(x_chroma_offset)
        .y_chroma_offset(y_chroma_offset)
        .chroma_filter(chroma_filter)
        .force_explicit_reconstruction(false)
}

// ---- Compile-time ABI layout assertions ----

const _: () = {
    assert!(size_of::<ARect>() == 16);
    assert!(align_of::<ARect>() == 4);

    assert!(size_of::<AHardwareBuffer_Desc>() == 40);
    assert!(align_of::<AHardwareBuffer_Desc>() == 8);

    assert!(size_of::<jvalue>() == 8);
    assert!(align_of::<jvalue>() == 8);

    assert!(size_of::<vk::AndroidSurfaceCreateInfoKHR<'static>>() >= 24);
    assert!(size_of::<vk::ExternalFormatANDROID<'static>>() >= 24);
    assert!(size_of::<vk::SamplerYcbcrConversionCreateInfo<'static>>() >= 56);
};

// ---- Android runtime `libandroid.so` dynamic FFI loader ----

#[cfg(target_os = "android")]
pub mod ndk {
    use core::ffi::{CStr, c_char, c_int, c_long, c_void};
    use std::sync::OnceLock;

    use super::{
        AChoreographer, AChoreographer_frameCallback, AChoreographer_frameCallback64,
        AHardwareBuffer, AHardwareBuffer_Desc, ALooper, ALooper_callbackFunc, ANativeWindow,
        JNIEnv, jobject,
    };

    type FnWindowAcquire = unsafe extern "C" fn(*mut ANativeWindow);
    type FnWindowRelease = unsafe extern "C" fn(*mut ANativeWindow);
    type FnWindowGetDimension = unsafe extern "C" fn(*mut ANativeWindow) -> i32;
    type FnWindowFromSurface = unsafe extern "C" fn(JNIEnv, jobject) -> *mut ANativeWindow;
    type FnWindowSetFrameRate = unsafe extern "C" fn(*mut ANativeWindow, f32, i8) -> i32;

    type FnLooperForThread = unsafe extern "C" fn() -> *mut ALooper;
    type FnLooperPrepare = unsafe extern "C" fn(c_int) -> *mut ALooper;
    type FnLooperAcquire = unsafe extern "C" fn(*mut ALooper);
    type FnLooperRelease = unsafe extern "C" fn(*mut ALooper);
    type FnLooperWake = unsafe extern "C" fn(*mut ALooper);
    type FnLooperPollOnce =
        unsafe extern "C" fn(c_int, *mut c_int, *mut c_int, *mut *mut c_void) -> c_int;
    type FnLooperAddFd = unsafe extern "C" fn(
        *mut ALooper,
        c_int,
        c_int,
        c_int,
        ALooper_callbackFunc,
        *mut c_void,
    ) -> c_int;
    type FnLooperRemoveFd = unsafe extern "C" fn(*mut ALooper, c_int) -> c_int;

    type FnChoreographerGetInstance = unsafe extern "C" fn() -> *mut AChoreographer;
    type FnChoreographerPostCallback =
        unsafe extern "C" fn(*mut AChoreographer, AChoreographer_frameCallback, *mut c_void);
    type FnChoreographerPostDelayedCallback = unsafe extern "C" fn(
        *mut AChoreographer,
        AChoreographer_frameCallback,
        *mut c_void,
        c_long,
    );
    type FnChoreographerPostCallback64 =
        unsafe extern "C" fn(*mut AChoreographer, AChoreographer_frameCallback64, *mut c_void);
    type FnChoreographerPostDelayedCallback64 =
        unsafe extern "C" fn(*mut AChoreographer, AChoreographer_frameCallback64, *mut c_void, u32);

    type FnHardwareBufferDescribe =
        unsafe extern "C" fn(*const AHardwareBuffer, *mut AHardwareBuffer_Desc);
    type FnHardwareBufferAcquire = unsafe extern "C" fn(*mut AHardwareBuffer);
    type FnHardwareBufferRelease = unsafe extern "C" fn(*mut AHardwareBuffer);

    pub struct AndroidNdkSymbols {
        _library: *mut c_void,
        pub window_acquire: Option<FnWindowAcquire>,
        pub window_release: Option<FnWindowRelease>,
        pub window_get_width: Option<FnWindowGetDimension>,
        pub window_get_height: Option<FnWindowGetDimension>,
        pub window_from_surface: Option<FnWindowFromSurface>,
        pub window_set_frame_rate: Option<FnWindowSetFrameRate>,
        pub looper_for_thread: Option<FnLooperForThread>,
        pub looper_prepare: Option<FnLooperPrepare>,
        pub looper_acquire: Option<FnLooperAcquire>,
        pub looper_release: Option<FnLooperRelease>,
        pub looper_wake: Option<FnLooperWake>,
        pub looper_poll_once: Option<FnLooperPollOnce>,
        pub looper_add_fd: Option<FnLooperAddFd>,
        pub looper_remove_fd: Option<FnLooperRemoveFd>,
        pub choreographer_get_instance: Option<FnChoreographerGetInstance>,
        pub choreographer_post_callback: Option<FnChoreographerPostCallback>,
        pub choreographer_post_delayed_callback: Option<FnChoreographerPostDelayedCallback>,
        pub choreographer_post_callback64: Option<FnChoreographerPostCallback64>,
        pub choreographer_post_delayed_callback64: Option<FnChoreographerPostDelayedCallback64>,
        pub hardware_buffer_describe: Option<FnHardwareBufferDescribe>,
        pub hardware_buffer_acquire: Option<FnHardwareBufferAcquire>,
        pub hardware_buffer_release: Option<FnHardwareBufferRelease>,
    }

    // SAFETY: Function pointers loaded from `libandroid.so` are immutable process-wide symbols.
    unsafe impl Send for AndroidNdkSymbols {}
    unsafe impl Sync for AndroidNdkSymbols {}

    static NDK_SYMBOLS: OnceLock<Option<AndroidNdkSymbols>> = OnceLock::new();

    unsafe fn load_symbol<T: Copy>(library: *mut c_void, name: &CStr) -> Option<T> {
        let pointer = unsafe { libc::dlsym(library, name.as_ptr().cast::<c_char>()) };
        if pointer.is_null() {
            None
        } else {
            Some(unsafe { core::mem::transmute_copy::<*mut c_void, T>(&pointer) })
        }
    }

    pub fn symbols() -> Option<&'static AndroidNdkSymbols> {
        NDK_SYMBOLS
            .get_or_init(|| {
                let library = unsafe { libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW) };
                if library.is_null() {
                    return None;
                }
                unsafe {
                    Some(AndroidNdkSymbols {
                        _library: library,
                        window_acquire: load_symbol(library, c"ANativeWindow_acquire"),
                        window_release: load_symbol(library, c"ANativeWindow_release"),
                        window_get_width: load_symbol(library, c"ANativeWindow_getWidth"),
                        window_get_height: load_symbol(library, c"ANativeWindow_getHeight"),
                        window_from_surface: load_symbol(library, c"ANativeWindow_fromSurface"),
                        window_set_frame_rate: load_symbol(library, c"ANativeWindow_setFrameRate"),
                        looper_for_thread: load_symbol(library, c"ALooper_forThread"),
                        looper_prepare: load_symbol(library, c"ALooper_prepare"),
                        looper_acquire: load_symbol(library, c"ALooper_acquire"),
                        looper_release: load_symbol(library, c"ALooper_release"),
                        looper_wake: load_symbol(library, c"ALooper_wake"),
                        looper_poll_once: load_symbol(library, c"ALooper_pollOnce"),
                        looper_add_fd: load_symbol(library, c"ALooper_addFd"),
                        looper_remove_fd: load_symbol(library, c"ALooper_removeFd"),
                        choreographer_get_instance: load_symbol(
                            library,
                            c"AChoreographer_getInstance",
                        ),
                        choreographer_post_callback: load_symbol(
                            library,
                            c"AChoreographer_postFrameCallback",
                        ),
                        choreographer_post_delayed_callback: load_symbol(
                            library,
                            c"AChoreographer_postFrameCallbackDelayed",
                        ),
                        choreographer_post_callback64: load_symbol(
                            library,
                            c"AChoreographer_postFrameCallback64",
                        ),
                        choreographer_post_delayed_callback64: load_symbol(
                            library,
                            c"AChoreographer_postFrameCallbackDelayed64",
                        ),
                        hardware_buffer_describe: load_symbol(library, c"AHardwareBuffer_describe"),
                        hardware_buffer_acquire: load_symbol(library, c"AHardwareBuffer_acquire"),
                        hardware_buffer_release: load_symbol(library, c"AHardwareBuffer_release"),
                    })
                }
            })
            .as_ref()
    }

    /// Acquires an NDK reference on `window` via `ANativeWindow_acquire`.
    ///
    /// # Safety
    /// `window` must be null or a valid, live `ANativeWindow*`.
    pub unsafe fn native_window_acquire(window: *mut ANativeWindow) {
        if !window.is_null()
            && let Some(symbols) = symbols()
            && let Some(function) = symbols.window_acquire
        {
            unsafe { function(window) };
        }
    }

    /// Releases an NDK reference on `window` via `ANativeWindow_release`.
    ///
    /// # Safety
    /// `window` must be null or a valid `ANativeWindow*` with a matching prior acquire.
    pub unsafe fn native_window_release(window: *mut ANativeWindow) {
        if !window.is_null()
            && let Some(symbols) = symbols()
            && let Some(function) = symbols.window_release
        {
            unsafe { function(window) };
        }
    }

    /// Queries the physical pixel dimensions `(width, height)` of `window`.
    ///
    /// # Safety
    /// `window` must be null or a valid, live `ANativeWindow*`.
    pub unsafe fn native_window_size(window: *mut ANativeWindow) -> Option<(u32, u32)> {
        if window.is_null() {
            return None;
        }
        let symbols = symbols()?;
        let width = unsafe { (symbols.window_get_width?)(window) };
        let height = unsafe { (symbols.window_get_height?)(window) };
        if width > 0 && height > 0 {
            Some((width as u32, height as u32))
        } else {
            None
        }
    }

    /// Acquires an `ANativeWindow*` from a Java `android.view.Surface` object.
    ///
    /// # Safety
    /// `env` must be the current thread's `JNIEnv` and `surface` must be a valid `Surface` ref.
    pub unsafe fn native_window_from_surface(env: JNIEnv, surface: jobject) -> *mut ANativeWindow {
        if env.is_null() || surface.is_null() {
            return core::ptr::null_mut();
        }
        if let Some(symbols) = symbols()
            && let Some(function) = symbols.window_from_surface
        {
            unsafe { function(env, surface) }
        } else {
            core::ptr::null_mut()
        }
    }

    /// Queries [`AHardwareBuffer_Desc`] for `buffer` via `AHardwareBuffer_describe`.
    ///
    /// # Safety
    /// `buffer` must be null or a valid, live `AHardwareBuffer*`.
    pub unsafe fn hardware_buffer_describe(
        buffer: *const AHardwareBuffer,
    ) -> Option<AHardwareBuffer_Desc> {
        if buffer.is_null() {
            return None;
        }
        let symbols = symbols()?;
        let function = symbols.hardware_buffer_describe?;
        let mut description = AHardwareBuffer_Desc::default();
        unsafe { function(buffer, &mut description) };
        Some(description)
    }
}

/// Safe JNI helper routines operating on raw `<jni.h>` vtables without any external JNI crate.
#[cfg(target_os = "android")]
pub mod jni {
    use core::ffi::{CStr, c_char, c_void};

    use super::{
        JNI_OK, JNI_VERSION_1_6, JNIEnv, JavaVM, jboolean, jchar, jclass, jint, jmethodID,
        jni_slot, jobject, jsize, jstring, jvalue,
    };

    unsafe fn env_fn<T: Copy>(env: JNIEnv, slot: usize) -> Option<T> {
        if env.is_null() {
            return None;
        }
        let table = unsafe { *env };
        if table.is_null() {
            return None;
        }
        let pointer = unsafe { *table.add(slot) };
        if pointer.is_null() {
            None
        } else {
            Some(unsafe { core::mem::transmute_copy::<*const c_void, T>(&pointer) })
        }
    }

    unsafe fn vm_fn<T: Copy>(vm: JavaVM, slot: usize) -> Option<T> {
        if vm.is_null() {
            return None;
        }
        let table = unsafe { *vm };
        if table.is_null() {
            return None;
        }
        let pointer = unsafe { *table.add(slot) };
        if pointer.is_null() {
            None
        } else {
            Some(unsafe { core::mem::transmute_copy::<*const c_void, T>(&pointer) })
        }
    }

    /// Obtains the current thread's `JNIEnv` from `JavaVM`, attaching if needed.
    /// Returns `(env, did_attach)`.
    ///
    /// # Safety
    /// `vm` must be null or a valid `JavaVM*`.
    pub unsafe fn get_or_attach_env(vm: JavaVM) -> Option<(JNIEnv, bool)> {
        if vm.is_null() {
            return None;
        }
        type FnGetEnv = unsafe extern "C" fn(JavaVM, *mut *mut c_void, jint) -> jint;
        type FnAttach = unsafe extern "C" fn(JavaVM, *mut *mut c_void, *mut c_void) -> jint;

        let get_env: FnGetEnv = unsafe { vm_fn(vm, jni_slot::VM_GET_ENV)? };
        let mut raw_env: *mut c_void = core::ptr::null_mut();
        if unsafe { get_env(vm, &mut raw_env, JNI_VERSION_1_6) } == JNI_OK && !raw_env.is_null() {
            return Some((raw_env.cast::<*const *const c_void>(), false));
        }

        let attach: FnAttach = unsafe { vm_fn(vm, jni_slot::VM_ATTACH_CURRENT_THREAD)? };
        if unsafe { attach(vm, &mut raw_env, core::ptr::null_mut()) } == JNI_OK
            && !raw_env.is_null()
        {
            Some((raw_env.cast::<*const *const c_void>(), true))
        } else {
            None
        }
    }

    /// Detaches the current native thread from `JavaVM`.
    ///
    /// # Safety
    /// `vm` must be a valid `JavaVM*` previously attached on this thread.
    pub unsafe fn detach_current_thread(vm: JavaVM) {
        type FnDetach = unsafe extern "C" fn(JavaVM) -> jint;
        if let Some(function) = unsafe { vm_fn::<FnDetach>(vm, jni_slot::VM_DETACH_CURRENT_THREAD) }
        {
            let _ = unsafe { function(vm) };
        }
    }

    /// Checks whether a JNI exception is pending and clears it if present.
    ///
    /// # Safety
    /// `env` must be the current thread's valid `JNIEnv`.
    pub unsafe fn exception_check_and_clear(env: JNIEnv) -> bool {
        type FnCheck = unsafe extern "C" fn(JNIEnv) -> jboolean;
        type FnClear = unsafe extern "C" fn(JNIEnv);
        if let Some(check) = unsafe { env_fn::<FnCheck>(env, jni_slot::ENV_EXCEPTION_CHECK) }
            && unsafe { check(env) } != 0
        {
            if let Some(clear) = unsafe { env_fn::<FnClear>(env, jni_slot::ENV_EXCEPTION_CLEAR) } {
                unsafe { clear(env) };
            }
            return true;
        }
        false
    }

    /// Creates a new JNI global reference for `object`.
    ///
    /// # Safety
    /// `env` must be valid for the current thread and `object` must be null or a valid JNI reference.
    pub unsafe fn new_global_ref(env: JNIEnv, object: jobject) -> jobject {
        if object.is_null() {
            return core::ptr::null_mut();
        }
        type FnNewGlobal = unsafe extern "C" fn(JNIEnv, jobject) -> jobject;
        match unsafe { env_fn::<FnNewGlobal>(env, jni_slot::ENV_NEW_GLOBAL_REF) } {
            Some(function) => unsafe { function(env, object) },
            None => core::ptr::null_mut(),
        }
    }

    /// Deletes a JNI global reference.
    ///
    /// # Safety
    /// `env` must be valid for the current thread and `object` must be null or a live global ref.
    pub unsafe fn delete_global_ref(env: JNIEnv, object: jobject) {
        if object.is_null() {
            return;
        }
        type FnDeleteGlobal = unsafe extern "C" fn(JNIEnv, jobject);
        if let Some(function) =
            unsafe { env_fn::<FnDeleteGlobal>(env, jni_slot::ENV_DELETE_GLOBAL_REF) }
        {
            unsafe { function(env, object) };
        }
    }

    /// Deletes a JNI local reference.
    ///
    /// # Safety
    /// `env` must be valid for the current thread and `object` must be null or a live local ref.
    pub unsafe fn delete_local_ref(env: JNIEnv, object: jobject) {
        if object.is_null() {
            return;
        }
        type FnDeleteLocal = unsafe extern "C" fn(JNIEnv, jobject);
        if let Some(function) =
            unsafe { env_fn::<FnDeleteLocal>(env, jni_slot::ENV_DELETE_LOCAL_REF) }
        {
            unsafe { function(env, object) };
        }
    }

    /// Returns the Java `jclass` of `object`.
    ///
    /// # Safety
    /// `env` must be valid for the current thread and `object` must be null or a live object ref.
    pub unsafe fn get_object_class(env: JNIEnv, object: jobject) -> jclass {
        if object.is_null() {
            return core::ptr::null_mut();
        }
        type FnGetClass = unsafe extern "C" fn(JNIEnv, jobject) -> jclass;
        match unsafe { env_fn::<FnGetClass>(env, jni_slot::ENV_GET_OBJECT_CLASS) } {
            Some(function) => unsafe { function(env, object) },
            None => core::ptr::null_mut(),
        }
    }

    /// Looks up a Java class by JNI binary name (e.g. `c"android/content/Intent"`).
    ///
    /// # Safety
    /// `env` must be valid for the current thread.
    pub unsafe fn find_class(env: JNIEnv, name: &CStr) -> jclass {
        type FnFindClass = unsafe extern "C" fn(JNIEnv, *const c_char) -> jclass;
        match unsafe { env_fn::<FnFindClass>(env, jni_slot::ENV_FIND_CLASS) } {
            Some(function) => unsafe { function(env, name.as_ptr()) },
            None => core::ptr::null_mut(),
        }
    }

    /// Resolves an instance `jmethodID` on `class`.
    ///
    /// # Safety
    /// `env` must be valid for the current thread and `class` must be null or a valid `jclass`.
    pub unsafe fn get_method_id(
        env: JNIEnv,
        class: jclass,
        name: &CStr,
        signature: &CStr,
    ) -> jmethodID {
        if class.is_null() {
            return core::ptr::null_mut();
        }
        type FnGetMethodId =
            unsafe extern "C" fn(JNIEnv, jclass, *const c_char, *const c_char) -> jmethodID;
        match unsafe { env_fn::<FnGetMethodId>(env, jni_slot::ENV_GET_METHOD_ID) } {
            Some(function) => unsafe { function(env, class, name.as_ptr(), signature.as_ptr()) },
            None => core::ptr::null_mut(),
        }
    }

    /// Resolves a static `jmethodID` on `class`.
    ///
    /// # Safety
    /// `env` must be valid for the current thread and `class` must be null or a valid `jclass`.
    pub unsafe fn get_static_method_id(
        env: JNIEnv,
        class: jclass,
        name: &CStr,
        signature: &CStr,
    ) -> jmethodID {
        if class.is_null() {
            return core::ptr::null_mut();
        }
        type FnGetStaticMethodId =
            unsafe extern "C" fn(JNIEnv, jclass, *const c_char, *const c_char) -> jmethodID;
        match unsafe { env_fn::<FnGetStaticMethodId>(env, jni_slot::ENV_GET_STATIC_METHOD_ID) } {
            Some(function) => unsafe { function(env, class, name.as_ptr(), signature.as_ptr()) },
            None => core::ptr::null_mut(),
        }
    }

    /// Constructs a new Java object via `NewObjectA`.
    ///
    /// # Safety
    /// `env`, `class`, `constructor`, and `arguments` must match the target Java constructor signature.
    pub unsafe fn new_object_a(
        env: JNIEnv,
        class: jclass,
        constructor: jmethodID,
        arguments: &[jvalue],
    ) -> jobject {
        if class.is_null() || constructor.is_null() {
            return core::ptr::null_mut();
        }
        type FnNewObject =
            unsafe extern "C" fn(JNIEnv, jclass, jmethodID, *const jvalue) -> jobject;
        match unsafe { env_fn::<FnNewObject>(env, jni_slot::ENV_NEW_OBJECT_A) } {
            Some(function) => unsafe { function(env, class, constructor, arguments.as_ptr()) },
            None => core::ptr::null_mut(),
        }
    }

    /// Invokes an object-returning Java static method via `CallStaticObjectMethodA`.
    ///
    /// # Safety
    /// `env`, `class`, `method_id`, and `arguments` must match the target Java static method signature.
    pub unsafe fn call_static_object_method_a(
        env: JNIEnv,
        class: jclass,
        method_id: jmethodID,
        arguments: &[jvalue],
    ) -> jobject {
        if class.is_null() || method_id.is_null() {
            return core::ptr::null_mut();
        }
        type FnCallStaticObject =
            unsafe extern "C" fn(JNIEnv, jclass, jmethodID, *const jvalue) -> jobject;
        match unsafe {
            env_fn::<FnCallStaticObject>(env, jni_slot::ENV_CALL_STATIC_OBJECT_METHOD_A)
        } {
            Some(function) => unsafe { function(env, class, method_id, arguments.as_ptr()) },
            None => core::ptr::null_mut(),
        }
    }

    /// Allocates a Java `String` from a Rust `&str` using JNI standard UTF-16 `NewString`.
    ///
    /// Avoids Modified UTF-8 (`NewStringUTF`), which aborts ART on 4-byte UTF-8 supplementary
    /// characters (such as emoji) or embedded NULs.
    ///
    /// # Safety
    /// `env` must be valid for the current thread.
    pub unsafe fn new_string(env: JNIEnv, text: &str) -> jstring {
        type FnNewString = unsafe extern "C" fn(JNIEnv, *const jchar, jsize) -> jstring;
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let Ok(length) = jsize::try_from(utf16.len()) else {
            return core::ptr::null_mut();
        };
        match unsafe { env_fn::<FnNewString>(env, jni_slot::ENV_NEW_STRING) } {
            Some(function) => unsafe { function(env, utf16.as_ptr(), length) },
            None => core::ptr::null_mut(),
        }
    }

    /// Copies a Java `jstring` into a Rust `String` using JNI standard UTF-16
    /// `GetStringLength` / `GetStringChars` / `ReleaseStringChars`.
    ///
    /// # Safety
    /// `env` must be valid for the current thread and `java_string` must be null or a valid `jstring`.
    pub unsafe fn jstring_to_rust(env: JNIEnv, java_string: jstring) -> Option<String> {
        if java_string.is_null() {
            return None;
        }
        type FnGetLength = unsafe extern "C" fn(JNIEnv, jstring) -> jsize;
        type FnGetChars = unsafe extern "C" fn(JNIEnv, jstring, *mut jboolean) -> *const jchar;
        type FnReleaseChars = unsafe extern "C" fn(JNIEnv, jstring, *const jchar);
        let get_length = unsafe { env_fn::<FnGetLength>(env, jni_slot::ENV_GET_STRING_LENGTH)? };
        let get_chars = unsafe { env_fn::<FnGetChars>(env, jni_slot::ENV_GET_STRING_CHARS)? };
        let release_chars =
            unsafe { env_fn::<FnReleaseChars>(env, jni_slot::ENV_RELEASE_STRING_CHARS)? };
        let length = unsafe { get_length(env, java_string) };
        if length < 0 {
            return None;
        }
        if length == 0 {
            return Some(String::new());
        }
        let pointer = unsafe { get_chars(env, java_string, core::ptr::null_mut()) };
        if pointer.is_null() {
            return None;
        }
        let slice = unsafe { core::slice::from_raw_parts(pointer, length as usize) };
        let output = String::from_utf16_lossy(slice);
        unsafe { release_chars(env, java_string, pointer) };
        Some(output)
    }

    /// Invokes a `void`-returning Java instance method via `CallVoidMethodA`.
    ///
    /// # Safety
    /// `env`, `object`, `method_id`, and `arguments` must match the target Java method signature.
    pub unsafe fn call_void_method_a(
        env: JNIEnv,
        object: jobject,
        method_id: jmethodID,
        arguments: &[jvalue],
    ) {
        if object.is_null() || method_id.is_null() {
            return;
        }
        type FnCallVoid = unsafe extern "C" fn(JNIEnv, jobject, jmethodID, *const jvalue);
        if let Some(function) =
            unsafe { env_fn::<FnCallVoid>(env, jni_slot::ENV_CALL_VOID_METHOD_A) }
        {
            unsafe { function(env, object, method_id, arguments.as_ptr()) };
        }
    }

    /// Invokes an object-returning Java instance method via `CallObjectMethodA`.
    ///
    /// # Safety
    /// `env`, `object`, `method_id`, and `arguments` must match the target Java method signature.
    pub unsafe fn call_object_method_a(
        env: JNIEnv,
        object: jobject,
        method_id: jmethodID,
        arguments: &[jvalue],
    ) -> jobject {
        if object.is_null() || method_id.is_null() {
            return core::ptr::null_mut();
        }
        type FnCallObject =
            unsafe extern "C" fn(JNIEnv, jobject, jmethodID, *const jvalue) -> jobject;
        match unsafe { env_fn::<FnCallObject>(env, jni_slot::ENV_CALL_OBJECT_METHOD_A) } {
            Some(function) => unsafe { function(env, object, method_id, arguments.as_ptr()) },
            None => core::ptr::null_mut(),
        }
    }

    /// Invokes a `boolean`-returning Java instance method via `CallBooleanMethodA`.
    ///
    /// # Safety
    /// `env`, `object`, `method_id`, and `arguments` must match the target Java method signature.
    pub unsafe fn call_boolean_method_a(
        env: JNIEnv,
        object: jobject,
        method_id: jmethodID,
        arguments: &[jvalue],
    ) -> bool {
        if object.is_null() || method_id.is_null() {
            return false;
        }
        type FnCallBoolean =
            unsafe extern "C" fn(JNIEnv, jobject, jmethodID, *const jvalue) -> jboolean;
        match unsafe { env_fn::<FnCallBoolean>(env, jni_slot::ENV_CALL_BOOLEAN_METHOD_A) } {
            Some(function) => unsafe { function(env, object, method_id, arguments.as_ptr()) != 0 },
            None => false,
        }
    }

    /// Invokes an `int`-returning Java instance method via `CallIntMethodA`.
    ///
    /// # Safety
    /// `env`, `object`, `method_id`, and `arguments` must match the target Java method signature.
    pub unsafe fn call_int_method_a(
        env: JNIEnv,
        object: jobject,
        method_id: jmethodID,
        arguments: &[jvalue],
    ) -> jint {
        if object.is_null() || method_id.is_null() {
            return 0;
        }
        type FnCallInt = unsafe extern "C" fn(JNIEnv, jobject, jmethodID, *const jvalue) -> jint;
        match unsafe { env_fn::<FnCallInt>(env, jni_slot::ENV_CALL_INT_METHOD_A) } {
            Some(function) => unsafe { function(env, object, method_id, arguments.as_ptr()) },
            None => 0,
        }
    }
}

//! Native iOS / iPadOS `UIWindow` + `CujuMetalView` (`CAMetalLayer`) + `CADisplayLink` +
//! `UITextInput` IME + `UIVisualEffectView`/`UIGlassEffect` backdrop + `IosPopup` implementation.
//!
//! Safety invariants:
//! - Objective-C view / display-link / notification targets store ONLY a `u64` `window_id` ivar
//!   and look up `Weak<RefCell<WindowShared>>` in the main-thread registry (ZERO raw-pointer UAF).
//! - Every `WindowEvents::on_event` call takes `events: Option<Box<dyn WindowEvents>>` out of
//!   `WindowShared` and drops the `RefCell` borrow BEFORE invoking `on_event` (ZERO re-entrant
//!   borrow panics).
//! - `CADisplayLink`, `CFRunLoopTimer`, and `NSNotificationCenter` observers are always
//!   invalidated/removed on `close()` and `Drop`.

use core::cell::RefCell;
use core::ffi::{CStr, c_void};
use core::ptr;
use std::rc::Rc;
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant};

use cuju_platform::{
    CursorShape, KeyModifiers, MaterialSupport, PlatformError, PlatformPopup, PlatformWindow,
    PopupPlacement, PopupRequest, SurfaceHandle, SurfaceSize, TextInputRect, WindowActionKind,
    WindowConfig, WindowEvent, WindowEvents, WindowMaterial, WindowState,
};

use crate::abi::{CGFloat, CGPoint, CGRect, CGSize, NSRange, UIEdgeInsets, uikit};
use crate::input::{
    MultiTouchTracker, TouchKind, TouchPhase, TouchSample, translate_ui_key,
    utf16_index_to_utf8_byte, vk,
};
use crate::layout::{
    IosBackdropEffect, KeyboardAvoidanceState, SafeAreaInsets, compute_ios_popup_placement,
    resolve_window_material,
};
use crate::objc::{
    AutoreleasePool, Class, ClassBuilder, Id, NIL, ObjCBool, ObjcSuper, ObjectPtr, Sel, YES,
    get_class, get_ivar_usize, msg_send, msg_send_super, nsstring_from_str, nsstring_to_string,
    responds_to_selector, sel, set_ivar_usize,
};
use crate::platform::{
    UIAccessibilityIsReduceTransparencyEnabled, active_ui_window_scene, alloc_window_id,
    all_live_window_ids, cancel_delayed_frame_timer, kCFRunLoopCommonModes, lookup_window,
    read_system_appearance, register_window, schedule_delayed_frame_timer, unregister_window,
};

const IVAR_WINDOW_ID: &CStr = c"_cujuWindowId";
const IVAR_TEXT_OFFSET: &CStr = c"_cujuTextOffset";
const IVAR_RANGE_START: &CStr = c"_cujuRangeStart";
const IVAR_RANGE_END: &CStr = c"_cujuRangeEnd";
const MAX_DOCUMENT_TEXT_BYTES: usize = 4096;

static REGISTER_CLASSES: Once = Once::new();
static mut VIEW_CLASS: Class = NIL;
static mut DISPLAY_LINK_TARGET_CLASS: Class = NIL;
static mut NOTIFICATION_OBSERVER_CLASS: Class = NIL;
static mut TEXT_POSITION_CLASS: Class = NIL;
static mut TEXT_RANGE_CLASS: Class = NIL;
static START_INSTANT: OnceLock<Instant> = OnceLock::new();

fn monotonic_timestamp_milliseconds() -> u64 {
    let start = START_INSTANT.get_or_init(Instant::now);
    start.elapsed().as_millis() as u64
}

fn has_glass_effect_class() -> bool {
    !get_class(c"UIGlassEffect").is_null()
}

/// Shared mutable state for an [`IosWindow`] or [`IosPopup`].
pub(crate) struct WindowShared {
    pub(crate) window_id: u64,
    pub(crate) scene_id: u64,
    pub(crate) popup_id: u64,
    pub(crate) popup_owner_id: Option<u64>,
    pub(crate) popup_request: Option<PopupRequest>,
    pub(crate) popup_placement: PopupPlacement,
    pub(crate) child_popups: Vec<u64>,

    pub(crate) closed: bool,
    pub(crate) focused: bool,
    pub(crate) state: WindowState,
    pub(crate) title: String,
    pub(crate) logical_size: [f32; 2],
    pub(crate) surface_size: SurfaceSize,
    pub(crate) scale_factor: f32,
    pub(crate) safe_area: SafeAreaInsets,
    pub(crate) keyboard: KeyboardAvoidanceState,

    pub(crate) touch_tracker: MultiTouchTracker,
    pub(crate) ime_rect: TextInputRect,
    pub(crate) marked_text: String,
    pub(crate) document_text: String,
    pub(crate) selected_utf16_range: (usize, usize),
    pub(crate) input_delegate: Id,
    pub(crate) text_tokenizer: Option<ObjectPtr>,
    pub(crate) marked_text_style: Option<ObjectPtr>,

    pub(crate) transparent: bool,
    pub(crate) current_material: WindowMaterial,
    pub(crate) dark: bool,
    pub(crate) frame_requested: bool,
    pub(crate) frame_timer: *mut c_void,

    pub(crate) events: Option<Box<dyn WindowEvents>>,

    pub(crate) ui_window: Option<ObjectPtr>,
    pub(crate) ui_view: Option<ObjectPtr>,
    pub(crate) metal_layer: Option<ObjectPtr>,
    pub(crate) backdrop_clip_view: Option<ObjectPtr>,
    pub(crate) backdrop_effect_view: Option<ObjectPtr>,
    pub(crate) display_link: Option<ObjectPtr>,
    pub(crate) display_link_target: Option<ObjectPtr>,
    pub(crate) notification_observer: Option<ObjectPtr>,
}

impl WindowShared {
    fn append_document_text(&mut self, text: &str) {
        self.document_text.push_str(text);
        self.cap_document_text();
        let end = self.document_utf16_len();
        self.selected_utf16_range = (end, end);
    }

    fn cap_document_text(&mut self) {
        if self.document_text.len() > MAX_DOCUMENT_TEXT_BYTES {
            let mut cut = self.document_text.len() - MAX_DOCUMENT_TEXT_BYTES;
            while cut < self.document_text.len() && !self.document_text.is_char_boundary(cut) {
                cut += 1;
            }
            self.document_text.drain(..cut);
        }
    }

    fn document_utf16_len(&self) -> usize {
        self.document_text.encode_utf16().count()
    }

    fn total_utf16_len(&self) -> usize {
        self.document_utf16_len() + self.marked_text.encode_utf16().count()
    }
}

/// Dispatches `event` to `window_id`'s [`WindowEvents`] handler AFTER dropping the `RefCell`
/// borrow, eliminating any possibility of re-entrant borrow panics.
pub(crate) fn dispatch_window_event(window_id: u64, event: WindowEvent) {
    let Some(shared) = lookup_window(window_id) else {
        return;
    };
    let mut handler = {
        let mut st = shared.borrow_mut();
        if st.closed {
            return;
        }
        st.events.take()
    };

    if let Some(ref mut ev) = handler {
        ev.on_event(window_id, event);
    }

    if let Some(h) = handler {
        let mut st = shared.borrow_mut();
        if !st.closed && st.events.is_none() {
            st.events = Some(h);
        }
    }
}

pub(crate) fn on_delayed_frame_timer(window_id: u64) {
    if let Some(shared) = lookup_window(window_id) {
        let link = {
            let mut st = shared.borrow_mut();
            if st.closed {
                return;
            }
            st.frame_requested = true;
            st.display_link.clone()
        };
        if let Some(link) = link {
            unsafe { msg_send!(link.as_ptr(), sel(c"setPaused:"), false => ObjCBool => ()) };
            return;
        }
    }
    dispatch_window_event(
        window_id,
        WindowEvent::Frame {
            timestamp_milliseconds: monotonic_timestamp_milliseconds(),
        },
    );
}

// ---- Dynamic Objective-C subclasses ----

fn into_autoreleased(obj: ObjectPtr) -> Id {
    let ptr = obj.as_ptr();
    core::mem::forget(obj);
    unsafe { msg_send!(ptr, sel(c"autorelease") => Id) }
}

fn send_super_void(this: Id, selector: Sel) {
    let super_cls = get_class(c"UIView");
    if this.is_null() || super_cls.is_null() {
        return;
    }
    let mut sup = ObjcSuper {
        receiver: this,
        super_class: super_cls,
    };
    unsafe {
        msg_send_super!(&raw mut sup, selector => ());
    }
}

fn send_super_id(this: Id, selector: Sel, arg: Id) {
    let super_cls = get_class(c"UIView");
    if this.is_null() || super_cls.is_null() {
        return;
    }
    let mut sup = ObjcSuper {
        receiver: this,
        super_class: super_cls,
    };
    unsafe {
        msg_send_super!(&raw mut sup, selector, arg => Id => ());
    }
}

fn ensure_classes_registered() {
    REGISTER_CLASSES.call_once(|| {
        // 0a. CujuTextPosition => UITextPosition
        let pos_cls =
            if let Some(mut b) = ClassBuilder::new(c"CujuTextPosition", c"UITextPosition") {
                b.add_ivar_usize(IVAR_TEXT_OFFSET);
                b.register()
            } else {
                get_class(c"CujuTextPosition")
            };

        // 0b. CujuTextRange => UITextRange
        let range_cls = if let Some(mut b) = ClassBuilder::new(c"CujuTextRange", c"UITextRange") {
            b.add_ivar_usize(IVAR_RANGE_START);
            b.add_ivar_usize(IVAR_RANGE_END);
            unsafe {
                b.add_method(
                    sel(c"isEmpty"),
                    cuju_text_range_is_empty as *const c_void,
                    c"B@:",
                );
                b.add_method(
                    sel(c"start"),
                    cuju_text_range_start as *const c_void,
                    c"@@:",
                );
                b.add_method(
                    sel(c"end"),
                    cuju_text_range_end as *const c_void,
                    c"@@:",
                );
            }
            b.register()
        } else {
            get_class(c"CujuTextRange")
        };

        // 1. CujuMetalView => UIView (with `+(Class)layerClass` returning `CAMetalLayer`,
        //    conforming to `UIKeyInput` and `UITextInput`)
        let view_cls = if let Some(mut b) = ClassBuilder::new(c"CujuMetalView", c"UIView") {
            b.add_ivar_usize(IVAR_WINDOW_ID);
            b.add_protocol(c"UIKeyInput");
            b.add_protocol(c"UITextInput");
            unsafe {
                b.add_class_method(
                    sel(c"layerClass"),
                    cuju_view_layer_class as *const c_void,
                    c"#@:",
                );
                b.add_method(
                    sel(c"canBecomeFirstResponder"),
                    cuju_view_can_become_first_responder as *const c_void,
                    c"B@:",
                );
                b.add_method(
                    sel(c"layoutSubviews"),
                    cuju_view_layout_subviews as *const c_void,
                    c"v@:",
                );
                b.add_method(
                    sel(c"safeAreaInsetsDidChange"),
                    cuju_view_safe_area_did_change as *const c_void,
                    c"v@:",
                );
                b.add_method(
                    sel(c"traitCollectionDidChange:"),
                    cuju_view_trait_collection_did_change as *const c_void,
                    c"v@:@",
                );
                // Multi-touch handlers
                b.add_method(
                    sel(c"touchesBegan:withEvent:"),
                    cuju_view_touches_began as *const c_void,
                    c"v@:@@",
                );
                b.add_method(
                    sel(c"touchesMoved:withEvent:"),
                    cuju_view_touches_moved as *const c_void,
                    c"v@:@@",
                );
                b.add_method(
                    sel(c"touchesEnded:withEvent:"),
                    cuju_view_touches_ended as *const c_void,
                    c"v@:@@",
                );
                b.add_method(
                    sel(c"touchesCancelled:withEvent:"),
                    cuju_view_touches_cancelled as *const c_void,
                    c"v@:@@",
                );
                // Hardware keyboard handlers (UIKey)
                b.add_method(
                    sel(c"pressesBegan:withEvent:"),
                    cuju_view_presses_began as *const c_void,
                    c"v@:@@",
                );
                b.add_method(
                    sel(c"pressesEnded:withEvent:"),
                    cuju_view_presses_ended as *const c_void,
                    c"v@:@@",
                );
                // UIKeyInput required methods
                b.add_method(
                    sel(c"hasText"),
                    cuju_view_has_text as *const c_void,
                    c"B@:",
                );
                b.add_method(
                    sel(c"insertText:"),
                    cuju_view_insert_text as *const c_void,
                    c"v@:@",
                );
                b.add_method(
                    sel(c"deleteBackward"),
                    cuju_view_delete_backward as *const c_void,
                    c"v@:",
                );
                // UITextInput required methods & properties
                b.add_method(
                    sel(c"inputDelegate"),
                    cuju_view_input_delegate as *const c_void,
                    c"@@:",
                );
                b.add_method(
                    sel(c"setInputDelegate:"),
                    cuju_view_set_input_delegate as *const c_void,
                    c"v@:@",
                );
                b.add_method(
                    sel(c"tokenizer"),
                    cuju_view_tokenizer as *const c_void,
                    c"@@:",
                );
                b.add_method(
                    sel(c"selectedTextRange"),
                    cuju_view_selected_text_range as *const c_void,
                    c"@@:",
                );
                b.add_method(
                    sel(c"setSelectedTextRange:"),
                    cuju_view_set_selected_text_range as *const c_void,
                    c"v@:@",
                );
                b.add_method(
                    sel(c"markedTextRange"),
                    cuju_view_marked_text_range as *const c_void,
                    c"@@:",
                );
                b.add_method(
                    sel(c"markedTextStyle"),
                    cuju_view_marked_text_style as *const c_void,
                    c"@@:",
                );
                b.add_method(
                    sel(c"setMarkedTextStyle:"),
                    cuju_view_set_marked_text_style as *const c_void,
                    c"v@:@",
                );
                b.add_method(
                    sel(c"setMarkedText:selectedRange:"),
                    cuju_view_set_marked_text as *const c_void,
                    c"v@:@{_NSRange=QQ}",
                );
                b.add_method(
                    sel(c"unmarkText"),
                    cuju_view_unmark_text as *const c_void,
                    c"v@:",
                );
                b.add_method(
                    sel(c"beginningOfDocument"),
                    cuju_view_beginning_of_document as *const c_void,
                    c"@@:",
                );
                b.add_method(
                    sel(c"endOfDocument"),
                    cuju_view_end_of_document as *const c_void,
                    c"@@:",
                );
                b.add_method(
                    sel(c"textInRange:"),
                    cuju_view_text_in_range as *const c_void,
                    c"@@:@",
                );
                b.add_method(
                    sel(c"replaceRange:withText:"),
                    cuju_view_replace_range_with_text as *const c_void,
                    c"v@:@@",
                );
                b.add_method(
                    sel(c"textRangeFromPosition:toPosition:"),
                    cuju_view_text_range_from_position as *const c_void,
                    c"@@:@@",
                );
                b.add_method(
                    sel(c"positionFromPosition:offset:"),
                    cuju_view_position_from_position_offset as *const c_void,
                    c"@@:@q",
                );
                b.add_method(
                    sel(c"positionFromPosition:inDirection:offset:"),
                    cuju_view_position_from_position_in_direction as *const c_void,
                    c"@@:@qq",
                );
                b.add_method(
                    sel(c"comparePosition:toPosition:"),
                    cuju_view_compare_position as *const c_void,
                    c"q@:@@",
                );
                b.add_method(
                    sel(c"offsetFromPosition:toPosition:"),
                    cuju_view_offset_from_position as *const c_void,
                    c"q@:@@",
                );
                b.add_method(
                    sel(c"positionWithinRange:farthestInDirection:"),
                    cuju_view_position_within_range_farthest as *const c_void,
                    c"@@:@q",
                );
                b.add_method(
                    sel(c"characterRangeByExtendingPosition:inDirection:"),
                    cuju_view_character_range_by_extending as *const c_void,
                    c"@@:@q",
                );
                b.add_method(
                    sel(c"baseWritingDirectionForPosition:inDirection:"),
                    cuju_view_base_writing_direction as *const c_void,
                    c"q@:@q",
                );
                b.add_method(
                    sel(c"setBaseWritingDirection:forRange:"),
                    cuju_view_set_base_writing_direction as *const c_void,
                    c"v@:q@",
                );
                b.add_method(
                    sel(c"firstRectForRange:"),
                    cuju_view_first_rect_for_range as *const c_void,
                    c"{CGRect={CGPoint=dd}{CGSize=dd}}@:@",
                );
                b.add_method(
                    sel(c"caretRectForPosition:"),
                    cuju_view_caret_rect_for_position as *const c_void,
                    c"{CGRect={CGPoint=dd}{CGSize=dd}}@:@",
                );
                b.add_method(
                    sel(c"selectionRectsForRange:"),
                    cuju_view_selection_rects_for_range as *const c_void,
                    c"@@:@",
                );
                b.add_method(
                    sel(c"closestPositionToPoint:"),
                    cuju_view_closest_position_to_point as *const c_void,
                    c"@@:{CGPoint=dd}",
                );
                b.add_method(
                    sel(c"closestPositionToPoint:withinRange:"),
                    cuju_view_closest_position_to_point_within_range as *const c_void,
                    c"@@:{CGPoint=dd}@",
                );
                b.add_method(
                    sel(c"characterRangeAtPoint:"),
                    cuju_view_character_range_at_point as *const c_void,
                    c"@@:{CGPoint=dd}",
                );
            }
            b.register()
        } else {
            get_class(c"CujuMetalView")
        };

        // 2. CujuDisplayLinkTarget => NSObject
        let dl_cls =
            if let Some(mut b) = ClassBuilder::new(c"CujuDisplayLinkTarget", c"NSObject") {
                b.add_ivar_usize(IVAR_WINDOW_ID);
                unsafe {
                    b.add_method(
                        sel(c"onDisplayLink:"),
                        cuju_display_link_tick as *const c_void,
                        c"v@:@",
                    );
                }
                b.register()
            } else {
                get_class(c"CujuDisplayLinkTarget")
            };

        // 3. CujuNotificationObserver => NSObject
        let obs_cls =
            if let Some(mut b) = ClassBuilder::new(c"CujuNotificationObserver", c"NSObject") {
                b.add_ivar_usize(IVAR_WINDOW_ID);
                unsafe {
                    b.add_method(
                        sel(c"onKeyboardWillChangeFrame:"),
                        cuju_obs_keyboard_change as *const c_void,
                        c"v@:@",
                    );
                    b.add_method(
                        sel(c"onKeyboardWillHide:"),
                        cuju_obs_keyboard_hide as *const c_void,
                        c"v@:@",
                    );
                    b.add_method(
                        sel(c"onAppearanceDidChange:"),
                        cuju_obs_appearance_change as *const c_void,
                        c"v@:@",
                    );
                    b.add_method(
                        sel(c"onReduceTransparencyDidChange:"),
                        cuju_obs_transparency_change as *const c_void,
                        c"v@:@",
                    );
                }
                b.register()
            } else {
                get_class(c"CujuNotificationObserver")
            };

        unsafe {
            TEXT_POSITION_CLASS = pos_cls;
            TEXT_RANGE_CLASS = range_cls;
            VIEW_CLASS = view_cls;
            DISPLAY_LINK_TARGET_CLASS = dl_cls;
            NOTIFICATION_OBSERVER_CLASS = obs_cls;
        }
    });
}

fn make_text_position(offset: usize) -> Id {
    let cls = unsafe { TEXT_POSITION_CLASS };
    if cls.is_null() {
        return NIL;
    }
    let raw = unsafe {
        let a = msg_send!(cls, sel(c"alloc") => Id);
        msg_send!(a, sel(c"init") => Id)
    };
    let Some(obj) = (unsafe { ObjectPtr::from_owned(raw) }) else {
        return NIL;
    };
    unsafe { set_ivar_usize(obj.as_ptr(), IVAR_TEXT_OFFSET, offset) };
    into_autoreleased(obj)
}

fn make_text_range(start: usize, end: usize) -> Id {
    let cls = unsafe { TEXT_RANGE_CLASS };
    if cls.is_null() {
        return NIL;
    }
    let raw = unsafe {
        let a = msg_send!(cls, sel(c"alloc") => Id);
        msg_send!(a, sel(c"init") => Id)
    };
    let Some(obj) = (unsafe { ObjectPtr::from_owned(raw) }) else {
        return NIL;
    };
    let (lo, hi) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    unsafe {
        set_ivar_usize(obj.as_ptr(), IVAR_RANGE_START, lo);
        set_ivar_usize(obj.as_ptr(), IVAR_RANGE_END, hi);
    }
    into_autoreleased(obj)
}

fn read_text_position(pos: Id) -> Option<usize> {
    let cls = unsafe { TEXT_POSITION_CLASS };
    if pos.is_null() || cls.is_null() {
        return None;
    }
    let ok = unsafe { msg_send!(pos, sel(c"isKindOfClass:"), cls => Id => ObjCBool) };
    if !ok {
        return None;
    }
    Some(unsafe { get_ivar_usize(pos, IVAR_TEXT_OFFSET) })
}

fn read_text_range(range: Id) -> Option<(usize, usize)> {
    let cls = unsafe { TEXT_RANGE_CLASS };
    if range.is_null() || cls.is_null() {
        return None;
    }
    let ok = unsafe { msg_send!(range, sel(c"isKindOfClass:"), cls => Id => ObjCBool) };
    if !ok {
        return None;
    }
    let start = unsafe { get_ivar_usize(range, IVAR_RANGE_START) };
    let end = unsafe { get_ivar_usize(range, IVAR_RANGE_END) };
    Some((start, end))
}

extern "C" fn cuju_text_range_is_empty(this: Id, _sel: Sel) -> ObjCBool {
    let start = unsafe { get_ivar_usize(this, IVAR_RANGE_START) };
    let end = unsafe { get_ivar_usize(this, IVAR_RANGE_END) };
    start == end
}

extern "C" fn cuju_text_range_start(this: Id, _sel: Sel) -> Id {
    let start = unsafe { get_ivar_usize(this, IVAR_RANGE_START) };
    make_text_position(start)
}

extern "C" fn cuju_text_range_end(this: Id, _sel: Sel) -> Id {
    let end = unsafe { get_ivar_usize(this, IVAR_RANGE_END) };
    make_text_position(end)
}

extern "C" fn cuju_view_layer_class(_cls: Id, _sel: Sel) -> Class {
    get_class(c"CAMetalLayer")
}

extern "C" fn cuju_view_can_become_first_responder(_this: Id, _sel: Sel) -> ObjCBool {
    YES
}

extern "C" fn cuju_view_layout_subviews(this: Id, _sel: Sel) {
    send_super_void(this, sel(c"layoutSubviews"));
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    refresh_view_geometry(window_id, this);
}

extern "C" fn cuju_view_safe_area_did_change(this: Id, _sel: Sel) {
    send_super_void(this, sel(c"safeAreaInsetsDidChange"));
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    refresh_safe_area_and_popups(window_id, this);
}

extern "C" fn cuju_view_trait_collection_did_change(this: Id, _sel: Sel, prev_traits: Id) {
    send_super_id(this, sel(c"traitCollectionDidChange:"), prev_traits);
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let Some(shared) = lookup_window(window_id) else {
        return;
    };
    let (win_obj, prev_dark, material) = {
        let st = shared.borrow();
        if st.closed {
            return;
        }
        (st.ui_window.clone(), st.dark, st.current_material)
    };
    let (appearance, _) = read_system_appearance(win_obj.as_ref().map(ObjectPtr::as_ptr));
    let traits_changed = if !prev_traits.is_null() {
        let cur_traits = unsafe { msg_send!(this, sel(c"traitCollection") => Id) };
        if !cur_traits.is_null() {
            let old_style = unsafe { msg_send!(prev_traits, sel(c"userInterfaceStyle") => isize) };
            let new_style = unsafe { msg_send!(cur_traits, sel(c"userInterfaceStyle") => isize) };
            let old_contrast =
                unsafe { msg_send!(prev_traits, sel(c"accessibilityContrast") => isize) };
            let new_contrast =
                unsafe { msg_send!(cur_traits, sel(c"accessibilityContrast") => isize) };
            old_style != new_style || old_contrast != new_contrast
        } else {
            false
        }
    } else {
        false
    };
    if appearance.dark != prev_dark || traits_changed {
        shared.borrow_mut().dark = appearance.dark;
        if material != WindowMaterial::None {
            apply_backdrop_material(&shared, material);
        }
        dispatch_window_event(window_id, WindowEvent::Appearance(appearance));
    }
}

extern "C" fn cuju_view_touches_began(this: Id, _sel: Sel, touches: Id, _event: Id) {
    handle_ui_touches(this, touches, TouchPhase::Began);
}

extern "C" fn cuju_view_touches_moved(this: Id, _sel: Sel, touches: Id, _event: Id) {
    handle_ui_touches(this, touches, TouchPhase::Moved);
}

extern "C" fn cuju_view_touches_ended(this: Id, _sel: Sel, touches: Id, _event: Id) {
    handle_ui_touches(this, touches, TouchPhase::Ended);
}

extern "C" fn cuju_view_touches_cancelled(this: Id, _sel: Sel, touches: Id, _event: Id) {
    handle_ui_touches(this, touches, TouchPhase::Cancelled);
}

extern "C" fn cuju_view_presses_began(this: Id, _sel: Sel, presses: Id, _event: Id) {
    handle_ui_presses(this, presses, true);
}

extern "C" fn cuju_view_presses_ended(this: Id, _sel: Sel, presses: Id, _event: Id) {
    handle_ui_presses(this, presses, false);
}

extern "C" fn cuju_view_has_text(this: Id, _sel: Sel) -> ObjCBool {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    if let Some(shared) = lookup_window(window_id) {
        let st = shared.borrow();
        !st.document_text.is_empty() || !st.marked_text.is_empty() || st.ime_rect.enabled
    } else {
        YES
    }
}

extern "C" fn cuju_view_insert_text(this: Id, _sel: Sel, ns_text: Id) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let text = unsafe { nsstring_to_string(ns_text) };
    let had_marked = if let Some(shared) = lookup_window(window_id) {
        let mut st = shared.borrow_mut();
        let had = !st.marked_text.is_empty();
        st.marked_text.clear();
        st.append_document_text(&text);
        had
    } else {
        return;
    };

    if had_marked {
        dispatch_window_event(
            window_id,
            WindowEvent::ImePreedit {
                cursor_start: 0,
                cursor_end: 0,
                text: String::new(),
            },
        );
    }
    if !text.is_empty() {
        dispatch_window_event(window_id, WindowEvent::TextInput { text });
    }
}

extern "C" fn cuju_view_delete_backward(this: Id, _sel: Sel) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    if let Some(shared) = lookup_window(window_id) {
        let mut st = shared.borrow_mut();
        st.document_text.pop();
        let end = st.document_utf16_len();
        st.selected_utf16_range = (end, end);
    }
    dispatch_window_event(
        window_id,
        WindowEvent::KeyDown {
            key_code: vk::BACKSPACE,
            modifiers: KeyModifiers::empty(),
            repeat: false,
        },
    );
    dispatch_window_event(
        window_id,
        WindowEvent::KeyUp {
            key_code: vk::BACKSPACE,
            modifiers: KeyModifiers::empty(),
        },
    );
}

extern "C" fn cuju_view_input_delegate(this: Id, _sel: Sel) -> Id {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    lookup_window(window_id).map_or(NIL, |shared| shared.borrow().input_delegate)
}

extern "C" fn cuju_view_set_input_delegate(this: Id, _sel: Sel, delegate: Id) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    if let Some(shared) = lookup_window(window_id) {
        shared.borrow_mut().input_delegate = delegate;
    }
}

extern "C" fn cuju_view_tokenizer(this: Id, _sel: Sel) -> Id {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    if let Some(shared) = lookup_window(window_id)
        && let Some(existing) = shared.borrow().text_tokenizer.as_ref().map(ObjectPtr::as_ptr)
    {
        return existing;
    }
    let tok_cls = get_class(c"UITextInputStringTokenizer");
    if tok_cls.is_null() {
        return NIL;
    }
    let raw = unsafe {
        let a = msg_send!(tok_cls, sel(c"alloc") => Id);
        msg_send!(a, sel(c"initWithTextInput:"), this => Id => Id)
    };
    let Some(tok) = (unsafe { ObjectPtr::from_owned(raw) }) else {
        return NIL;
    };
    if let Some(shared) = lookup_window(window_id) {
        let mut st = shared.borrow_mut();
        if !st.closed {
            let ptr = tok.as_ptr();
            st.text_tokenizer = Some(tok);
            return ptr;
        }
    }
    into_autoreleased(tok)
}

extern "C" fn cuju_view_selected_text_range(this: Id, _sel: Sel) -> Id {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let (start, end) = lookup_window(window_id).map_or((0, 0), |shared| {
        let st = shared.borrow();
        let max_len = st.total_utf16_len();
        (
            st.selected_utf16_range.0.min(max_len),
            st.selected_utf16_range.1.min(max_len),
        )
    });
    make_text_range(start, end)
}

extern "C" fn cuju_view_set_selected_text_range(this: Id, _sel: Sel, range: Id) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let Some((start, end)) = read_text_range(range) else {
        return;
    };
    if let Some(shared) = lookup_window(window_id) {
        let mut st = shared.borrow_mut();
        let max_len = st.total_utf16_len();
        st.selected_utf16_range = (start.min(max_len), end.min(max_len));
    }
}

extern "C" fn cuju_view_marked_text_range(this: Id, _sel: Sel) -> Id {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let Some(shared) = lookup_window(window_id) else {
        return NIL;
    };
    let (doc_len, marked_len) = {
        let st = shared.borrow();
        (st.document_utf16_len(), st.marked_text.encode_utf16().count())
    };
    if marked_len == 0 {
        NIL
    } else {
        make_text_range(doc_len, doc_len + marked_len)
    }
}

extern "C" fn cuju_view_marked_text_style(this: Id, _sel: Sel) -> Id {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    lookup_window(window_id).map_or(NIL, |shared| {
        shared
            .borrow()
            .marked_text_style
            .as_ref()
            .map_or(NIL, ObjectPtr::as_ptr)
    })
}

extern "C" fn cuju_view_set_marked_text_style(this: Id, _sel: Sel, style: Id) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let copied = if style.is_null() {
        None
    } else {
        let copy_raw = unsafe { msg_send!(style, sel(c"copy") => Id) };
        unsafe { ObjectPtr::from_owned(copy_raw) }
    };
    if let Some(shared) = lookup_window(window_id) {
        shared.borrow_mut().marked_text_style = copied;
    }
}

extern "C" fn cuju_view_set_marked_text(
    this: Id,
    _sel: Sel,
    ns_marked_text: Id,
    selected_range: NSRange,
) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let marked = unsafe { nsstring_to_string(ns_marked_text) };

    // Convert UTF-16 `selectedRange` into safe UTF-8 byte offsets via `utf16_index_to_utf8_byte`.
    let utf16_start = if selected_range.location == NSRange::NOT_FOUND {
        0
    } else {
        selected_range.location
    };
    let utf16_end = utf16_start.saturating_add(selected_range.length);
    let cursor_start = utf16_index_to_utf8_byte(&marked, utf16_start) as u32;
    let cursor_end = utf16_index_to_utf8_byte(&marked, utf16_end) as u32;

    if let Some(shared) = lookup_window(window_id) {
        let mut st = shared.borrow_mut();
        let doc_len = st.document_utf16_len();
        let marked_utf16_len = marked.encode_utf16().count();
        st.marked_text = marked.clone();
        st.selected_utf16_range = (
            doc_len + utf16_start.min(marked_utf16_len),
            doc_len + utf16_end.min(marked_utf16_len),
        );
    }

    dispatch_window_event(
        window_id,
        WindowEvent::ImePreedit {
            cursor_start,
            cursor_end,
            text: marked,
        },
    );
}

extern "C" fn cuju_view_unmark_text(this: Id, _sel: Sel) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let committed = if let Some(shared) = lookup_window(window_id) {
        let mut st = shared.borrow_mut();
        let prev = std::mem::take(&mut st.marked_text);
        st.append_document_text(&prev);
        prev
    } else {
        return;
    };

    if !committed.is_empty() {
        dispatch_window_event(
            window_id,
            WindowEvent::ImePreedit {
                cursor_start: 0,
                cursor_end: 0,
                text: String::new(),
            },
        );
        dispatch_window_event(window_id, WindowEvent::TextInput { text: committed });
    }
}

extern "C" fn cuju_view_beginning_of_document(_this: Id, _sel: Sel) -> Id {
    make_text_position(0)
}

extern "C" fn cuju_view_end_of_document(this: Id, _sel: Sel) -> Id {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let len = lookup_window(window_id).map_or(0, |shared| shared.borrow().total_utf16_len());
    make_text_position(len)
}

extern "C" fn cuju_view_text_in_range(this: Id, _sel: Sel, range: Id) -> Id {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let Some((start, end)) = read_text_range(range) else {
        return nsstring_from_str("").map_or(NIL, into_autoreleased);
    };
    let slice_str = lookup_window(window_id).map_or_else(String::new, |shared| {
        let st = shared.borrow();
        let combined = if st.marked_text.is_empty() {
            st.document_text.clone()
        } else {
            let mut s = String::with_capacity(st.document_text.len() + st.marked_text.len());
            s.push_str(&st.document_text);
            s.push_str(&st.marked_text);
            s
        };
        let b_start = utf16_index_to_utf8_byte(&combined, start);
        let b_end = utf16_index_to_utf8_byte(&combined, end).max(b_start);
        combined[b_start..b_end].to_owned()
    });
    nsstring_from_str(&slice_str).map_or(NIL, into_autoreleased)
}

extern "C" fn cuju_view_replace_range_with_text(this: Id, _sel: Sel, range: Id, ns_text: Id) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let text = unsafe { nsstring_to_string(ns_text) };
    if let Some(shared) = lookup_window(window_id) {
        let mut st = shared.borrow_mut();
        st.marked_text.clear();
        if let Some((start, end)) = read_text_range(range) {
            let b_start = utf16_index_to_utf8_byte(&st.document_text, start);
            let b_end = utf16_index_to_utf8_byte(&st.document_text, end).max(b_start);
            st.document_text.replace_range(b_start..b_end, &text);
            st.cap_document_text();
            let new_end = st.document_utf16_len();
            st.selected_utf16_range = (new_end, new_end);
        } else {
            st.append_document_text(&text);
        }
    }
    if !text.is_empty() {
        dispatch_window_event(window_id, WindowEvent::TextInput { text });
    }
}

extern "C" fn cuju_view_text_range_from_position(
    _this: Id,
    _sel: Sel,
    from_pos: Id,
    to_pos: Id,
) -> Id {
    let (Some(a), Some(b)) = (read_text_position(from_pos), read_text_position(to_pos)) else {
        return NIL;
    };
    make_text_range(a, b)
}

extern "C" fn cuju_view_position_from_position_offset(
    this: Id,
    _sel: Sel,
    position: Id,
    offset: isize,
) -> Id {
    let Some(base) = read_text_position(position) else {
        return NIL;
    };
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let max_len = lookup_window(window_id).map_or(0, |shared| shared.borrow().total_utf16_len());
    let next = (base as isize).checked_add(offset);
    match next {
        Some(n) if n >= 0 && (n as usize) <= max_len => make_text_position(n as usize),
        _ => NIL,
    }
}

extern "C" fn cuju_view_position_from_position_in_direction(
    this: Id,
    _sel: Sel,
    position: Id,
    direction: isize,
    offset: isize,
) -> Id {
    let signed = match direction {
        uikit::TEXT_LAYOUT_DIRECTION_LEFT | uikit::TEXT_LAYOUT_DIRECTION_UP => -offset,
        _ => offset,
    };
    cuju_view_position_from_position_offset(this, _sel, position, signed)
}

extern "C" fn cuju_view_compare_position(
    _this: Id,
    _sel: Sel,
    pos_a: Id,
    pos_b: Id,
) -> isize {
    let a = read_text_position(pos_a).unwrap_or(0);
    let b = read_text_position(pos_b).unwrap_or(0);
    if a < b {
        uikit::NS_ORDERED_ASCENDING
    } else if a > b {
        uikit::NS_ORDERED_DESCENDING
    } else {
        uikit::NS_ORDERED_SAME
    }
}

extern "C" fn cuju_view_offset_from_position(
    _this: Id,
    _sel: Sel,
    from_pos: Id,
    to_pos: Id,
) -> isize {
    let a = read_text_position(from_pos).unwrap_or(0) as isize;
    let b = read_text_position(to_pos).unwrap_or(0) as isize;
    b.saturating_sub(a)
}

extern "C" fn cuju_view_position_within_range_farthest(
    _this: Id,
    _sel: Sel,
    range: Id,
    direction: isize,
) -> Id {
    let Some((start, end)) = read_text_range(range) else {
        return NIL;
    };
    let offset = match direction {
        uikit::TEXT_LAYOUT_DIRECTION_LEFT | uikit::TEXT_LAYOUT_DIRECTION_UP => start,
        _ => end,
    };
    make_text_position(offset)
}

extern "C" fn cuju_view_character_range_by_extending(
    this: Id,
    _sel: Sel,
    position: Id,
    direction: isize,
) -> Id {
    let Some(pos) = read_text_position(position) else {
        return NIL;
    };
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let max_len = lookup_window(window_id).map_or(0, |shared| shared.borrow().total_utf16_len());
    let clamped = pos.min(max_len);
    match direction {
        uikit::TEXT_LAYOUT_DIRECTION_LEFT | uikit::TEXT_LAYOUT_DIRECTION_UP => {
            make_text_range(0, clamped)
        }
        _ => make_text_range(clamped, max_len),
    }
}

extern "C" fn cuju_view_base_writing_direction(
    _this: Id,
    _sel: Sel,
    _position: Id,
    _direction: isize,
) -> isize {
    uikit::WRITING_DIRECTION_LEFT_TO_RIGHT
}

extern "C" fn cuju_view_set_base_writing_direction(
    _this: Id,
    _sel: Sel,
    _writing_direction: isize,
    _range: Id,
) {
}

extern "C" fn cuju_view_selection_rects_for_range(_this: Id, _sel: Sel, _range: Id) -> Id {
    let arr_cls = get_class(c"NSArray");
    if arr_cls.is_null() {
        NIL
    } else {
        unsafe { msg_send!(arr_cls, sel(c"array") => Id) }
    }
}

extern "C" fn cuju_view_closest_position_to_point(this: Id, _sel: Sel, _point: CGPoint) -> Id {
    cuju_view_end_of_document(this, _sel)
}

extern "C" fn cuju_view_closest_position_to_point_within_range(
    this: Id,
    _sel: Sel,
    _point: CGPoint,
    range: Id,
) -> Id {
    if let Some((_start, end)) = read_text_range(range) {
        make_text_position(end)
    } else {
        cuju_view_end_of_document(this, _sel)
    }
}

extern "C" fn cuju_view_character_range_at_point(this: Id, _sel: Sel, _point: CGPoint) -> Id {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let len = lookup_window(window_id).map_or(0, |shared| shared.borrow().total_utf16_len());
    make_text_range(len, len)
}

extern "C" fn cuju_view_first_rect_for_range(this: Id, _sel: Sel, _range: Id) -> CGRect {
    ime_cg_rect_for_view(this)
}

extern "C" fn cuju_view_caret_rect_for_position(this: Id, _sel: Sel, _pos: Id) -> CGRect {
    ime_cg_rect_for_view(this)
}

fn ime_cg_rect_for_view(view: Id) -> CGRect {
    let window_id = unsafe { get_ivar_usize(view, IVAR_WINDOW_ID) } as u64;
    if let Some(shared) = lookup_window(window_id) {
        let r = shared.borrow().ime_rect;
        CGRect::new(
            f64::from(r.x),
            f64::from(r.y),
            f64::from(r.width.max(1.0)),
            f64::from(r.height.max(1.0)),
        )
    } else {
        CGRect::ZERO
    }
}

extern "C" fn cuju_display_link_tick(this: Id, _sel: Sel, link: Id) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let (invalidate, pause, should_emit) = if let Some(shared) = lookup_window(window_id) {
        let mut st = shared.borrow_mut();
        if st.closed {
            (true, false, false)
        } else {
            let wanted = st.frame_requested;
            st.frame_requested = false;
            (false, !wanted, wanted)
        }
    } else {
        (true, false, false)
    };

    if invalidate {
        unsafe { msg_send!(link, sel(c"invalidate") => ()) };
        return;
    }
    if pause {
        unsafe { msg_send!(link, sel(c"setPaused:"), true => ObjCBool => ()) };
    }
    if should_emit {
        dispatch_window_event(
            window_id,
            WindowEvent::Frame {
                timestamp_milliseconds: monotonic_timestamp_milliseconds(),
            },
        );
    }
}

extern "C" fn cuju_obs_keyboard_change(this: Id, _sel: Sel, notification: Id) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let Some(shared) = lookup_window(window_id) else {
        return;
    };
    let _pool = AutoreleasePool::push();
    if notification.is_null() {
        return;
    }
    let user_info = unsafe { msg_send!(notification, sel(c"userInfo") => Id) };
    if user_info.is_null() {
        return;
    }

    let Some(frame_key) = nsstring_from_str("UIKeyboardFrameEndUserInfoKey") else {
        return;
    };
    let frame_val =
        unsafe { msg_send!(user_info, sel(c"objectForKey:"), frame_key.as_ptr() => Id => Id) };
    if frame_val.is_null() {
        return;
    }
    let screen_rect = unsafe { msg_send!(frame_val, sel(c"CGRectValue") => CGRect) };

    let duration_secs = nsstring_from_str("UIKeyboardAnimationDurationUserInfoKey")
        .map(|k| unsafe { msg_send!(user_info, sel(c"objectForKey:"), k.as_ptr() => Id => Id) })
        .filter(|&v| !v.is_null())
        .map_or(0.25, |v| unsafe { msg_send!(v, sel(c"doubleValue") => f64) });

    let (win_obj, view_obj) = {
        let st = shared.borrow();
        (st.ui_window.clone(), st.ui_view.clone())
    };
    let win_rect = if let Some(ref win) = win_obj {
        unsafe {
            msg_send!(
                win.as_ptr(),
                sel(c"convertRect:fromWindow:"),
                screen_rect => CGRect,
                NIL => Id
                => CGRect
            )
        }
    } else {
        screen_rect
    };
    let local_rect = if let Some(ref view) = view_obj {
        unsafe {
            msg_send!(
                view.as_ptr(),
                sel(c"convertRect:fromView:"),
                win_rect => CGRect,
                NIL => Id
                => CGRect
            )
        }
    } else {
        win_rect
    };

    {
        let mut st = shared.borrow_mut();
        let win_bounds = [0.0, 0.0, st.logical_size[0], st.logical_size[1]];
        let kb_frame = [
            local_rect.origin.x as f32,
            local_rect.origin.y as f32,
            local_rect.size.width as f32,
            local_rect.size.height as f32,
        ];
        st.keyboard
            .update_from_window_frame(win_bounds, kb_frame, duration_secs);
    }
    reposition_child_popups(window_id);
}

extern "C" fn cuju_obs_keyboard_hide(this: Id, _sel: Sel, _notification: Id) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    if let Some(shared) = lookup_window(window_id) {
        shared.borrow_mut().keyboard.clear();
        reposition_child_popups(window_id);
    }
}

extern "C" fn cuju_obs_appearance_change(this: Id, _sel: Sel, _notification: Id) {
    let window_id = unsafe { get_ivar_usize(this, IVAR_WINDOW_ID) } as u64;
    let Some(shared) = lookup_window(window_id) else {
        return;
    };
    let (win_obj, material) = {
        let st = shared.borrow();
        if st.closed {
            return;
        }
        (st.ui_window.clone(), st.current_material)
    };
    let (appearance, _) = read_system_appearance(win_obj.as_ref().map(ObjectPtr::as_ptr));
    let dark_changed = {
        let mut st = shared.borrow_mut();
        let changed = st.dark != appearance.dark;
        st.dark = appearance.dark;
        changed
    };
    if dark_changed && material != WindowMaterial::None {
        apply_backdrop_material(&shared, material);
    }
    dispatch_window_event(window_id, WindowEvent::Appearance(appearance));
}

extern "C" fn cuju_obs_transparency_change(_this: Id, _sel: Sel, _notification: Id) {
    let reduce = unsafe { UIAccessibilityIsReduceTransparencyEnabled() };
    let has_glass = has_glass_effect_class();
    for wid in all_live_window_ids() {
        let Some(shared) = lookup_window(wid) else {
            continue;
        };
        let (material, support) = {
            let st = shared.borrow();
            if st.closed {
                continue;
            }
            let support =
                resolve_window_material(st.current_material, st.dark, reduce, has_glass).support;
            (st.current_material, support)
        };
        apply_backdrop_material(&shared, material);
        dispatch_window_event(wid, WindowEvent::MaterialSupportChanged(support));
    }
}

fn handle_ui_touches(view: Id, touches: Id, fallback_phase: TouchPhase) {
    let window_id = unsafe { get_ivar_usize(view, IVAR_WINDOW_ID) } as u64;
    let Some(shared) = lookup_window(window_id) else {
        return;
    };
    if touches.is_null() {
        return;
    }

    let arr = unsafe { msg_send!(touches, sel(c"allObjects") => Id) };
    if arr.is_null() {
        return;
    }
    let count = unsafe { msg_send!(arr, sel(c"count") => usize) };
    let mut samples = Vec::with_capacity(count);
    for i in 0..count {
        let t = unsafe { msg_send!(arr, sel(c"objectAtIndex:"), i => usize => Id) };
        if t.is_null() {
            continue;
        }
        let loc = unsafe { msg_send!(t, sel(c"locationInView:"), view => Id => CGPoint) };
        let phase_raw = unsafe { msg_send!(t, sel(c"phase") => isize) };
        let tap_count = unsafe { msg_send!(t, sel(c"tapCount") => usize) } as u32;
        let kind_raw = unsafe { msg_send!(t, sel(c"type") => isize) };
        let force = (unsafe { msg_send!(t, sel(c"force") => CGFloat) }) as f32;
        let max_force = (unsafe { msg_send!(t, sel(c"maximumPossibleForce") => CGFloat) }) as f32;
        let altitude_rad = (unsafe { msg_send!(t, sel(c"altitudeAngle") => CGFloat) }) as f32;
        let azimuth_rad =
            (unsafe { msg_send!(t, sel(c"azimuthAngleInView:"), view => Id => CGFloat) }) as f32;

        samples.push(TouchSample {
            touch_id: t as usize,
            x: loc.x as f32,
            y: loc.y as f32,
            phase: match fallback_phase {
                TouchPhase::Cancelled => TouchPhase::Cancelled,
                _ => TouchPhase::from_uikit(phase_raw),
            },
            tap_count: tap_count.max(1),
            kind: TouchKind::from_uikit(kind_raw),
            force,
            max_force,
            altitude_rad,
            azimuth_rad,
        });
    }

    let events = shared
        .borrow_mut()
        .touch_tracker
        .process_touches(&samples, KeyModifiers::empty());
    for ev in events {
        dispatch_window_event(window_id, ev);
    }
}

fn handle_ui_presses(view: Id, presses: Id, is_down: bool) {
    let window_id = unsafe { get_ivar_usize(view, IVAR_WINDOW_ID) } as u64;
    if presses.is_null() {
        return;
    }
    let arr = unsafe { msg_send!(presses, sel(c"allObjects") => Id) };
    if arr.is_null() {
        return;
    }
    let count = unsafe { msg_send!(arr, sel(c"count") => usize) };
    for i in 0..count {
        let press = unsafe { msg_send!(arr, sel(c"objectAtIndex:"), i => usize => Id) };
        if press.is_null() || !unsafe { responds_to_selector(press, sel(c"key")) } {
            continue;
        }
        let ui_key = unsafe { msg_send!(press, sel(c"key") => Id) };
        if ui_key.is_null() {
            continue;
        }
        let usage = (unsafe { msg_send!(ui_key, sel(c"keyCode") => isize) }) as u32;
        let mods_raw = (unsafe { msg_send!(ui_key, sel(c"modifierFlags") => isize) }) as u64;
        let chars_id = unsafe { msg_send!(ui_key, sel(c"characters") => Id) };
        let chars_ign_id = unsafe { msg_send!(ui_key, sel(c"charactersIgnoringModifiers") => Id) };
        let chars = unsafe { nsstring_to_string(chars_id) };
        let chars_ign = unsafe { nsstring_to_string(chars_ign_id) };

        let translated = translate_ui_key(usage, mods_raw, &chars, &chars_ign, is_down);
        if is_down {
            dispatch_window_event(
                window_id,
                WindowEvent::KeyDown {
                    key_code: translated.key_code,
                    modifiers: translated.modifiers,
                    repeat: false,
                },
            );
            if let Some(text) = translated.text {
                dispatch_window_event(window_id, WindowEvent::TextInput { text });
            }
        } else {
            dispatch_window_event(
                window_id,
                WindowEvent::KeyUp {
                    key_code: translated.key_code,
                    modifiers: translated.modifiers,
                },
            );
        }
    }
}

fn refresh_view_geometry(window_id: u64, view: Id) {
    let Some(shared) = lookup_window(window_id) else {
        return;
    };
    let frame = unsafe { msg_send!(view, sel(c"frame") => CGRect) };
    let bounds = unsafe { msg_send!(view, sel(c"bounds") => CGRect) };
    let scale = (unsafe { msg_send!(view, sel(c"contentScaleFactor") => CGFloat) }) as f32;
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let width_pixels = ((bounds.size.width as f32) * scale).round().max(1.0) as u32;
    let height_pixels = ((bounds.size.height as f32) * scale).round().max(1.0) as u32;
    let safe_raw = unsafe { msg_send!(view, sel(c"safeAreaInsets") => UIEdgeInsets) };

    let (metal_layer, backdrop_clip, backdrop_eff, changed) = {
        let mut st = shared.borrow_mut();
        st.logical_size = [bounds.size.width as f32, bounds.size.height as f32];
        st.safe_area = SafeAreaInsets::sanitized(
            safe_raw.top as f32,
            safe_raw.left as f32,
            safe_raw.bottom as f32,
            safe_raw.right as f32,
        );
        let next_size = SurfaceSize {
            width: width_pixels,
            height: height_pixels,
        };
        let did_change = st.surface_size != next_size || (st.scale_factor - scale).abs() > 1e-4;
        st.surface_size = next_size;
        st.scale_factor = scale;
        (
            st.metal_layer.clone(),
            st.backdrop_clip_view.clone(),
            st.backdrop_effect_view.clone(),
            did_change,
        )
    };

    if let Some(ref layer) = metal_layer {
        unsafe {
            msg_send!(layer.as_ptr(), sel(c"setContentsScale:"), f64::from(scale) => CGFloat => ());
            msg_send!(
                layer.as_ptr(),
                sel(c"setDrawableSize:"),
                CGSize::new(f64::from(width_pixels), f64::from(height_pixels)) => CGSize
                => ()
            );
        }
    }
    if let Some(ref clip) = backdrop_clip {
        unsafe {
            msg_send!(clip.as_ptr(), sel(c"setFrame:"), frame => CGRect => ());
        }
    }
    if let Some(ref eff) = backdrop_eff {
        let eff_bounds = CGRect::new(0.0, 0.0, frame.size.width, frame.size.height);
        unsafe {
            msg_send!(eff.as_ptr(), sel(c"setFrame:"), eff_bounds => CGRect => ());
        }
    }

    if changed {
        dispatch_window_event(
            window_id,
            WindowEvent::Resize {
                width_pixels,
                height_pixels,
                scale,
            },
        );
        reposition_child_popups(window_id);
    }
}

fn refresh_safe_area_and_popups(window_id: u64, view: Id) {
    let Some(shared) = lookup_window(window_id) else {
        return;
    };
    let safe_raw = unsafe { msg_send!(view, sel(c"safeAreaInsets") => UIEdgeInsets) };
    shared.borrow_mut().safe_area = SafeAreaInsets::sanitized(
        safe_raw.top as f32,
        safe_raw.left as f32,
        safe_raw.bottom as f32,
        safe_raw.right as f32,
    );
    reposition_child_popups(window_id);
}

fn reposition_child_popups(owner_id: u64) {
    let Some(owner_shared) = lookup_window(owner_id) else {
        return;
    };
    let (root_size, safe_area, keyboard, scale, children) = {
        let st = owner_shared.borrow();
        (
            st.logical_size,
            st.safe_area,
            st.keyboard,
            st.scale_factor,
            st.child_popups.clone(),
        )
    };
    for popup_wid in children {
        let Some(popup_shared) = lookup_window(popup_wid) else {
            continue;
        };
        let req_opt = popup_shared.borrow().popup_request;
        let Some(req) = req_opt else {
            continue;
        };
        let (placement, frame) = compute_ios_popup_placement(
            &req,
            [0.0, 0.0],
            root_size,
            safe_area,
            &keyboard,
            scale,
        );
        apply_popup_frame(&popup_shared, placement, frame);
    }
}

fn apply_popup_frame(
    popup_shared: &Rc<RefCell<WindowShared>>,
    placement: PopupPlacement,
    frame: [f32; 4],
) {
    let cg_frame = CGRect::new(
        f64::from(frame[0]),
        f64::from(frame[1]),
        f64::from(frame[2]),
        f64::from(frame[3]),
    );
    let eff_bounds = CGRect::new(0.0, 0.0, f64::from(frame[2]), f64::from(frame[3]));

    let (ui_view, backdrop_clip, backdrop_eff, metal_layer, surface_size) = {
        let mut st = popup_shared.borrow_mut();
        st.popup_placement = placement;
        st.logical_size = [frame[2], frame[3]];
        let scale = st.scale_factor;
        st.surface_size = SurfaceSize {
            width: (frame[2] * scale).round().max(1.0) as u32,
            height: (frame[3] * scale).round().max(1.0) as u32,
        };
        (
            st.ui_view.clone(),
            st.backdrop_clip_view.clone(),
            st.backdrop_effect_view.clone(),
            st.metal_layer.clone(),
            st.surface_size,
        )
    };

    if let Some(ref view) = ui_view {
        unsafe {
            msg_send!(view.as_ptr(), sel(c"setFrame:"), cg_frame => CGRect => ());
        }
    }
    if let Some(ref clip) = backdrop_clip {
        unsafe {
            msg_send!(clip.as_ptr(), sel(c"setFrame:"), cg_frame => CGRect => ());
        }
    }
    if let Some(ref eff) = backdrop_eff {
        unsafe {
            msg_send!(eff.as_ptr(), sel(c"setFrame:"), eff_bounds => CGRect => ());
        }
    }
    if let Some(ref layer) = metal_layer {
        unsafe {
            msg_send!(
                layer.as_ptr(),
                sel(c"setDrawableSize:"),
                CGSize::new(f64::from(surface_size.width), f64::from(surface_size.height)) => CGSize
                => ()
            );
        }
    }
}

fn create_display_link(window_id: u64) -> (Option<ObjectPtr>, Option<ObjectPtr>) {
    let dl_cls = get_class(c"CADisplayLink");
    let target_cls = unsafe { DISPLAY_LINK_TARGET_CLASS };
    if dl_cls.is_null() || target_cls.is_null() {
        return (None, None);
    }
    let target = unsafe {
        let alloc = msg_send!(target_cls, sel(c"alloc") => Id);
        let init = msg_send!(alloc, sel(c"init") => Id);
        ObjectPtr::from_owned(init)
    };
    let Some(target) = target else {
        return (None, None);
    };
    unsafe { set_ivar_usize(target.as_ptr(), IVAR_WINDOW_ID, window_id as usize) };

    let link_raw = unsafe {
        msg_send!(
            dl_cls,
            sel(c"displayLinkWithTarget:selector:"),
            target.as_ptr() => Id,
            sel(c"onDisplayLink:") => Sel
            => Id
        )
    };
    let Some(link) = (unsafe { ObjectPtr::from_retained(link_raw) }) else {
        return (None, None);
    };

    unsafe { msg_send!(link.as_ptr(), sel(c"setPaused:"), true => ObjCBool => ()) };
    let rl_cls = get_class(c"NSRunLoop");
    let common_modes = unsafe { kCFRunLoopCommonModes as Id };
    if !rl_cls.is_null() && !common_modes.is_null() {
        let main_rl = unsafe { msg_send!(rl_cls, sel(c"mainRunLoop") => Id) };
        if !main_rl.is_null() {
            unsafe {
                msg_send!(
                    link.as_ptr(),
                    sel(c"addToRunLoop:forMode:"),
                    main_rl => Id,
                    common_modes => Id
                    => ()
                );
            }
        }
    }
    (Some(link), Some(target))
}

fn register_notification_observer(window_id: u64) -> Option<ObjectPtr> {
    let obs_cls = unsafe { NOTIFICATION_OBSERVER_CLASS };
    let nc_cls = get_class(c"NSNotificationCenter");
    if obs_cls.is_null() || nc_cls.is_null() {
        return None;
    }
    let observer = unsafe {
        let alloc = msg_send!(obs_cls, sel(c"alloc") => Id);
        let init = msg_send!(alloc, sel(c"init") => Id);
        ObjectPtr::from_owned(init)
    }?;
    unsafe { set_ivar_usize(observer.as_ptr(), IVAR_WINDOW_ID, window_id as usize) };

    let center = unsafe { msg_send!(nc_cls, sel(c"defaultCenter") => Id) };
    if center.is_null() {
        return None;
    }

    let entries: &[(&str, &CStr)] = &[
        ("UIKeyboardWillChangeFrameNotification", c"onKeyboardWillChangeFrame:"),
        ("UIKeyboardWillHideNotification", c"onKeyboardWillHide:"),
        ("UIContentSizeCategoryDidChangeNotification", c"onAppearanceDidChange:"),
        ("UIAccessibilityReduceMotionStatusDidChangeNotification", c"onAppearanceDidChange:"),
        ("UIAccessibilityDarkerSystemColorsStatusDidChangeNotification", c"onAppearanceDidChange:"),
        (
            "UIAccessibilityReduceTransparencyStatusDidChangeNotification",
            c"onReduceTransparencyDidChange:",
        ),
    ];
    for &(name, selector_name) in entries {
        if let Some(ns_name) = nsstring_from_str(name) {
            unsafe {
                msg_send!(
                    center,
                    sel(c"addObserver:selector:name:object:"),
                    observer.as_ptr() => Id,
                    sel(selector_name) => Sel,
                    ns_name.as_ptr() => Id,
                    NIL => Id
                    => ()
                );
            }
        }
    }
    Some(observer)
}

fn apply_backdrop_material(shared: &Rc<RefCell<WindowShared>>, material: WindowMaterial) {
    let _pool = AutoreleasePool::push();
    let reduce = unsafe { UIAccessibilityIsReduceTransparencyEnabled() };
    let has_glass = has_glass_effect_class();

    let (recipe, transparent, ui_view, metal_layer, mut clip_view, mut eff_view) = {
        let mut st = shared.borrow_mut();
        st.current_material = material;
        let recipe = resolve_window_material(material, st.dark, reduce, has_glass);
        (
            recipe,
            st.transparent,
            st.ui_view.clone(),
            st.metal_layer.clone(),
            st.backdrop_clip_view.clone(),
            st.backdrop_effect_view.clone(),
        )
    };

    let translucent_material = !matches!(recipe.effect, IosBackdropEffect::None);
    let is_opaque = !translucent_material && !transparent;
    if let Some(ref view) = ui_view {
        unsafe {
            msg_send!(view.as_ptr(), sel(c"setOpaque:"), is_opaque => ObjCBool => ());
            if !is_opaque {
                let color_cls = get_class(c"UIColor");
                if !color_cls.is_null() {
                    let clear = msg_send!(color_cls, sel(c"clearColor") => Id);
                    if !clear.is_null() {
                        msg_send!(view.as_ptr(), sel(c"setBackgroundColor:"), clear => Id => ());
                    }
                }
            }
        }
    }
    if let Some(ref layer) = metal_layer {
        unsafe {
            msg_send!(layer.as_ptr(), sel(c"setOpaque:"), is_opaque => ObjCBool => ());
        }
    }

    if !translucent_material {
        if let Some(ref clip) = clip_view {
            unsafe { msg_send!(clip.as_ptr(), sel(c"setHidden:"), true => ObjCBool => ()) };
        }
        return;
    }

    // Lazily create clip + UIVisualEffectView beneath the Metal view (NO RefCell borrow held!).
    if eff_view.is_none()
        && let Some(ref metal_view) = ui_view
    {
        let view_cls = get_class(c"UIView");
        let vef_cls = get_class(c"UIVisualEffectView");
        if !view_cls.is_null() && !vef_cls.is_null() {
            let frame = unsafe { msg_send!(metal_view.as_ptr(), sel(c"frame") => CGRect) };
            let clip_raw = unsafe {
                let a = msg_send!(view_cls, sel(c"alloc") => Id);
                msg_send!(a, sel(c"initWithFrame:"), frame => CGRect => Id)
            };
            let eff_raw = unsafe {
                let a = msg_send!(vef_cls, sel(c"alloc") => Id);
                msg_send!(a, sel(c"initWithEffect:"), NIL => Id => Id)
            };
            if let (Some(clip), Some(eff)) = (
                unsafe { ObjectPtr::from_owned(clip_raw) },
                unsafe { ObjectPtr::from_owned(eff_raw) },
            ) {
                let bounds = CGRect::new(0.0, 0.0, frame.size.width, frame.size.height);
                let flex_mask = uikit::VIEW_AUTORESIZING_FLEXIBLE_WIDTH
                    | uikit::VIEW_AUTORESIZING_FLEXIBLE_HEIGHT;
                unsafe {
                    msg_send!(clip.as_ptr(), sel(c"setUserInteractionEnabled:"), false => ObjCBool => ());
                    msg_send!(clip.as_ptr(), sel(c"setClipsToBounds:"), true => ObjCBool => ());
                    msg_send!(clip.as_ptr(), sel(c"setAutoresizingMask:"), flex_mask => usize => ());
                    msg_send!(eff.as_ptr(), sel(c"setUserInteractionEnabled:"), false => ObjCBool => ());
                    msg_send!(eff.as_ptr(), sel(c"setFrame:"), bounds => CGRect => ());
                    msg_send!(eff.as_ptr(), sel(c"setAutoresizingMask:"), flex_mask => usize => ());
                    msg_send!(clip.as_ptr(), sel(c"addSubview:"), eff.as_ptr() => Id => ());
                    let superview = msg_send!(metal_view.as_ptr(), sel(c"superview") => Id);
                    if !superview.is_null() {
                        msg_send!(
                            superview,
                            sel(c"insertSubview:belowSubview:"),
                            clip.as_ptr() => Id,
                            metal_view.as_ptr() => Id
                            => ()
                        );
                    }
                }
                let installed = {
                    let mut st = shared.borrow_mut();
                    if !st.closed && st.backdrop_effect_view.is_none() {
                        st.backdrop_clip_view = Some(clip.clone());
                        st.backdrop_effect_view = Some(eff.clone());
                        true
                    } else {
                        false
                    }
                };
                if installed {
                    clip_view = Some(clip);
                    eff_view = Some(eff);
                } else {
                    unsafe {
                        msg_send!(clip.as_ptr(), sel(c"removeFromSuperview") => ());
                    }
                    let st = shared.borrow();
                    clip_view = st.backdrop_clip_view.clone();
                    eff_view = st.backdrop_effect_view.clone();
                }
            }
        }
    }

    let effect_obj = match recipe.effect {
        IosBackdropEffect::None => NIL,
        IosBackdropEffect::UiBlurEffect { style } => {
            let cls = get_class(c"UIBlurEffect");
            if cls.is_null() {
                NIL
            } else {
                unsafe { msg_send!(cls, sel(c"effectWithStyle:"), style => isize => Id) }
            }
        }
        IosBackdropEffect::UiGlassEffect { style } => {
            let cls = get_class(c"UIGlassEffect");
            if cls.is_null() {
                NIL
            } else {
                unsafe { msg_send!(cls, sel(c"effectWithStyle:"), style => isize => Id) }
            }
        }
    };

    if let Some(ref eff) = eff_view {
        unsafe {
            msg_send!(
                eff.as_ptr(),
                sel(c"setOverrideUserInterfaceStyle:"),
                recipe.override_user_interface_style => isize
                => ()
            );
            msg_send!(eff.as_ptr(), sel(c"setEffect:"), effect_obj => Id => ());
            msg_send!(
                eff.as_ptr(),
                sel(c"setClipsToBounds:"),
                recipe.clips_to_bounds => ObjCBool
                => ()
            );
        }
    }
    if let Some(ref clip) = clip_view {
        unsafe { msg_send!(clip.as_ptr(), sel(c"setHidden:"), false => ObjCBool => ()) };
    }
}

fn teardown_shared(shared: &Rc<RefCell<WindowShared>>) {
    let _pool = AutoreleasePool::push();
    let (
        window_id,
        timer,
        display_link,
        display_link_target,
        observer,
        clip,
        view,
        ui_win,
        child_ids,
        owner_id,
    ) = {
        let mut st = shared.borrow_mut();
        if st.closed {
            return;
        }
        st.closed = true;
        st.events = None;
        st.input_delegate = NIL;
        let _ = st.text_tokenizer.take();
        let _ = st.marked_text_style.take();
        let _ = st.backdrop_effect_view.take();
        let t = st.frame_timer;
        st.frame_timer = ptr::null_mut();
        (
            st.window_id,
            t,
            st.display_link.take(),
            st.display_link_target.take(),
            st.notification_observer.take(),
            st.backdrop_clip_view.take(),
            st.ui_view.take(),
            st.ui_window.take(),
            std::mem::take(&mut st.child_popups),
            st.popup_owner_id,
        )
    };

    unregister_window(window_id);
    cancel_delayed_frame_timer(timer);

    if let Some(owner) = owner_id
        && let Some(owner_shared) = lookup_window(owner)
    {
        owner_shared
            .borrow_mut()
            .child_popups
            .retain(|&id| id != window_id);
    }

    for cid in child_ids {
        if let Some(child) = lookup_window(cid) {
            teardown_shared(&child);
        }
    }

    if let Some(link) = display_link {
        unsafe { msg_send!(link.as_ptr(), sel(c"invalidate") => ()) };
    }
    if let Some(target) = display_link_target {
        unsafe { set_ivar_usize(target.as_ptr(), IVAR_WINDOW_ID, 0) };
    }
    if let Some(obs) = observer {
        let nc_cls = get_class(c"NSNotificationCenter");
        if !nc_cls.is_null() {
            let center = unsafe { msg_send!(nc_cls, sel(c"defaultCenter") => Id) };
            if !center.is_null() {
                unsafe { msg_send!(center, sel(c"removeObserver:"), obs.as_ptr() => Id => ()) };
            }
        }
    }
    if let Some(clip_view) = clip {
        unsafe { msg_send!(clip_view.as_ptr(), sel(c"removeFromSuperview") => ()) };
    }
    if let Some(v) = view {
        unsafe {
            set_ivar_usize(v.as_ptr(), IVAR_WINDOW_ID, 0);
            msg_send!(v.as_ptr(), sel(c"removeFromSuperview") => ());
        }
    }
    if let Some(win) = ui_win {
        unsafe { msg_send!(win.as_ptr(), sel(c"setHidden:"), true => ObjCBool => ()) };
    }
}

// ---- Public IosWindow & IosPopup ----

/// Native iOS / iPadOS top-level window backed by `UIWindow` + `CujuMetalView` (`CAMetalLayer`).
pub struct IosWindow {
    shared: Rc<RefCell<WindowShared>>,
}

impl IosWindow {
    pub(crate) fn new(
        scene_id: u64,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
    ) -> Result<Self, PlatformError> {
        ensure_classes_registered();
        let _pool = AutoreleasePool::push();

        let window_id = alloc_window_id();
        let win_cls = get_class(c"UIWindow");
        let vc_cls = get_class(c"UIViewController");
        let view_cls = unsafe { VIEW_CLASS };
        if win_cls.is_null() || view_cls.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "UIKit UIWindow or CujuMetalView class unavailable",
            )));
        }

        // Attach to an active UIWindowScene on iOS 13+ / iPadOS multi-scene when available.
        let ui_window_raw = if let Some(scene) = active_ui_window_scene() {
            unsafe {
                let a = msg_send!(win_cls, sel(c"alloc") => Id);
                msg_send!(a, sel(c"initWithWindowScene:"), scene.as_ptr() => Id => Id)
            }
        } else {
            let screen_cls = get_class(c"UIScreen");
            let frame = if !screen_cls.is_null() {
                let main_scr = unsafe { msg_send!(screen_cls, sel(c"mainScreen") => Id) };
                if !main_scr.is_null() {
                    unsafe { msg_send!(main_scr, sel(c"bounds") => CGRect) }
                } else {
                    CGRect::new(0.0, 0.0, f64::from(config.size.width), f64::from(config.size.height))
                }
            } else {
                CGRect::new(0.0, 0.0, f64::from(config.size.width), f64::from(config.size.height))
            };
            unsafe {
                let a = msg_send!(win_cls, sel(c"alloc") => Id);
                msg_send!(a, sel(c"initWithFrame:"), frame => CGRect => Id)
            }
        };

        let ui_window = unsafe { ObjectPtr::from_owned(ui_window_raw) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("failed to allocate UIWindow"))
        })?;

        let bounds = unsafe { msg_send!(ui_window.as_ptr(), sel(c"bounds") => CGRect) };
        let view_raw = unsafe {
            let a = msg_send!(view_cls, sel(c"alloc") => Id);
            msg_send!(a, sel(c"initWithFrame:"), bounds => CGRect => Id)
        };
        let ui_view = unsafe { ObjectPtr::from_owned(view_raw) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("failed to allocate CujuMetalView"))
        })?;
        unsafe {
            set_ivar_usize(ui_view.as_ptr(), IVAR_WINDOW_ID, window_id as usize);
            msg_send!(ui_view.as_ptr(), sel(c"setMultipleTouchEnabled:"), true => ObjCBool => ());
        }

        let layer_raw = unsafe { msg_send!(ui_view.as_ptr(), sel(c"layer") => Id) };
        let metal_layer = unsafe { ObjectPtr::from_retained(layer_raw) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from(
                "CujuMetalView.layer did not return a CAMetalLayer",
            ))
        })?;

        let screen = unsafe { msg_send!(ui_window.as_ptr(), sel(c"screen") => Id) };
        let scale = if !screen.is_null() {
            (unsafe { msg_send!(screen, sel(c"scale") => CGFloat) }) as f32
        } else {
            2.0
        }
        .max(1.0);

        let logical_w = (bounds.size.width as f32).max(1.0);
        let logical_h = (bounds.size.height as f32).max(1.0);
        let phys_w = (logical_w * scale).round().max(1.0) as u32;
        let phys_h = (logical_h * scale).round().max(1.0) as u32;

        let initial_opaque = config.material == WindowMaterial::None;
        unsafe {
            msg_send!(ui_view.as_ptr(), sel(c"setOpaque:"), initial_opaque => ObjCBool => ());
            msg_send!(ui_view.as_ptr(), sel(c"setContentScaleFactor:"), f64::from(scale) => CGFloat => ());
            msg_send!(metal_layer.as_ptr(), sel(c"setOpaque:"), initial_opaque => ObjCBool => ());
            msg_send!(metal_layer.as_ptr(), sel(c"setContentsScale:"), f64::from(scale) => CGFloat => ());
            msg_send!(
                metal_layer.as_ptr(),
                sel(c"setDrawableSize:"),
                CGSize::new(f64::from(phys_w), f64::from(phys_h)) => CGSize
                => ()
            );
        }

        if !vc_cls.is_null() {
            let vc_raw = unsafe {
                let a = msg_send!(vc_cls, sel(c"alloc") => Id);
                msg_send!(a, sel(c"init") => Id)
            };
            if let Some(vc) = unsafe { ObjectPtr::from_owned(vc_raw) } {
                unsafe {
                    msg_send!(vc.as_ptr(), sel(c"setView:"), ui_view.as_ptr() => Id => ());
                    msg_send!(ui_window.as_ptr(), sel(c"setRootViewController:"), vc.as_ptr() => Id => ());
                }
            }
        }
        if config.visible {
            unsafe { msg_send!(ui_window.as_ptr(), sel(c"makeKeyAndVisible") => ()) };
        }

        let safe_raw = unsafe { msg_send!(ui_view.as_ptr(), sel(c"safeAreaInsets") => UIEdgeInsets) };
        let safe_area = SafeAreaInsets::sanitized(
            safe_raw.top as f32,
            safe_raw.left as f32,
            safe_raw.bottom as f32,
            safe_raw.right as f32,
        );

        let (display_link, display_link_target) = create_display_link(window_id);
        let notification_observer = register_notification_observer(window_id);
        let dark = read_system_appearance(Some(ui_window.as_ptr())).0.dark;

        let shared = Rc::new(RefCell::new(WindowShared {
            window_id,
            scene_id,
            popup_id: 0,
            popup_owner_id: None,
            popup_request: None,
            popup_placement: PopupPlacement::default(),
            child_popups: Vec::new(),
            closed: false,
            focused: true,
            state: config.state,
            title: config.title.clone(),
            logical_size: [logical_w, logical_h],
            surface_size: SurfaceSize {
                width: phys_w,
                height: phys_h,
            },
            scale_factor: scale,
            safe_area,
            keyboard: KeyboardAvoidanceState::default(),
            touch_tracker: MultiTouchTracker::new(),
            ime_rect: TextInputRect::default(),
            marked_text: String::new(),
            document_text: String::new(),
            selected_utf16_range: (0, 0),
            input_delegate: NIL,
            text_tokenizer: None,
            marked_text_style: None,
            transparent: false,
            current_material: config.material,
            dark,
            frame_requested: false,
            frame_timer: ptr::null_mut(),
            events: Some(events),
            ui_window: Some(ui_window),
            ui_view: Some(ui_view),
            metal_layer: Some(metal_layer),
            backdrop_clip_view: None,
            backdrop_effect_view: None,
            display_link,
            display_link_target,
            notification_observer,
        }));

        register_window(window_id, Rc::downgrade(&shared));
        if config.material != WindowMaterial::None {
            apply_backdrop_material(&shared, config.material);
        }

        Ok(Self { shared })
    }

    /// Returns the connected iPadOS / iOS `scene_id` owning this window.
    pub fn scene_id(&self) -> u64 {
        self.shared.borrow().scene_id
    }

    /// Returns the current safe-area insets in logical points.
    pub fn safe_area_insets(&self) -> SafeAreaInsets {
        self.shared.borrow().safe_area
    }

    /// Returns the current software keyboard avoidance state.
    pub fn keyboard_avoidance(&self) -> KeyboardAvoidanceState {
        self.shared.borrow().keyboard
    }

    /// Notification hook called by `cuju-runner` after a Metal drawable has been presented.
    pub fn notify_frame_presented(&mut self) {}
}

impl Drop for IosWindow {
    fn drop(&mut self) {
        teardown_shared(&self.shared);
    }
}

impl PlatformWindow for IosWindow {
    fn id(&self) -> u64 {
        self.shared.borrow().window_id
    }

    fn surface_handle(&self) -> SurfaceHandle {
        let st = self.shared.borrow();
        SurfaceHandle::UiKit {
            ui_view: st.ui_view.as_ref().map_or(NIL, ObjectPtr::as_ptr),
            metal_layer: st.metal_layer.as_ref().map_or(NIL, ObjectPtr::as_ptr),
        }
    }

    fn surface_size(&self) -> SurfaceSize {
        self.shared.borrow().surface_size
    }

    fn scale_factor(&self) -> f32 {
        self.shared.borrow().scale_factor
    }

    fn is_focused(&self) -> bool {
        self.shared.borrow().focused
    }

    fn state(&self) -> WindowState {
        self.shared.borrow().state
    }

    fn request_frame(&mut self) {
        let link = {
            let mut st = self.shared.borrow_mut();
            if st.closed {
                return;
            }
            st.frame_requested = true;
            st.display_link.clone()
        };
        if let Some(dl) = link {
            unsafe { msg_send!(dl.as_ptr(), sel(c"setPaused:"), false => ObjCBool => ()) };
        }
    }

    fn request_frame_after(&mut self, delay: Duration) {
        if delay.is_zero() {
            self.request_frame();
            return;
        }
        let mut st = self.shared.borrow_mut();
        if st.closed {
            return;
        }
        cancel_delayed_frame_timer(st.frame_timer);
        st.frame_timer = schedule_delayed_frame_timer(st.window_id, delay);
    }

    fn close(&mut self) {
        teardown_shared(&self.shared);
    }

    fn set_title(&mut self, title: &str) {
        let ui_window = {
            let mut st = self.shared.borrow_mut();
            st.title = title.to_owned();
            st.ui_window.clone()
        };
        if let Some(ref win) = ui_window {
            let scene = unsafe { msg_send!(win.as_ptr(), sel(c"windowScene") => Id) };
            if !scene.is_null()
                && unsafe { responds_to_selector(scene, sel(c"setTitle:")) }
                && let Some(ns_title) = nsstring_from_str(title)
            {
                unsafe { msg_send!(scene, sel(c"setTitle:"), ns_title.as_ptr() => Id => ()) };
            }
        }
    }

    fn set_cursor(&mut self, _shape: CursorShape) {}

    fn set_ime_state(&mut self, rect: TextInputRect) {
        let view = {
            let mut st = self.shared.borrow_mut();
            st.ime_rect = rect;
            st.ui_view.clone()
        };
        if let Some(v) = view {
            unsafe {
                if rect.enabled {
                    msg_send!(v.as_ptr(), sel(c"becomeFirstResponder") => ObjCBool);
                } else {
                    msg_send!(v.as_ptr(), sel(c"resignFirstResponder") => ObjCBool);
                }
            }
        }
    }

    fn set_appearance(&mut self, dark: bool) {
        let (ui_window, material) = {
            let mut st = self.shared.borrow_mut();
            st.dark = dark;
            (st.ui_window.clone(), st.current_material)
        };
        let style = if dark {
            uikit::USER_INTERFACE_STYLE_DARK
        } else {
            uikit::USER_INTERFACE_STYLE_LIGHT
        };
        if let Some(ref win) = ui_window {
            unsafe { msg_send!(win.as_ptr(), sel(c"setOverrideUserInterfaceStyle:"), style => isize => ()) };
        }
        if material != WindowMaterial::None {
            apply_backdrop_material(&self.shared, material);
        }
    }

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        let st = self.shared.borrow();
        let reduce = unsafe { UIAccessibilityIsReduceTransparencyEnabled() };
        resolve_window_material(material, st.dark, reduce, has_glass_effect_class()).support
    }

    fn set_window_material(&mut self, material: WindowMaterial, _blur_radius: f32) {
        apply_backdrop_material(&self.shared, material);
    }

    fn perform_window_action(&mut self, action: WindowActionKind, _edge_flags: u8) {
        if action == WindowActionKind::Close {
            self.close();
        }
    }

    fn create_popup(
        &mut self,
        popup_id: u64,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
    ) -> Result<Box<dyn PlatformPopup>, PlatformError> {
        let popup = IosPopup::new(&self.shared, popup_id, request, events)?;
        Ok(Box::new(popup))
    }
}

/// Owned popup surface placed strictly inside the safe area and above the software keyboard.
pub struct IosPopup {
    shared: Rc<RefCell<WindowShared>>,
}

impl IosPopup {
    fn new(
        owner: &Rc<RefCell<WindowShared>>,
        popup_id: u64,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
    ) -> Result<Self, PlatformError> {
        ensure_classes_registered();
        let _pool = AutoreleasePool::push();

        let (owner_id, scene_id, root_view, root_size, safe_area, keyboard, scale, dark) = {
            let st = owner.borrow();
            if st.closed {
                return Err(PlatformError::SurfaceLost(String::from(
                    "cannot create popup on closed parent window",
                )));
            }
            (
                st.window_id,
                st.scene_id,
                st.ui_view.clone(),
                st.logical_size,
                st.safe_area,
                st.keyboard,
                st.scale_factor,
                st.dark,
            )
        };

        let (placement, frame) = compute_ios_popup_placement(
            request,
            [0.0, 0.0],
            root_size,
            safe_area,
            &keyboard,
            scale,
        );

        let view_cls = unsafe { VIEW_CLASS };
        if view_cls.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "CujuMetalView class unavailable",
            )));
        }

        let window_id = alloc_window_id();
        let cg_frame = CGRect::new(
            f64::from(frame[0]),
            f64::from(frame[1]),
            f64::from(frame[2]),
            f64::from(frame[3]),
        );
        let view_raw = unsafe {
            let a = msg_send!(view_cls, sel(c"alloc") => Id);
            msg_send!(a, sel(c"initWithFrame:"), cg_frame => CGRect => Id)
        };
        let ui_view = unsafe { ObjectPtr::from_owned(view_raw) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("failed to allocate popup view"))
        })?;
        unsafe {
            set_ivar_usize(ui_view.as_ptr(), IVAR_WINDOW_ID, window_id as usize);
            msg_send!(ui_view.as_ptr(), sel(c"setOpaque:"), request.opaque => ObjCBool => ());
            msg_send!(ui_view.as_ptr(), sel(c"setContentScaleFactor:"), f64::from(scale) => CGFloat => ());
        }

        let layer_raw = unsafe { msg_send!(ui_view.as_ptr(), sel(c"layer") => Id) };
        let metal_layer = unsafe { ObjectPtr::from_retained(layer_raw) }.ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("popup view missing CAMetalLayer"))
        })?;

        let phys_w = (frame[2] * scale).round().max(1.0) as u32;
        let phys_h = (frame[3] * scale).round().max(1.0) as u32;
        unsafe {
            msg_send!(metal_layer.as_ptr(), sel(c"setOpaque:"), request.opaque => ObjCBool => ());
            msg_send!(metal_layer.as_ptr(), sel(c"setContentsScale:"), f64::from(scale) => CGFloat => ());
            msg_send!(
                metal_layer.as_ptr(),
                sel(c"setDrawableSize:"),
                CGSize::new(f64::from(phys_w), f64::from(phys_h)) => CGSize
                => ()
            );
        }

        if let Some(ref parent_view) = root_view {
            unsafe {
                msg_send!(parent_view.as_ptr(), sel(c"addSubview:"), ui_view.as_ptr() => Id => ());
            }
        }

        let (display_link, display_link_target) = create_display_link(window_id);

        let shared = Rc::new(RefCell::new(WindowShared {
            window_id,
            scene_id,
            popup_id,
            popup_owner_id: Some(owner_id),
            popup_request: Some(*request),
            popup_placement: placement,
            child_popups: Vec::new(),
            closed: false,
            focused: false,
            state: WindowState::Normal,
            title: String::new(),
            logical_size: [frame[2], frame[3]],
            surface_size: SurfaceSize {
                width: phys_w,
                height: phys_h,
            },
            scale_factor: scale,
            safe_area,
            keyboard,
            touch_tracker: MultiTouchTracker::new(),
            ime_rect: TextInputRect::default(),
            marked_text: String::new(),
            document_text: String::new(),
            selected_utf16_range: (0, 0),
            input_delegate: NIL,
            text_tokenizer: None,
            marked_text_style: None,
            transparent: !request.opaque,
            current_material: WindowMaterial::None,
            dark,
            frame_requested: false,
            frame_timer: ptr::null_mut(),
            events: Some(events),
            ui_window: None,
            ui_view: Some(ui_view),
            metal_layer: Some(metal_layer),
            backdrop_clip_view: None,
            backdrop_effect_view: None,
            display_link,
            display_link_target,
            notification_observer: None,
        }));

        register_window(window_id, Rc::downgrade(&shared));
        owner.borrow_mut().child_popups.push(window_id);

        Ok(Self { shared })
    }
}

impl Drop for IosPopup {
    fn drop(&mut self) {
        teardown_shared(&self.shared);
    }
}

impl PlatformWindow for IosPopup {
    fn id(&self) -> u64 {
        self.shared.borrow().window_id
    }

    fn surface_handle(&self) -> SurfaceHandle {
        let st = self.shared.borrow();
        SurfaceHandle::UiKit {
            ui_view: st.ui_view.as_ref().map_or(NIL, ObjectPtr::as_ptr),
            metal_layer: st.metal_layer.as_ref().map_or(NIL, ObjectPtr::as_ptr),
        }
    }

    fn surface_size(&self) -> SurfaceSize {
        self.shared.borrow().surface_size
    }

    fn scale_factor(&self) -> f32 {
        self.shared.borrow().scale_factor
    }

    fn is_focused(&self) -> bool {
        false
    }

    fn request_frame(&mut self) {
        let link = {
            let mut st = self.shared.borrow_mut();
            if st.closed {
                return;
            }
            st.frame_requested = true;
            st.display_link.clone()
        };
        if let Some(dl) = link {
            unsafe { msg_send!(dl.as_ptr(), sel(c"setPaused:"), false => ObjCBool => ()) };
        }
    }

    fn request_frame_after(&mut self, delay: Duration) {
        if delay.is_zero() {
            self.request_frame();
            return;
        }
        let mut st = self.shared.borrow_mut();
        if st.closed {
            return;
        }
        cancel_delayed_frame_timer(st.frame_timer);
        st.frame_timer = schedule_delayed_frame_timer(st.window_id, delay);
    }

    fn close(&mut self) {
        teardown_shared(&self.shared);
    }

    fn set_title(&mut self, _title: &str) {}

    fn set_cursor(&mut self, _shape: CursorShape) {}

    fn set_ime_state(&mut self, rect: TextInputRect) {
        self.shared.borrow_mut().ime_rect = rect;
    }

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        let st = self.shared.borrow();
        if st.popup_request.is_some_and(|r| r.opaque) {
            return MaterialSupport::None;
        }
        let reduce = unsafe { UIAccessibilityIsReduceTransparencyEnabled() };
        resolve_window_material(material, st.dark, reduce, has_glass_effect_class()).support
    }

    fn set_window_material(&mut self, material: WindowMaterial, _blur_radius: f32) {
        apply_backdrop_material(&self.shared, material);
    }
}

impl PlatformPopup for IosPopup {
    fn popup_id(&self) -> u64 {
        self.shared.borrow().popup_id
    }

    fn placement(&self) -> PopupPlacement {
        self.shared.borrow().popup_placement
    }

    fn reposition(&mut self, request: &PopupRequest) -> Result<(), PlatformError> {
        let owner_id = self.shared.borrow().popup_owner_id.ok_or_else(|| {
            PlatformError::SurfaceLost(String::from("popup has no live parent window"))
        })?;
        let owner = lookup_window(owner_id).ok_or_else(|| {
            PlatformError::SurfaceLost(String::from("popup parent window was closed"))
        })?;
        let (root_size, safe_area, keyboard, scale) = {
            let st = owner.borrow();
            (st.logical_size, st.safe_area, st.keyboard, st.scale_factor)
        };
        let (placement, frame) = compute_ios_popup_placement(
            request,
            [0.0, 0.0],
            root_size,
            safe_area,
            &keyboard,
            scale,
        );
        self.shared.borrow_mut().popup_request = Some(*request);
        apply_popup_frame(&self.shared, placement, frame);
        Ok(())
    }
}

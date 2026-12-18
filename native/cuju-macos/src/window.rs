//! Native macOS `NSWindow` / `NSPanel`, `CAMetalLayer`-backed `CujuView`, `CVDisplayLink` frame
//! pacing, `NSTextInputClient` IME hooks, custom titlebar traffic lights (`TrafficLightLayout`),
//! backdrop materials (`NSVisualEffectView` / `NSGlassEffectView`), and popup windows.

use core::ffi::c_void;
use core::ptr;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use cuju_platform::{
    CursorShape, FrameHit, MaterialSupport, PlatformError, PlatformPopup, PlatformWaker,
    PlatformWindow, PointerButton, PopupPlacement, PopupRequest, SurfaceHandle, SurfaceSize,
    TextInputRect, TitleBarStyle, WindowActionKind, WindowConfig, WindowEvent, WindowEvents,
    WindowMaterial, WindowState,
};

use crate::abi::appkit;
use crate::abi::{
    CGFloat, CGPoint, CGRect, CGSize, Class, Id, NSInteger, NSRange, NSUInteger, Sel,
};
use crate::geometry::{
    TrafficLightLayout, caret_rect_to_appkit, clamp_scale_factor, flip_point_y,
    logical_to_physical_size, resolve_popup_placement, screen_rect_to_top_left,
};
use crate::keys::{
    MacCursorRecipe, MacMaterialRecipe, mac_keycode_to_cuju, map_cursor_shape, map_window_material,
    translate_flags_changed, translate_modifiers, utf16_index_to_utf8_byte,
};
use crate::objc::{
    AutoreleasePool, ClassBuilder, NIL, NO, ObjectPtr, YES, get_class, get_ivar_ptr, msg_bool,
    msg_bool_1, msg_f64, msg_id, msg_id_1, msg_id_2, msg_id_4, msg_int, msg_point, msg_point_2,
    msg_rect, msg_rect_1, msg_rect_2, msg_u16, msg_uint, msg_void, msg_void_1, msg_void_2,
    nsstring_from_str, nsstring_to_string, responds_to_selector, sel, set_ivar_ptr,
};
use crate::platform::{MacWaker, schedule_main_timer};

type CVDisplayLinkRef = *mut c_void;
type CVReturn = i32;

unsafe extern "C" {
    fn CVDisplayLinkCreateWithActiveCGDisplays(display_link_out: *mut CVDisplayLinkRef)
    -> CVReturn;
    fn CVDisplayLinkSetOutputCallback(
        link: CVDisplayLinkRef,
        callback: unsafe extern "C" fn(
            CVDisplayLinkRef,
            *const c_void,
            *const c_void,
            u64,
            *mut u64,
            *mut c_void,
        ) -> CVReturn,
        user_info: *mut c_void,
    ) -> CVReturn;
    fn CVDisplayLinkStart(link: CVDisplayLinkRef) -> CVReturn;
    fn CVDisplayLinkStop(link: CVDisplayLinkRef) -> CVReturn;
    fn CVDisplayLinkRelease(link: CVDisplayLinkRef);
}

const IVAR_STATE: &core::ffi::CStr = c"_cujuState";

thread_local! {
    /// Main-thread registry of live windows keyed by `window_id` so cross-thread closures
    /// (`CVDisplayLink` / fallback timers) never dereference raw pointers after window teardown.
    static LIVE_WINDOWS: RefCell<HashMap<u64, Weak<RefCell<WindowInner>>>> =
        RefCell::new(HashMap::new());
}

fn register_live_window(id: u64, inner: &Rc<RefCell<WindowInner>>) {
    LIVE_WINDOWS.with(|map| {
        map.borrow_mut().insert(id, Rc::downgrade(inner));
    });
}

fn unregister_live_window(id: u64) {
    LIVE_WINDOWS.with(|map| {
        map.borrow_mut().remove(&id);
    });
}

fn lookup_live_window(id: u64) -> Option<Rc<RefCell<WindowInner>>> {
    LIVE_WINDOWS.with(|map| map.borrow().get(&id).and_then(Weak::upgrade))
}

/// Shared interior state owned by a `MacWindow` (or `MacPopup`) and referenced by Objective-C
/// `CujuView` and `CujuWindowDelegate` callbacks on the main thread.
struct WindowInner {
    id: u64,
    ns_window: Id,
    ns_view: Id,
    metal_layer: Id,
    material_container: Option<ObjectPtr>,
    material_view: Option<ObjectPtr>,
    material_is_glass: bool,
    events: Option<Box<dyn WindowEvents>>,
    waker: Arc<MacWaker>,
    origin_instant: Instant,
    surface_size: SurfaceSize,
    scale_factor: f32,
    focused: bool,
    window_state: WindowState,
    title_bar: TitleBarStyle,
    traffic_lights: Option<TrafficLightLayout>,
    traffic_light_offset: [CGFloat; 2],
    ime_rectangle: TextInputRect,
    marked_text: String,
    cursor_hidden: bool,
    closed: bool,
    frame_pending: Arc<AtomicBool>,
    is_popup: bool,
    popup_shown: bool,
    last_mouse_down_event: Option<ObjectPtr>,
    dropped_files: Vec<String>,
}

/// Delivers `event` to `WindowEvents::on_event` without holding a `RefCell` borrow across the
/// callback, allowing re-entrant window queries and `close()` calls safely.
fn emit_window_event(window_inner: &Rc<RefCell<WindowInner>>, event: WindowEvent) {
    let (window_id, mut events) = {
        let Ok(mut state) = window_inner.try_borrow_mut() else {
            return;
        };
        if state.closed {
            return;
        }
        let Some(events) = state.events.take() else {
            return;
        };
        (state.id, events)
    };
    events.on_event(window_id, event);
    if let Ok(mut state) = window_inner.try_borrow_mut()
        && !state.closed
    {
        state.events = Some(events);
    }
}

/// Queries `WindowEvents::hit_test_frame` without holding a `RefCell` borrow across the callback,
/// then applies custom traffic-light hit-testing if configured.
fn hit_test_window_frame(window_inner: &Rc<RefCell<WindowInner>>, x: f32, y: f32) -> FrameHit {
    let (window_id, events) = {
        let Ok(mut state) = window_inner.try_borrow_mut() else {
            return FrameHit::Client;
        };
        if state.closed {
            return FrameHit::Client;
        }
        let Some(events) = state.events.take() else {
            return FrameHit::Client;
        };
        (state.id, events)
    };
    let client_hit = events.hit_test_frame(window_id, x, y);
    if let Ok(mut state) = window_inner.try_borrow_mut()
        && !state.closed
    {
        state.events = Some(events);
        if let Some(ref layout) = state.traffic_lights
            && state.title_bar == TitleBarStyle::Custom
            && !state.ns_window.is_null()
        {
            let window_size = unsafe { msg_rect(state.ns_window, sel(c"frame")).size };
            return layout.hit_test_titlebar([x, y], state.button_sizes(), window_size, client_hit);
        }
    }
    client_hit
}

fn refresh_geometry_and_emit(window_inner: &Rc<RefCell<WindowInner>>) {
    let resize_event = {
        let Ok(mut state) = window_inner.try_borrow_mut() else {
            return;
        };
        state.refresh_geometry()
    };
    if let Some(event) = resize_event {
        emit_window_event(window_inner, event);
    }
}

fn deliver_frame_for_window(window_id: u64) {
    let Some(window_inner) = lookup_live_window(window_id) else {
        return;
    };
    let timestamp_milliseconds = {
        let Ok(state) = window_inner.try_borrow() else {
            return;
        };
        if state.closed {
            return;
        }
        state.frame_pending.store(false, Ordering::Release);
        state.timestamp_milliseconds()
    };
    emit_window_event(
        &window_inner,
        WindowEvent::Frame {
            timestamp_milliseconds,
        },
    );
    if let Ok(mut state) = window_inner.try_borrow_mut()
        && state.is_popup
        && !state.popup_shown
        && !state.closed
    {
        state.popup_shown = true;
        unsafe { msg_void_1(state.ns_window, sel(c"setAlphaValue:"), 1.0f64) };
    }
}

impl WindowInner {
    fn timestamp_milliseconds(&self) -> u64 {
        self.origin_instant.elapsed().as_millis() as u64
    }

    fn refresh_geometry(&mut self) -> Option<WindowEvent> {
        if self.closed || self.ns_view.is_null() || self.ns_window.is_null() {
            return None;
        }
        unsafe {
            let bounds = msg_rect(self.ns_view, sel(c"bounds"));
            let scale = clamp_scale_factor(msg_f64(self.ns_window, sel(c"backingScaleFactor")));
            let physical = logical_to_physical_size(bounds.size.width, bounds.size.height, scale);
            msg_void_1(
                self.metal_layer,
                sel(c"setContentsScale:"),
                f64::from(scale),
            );
            msg_void_1(
                self.metal_layer,
                sel(c"setDrawableSize:"),
                CGSize::new(f64::from(physical.width), f64::from(physical.height)),
            );

            let changed = physical != self.surface_size || (scale - self.scale_factor).abs() > 1e-4;
            self.surface_size = physical;
            self.scale_factor = scale;
            changed.then_some(WindowEvent::Resize {
                width_pixels: physical.width,
                height_pixels: physical.height,
                scale,
            })
        }
    }

    fn read_window_state(&self) -> WindowState {
        if self.ns_window.is_null() {
            return WindowState::Normal;
        }
        unsafe {
            let mask = msg_uint(self.ns_window, sel(c"styleMask"));
            if (mask & appkit::STYLE_MASK_FULL_SCREEN) != 0 {
                WindowState::Fullscreen
            } else if msg_bool(self.ns_window, sel(c"isMiniaturized")) {
                WindowState::Minimized
            } else if msg_bool(self.ns_window, sel(c"isZoomed")) {
                WindowState::Maximized
            } else {
                WindowState::Normal
            }
        }
    }

    fn button_frame_in_window(&self, kind: NSUInteger) -> CGRect {
        if self.ns_window.is_null() {
            return CGRect::ZERO;
        }
        unsafe {
            let button = msg_id_1(self.ns_window, sel(c"standardWindowButton:"), kind);
            if button.is_null() {
                return CGRect::ZERO;
            }
            let bounds = msg_rect(button, sel(c"bounds"));
            msg_rect_2(button, sel(c"convertRect:toView:"), bounds, NIL)
        }
    }

    fn button_sizes(&self) -> [CGSize; 3] {
        [
            self.button_frame_in_window(appkit::WINDOW_BUTTON_CLOSE)
                .size,
            self.button_frame_in_window(appkit::WINDOW_BUTTON_MINIATURIZE)
                .size,
            self.button_frame_in_window(appkit::WINDOW_BUTTON_ZOOM).size,
        ]
    }

    /// Reapplies custom titlebar traffic-light button placement whenever AppKit resets the
    /// titlebar layout (after resize, exit fullscreen, title change, or appearance change).
    fn keep_buttons(&mut self) {
        if self.closed
            || self.is_popup
            || self.title_bar != TitleBarStyle::Custom
            || self.ns_window.is_null()
            || self.read_window_state() == WindowState::Fullscreen
        {
            return;
        }
        unsafe {
            let close = msg_id_1(
                self.ns_window,
                sel(c"standardWindowButton:"),
                appkit::WINDOW_BUTTON_CLOSE,
            );
            if close.is_null() {
                return;
            }
            let titlebar = msg_id(close, sel(c"superview"));
            let container = if titlebar.is_null() {
                NIL
            } else {
                msg_id(titlebar, sel(c"superview"))
            };
            if container.is_null() {
                return;
            }
            let window_size = msg_rect(self.ns_window, sel(c"frame")).size;

            if self.traffic_lights.is_none() {
                let right_to_left = msg_int(self.ns_window, sel(c"windowTitlebarLayoutDirection"))
                    == appkit::LAYOUT_DIRECTION_RIGHT_TO_LEFT;
                let frames = [
                    self.button_frame_in_window(appkit::WINDOW_BUTTON_CLOSE),
                    self.button_frame_in_window(appkit::WINDOW_BUTTON_MINIATURIZE),
                    self.button_frame_in_window(appkit::WINDOW_BUTTON_ZOOM),
                ];
                let container_height = msg_rect(container, sel(c"frame")).size.height;
                if let Some(mut layout) = TrafficLightLayout::from_default_frames(
                    frames,
                    container_height,
                    window_size,
                    right_to_left,
                ) {
                    layout.set_offset(self.traffic_light_offset[0], self.traffic_light_offset[1]);
                    self.traffic_lights = Some(layout);
                } else {
                    return;
                }
            }

            let Some(layout) = self.traffic_lights else {
                return;
            };
            let close_frame = self.button_frame_in_window(appkit::WINDOW_BUTTON_CLOSE);
            let container_frame = msg_rect(container, sel(c"frame"));
            if !layout.needs_relayout(close_frame, container_frame.size.height, window_size) {
                return;
            }

            let parent = msg_id(container, sel(c"superview"));
            let parent_flipped = !parent.is_null() && msg_bool(parent, sel(c"isFlipped"));
            let new_container_frame =
                layout.container_frame_in_parent(container_frame, parent_flipped);
            msg_void_1(container, sel(c"setFrame:"), new_container_frame);

            for kind in appkit::WINDOW_BUTTON_CLOSE..=appkit::WINDOW_BUTTON_ZOOM {
                let button = msg_id_1(self.ns_window, sel(c"standardWindowButton:"), kind);
                if button.is_null() {
                    continue;
                }
                let superview = msg_id(button, sel(c"superview"));
                if superview.is_null() {
                    continue;
                }
                let own_frame = msg_rect(button, sel(c"frame"));
                let in_window = layout.button_frame_in_window(kind, own_frame.size, window_size);
                let in_superview =
                    msg_rect_2(superview, sel(c"convertRect:fromView:"), in_window, NIL);
                msg_void_1(button, sel(c"setFrameOrigin:"), in_superview.origin);
            }
        }
    }

    fn apply_window_material(&mut self, material: WindowMaterial) {
        if self.closed || self.ns_window.is_null() || self.ns_view.is_null() {
            return;
        }
        let glass_class = get_class(c"NSGlassEffectView");
        let recipe = map_window_material(material, !glass_class.is_null());

        unsafe {
            match recipe {
                MacMaterialRecipe::None => {
                    if let Some(ref material_view) = self.material_view {
                        msg_void_1(material_view.as_ptr(), sel(c"setHidden:"), YES);
                    }
                    msg_void_1(self.metal_layer, sel(c"setOpaque:"), YES);
                }
                MacMaterialRecipe::VisualEffect {
                    material: ns_material,
                    blending_mode,
                    state,
                } => {
                    self.ensure_material_view(false);
                    if let Some(ref material_view) = self.material_view {
                        msg_void_1(material_view.as_ptr(), sel(c"setMaterial:"), ns_material);
                        msg_void_1(
                            material_view.as_ptr(),
                            sel(c"setBlendingMode:"),
                            blending_mode,
                        );
                        msg_void_1(material_view.as_ptr(), sel(c"setState:"), state);
                        msg_void_1(material_view.as_ptr(), sel(c"setHidden:"), NO);
                    }
                    msg_void_1(self.ns_window, sel(c"setOpaque:"), NO);
                    let clear = msg_id(get_class(c"NSColor"), sel(c"clearColor"));
                    msg_void_1(self.ns_window, sel(c"setBackgroundColor:"), clear);
                    msg_void_1(self.metal_layer, sel(c"setOpaque:"), NO);
                }
                MacMaterialRecipe::Glass { style } => {
                    self.ensure_material_view(true);
                    if let Some(ref material_view) = self.material_view {
                        msg_void_1(material_view.as_ptr(), sel(c"setStyle:"), style);
                        msg_void_1(material_view.as_ptr(), sel(c"setHidden:"), NO);
                    }
                    msg_void_1(self.ns_window, sel(c"setOpaque:"), NO);
                    let clear = msg_id(get_class(c"NSColor"), sel(c"clearColor"));
                    msg_void_1(self.ns_window, sel(c"setBackgroundColor:"), clear);
                    msg_void_1(self.metal_layer, sel(c"setOpaque:"), NO);
                }
            }
        }
    }

    unsafe fn ensure_material_view(&mut self, want_glass: bool) {
        if self.material_view.is_some() && self.material_is_glass == want_glass {
            return;
        }
        let bounds = unsafe { msg_rect(self.ns_view, sel(c"bounds")) };
        let mask = appkit::AUTORESIZING_WIDTH_SIZABLE | appkit::AUTORESIZING_HEIGHT_SIZABLE;

        if self.material_container.is_none() {
            let container = unsafe {
                let raw = msg_id_1(
                    msg_id(get_class(c"NSView"), sel(c"alloc")),
                    sel(c"initWithFrame:"),
                    bounds,
                );
                ObjectPtr::from_owned(raw)
            };
            let Some(container) = container else {
                return;
            };
            unsafe {
                let _retained_view = ObjectPtr::retain(self.ns_view);
                msg_void_1(self.ns_window, sel(c"setContentView:"), container.as_ptr());
                msg_void_1(self.ns_view, sel(c"setAutoresizingMask:"), mask);
                msg_void_1(container.as_ptr(), sel(c"addSubview:"), self.ns_view);
            }
            self.material_container = Some(container);
        }

        if let Some(old_material_view) = self.material_view.take() {
            unsafe { msg_void(old_material_view.as_ptr(), sel(c"removeFromSuperview")) };
        }

        let material_class = if want_glass {
            get_class(c"NSGlassEffectView")
        } else {
            get_class(c"NSVisualEffectView")
        };
        if material_class.is_null() {
            return;
        }
        let material_view = unsafe {
            let raw = msg_id_1(
                msg_id(material_class, sel(c"alloc")),
                sel(c"initWithFrame:"),
                bounds,
            );
            ObjectPtr::from_owned(raw)
        };
        let Some(material_view) = material_view else {
            return;
        };
        unsafe {
            msg_void_1(material_view.as_ptr(), sel(c"setAutoresizingMask:"), mask);
            if let Some(ref container) = self.material_container {
                // Position material view below the Metal NSView.
                msg_void_1(
                    container.as_ptr(),
                    sel(c"addSubview:"),
                    material_view.as_ptr(),
                );
                let _retained_view = ObjectPtr::retain(self.ns_view);
                msg_void(self.ns_view, sel(c"removeFromSuperview"));
                msg_void_1(container.as_ptr(), sel(c"addSubview:"), self.ns_view);
            }
        }
        self.material_view = Some(material_view);
        self.material_is_glass = want_glass;
    }
}

/// Raw pointer wrapper stored in ObjC ivar `_cujuState` (`*mut Rc<RefCell<WindowInner>>`).
type StateCellPointer = *mut Rc<RefCell<WindowInner>>;

unsafe fn borrow_state<'a>(object: Id) -> Option<&'a Rc<RefCell<WindowInner>>> {
    let raw = unsafe { get_ivar_ptr(object, IVAR_STATE) as StateCellPointer };
    if raw.is_null() {
        None
    } else {
        Some(unsafe { &*raw })
    }
}

// ---- Dynamic Objective-C Subclasses: `CujuView` & `CujuWindowDelegate` ----

static CUJU_VIEW_CLASS: OnceLock<usize> = OnceLock::new();
static CUJU_WINDOW_DELEGATE_CLASS: OnceLock<usize> = OnceLock::new();

fn cuju_view_class() -> Class {
    let raw = *CUJU_VIEW_CLASS.get_or_init(|| {
        if let Some(mut builder) = ClassBuilder::new(c"NSView", c"CujuView") {
            builder.add_ivar_ptr(IVAR_STATE);
            unsafe {
                builder.add_method(
                    sel(c"acceptsFirstResponder"),
                    view_yes as *const c_void,
                    c"c@:",
                );
                builder.add_method(sel(c"isOpaque"), view_is_opaque as *const c_void, c"c@:");
                builder.add_method(
                    sel(c"mouseDown:"),
                    view_mouse_down as *const c_void,
                    c"v@:@",
                );
                builder.add_method(sel(c"mouseUp:"), view_mouse_up as *const c_void, c"v@:@");
                builder.add_method(
                    sel(c"rightMouseDown:"),
                    view_right_mouse_down as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"rightMouseUp:"),
                    view_right_mouse_up as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"otherMouseDown:"),
                    view_other_mouse_down as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"otherMouseUp:"),
                    view_other_mouse_up as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"mouseMoved:"),
                    view_mouse_moved as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"mouseDragged:"),
                    view_mouse_moved as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"rightMouseDragged:"),
                    view_mouse_moved as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"otherMouseDragged:"),
                    view_mouse_moved as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"mouseExited:"),
                    view_mouse_exited as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"scrollWheel:"),
                    view_scroll_wheel as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"magnifyWithEvent:"),
                    view_magnify as *const c_void,
                    c"v@:@",
                );
                builder.add_method(sel(c"keyDown:"), view_key_down as *const c_void, c"v@:@");
                builder.add_method(sel(c"keyUp:"), view_key_up as *const c_void, c"v@:@");
                builder.add_method(
                    sel(c"flagsChanged:"),
                    view_flags_changed as *const c_void,
                    c"v@:@",
                );
                // NSTextInputClient IME hooks
                builder.add_method(
                    sel(c"insertText:replacementRange:"),
                    ime_insert_text as *const c_void,
                    c"v@:@{_NSRange=QQ}",
                );
                builder.add_method(
                    sel(c"setMarkedText:selectedRange:replacementRange:"),
                    ime_set_marked_text as *const c_void,
                    c"v@:@{_NSRange=QQ}{_NSRange=QQ}",
                );
                builder.add_method(sel(c"unmarkText"), ime_unmark_text as *const c_void, c"v@:");
                builder.add_method(
                    sel(c"selectedRange"),
                    ime_selected_range as *const c_void,
                    c"{_NSRange=QQ}@:",
                );
                builder.add_method(
                    sel(c"markedRange"),
                    ime_marked_range as *const c_void,
                    c"{_NSRange=QQ}@:",
                );
                builder.add_method(
                    sel(c"hasMarkedText"),
                    ime_has_marked_text as *const c_void,
                    c"c@:",
                );
                builder.add_method(
                    sel(c"attributedSubstringForProposedRange:actualRange:"),
                    ime_attributed_substring as *const c_void,
                    c"@@:{_NSRange=QQ}^{_NSRange=QQ}",
                );
                builder.add_method(
                    sel(c"validAttributesForMarkedText"),
                    ime_valid_attributes as *const c_void,
                    c"@@:",
                );
                builder.add_method(
                    sel(c"firstRectForCharacterRange:actualRange:"),
                    ime_first_rectangle as *const c_void,
                    c"{CGRect={CGPoint=dd}{CGSize=dd}}@:{_NSRange=QQ}^{_NSRange=QQ}",
                );
                builder.add_method(
                    sel(c"characterIndexForPoint:"),
                    ime_character_index as *const c_void,
                    c"Q@:{CGPoint=dd}",
                );
                builder.add_method(
                    sel(c"doCommandBySelector:"),
                    ime_do_command as *const c_void,
                    c"v@::",
                );
                // Drag & drop
                builder.add_method(
                    sel(c"draggingEntered:"),
                    drag_and_drop_dragging_entered as *const c_void,
                    c"Q@:@",
                );
                builder.add_method(
                    sel(c"performDragOperation:"),
                    drag_and_drop_perform_drag as *const c_void,
                    c"c@:@",
                );
            }
            builder.register() as usize
        } else {
            get_class(c"CujuView") as usize
        }
    });
    raw as Class
}

fn cuju_window_delegate_class() -> Class {
    let raw = *CUJU_WINDOW_DELEGATE_CLASS.get_or_init(|| {
        if let Some(mut builder) = ClassBuilder::new(c"NSObject", c"CujuWindowDelegate") {
            builder.add_ivar_ptr(IVAR_STATE);
            unsafe {
                builder.add_method(
                    sel(c"windowShouldClose:"),
                    delegate_window_should_close as *const c_void,
                    c"c@:@",
                );
                builder.add_method(
                    sel(c"windowWillClose:"),
                    delegate_window_will_close as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"windowDidResize:"),
                    delegate_window_did_resize as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"windowDidChangeBackingProperties:"),
                    delegate_window_did_resize as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"windowDidBecomeKey:"),
                    delegate_window_did_become_key as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"windowDidResignKey:"),
                    delegate_window_did_resign_key as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"windowDidMiniaturize:"),
                    delegate_window_state_changed as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"windowDidDeminiaturize:"),
                    delegate_window_state_changed as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"windowDidEnterFullScreen:"),
                    delegate_window_state_changed as *const c_void,
                    c"v@:@",
                );
                builder.add_method(
                    sel(c"windowDidExitFullScreen:"),
                    delegate_window_state_changed as *const c_void,
                    c"v@:@",
                );
            }
            builder.register() as usize
        } else {
            get_class(c"CujuWindowDelegate") as usize
        }
    });
    raw as Class
}

unsafe fn event_view_point(view: Id, event: Id) -> (f32, f32) {
    let window_point = unsafe { msg_point(event, sel(c"locationInWindow")) };
    let local = unsafe { msg_point_2(view, sel(c"convertPoint:fromView:"), window_point, NIL) };
    let bounds = unsafe { msg_rect(view, sel(c"bounds")) };
    let flipped = flip_point_y(local.x, local.y, bounds.size.height);
    (flipped.x as f32, flipped.y as f32)
}

unsafe extern "C" fn view_yes(_self: Id, _selector: Sel) -> i8 {
    YES
}

unsafe extern "C" fn view_is_opaque(this: Id, _selector: Sel) -> i8 {
    if let Some(window_inner) = unsafe { borrow_state(this) }
        && let Ok(state) = window_inner.try_borrow()
    {
        return if state.material_view.is_some() || state.is_popup {
            NO
        } else {
            YES
        };
    }
    YES
}

unsafe fn handle_mouse_down(this: Id, event: Id, button: PointerButton) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let (x, y) = unsafe { event_view_point(this, event) };
    let modifiers = translate_modifiers(unsafe { msg_uint(event, sel(c"modifierFlags")) });
    let click_count = unsafe { msg_int(event, sel(c"clickCount")).max(1) as u32 };

    let (custom_titlebar, ns_window) = {
        let Ok(mut state) = window_inner.try_borrow_mut() else {
            return;
        };
        if state.closed {
            return;
        }
        state.last_mouse_down_event = unsafe { ObjectPtr::retain(event) };
        (state.title_bar == TitleBarStyle::Custom, state.ns_window)
    };

    if button == PointerButton::Primary && custom_titlebar {
        match hit_test_window_frame(&window_inner, x, y) {
            FrameHit::Caption => {
                if click_count == 2 {
                    unsafe { msg_void_1(ns_window, sel(c"performZoom:"), NIL) };
                } else {
                    unsafe { msg_void_1(ns_window, sel(c"performWindowDragWithEvent:"), event) };
                }
                return;
            }
            FrameHit::Close | FrameHit::Minimize | FrameHit::Maximize => {
                // Traffic light clicks are never swallowed by caption drag.
                return;
            }
            _ => {}
        }
    }

    emit_window_event(
        &window_inner,
        WindowEvent::PointerDown {
            x,
            y,
            button,
            click_count,
            modifiers,
        },
    );
}

unsafe fn handle_mouse_up(this: Id, event: Id, button: PointerButton) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let (x, y) = unsafe { event_view_point(this, event) };
    let modifiers = translate_modifiers(unsafe { msg_uint(event, sel(c"modifierFlags")) });
    if let Ok(mut state) = window_inner.try_borrow_mut() {
        state.last_mouse_down_event = None;
    }
    emit_window_event(
        &window_inner,
        WindowEvent::PointerUp {
            x,
            y,
            button,
            modifiers,
        },
    );
}

unsafe extern "C" fn view_mouse_down(this: Id, _selector: Sel, event: Id) {
    unsafe { handle_mouse_down(this, event, PointerButton::Primary) };
}

unsafe extern "C" fn view_mouse_up(this: Id, _selector: Sel, event: Id) {
    unsafe { handle_mouse_up(this, event, PointerButton::Primary) };
}

unsafe extern "C" fn view_right_mouse_down(this: Id, _selector: Sel, event: Id) {
    unsafe { handle_mouse_down(this, event, PointerButton::Secondary) };
}

unsafe extern "C" fn view_right_mouse_up(this: Id, _selector: Sel, event: Id) {
    unsafe { handle_mouse_up(this, event, PointerButton::Secondary) };
}

unsafe extern "C" fn view_other_mouse_down(this: Id, _selector: Sel, event: Id) {
    unsafe { handle_mouse_down(this, event, PointerButton::Middle) };
}

unsafe extern "C" fn view_other_mouse_up(this: Id, _selector: Sel, event: Id) {
    unsafe { handle_mouse_up(this, event, PointerButton::Middle) };
}

unsafe extern "C" fn view_mouse_moved(this: Id, _selector: Sel, event: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let (x, y) = unsafe { event_view_point(this, event) };
    let modifiers = translate_modifiers(unsafe { msg_uint(event, sel(c"modifierFlags")) });
    emit_window_event(&window_inner, WindowEvent::PointerMove { x, y, modifiers });
}

unsafe extern "C" fn view_mouse_exited(this: Id, _selector: Sel, _event: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    emit_window_event(&window_inner, WindowEvent::PointerLeave);
}

unsafe extern "C" fn view_scroll_wheel(this: Id, _selector: Sel, event: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let (x, y) = unsafe { event_view_point(this, event) };
    let modifiers = translate_modifiers(unsafe { msg_uint(event, sel(c"modifierFlags")) });
    let precise = unsafe { msg_bool(event, sel(c"hasPreciseScrollingDeltas")) };
    let scale = if precise { 1.0 } else { 20.0 };
    let delta_x = (unsafe { msg_f64(event, sel(c"scrollingDeltaX")) } * scale) as f32;
    let delta_y = (unsafe { msg_f64(event, sel(c"scrollingDeltaY")) } * scale) as f32;
    emit_window_event(
        &window_inner,
        WindowEvent::Scroll {
            x,
            y,
            dx: delta_x,
            dy: delta_y,
            modifiers,
        },
    );
}

unsafe extern "C" fn view_magnify(this: Id, _selector: Sel, event: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let (x, y) = unsafe { event_view_point(this, event) };
    let magnification = unsafe { msg_f64(event, sel(c"magnification")) } as f32;
    // Map pinch magnification onto a Control+Scroll delta convention.
    let mut modifiers = translate_modifiers(unsafe { msg_uint(event, sel(c"modifierFlags")) });
    modifiers |= cuju_platform::KeyModifiers::CONTROL;
    emit_window_event(
        &window_inner,
        WindowEvent::Scroll {
            x,
            y,
            dx: 0.0,
            dy: magnification * 100.0,
            modifiers,
        },
    );
}

unsafe extern "C" fn view_key_down(this: Id, _selector: Sel, event: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let raw_code = unsafe { msg_u16(event, sel(c"keyCode")) };
    let modifiers = translate_modifiers(unsafe { msg_uint(event, sel(c"modifierFlags")) });
    let repeat = unsafe { msg_bool(event, sel(c"isARepeat")) };
    let key_code = mac_keycode_to_cuju(raw_code);

    emit_window_event(
        &window_inner,
        WindowEvent::KeyDown {
            key_code,
            modifiers,
            repeat,
        },
    );

    let (closed, ime_active) = window_inner.try_borrow().map_or((true, false), |state| {
        (state.closed, state.ime_rectangle.enabled)
    });
    if closed {
        return;
    }

    if ime_active {
        unsafe {
            let input_context = msg_id(this, sel(c"inputContext"));
            if !input_context.is_null() {
                let _ = msg_bool_1(input_context, sel(c"handleEvent:"), event);
            }
        }
    } else if !modifiers
        .intersects(cuju_platform::KeyModifiers::CONTROL | cuju_platform::KeyModifiers::META)
    {
        let characters = unsafe { msg_id(event, sel(c"characters")) };
        let text = unsafe { nsstring_to_string(characters) };
        if !text.is_empty()
            && !text
                .chars()
                .all(|character| character < ' ' || character == '\x7f')
        {
            emit_window_event(&window_inner, WindowEvent::TextInput { text });
        }
    }
}

unsafe extern "C" fn view_key_up(this: Id, _selector: Sel, event: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let raw_code = unsafe { msg_u16(event, sel(c"keyCode")) };
    let modifiers = translate_modifiers(unsafe { msg_uint(event, sel(c"modifierFlags")) });
    let key_code = mac_keycode_to_cuju(raw_code);
    emit_window_event(
        &window_inner,
        WindowEvent::KeyUp {
            key_code,
            modifiers,
        },
    );
}

unsafe extern "C" fn view_flags_changed(this: Id, _selector: Sel, event: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let raw_code = unsafe { msg_u16(event, sel(c"keyCode")) };
    let flags = unsafe { msg_uint(event, sel(c"modifierFlags")) };
    let Some(transition) = translate_flags_changed(raw_code, flags) else {
        return;
    };
    if transition.is_down {
        emit_window_event(
            &window_inner,
            WindowEvent::KeyDown {
                key_code: transition.key_code,
                modifiers: transition.modifiers,
                repeat: false,
            },
        );
        if transition.is_caps_lock {
            emit_window_event(
                &window_inner,
                WindowEvent::KeyUp {
                    key_code: transition.key_code,
                    modifiers: transition.modifiers,
                },
            );
        }
    } else {
        emit_window_event(
            &window_inner,
            WindowEvent::KeyUp {
                key_code: transition.key_code,
                modifiers: transition.modifiers,
            },
        );
    }
}

// ---- NSTextInputClient IME callbacks ----

unsafe fn extract_ns_string_from_text(object: Id) -> String {
    if object.is_null() {
        return String::new();
    }
    let string_selector = sel(c"string");
    let ns_string = if unsafe { responds_to_selector(object, string_selector) } {
        unsafe { msg_id(object, string_selector) }
    } else {
        object
    };
    unsafe { nsstring_to_string(ns_string) }
}

unsafe extern "C" fn ime_insert_text(
    this: Id,
    _selector: Sel,
    text_object: Id,
    _replacement: NSRange,
) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let text = unsafe { extract_ns_string_from_text(text_object) };
    let had_marked = if let Ok(mut state) = window_inner.try_borrow_mut() {
        let had = !state.marked_text.is_empty();
        state.marked_text.clear();
        had
    } else {
        false
    };
    if had_marked {
        emit_window_event(
            &window_inner,
            WindowEvent::ImePreedit {
                cursor_start: 0,
                cursor_end: 0,
                text: String::new(),
            },
        );
    }
    if !text.is_empty() {
        emit_window_event(&window_inner, WindowEvent::TextInput { text });
    }
}

unsafe extern "C" fn ime_set_marked_text(
    this: Id,
    _selector: Sel,
    text_object: Id,
    selected: NSRange,
    _replacement: NSRange,
) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let text = unsafe { extract_ns_string_from_text(text_object) };
    if let Ok(mut state) = window_inner.try_borrow_mut() {
        state.marked_text.clone_from(&text);
    } else {
        return;
    }
    let start = utf16_index_to_utf8_byte(&text, selected.location) as u32;
    let end =
        utf16_index_to_utf8_byte(&text, selected.location.saturating_add(selected.length)) as u32;
    emit_window_event(
        &window_inner,
        WindowEvent::ImePreedit {
            cursor_start: start,
            cursor_end: end,
            text,
        },
    );
}

unsafe extern "C" fn ime_unmark_text(this: Id, _selector: Sel) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let had_marked = if let Ok(mut state) = window_inner.try_borrow_mut() {
        let had = !state.marked_text.is_empty();
        state.marked_text.clear();
        had
    } else {
        false
    };
    if had_marked {
        emit_window_event(
            &window_inner,
            WindowEvent::ImePreedit {
                cursor_start: 0,
                cursor_end: 0,
                text: String::new(),
            },
        );
    }
}

unsafe extern "C" fn ime_selected_range(_this: Id, _selector: Sel) -> NSRange {
    NSRange::new(0, 0)
}

unsafe extern "C" fn ime_marked_range(this: Id, _selector: Sel) -> NSRange {
    if let Some(window_inner) = unsafe { borrow_state(this) }
        && let Ok(state) = window_inner.try_borrow()
        && !state.marked_text.is_empty()
    {
        return NSRange::new(0, state.marked_text.encode_utf16().count());
    }
    NSRange::not_found()
}

unsafe extern "C" fn ime_has_marked_text(this: Id, _selector: Sel) -> i8 {
    if let Some(window_inner) = unsafe { borrow_state(this) }
        && let Ok(state) = window_inner.try_borrow()
        && !state.marked_text.is_empty()
    {
        return YES;
    }
    NO
}

unsafe extern "C" fn ime_attributed_substring(
    _this: Id,
    _selector: Sel,
    _proposed: NSRange,
    _actual: *mut NSRange,
) -> Id {
    NIL
}

unsafe extern "C" fn ime_valid_attributes(_this: Id, _selector: Sel) -> Id {
    let array_class = get_class(c"NSArray");
    if array_class.is_null() {
        NIL
    } else {
        unsafe { msg_id(array_class, sel(c"array")) }
    }
}

unsafe extern "C" fn ime_first_rectangle(
    this: Id,
    _selector: Sel,
    _range: NSRange,
    _actual: *mut NSRange,
) -> CGRect {
    let Some(window_inner) = (unsafe { borrow_state(this) }) else {
        return CGRect::ZERO;
    };
    let Ok(state) = window_inner.try_borrow() else {
        return CGRect::ZERO;
    };
    let bounds = unsafe { msg_rect(this, sel(c"bounds")) };
    let local_rectangle = caret_rect_to_appkit(state.ime_rectangle, bounds.size.height);
    let in_window = unsafe { msg_rect_2(this, sel(c"convertRect:toView:"), local_rectangle, NIL) };
    unsafe { msg_rect_1(state.ns_window, sel(c"convertRectToScreen:"), in_window) }
}

unsafe extern "C" fn ime_character_index(_this: Id, _selector: Sel, _point: CGPoint) -> NSUInteger {
    NSRange::NOT_FOUND
}

unsafe extern "C" fn ime_do_command(_this: Id, _selector: Sel, _command_selector: Sel) {}

// ---- Drag & Drop callbacks ----

unsafe fn extract_dropped_file_paths(sender: Id) -> Vec<String> {
    let mut paths = Vec::new();
    if sender.is_null() {
        return paths;
    }
    let pasteboard = unsafe { msg_id(sender, sel(c"draggingPasteboard")) };
    if pasteboard.is_null() {
        return paths;
    }

    // Modern AppKit path: read NSURL objects directly from the dragging pasteboard.
    let url_class = get_class(c"NSURL");
    let array_class = get_class(c"NSArray");
    if !url_class.is_null() && !array_class.is_null() {
        let classes = unsafe { msg_id_1(array_class, sel(c"arrayWithObject:"), url_class) };
        if !classes.is_null() {
            let urls = unsafe {
                msg_id_2(
                    pasteboard,
                    sel(c"readObjectsForClasses:options:"),
                    classes,
                    NIL,
                )
            };
            if !urls.is_null() {
                let count = unsafe { msg_uint(urls, sel(c"count")) };
                for index in 0..count {
                    let url = unsafe { msg_id_1(urls, sel(c"objectAtIndex:"), index) };
                    if !url.is_null() && unsafe { msg_bool(url, sel(c"isFileURL")) } {
                        let ns_path = unsafe { msg_id(url, sel(c"path")) };
                        let path = unsafe { nsstring_to_string(ns_path) };
                        if !path.is_empty() {
                            paths.push(path);
                        }
                    }
                }
            }
        }
    }

    // Legacy fallback: NSFilenamesPboardType property list array of file paths.
    if paths.is_empty()
        && let Some(pasteboard_type) = nsstring_from_str("NSFilenamesPboardType")
    {
        let property_list = unsafe {
            msg_id_1(
                pasteboard,
                sel(c"propertyListForType:"),
                pasteboard_type.as_ptr(),
            )
        };
        if !property_list.is_null() && unsafe { responds_to_selector(property_list, sel(c"count")) }
        {
            let count = unsafe { msg_uint(property_list, sel(c"count")) };
            for index in 0..count {
                let item = unsafe { msg_id_1(property_list, sel(c"objectAtIndex:"), index) };
                let path = unsafe { nsstring_to_string(item) };
                if !path.is_empty() {
                    paths.push(path);
                }
            }
        }
    }

    paths
}

unsafe extern "C" fn drag_and_drop_dragging_entered(
    _this: Id,
    _selector: Sel,
    _sender: Id,
) -> NSUInteger {
    appkit::DRAG_OPERATION_COPY
}

unsafe extern "C" fn drag_and_drop_perform_drag(this: Id, _selector: Sel, sender: Id) -> i8 {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return NO;
    };
    let paths = unsafe { extract_dropped_file_paths(sender) };
    if paths.is_empty() {
        return NO;
    }
    if let Ok(mut state) = window_inner.try_borrow_mut() {
        if state.closed {
            return NO;
        }
        state.dropped_files.extend(paths);
        return YES;
    }
    NO
}

// ---- NSWindowDelegate callbacks ----

unsafe extern "C" fn delegate_window_should_close(this: Id, _selector: Sel, _sender: Id) -> i8 {
    if let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) {
        emit_window_event(&window_inner, WindowEvent::CloseRequested);
        return NO;
    }
    YES
}

unsafe extern "C" fn delegate_window_will_close(this: Id, _selector: Sel, _notification: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    emit_window_event(&window_inner, WindowEvent::Closed);
    if let Ok(mut state) = window_inner.try_borrow_mut() {
        state.closed = true;
        state.events = None;
        state.last_mouse_down_event = None;
    }
}

unsafe extern "C" fn delegate_window_did_resize(this: Id, _selector: Sel, _notification: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    if let Ok(mut state) = window_inner.try_borrow_mut() {
        state.keep_buttons();
    }
    refresh_geometry_and_emit(&window_inner);
}

unsafe extern "C" fn delegate_window_did_become_key(this: Id, _selector: Sel, _notification: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    if let Ok(mut state) = window_inner.try_borrow_mut() {
        state.focused = true;
    }
    emit_window_event(&window_inner, WindowEvent::Focus { focused: true });
}

unsafe extern "C" fn delegate_window_did_resign_key(this: Id, _selector: Sel, _notification: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    if let Ok(mut state) = window_inner.try_borrow_mut() {
        state.focused = false;
    }
    emit_window_event(&window_inner, WindowEvent::Focus { focused: false });
}

unsafe extern "C" fn delegate_window_state_changed(this: Id, _selector: Sel, _notification: Id) {
    let Some(window_inner) = (unsafe { borrow_state(this) }).map(Rc::clone) else {
        return;
    };
    let changed_state = if let Ok(mut state) = window_inner.try_borrow_mut() {
        let new_state = state.read_window_state();
        if new_state != state.window_state {
            state.window_state = new_state;
            Some(new_state)
        } else {
            None
        }
    } else {
        None
    };
    if let Some(new_state) = changed_state {
        emit_window_event(&window_inner, WindowEvent::StateChanged(new_state));
    }
    if let Ok(mut state) = window_inner.try_borrow_mut() {
        state.keep_buttons();
    }
    refresh_geometry_and_emit(&window_inner);
}

// ---- CVDisplayLink callback ----

struct DisplayLinkContext {
    waker: Arc<MacWaker>,
    frame_pending: Arc<AtomicBool>,
    window_id: u64,
}

unsafe extern "C" fn display_link_callback(
    _link: CVDisplayLinkRef,
    _now: *const c_void,
    _output_time: *const c_void,
    _flags_in: u64,
    _flags_out: *mut u64,
    user_info: *mut c_void,
) -> CVReturn {
    if user_info.is_null() {
        return 0;
    }
    let context = unsafe { &*user_info.cast::<DisplayLinkContext>() };
    if context
        .frame_pending
        .compare_exchange(true, false, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let window_id = context.window_id;
        let _ = context.waker.post(Box::new(move || {
            deliver_frame_for_window(window_id);
        }));
    }
    0
}

/// Native macOS top-level window implementing [`cuju_platform::PlatformWindow`].
pub struct MacWindow {
    window_id: u64,
    inner: Rc<RefCell<WindowInner>>,
    state_box_pointer: StateCellPointer,
    ns_window: ObjectPtr,
    ns_view: ObjectPtr,
    ns_delegate: ObjectPtr,
    metal_layer: ObjectPtr,
    display_link: CVDisplayLinkRef,
    display_link_context: *mut DisplayLinkContext,
}

impl MacWindow {
    pub(crate) fn new(
        id: u64,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
        waker: Arc<MacWaker>,
    ) -> Result<Self, PlatformError> {
        let _pool = AutoreleasePool::new();
        let mut style = if config.decorated {
            appkit::STYLE_MASK_TITLED
                | appkit::STYLE_MASK_CLOSABLE
                | appkit::STYLE_MASK_MINIATURIZABLE
        } else {
            appkit::STYLE_MASK_BORDERLESS
        };
        if config.resizable {
            style |= appkit::STYLE_MASK_RESIZABLE;
        }
        if config.title_bar == TitleBarStyle::Custom {
            style |= appkit::STYLE_MASK_FULL_SIZE_CONTENT_VIEW;
        }

        let content_rectangle = CGRect::new(
            0.0,
            0.0,
            f64::from(config.size.width.max(1)),
            f64::from(config.size.height.max(1)),
        );

        let ns_window = unsafe {
            let allocated = msg_id(get_class(c"NSWindow"), sel(c"alloc"));
            let raw = msg_id_4(
                allocated,
                sel(c"initWithContentRect:styleMask:backing:defer:"),
                content_rectangle,
                style,
                appkit::BACKING_STORE_BUFFERED,
                NO,
            );
            ObjectPtr::from_owned(raw)
        }
        .ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("NSWindow allocation failed"))
        })?;

        unsafe {
            msg_void_1(ns_window.as_ptr(), sel(c"setReleasedWhenClosed:"), NO);
            if config.title_bar == TitleBarStyle::Custom {
                msg_void_1(
                    ns_window.as_ptr(),
                    sel(c"setTitlebarAppearsTransparent:"),
                    YES,
                );
                msg_void_1(
                    ns_window.as_ptr(),
                    sel(c"setTitleVisibility:"),
                    appkit::WINDOW_TITLE_HIDDEN,
                );
            }
            if let Some(title) = nsstring_from_str(&config.title) {
                msg_void_1(ns_window.as_ptr(), sel(c"setTitle:"), title.as_ptr());
            }
            if config.always_on_top {
                msg_void_1(
                    ns_window.as_ptr(),
                    sel(c"setLevel:"),
                    appkit::FLOATING_WINDOW_LEVEL,
                );
            }
            if let Some(minimum) = config.minimum_size {
                msg_void_1(
                    ns_window.as_ptr(),
                    sel(c"setContentMinSize:"),
                    CGSize::new(f64::from(minimum.width), f64::from(minimum.height)),
                );
            }
            if let Some(maximum) = config.maximum_size {
                msg_void_1(
                    ns_window.as_ptr(),
                    sel(c"setContentMaxSize:"),
                    CGSize::new(f64::from(maximum.width), f64::from(maximum.height)),
                );
            }
        }

        Self::assemble_window(id, ns_window, config, events, waker, false)
    }

    fn assemble_window(
        id: u64,
        ns_window: ObjectPtr,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
        waker: Arc<MacWaker>,
        is_popup: bool,
    ) -> Result<Self, PlatformError> {
        let view_class = cuju_view_class();
        let delegate_class = cuju_window_delegate_class();
        let layer_class = get_class(c"CAMetalLayer");

        let bounds = CGRect::new(
            0.0,
            0.0,
            f64::from(config.size.width.max(1)),
            f64::from(config.size.height.max(1)),
        );

        let ns_view = unsafe {
            let raw = msg_id_1(
                msg_id(view_class, sel(c"alloc")),
                sel(c"initWithFrame:"),
                bounds,
            );
            ObjectPtr::from_owned(raw)
        }
        .ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("CujuView allocation failed"))
        })?;

        let ns_delegate = unsafe {
            let raw = msg_id(msg_id(delegate_class, sel(c"alloc")), sel(c"init"));
            ObjectPtr::from_owned(raw)
        }
        .ok_or_else(|| {
            PlatformError::InitializationFailed(String::from(
                "CujuWindowDelegate allocation failed",
            ))
        })?;

        let metal_layer = unsafe {
            let raw = msg_id(layer_class, sel(c"layer"));
            ObjectPtr::retain(raw)
        }
        .ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("CAMetalLayer creation failed"))
        })?;

        let scale =
            unsafe { clamp_scale_factor(msg_f64(ns_window.as_ptr(), sel(c"backingScaleFactor"))) };
        let physical_size = logical_to_physical_size(bounds.size.width, bounds.size.height, scale);

        unsafe {
            msg_void_1(
                metal_layer.as_ptr(),
                sel(c"setContentsScale:"),
                f64::from(scale),
            );
            msg_void_1(
                metal_layer.as_ptr(),
                sel(c"setDrawableSize:"),
                CGSize::new(
                    f64::from(physical_size.width),
                    f64::from(physical_size.height),
                ),
            );
            // Layer-hosting NSView: setLayer: before setWantsLayer:YES.
            msg_void_1(ns_view.as_ptr(), sel(c"setLayer:"), metal_layer.as_ptr());
            msg_void_1(ns_view.as_ptr(), sel(c"setWantsLayer:"), YES);
            msg_void_1(
                ns_window.as_ptr(),
                sel(c"setContentView:"),
                ns_view.as_ptr(),
            );
            msg_void_1(
                ns_window.as_ptr(),
                sel(c"setDelegate:"),
                ns_delegate.as_ptr(),
            );
            msg_void_1(ns_window.as_ptr(), sel(c"setAcceptsMouseMovedEvents:"), YES);

            // Install NSTrackingArea for mouseMoved / mouseExited.
            let tracking_area_class = get_class(c"NSTrackingArea");
            if !tracking_area_class.is_null() {
                let tracking_area = msg_id_4(
                    msg_id(tracking_area_class, sel(c"alloc")),
                    sel(c"initWithRect:options:owner:userInfo:"),
                    CGRect::ZERO,
                    appkit::TRACKING_MOUSE_ENTERED_AND_EXITED
                        | appkit::TRACKING_MOUSE_MOVED
                        | appkit::TRACKING_ACTIVE_ALWAYS
                        | appkit::TRACKING_IN_VISIBLE_RECT,
                    ns_view.as_ptr(),
                    NIL,
                );
                if !tracking_area.is_null() {
                    msg_void_1(ns_view.as_ptr(), sel(c"addTrackingArea:"), tracking_area);
                    let _ = ObjectPtr::from_owned(tracking_area);
                }
            }

            // Register file-URL drag-and-drop.
            if let Some(file_url_uti) = nsstring_from_str("public.file-url") {
                let array = msg_id_1(
                    get_class(c"NSArray"),
                    sel(c"arrayWithObject:"),
                    file_url_uti.as_ptr(),
                );
                if !array.is_null() {
                    msg_void_1(ns_view.as_ptr(), sel(c"registerForDraggedTypes:"), array);
                }
            }
        }

        let frame_pending = Arc::new(AtomicBool::new(false));
        let inner = Rc::new(RefCell::new(WindowInner {
            id,
            ns_window: ns_window.as_ptr(),
            ns_view: ns_view.as_ptr(),
            metal_layer: metal_layer.as_ptr(),
            material_container: None,
            material_view: None,
            material_is_glass: false,
            events: Some(events),
            waker: Arc::clone(&waker),
            origin_instant: Instant::now(),
            surface_size: physical_size,
            scale_factor: scale,
            focused: !is_popup,
            window_state: config.state,
            title_bar: config.title_bar,
            traffic_lights: None,
            traffic_light_offset: [0.0, 0.0],
            ime_rectangle: TextInputRect::default(),
            marked_text: String::new(),
            cursor_hidden: false,
            closed: false,
            frame_pending: Arc::clone(&frame_pending),
            is_popup,
            popup_shown: !is_popup,
            last_mouse_down_event: None,
            dropped_files: Vec::new(),
        }));
        register_live_window(id, &inner);

        let state_box_pointer = Box::into_raw(Box::new(Rc::clone(&inner)));
        unsafe {
            set_ivar_ptr(
                ns_view.as_ptr(),
                IVAR_STATE,
                state_box_pointer.cast::<c_void>(),
            );
            set_ivar_ptr(
                ns_delegate.as_ptr(),
                IVAR_STATE,
                state_box_pointer.cast::<c_void>(),
            );
        }

        // Create CVDisplayLink for vsync frame pacing.
        let mut display_link: CVDisplayLinkRef = ptr::null_mut();
        let display_link_context = Box::into_raw(Box::new(DisplayLinkContext {
            waker,
            frame_pending,
            window_id: id,
        }));
        unsafe {
            if CVDisplayLinkCreateWithActiveCGDisplays(&raw mut display_link) == 0
                && !display_link.is_null()
            {
                let _ = CVDisplayLinkSetOutputCallback(
                    display_link,
                    display_link_callback,
                    display_link_context.cast::<c_void>(),
                );
                let _ = CVDisplayLinkStart(display_link);
            }
        }

        if config.material != WindowMaterial::None {
            inner.borrow_mut().apply_window_material(config.material);
        }
        if !is_popup && config.visible {
            unsafe {
                msg_void(ns_window.as_ptr(), sel(c"center"));
                msg_void_1(ns_window.as_ptr(), sel(c"makeKeyAndOrderFront:"), NIL);
            }
        }
        inner.borrow_mut().keep_buttons();

        Ok(Self {
            window_id: id,
            inner,
            state_box_pointer,
            ns_window,
            ns_view,
            ns_delegate,
            metal_layer,
            display_link,
            display_link_context,
        })
    }

    /// Drains any file paths received via AppKit drag-and-drop (`performDragOperation:`).
    pub fn take_dropped_files(&mut self) -> Vec<String> {
        self.inner.try_borrow_mut().map_or_else(
            |_| Vec::new(),
            |mut state| core::mem::take(&mut state.dropped_files),
        )
    }

    /// Configures custom titlebar traffic-light button offset `[offset_x, offset_y]` in logical
    /// points and immediately repositions AppKit's standard window buttons & titlebar container.
    pub fn set_window_buttons_offset(&mut self, offset_x: f64, offset_y: f64) {
        let mut state = self.inner.borrow_mut();
        state.traffic_light_offset = [offset_x, offset_y];
        if let Some(ref mut layout) = state.traffic_lights {
            layout.set_offset(offset_x, offset_y);
        }
        state.keep_buttons();
    }

    /// Returns the `SystemTitleBarControls` exclusion rectangle `[x, y, width, height]` in Cuju
    /// top-left logical coordinates (or `[0; 4]` when using a system title bar).
    pub fn system_titlebar_controls_rect(&self) -> [f32; 4] {
        let state = self.inner.borrow();
        let Some(ref layout) = state.traffic_lights else {
            return [0.0; 4];
        };
        let window_size = unsafe { msg_rect(state.ns_window, sel(c"frame")).size };
        layout.system_controls_exclusion_rect(state.button_sizes(), window_size)
    }

    fn cleanup_native(&mut self) {
        unregister_live_window(self.window_id);
        if !self.display_link.is_null() {
            unsafe {
                let _ = CVDisplayLinkStop(self.display_link);
                CVDisplayLinkRelease(self.display_link);
            }
            self.display_link = ptr::null_mut();
        }
        unsafe {
            set_ivar_ptr(self.ns_view.as_ptr(), IVAR_STATE, ptr::null_mut());
            set_ivar_ptr(self.ns_delegate.as_ptr(), IVAR_STATE, ptr::null_mut());
            msg_void_1(self.ns_window.as_ptr(), sel(c"setDelegate:"), NIL);
            msg_void(self.ns_window.as_ptr(), sel(c"close"));
        }
        if let Ok(mut state) = self.inner.try_borrow_mut() {
            state.closed = true;
            state.events = None;
            state.last_mouse_down_event = None;
            state.material_view = None;
            state.material_container = None;
            state.dropped_files.clear();
        }
    }
}

impl Drop for MacWindow {
    fn drop(&mut self) {
        self.cleanup_native();
        if !self.display_link_context.is_null() {
            let _ = unsafe { Box::from_raw(self.display_link_context) };
            self.display_link_context = ptr::null_mut();
        }
        if !self.state_box_pointer.is_null() {
            let _ = unsafe { Box::from_raw(self.state_box_pointer) };
            self.state_box_pointer = ptr::null_mut();
        }
    }
}

fn query_material_support(material: WindowMaterial) -> MaterialSupport {
    if material == WindowMaterial::None {
        return MaterialSupport::None;
    }
    unsafe {
        let workspace = msg_id(get_class(c"NSWorkspace"), sel(c"sharedWorkspace"));
        if !workspace.is_null()
            && msg_bool(
                workspace,
                sel(c"accessibilityDisplayShouldReduceTransparency"),
            )
        {
            MaterialSupport::None
        } else {
            MaterialSupport::Full
        }
    }
}

impl PlatformWindow for MacWindow {
    fn id(&self) -> u64 {
        self.window_id
    }

    fn surface_handle(&self) -> SurfaceHandle {
        SurfaceHandle::AppKit {
            ns_view: self.ns_view.as_ptr(),
            metal_layer: self.metal_layer.as_ptr(),
        }
    }

    fn surface_size(&self) -> SurfaceSize {
        self.inner.borrow().surface_size
    }

    fn scale_factor(&self) -> f32 {
        self.inner.borrow().scale_factor
    }

    fn is_focused(&self) -> bool {
        self.inner.borrow().focused
    }

    fn state(&self) -> WindowState {
        self.inner.borrow().window_state
    }

    fn request_frame(&mut self) {
        let waker = {
            let state = self.inner.borrow();
            if state.closed {
                return;
            }
            state.frame_pending.store(true, Ordering::Release);
            if !self.display_link.is_null() {
                return;
            }
            Arc::clone(&state.waker)
        };
        let window_id = self.window_id;
        let _ = waker.post(Box::new(move || {
            deliver_frame_for_window(window_id);
        }));
    }

    fn request_frame_after(&mut self, delay: Duration) {
        if delay.is_zero() {
            self.request_frame();
            return;
        }
        let (frame_pending, waker) = {
            let state = self.inner.borrow();
            if state.closed {
                return;
            }
            (Arc::clone(&state.frame_pending), Arc::clone(&state.waker))
        };
        let has_display_link = !self.display_link.is_null();
        let window_id = self.window_id;
        schedule_main_timer(
            delay,
            Box::new(move || {
                frame_pending.store(true, Ordering::Release);
                if has_display_link {
                    let _ = waker.wake();
                } else {
                    let _ = waker.post(Box::new(move || {
                        deliver_frame_for_window(window_id);
                    }));
                }
            }),
        );
    }

    fn close(&mut self) {
        self.cleanup_native();
    }

    fn set_title(&mut self, title: &str) {
        let _pool = AutoreleasePool::new();
        if let Some(ns_title) = nsstring_from_str(title) {
            unsafe {
                msg_void_1(
                    self.ns_window.as_ptr(),
                    sel(c"setTitle:"),
                    ns_title.as_ptr(),
                )
            };
        }
        self.inner.borrow_mut().keep_buttons();
    }

    fn set_cursor(&mut self, shape: CursorShape) {
        let _pool = AutoreleasePool::new();
        let cursor_class = get_class(c"NSCursor");
        if cursor_class.is_null() {
            return;
        }
        let mut state = self.inner.borrow_mut();
        match map_cursor_shape(shape) {
            MacCursorRecipe::Hidden => {
                if !state.cursor_hidden {
                    unsafe { msg_void(cursor_class, sel(c"hide")) };
                    state.cursor_hidden = true;
                }
            }
            MacCursorRecipe::Selector(name) => {
                if state.cursor_hidden {
                    unsafe { msg_void(cursor_class, sel(c"unhide")) };
                    state.cursor_hidden = false;
                }
                if let Ok(selector_name) = std::ffi::CString::new(name) {
                    unsafe {
                        let cursor = msg_id(cursor_class, sel(&selector_name));
                        if !cursor.is_null() {
                            msg_void(cursor, sel(c"set"));
                        }
                    }
                }
            }
            MacCursorRecipe::FrameResize {
                position,
                fallback_selector,
            } => {
                if state.cursor_hidden {
                    unsafe { msg_void(cursor_class, sel(c"unhide")) };
                    state.cursor_hidden = false;
                }
                unsafe {
                    let modern_selector = sel(c"frameResizeCursorFromPosition:inDirections:");
                    let cursor = if responds_to_selector(cursor_class, modern_selector) {
                        msg_id_2(
                            cursor_class,
                            modern_selector,
                            position,
                            appkit::FRAME_RESIZE_DIRECTIONS_ALL,
                        )
                    } else if let Ok(selector_name) = std::ffi::CString::new(fallback_selector) {
                        msg_id(cursor_class, sel(&selector_name))
                    } else {
                        NIL
                    };
                    if !cursor.is_null() {
                        msg_void(cursor, sel(c"set"));
                    }
                }
            }
        }
    }

    fn set_ime_state(&mut self, rectangle: TextInputRect) {
        let should_discard = {
            let mut state = self.inner.borrow_mut();
            let was_enabled = state.ime_rectangle.enabled;
            state.ime_rectangle = rectangle;
            if was_enabled && !rectangle.enabled && !state.marked_text.is_empty() {
                state.marked_text.clear();
                true
            } else {
                false
            }
        };
        if should_discard {
            unsafe {
                let input_context = msg_id(self.ns_view.as_ptr(), sel(c"inputContext"));
                if !input_context.is_null() {
                    msg_void(input_context, sel(c"discardMarkedText"));
                }
            }
        }
    }

    fn set_state(&mut self, state: WindowState) {
        let current = self.inner.borrow().read_window_state();
        if current == state {
            return;
        }
        unsafe {
            match state {
                WindowState::Minimized => {
                    msg_void_1(self.ns_window.as_ptr(), sel(c"miniaturize:"), NIL);
                }
                WindowState::Maximized => {
                    if current == WindowState::Minimized {
                        msg_void_1(self.ns_window.as_ptr(), sel(c"deminiaturize:"), NIL);
                    }
                    if !msg_bool(self.ns_window.as_ptr(), sel(c"isZoomed")) {
                        msg_void_1(self.ns_window.as_ptr(), sel(c"zoom:"), NIL);
                    }
                }
                WindowState::Fullscreen => {
                    msg_void_1(self.ns_window.as_ptr(), sel(c"toggleFullScreen:"), NIL);
                }
                WindowState::Normal => {
                    if current == WindowState::Fullscreen {
                        msg_void_1(self.ns_window.as_ptr(), sel(c"toggleFullScreen:"), NIL);
                    } else if current == WindowState::Minimized {
                        msg_void_1(self.ns_window.as_ptr(), sel(c"deminiaturize:"), NIL);
                    } else if current == WindowState::Maximized {
                        msg_void_1(self.ns_window.as_ptr(), sel(c"zoom:"), NIL);
                    }
                }
            }
        }
    }

    fn set_size_limits(&mut self, minimum: Option<SurfaceSize>, maximum: Option<SurfaceSize>) {
        unsafe {
            let minimum_size = minimum.map_or(CGSize::new(0.0, 0.0), |size| {
                CGSize::new(f64::from(size.width), f64::from(size.height))
            });
            let maximum_size = maximum.map_or(CGSize::new(1e7, 1e7), |size| {
                CGSize::new(f64::from(size.width), f64::from(size.height))
            });
            msg_void_1(
                self.ns_window.as_ptr(),
                sel(c"setContentMinSize:"),
                minimum_size,
            );
            msg_void_1(
                self.ns_window.as_ptr(),
                sel(c"setContentMaxSize:"),
                maximum_size,
            );
        }
    }

    fn set_appearance(&mut self, dark: bool) {
        let _pool = AutoreleasePool::new();
        let name = if dark {
            "NSAppearanceNameDarkAqua"
        } else {
            "NSAppearanceNameAqua"
        };
        if let Some(ns_name) = nsstring_from_str(name) {
            unsafe {
                let appearance = msg_id_1(
                    get_class(c"NSAppearance"),
                    sel(c"appearanceNamed:"),
                    ns_name.as_ptr(),
                );
                if !appearance.is_null() {
                    msg_void_1(self.ns_window.as_ptr(), sel(c"setAppearance:"), appearance);
                }
            }
        }
        self.inner.borrow_mut().keep_buttons();
    }

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        query_material_support(material)
    }

    fn set_window_material(&mut self, material: WindowMaterial, _blur_radius: f32) {
        self.inner.borrow_mut().apply_window_material(material);
    }

    fn perform_window_action(&mut self, action: WindowActionKind, _edge_flags: u8) {
        match action {
            WindowActionKind::Close => unsafe {
                msg_void_1(self.ns_window.as_ptr(), sel(c"performClose:"), NIL);
            },
            WindowActionKind::Minimize => self.set_state(WindowState::Minimized),
            WindowActionKind::Maximize => self.set_state(WindowState::Maximized),
            WindowActionKind::Restore => self.set_state(WindowState::Normal),
            WindowActionKind::BeginDrag => {
                let event = self.inner.borrow().last_mouse_down_event.clone();
                if let Some(event) = event {
                    unsafe {
                        msg_void_1(
                            self.ns_window.as_ptr(),
                            sel(c"performWindowDragWithEvent:"),
                            event.as_ptr(),
                        );
                    }
                }
            }
            WindowActionKind::BeginResize => {}
            WindowActionKind::SetFullscreen => self.set_state(WindowState::Fullscreen),
            WindowActionKind::UnsetFullscreen => self.set_state(WindowState::Normal),
        }
    }

    fn create_popup(
        &mut self,
        popup_id: u64,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
    ) -> Result<Box<dyn PlatformPopup>, PlatformError> {
        let waker = Arc::clone(&self.inner.borrow().waker);
        let popup = MacPopup::new(
            popup_id,
            self.ns_window.as_ptr(),
            self.ns_view.as_ptr(),
            request,
            events,
            waker,
        )?;
        Ok(Box::new(popup))
    }
}

/// Owned borderless non-activating `NSPanel` popup implementing [`cuju_platform::PlatformPopup`].
pub struct MacPopup {
    popup_id: u64,
    owner_window: Option<ObjectPtr>,
    owner_view: Option<ObjectPtr>,
    placement: PopupPlacement,
    window: MacWindow,
}

impl MacPopup {
    fn resolve_for_owner(
        owner_window: Id,
        owner_view: Id,
        request: &PopupRequest,
    ) -> (CGRect, PopupPlacement) {
        unsafe {
            let screens = msg_id(get_class(c"NSScreen"), sel(c"screens"));
            let count = if screens.is_null() {
                0
            } else {
                msg_uint(screens, sel(c"count"))
            };
            let primary_height = if count > 0 {
                let primary_screen = msg_id_1(screens, sel(c"objectAtIndex:"), 0usize);
                msg_rect(primary_screen, sel(c"frame")).size.height
            } else {
                1080.0
            };

            let owner_bounds = msg_rect(owner_view, sel(c"bounds"));
            let in_window = msg_rect_2(owner_view, sel(c"convertRect:toView:"), owner_bounds, NIL);
            let on_screen = msg_rect_1(owner_window, sel(c"convertRectToScreen:"), in_window);
            let owner_top_left = screen_rect_to_top_left(on_screen, primary_height);

            let anchor_center_x = owner_top_left[0] + request.anchor[0] + request.anchor[2] * 0.5;
            let anchor_center_y = owner_top_left[1] + request.anchor[1] + request.anchor[3] * 0.5;

            let mut work = [0.0f32, 0.0, 1e6, 1e6];
            let mut best_distance_squared = f32::INFINITY;
            for index in 0..count {
                let screen = msg_id_1(screens, sel(c"objectAtIndex:"), index);
                let frame_top_left =
                    screen_rect_to_top_left(msg_rect(screen, sel(c"frame")), primary_height);
                let delta_x = (frame_top_left[0] - anchor_center_x)
                    .max(anchor_center_x - (frame_top_left[0] + frame_top_left[2]))
                    .max(0.0);
                let delta_y = (frame_top_left[1] - anchor_center_y)
                    .max(anchor_center_y - (frame_top_left[1] + frame_top_left[3]))
                    .max(0.0);
                let distance_squared = delta_x * delta_x + delta_y * delta_y;
                if distance_squared < best_distance_squared {
                    best_distance_squared = distance_squared;
                    work = screen_rect_to_top_left(
                        msg_rect(screen, sel(c"visibleFrame")),
                        primary_height,
                    );
                }
            }

            let resolved = resolve_popup_placement(request, owner_top_left, work, primary_height);
            (resolved.screen_frame, resolved.placement)
        }
    }

    fn new(
        popup_id: u64,
        owner_window: Id,
        owner_view: Id,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
        waker: Arc<MacWaker>,
    ) -> Result<Self, PlatformError> {
        let _pool = AutoreleasePool::new();
        let (frame, placement) = Self::resolve_for_owner(owner_window, owner_view, request);

        let panel = unsafe {
            let allocated = msg_id(get_class(c"NSPanel"), sel(c"alloc"));
            let raw = msg_id_4(
                allocated,
                sel(c"initWithContentRect:styleMask:backing:defer:"),
                frame,
                appkit::STYLE_MASK_BORDERLESS | appkit::STYLE_MASK_NONACTIVATING_PANEL,
                appkit::BACKING_STORE_BUFFERED,
                NO,
            );
            ObjectPtr::from_owned(raw)
        }
        .ok_or_else(|| {
            PlatformError::InitializationFailed(String::from("NSPanel popup allocation failed"))
        })?;

        unsafe {
            msg_void_1(panel.as_ptr(), sel(c"setReleasedWhenClosed:"), NO);
            msg_void_1(panel.as_ptr(), sel(c"setHidesOnDeactivate:"), NO);
            msg_void_1(panel.as_ptr(), sel(c"setHasShadow:"), NO);
            if !request.opaque {
                msg_void_1(panel.as_ptr(), sel(c"setOpaque:"), NO);
                let clear = msg_id(get_class(c"NSColor"), sel(c"clearColor"));
                msg_void_1(panel.as_ptr(), sel(c"setBackgroundColor:"), clear);
            }
            // Start invisible (alpha = 0) until first frame presents.
            msg_void_1(panel.as_ptr(), sel(c"setAlphaValue:"), 0.0f64);
        }

        let window_config = WindowConfig {
            size: SurfaceSize {
                width: frame.size.width.ceil().max(1.0) as u32,
                height: frame.size.height.ceil().max(1.0) as u32,
            },
            decorated: false,
            resizable: false,
            visible: false,
            ..WindowConfig::default()
        };

        let panel_raw = panel.as_ptr();
        let window =
            MacWindow::assemble_window(popup_id, panel, &window_config, events, waker, true)?;
        unsafe {
            if !request.opaque {
                msg_void_1(window.metal_layer.as_ptr(), sel(c"setOpaque:"), NO);
            }
            msg_void_2(
                owner_window,
                sel(c"addChildWindow:ordered:"),
                panel_raw,
                appkit::WINDOW_ABOVE as NSInteger,
            );
        }

        let retained_owner_window = unsafe { ObjectPtr::retain(owner_window) };
        let retained_owner_view = unsafe { ObjectPtr::retain(owner_view) };

        Ok(Self {
            popup_id,
            owner_window: retained_owner_window,
            owner_view: retained_owner_view,
            placement,
            window,
        })
    }
}

impl Drop for MacPopup {
    fn drop(&mut self) {
        if let Some(owner) = self.owner_window.take() {
            unsafe {
                msg_void_1(
                    owner.as_ptr(),
                    sel(c"removeChildWindow:"),
                    self.window.ns_window.as_ptr(),
                );
            }
        }
        self.owner_view = None;
    }
}

impl PlatformWindow for MacPopup {
    fn id(&self) -> u64 {
        self.window.id()
    }

    fn surface_handle(&self) -> SurfaceHandle {
        self.window.surface_handle()
    }

    fn surface_size(&self) -> SurfaceSize {
        self.window.surface_size()
    }

    fn scale_factor(&self) -> f32 {
        self.window.scale_factor()
    }

    fn is_focused(&self) -> bool {
        false
    }

    fn request_frame(&mut self) {
        self.window.request_frame();
    }

    fn request_frame_after(&mut self, delay: Duration) {
        self.window.request_frame_after(delay);
    }

    fn close(&mut self) {
        if let Some(owner) = self.owner_window.take() {
            unsafe {
                msg_void_1(
                    owner.as_ptr(),
                    sel(c"removeChildWindow:"),
                    self.window.ns_window.as_ptr(),
                );
            }
        }
        self.owner_view = None;
        self.window.close();
    }

    fn set_title(&mut self, title: &str) {
        self.window.set_title(title);
    }

    fn set_cursor(&mut self, shape: CursorShape) {
        self.window.set_cursor(shape);
    }

    fn set_ime_state(&mut self, rectangle: TextInputRect) {
        self.window.set_ime_state(rectangle);
    }

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        query_material_support(material)
    }

    fn set_window_material(&mut self, material: WindowMaterial, blur_radius: f32) {
        self.window.set_window_material(material, blur_radius);
    }
}

impl PlatformPopup for MacPopup {
    fn popup_id(&self) -> u64 {
        self.popup_id
    }

    fn placement(&self) -> PopupPlacement {
        self.placement
    }

    fn reposition(&mut self, request: &PopupRequest) -> Result<(), PlatformError> {
        if self.window.inner.borrow().closed {
            return Ok(());
        }
        let (Some(owner_window), Some(owner_view)) = (&self.owner_window, &self.owner_view) else {
            return Ok(());
        };
        let _pool = AutoreleasePool::new();
        let (frame, placement) =
            Self::resolve_for_owner(owner_window.as_ptr(), owner_view.as_ptr(), request);
        self.placement = placement;
        unsafe {
            msg_void_2(
                self.window.ns_window.as_ptr(),
                sel(c"setFrame:display:"),
                frame,
                NO,
            );
        }
        refresh_geometry_and_emit(&self.window.inner);
        Ok(())
    }
}

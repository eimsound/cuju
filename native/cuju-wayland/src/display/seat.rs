//! Seat state, capability changes, and per-seat protocol extensions.

use std::ptr;

use cuju_platform::{PlatformError, PointerButton, WindowEvent};

use super::dispatch::ProxyTag;
use super::state::DisplayState;
use crate::clipboard::WaylandClipboard;
use crate::cursor::WaylandCursor;
use crate::ime::WaylandTextInput;
use crate::keyboard::XkbKeyboard;
use crate::loop_fd::TimerFd;
use crate::sys::{
    self, WlArgument, WlProxy, op, wl_data_device_interface, wl_keyboard_interface,
    wl_pointer_interface, wl_proxy_destroy, wl_touch_interface, zwp_text_input_v3_interface,
};

pub(super) struct TouchPoint {
    pub(super) id: i32,
    pub(super) window_id: u64,
    pub(super) x: f32,
    pub(super) y: f32,
}

pub(super) struct SeatState {
    pub(super) proxy: *mut WlProxy,
    pub(super) version: u32,
    pub(super) global_name: u32,
    pub(super) pointer: *mut WlProxy,
    keyboard: *mut WlProxy,
    touch: *mut WlProxy,
    pub(super) cursor: Option<WaylandCursor>,
    pub(super) text_input: Option<WaylandTextInput>,
    pub(super) clipboard: Option<WaylandClipboard>,
    pub(super) xkb: XkbKeyboard,

    // Serials
    pub(super) last_input_serial: u32,
    pub(super) grab_serial: u32,
    pub(super) pointer_enter_serial: u32,

    // Pointer state
    pub(super) pointer_window_id: Option<u64>,
    pub(super) pointer_x: f32,
    pub(super) pointer_y: f32,
    pub(super) last_press_time: u32,
    pub(super) last_press_button: PointerButton,
    pub(super) last_press_x: f32,
    pub(super) last_press_y: f32,
    pub(super) click_count: u32,

    // Scroll accumulation until wl_pointer.frame
    pub(super) scroll_x: f32,
    pub(super) scroll_y: f32,
    pub(super) scrolled: bool,
    pub(super) wheel: bool,

    // Keyboard focus & repeat
    pub(super) keyboard_window_id: Option<u64>,
    pub(super) repeat_timer: TimerFd,
    pub(super) repeat_evdev_key: Option<u32>,
    pub(super) repeat_rate: i32,
    pub(super) repeat_delay_milliseconds: i32,

    // Active touch points
    pub(super) touches: Vec<TouchPoint>,

    // Grabbing popup stack (outermost last)
    pub(super) grabbing_popups: Vec<u64>,
}

impl SeatState {
    pub(super) fn new(proxy: *mut WlProxy, version: u32, global_name: u32) -> Result<Self, PlatformError> {
        Ok(Self {
            proxy,
            version,
            global_name,
            pointer: ptr::null_mut(),
            keyboard: ptr::null_mut(),
            touch: ptr::null_mut(),
            cursor: None,
            text_input: None,
            clipboard: None,
            xkb: XkbKeyboard::new(),
            last_input_serial: 0,
            grab_serial: 0,
            pointer_enter_serial: 0,
            pointer_window_id: None,
            pointer_x: 0.0,
            pointer_y: 0.0,
            last_press_time: 0,
            last_press_button: PointerButton::None,
            last_press_x: 0.0,
            last_press_y: 0.0,
            click_count: 0,
            scroll_x: 0.0,
            scroll_y: 0.0,
            scrolled: false,
            wheel: false,
            keyboard_window_id: None,
            repeat_timer: TimerFd::new()?,
            repeat_evdev_key: None,
            repeat_rate: 25,
            repeat_delay_milliseconds: 600,
            touches: Vec::new(),
            grabbing_popups: Vec::new(),
        })
    }

    pub(super) fn stop_repeat(&mut self) {
        self.repeat_evdev_key = None;
        self.repeat_timer.disarm();
    }

    pub(super) fn can_grab_on(&self, owner_id: u64, owner_is_popup: bool, owner_focus_root: u64) -> bool {
        if self.grab_serial == 0 || self.keyboard_window_id != Some(owner_focus_root) {
            return false;
        }
        match self.grabbing_popups.last().copied() {
            None => !owner_is_popup,
            Some(topmost) => topmost == owner_id,
        }
    }

    pub(super) unsafe fn destroy(&mut self) {
        self.stop_repeat();
        if let Some(mut text_input) = self.text_input.take() {
            unsafe {
                text_input.destroy();
            }
        }
        if let Some(mut clipboard) = self.clipboard.take() {
            unsafe {
                clipboard.destroy();
            }
        }
        if let Some(mut cursor) = self.cursor.take() {
            unsafe {
                cursor.destroy();
            }
        }
        unsafe {
            release_seat_device(&mut self.pointer, self.version, op::WL_POINTER_RELEASE);
            release_seat_device(&mut self.keyboard, self.version, op::WL_KEYBOARD_RELEASE);
            release_seat_device(&mut self.touch, self.version, op::WL_TOUCH_RELEASE);
            if !self.proxy.is_null() {
                if self.version >= 5 {
                    sys::marshal_destroy(self.proxy, op::WL_SEAT_RELEASE);
                } else {
                    wl_proxy_destroy(self.proxy);
                }
                self.proxy = ptr::null_mut();
            }
        }
    }
}

unsafe fn release_seat_device(proxy: &mut *mut WlProxy, seat_version: u32, release_opcode: u32) {
    if proxy.is_null() {
        return;
    }
    unsafe {
        if seat_version >= 3 {
            sys::marshal_destroy(*proxy, release_opcode);
        } else {
            wl_proxy_destroy(*proxy);
        }
    }
    *proxy = ptr::null_mut();
}

impl DisplayState {
    pub(super) fn ensure_seat_extensions(&mut self) {
        let text_input_manager = self.globals.text_input_manager;
        let data_device_manager = self.globals.data_device_manager;
        let cursor_shape_manager = self.globals.cursor_shape_manager;

        let mut new_text_input: *mut WlProxy = ptr::null_mut();
        let mut new_data_device: *mut WlProxy = ptr::null_mut();

        if let Some(seat) = &mut self.seat {
            if seat.text_input.is_none()
                && !text_input_manager.is_null()
                && !seat.proxy.is_null()
            {
                let mut arguments = [WlArgument::new_id(), WlArgument::object(seat.proxy)];
                let text_input = unsafe {
                    sys::marshal_new(
                        text_input_manager,
                        op::ZWP_TEXT_INPUT_MGR_GET,
                        &zwp_text_input_v3_interface,
                        &mut arguments,
                    )
                };
                if !text_input.is_null() {
                    seat.text_input = Some(WaylandTextInput::new(text_input));
                    new_text_input = text_input;
                }
            }
            if seat.clipboard.is_none()
                && !data_device_manager.is_null()
                && !seat.proxy.is_null()
            {
                let mut arguments = [WlArgument::new_id(), WlArgument::object(seat.proxy)];
                let data_device = unsafe {
                    sys::marshal_new(
                        data_device_manager,
                        op::WL_DATA_DEVICE_MANAGER_GET_DATA_DEVICE,
                        &wl_data_device_interface,
                        &mut arguments,
                    )
                };
                if !data_device.is_null() {
                    seat.clipboard = Some(WaylandClipboard::new(data_device));
                    new_data_device = data_device;
                }
            }
            if let Some(cursor) = &mut seat.cursor {
                unsafe {
                    cursor.ensure_shape_device(cursor_shape_manager, seat.pointer);
                }
            } else if !seat.pointer.is_null() {
                seat.cursor = Some(unsafe { WaylandCursor::new(cursor_shape_manager, seat.pointer) });
            }
        }

        if !new_text_input.is_null() {
            self.attach_dispatcher(new_text_input, ProxyTag::TextInput, 0);
        }
        if !new_data_device.is_null() {
            self.attach_dispatcher(new_data_device, ProxyTag::DataDevice, 0);
        }
    }

    pub(super) unsafe fn on_seat_event(&mut self, opcode: u32, arguments: *mut WlArgument) {
        if opcode != op::WL_SEAT_EV_CAPABILITIES {
            return;
        }
        let capabilities = unsafe { (*arguments.add(0)).u };
        let has_pointer = (capabilities & op::WL_SEAT_CAP_POINTER) != 0;
        let has_keyboard = (capabilities & op::WL_SEAT_CAP_KEYBOARD) != 0;
        let has_touch = (capabilities & op::WL_SEAT_CAP_TOUCH) != 0;

        let cursor_shape_manager = self.globals.cursor_shape_manager;
        let mut new_pointer: *mut WlProxy = ptr::null_mut();
        let mut new_keyboard: *mut WlProxy = ptr::null_mut();
        let mut new_touch: *mut WlProxy = ptr::null_mut();
        let mut lost_keyboard_window: Option<u64> = None;

        if let Some(seat) = &mut self.seat {
            unsafe {
                new_pointer = seat.update_pointer_device(has_pointer, cursor_shape_manager);
                (new_keyboard, lost_keyboard_window) = seat.update_keyboard_device(has_keyboard);
                new_touch = seat.update_touch_device(has_touch);
            }
        }

        if !new_pointer.is_null() {
            self.attach_dispatcher(new_pointer, ProxyTag::Pointer, 0);
        }
        if !new_keyboard.is_null() {
            self.attach_dispatcher(new_keyboard, ProxyTag::Keyboard, 0);
        }
        if !new_touch.is_null() {
            self.attach_dispatcher(new_touch, ProxyTag::Touch, 0);
        }
        if let Some(window_id) = lost_keyboard_window {
            if let Some(window) = self.windows.get_mut(&window_id) {
                window.focused = false;
            }
            self.pending_events
                .push_back((window_id, WindowEvent::Focus { focused: false }));
        }
    }
}

impl SeatState {
    /// Creates or releases `wl_pointer`; returns the new proxy, or null when none was created.
    unsafe fn update_pointer_device(
        &mut self,
        has_pointer: bool,
        cursor_shape_manager: *mut WlProxy,
    ) -> *mut WlProxy {
        if has_pointer && self.pointer.is_null() {
            let mut arguments = [WlArgument::new_id()];
            self.pointer = unsafe {
                sys::marshal_new(
                    self.proxy,
                    op::WL_SEAT_GET_POINTER,
                    &wl_pointer_interface,
                    &mut arguments,
                )
            };
            if let Some(cursor) = &mut self.cursor {
                unsafe {
                    cursor.ensure_shape_device(cursor_shape_manager, self.pointer);
                }
            } else if !self.pointer.is_null() {
                self.cursor =
                    Some(unsafe { WaylandCursor::new(cursor_shape_manager, self.pointer) });
            }
            return self.pointer;
        } else if !has_pointer && !self.pointer.is_null() {
            if let Some(cursor) = &mut self.cursor {
                unsafe {
                    cursor.on_pointer_destroyed();
                }
            }
            unsafe {
                release_seat_device(&mut self.pointer, self.version, op::WL_POINTER_RELEASE);
            }
            self.pointer_window_id = None;
        }
        ptr::null_mut()
    }

    /// Creates or releases `wl_keyboard`; returns the new proxy (or null) and the window that lost
    /// keyboard focus with the device.
    unsafe fn update_keyboard_device(&mut self, has_keyboard: bool) -> (*mut WlProxy, Option<u64>) {
        if has_keyboard && self.keyboard.is_null() {
            let mut arguments = [WlArgument::new_id()];
            self.keyboard = unsafe {
                sys::marshal_new(
                    self.proxy,
                    op::WL_SEAT_GET_KEYBOARD,
                    &wl_keyboard_interface,
                    &mut arguments,
                )
            };
            return (self.keyboard, None);
        } else if !has_keyboard && !self.keyboard.is_null() {
            unsafe {
                release_seat_device(&mut self.keyboard, self.version, op::WL_KEYBOARD_RELEASE);
            }
            let lost_window = self.keyboard_window_id.take();
            self.stop_repeat();
            return (ptr::null_mut(), lost_window);
        }
        (ptr::null_mut(), None)
    }

    /// Creates or releases `wl_touch`; returns the new proxy, or null when none was created.
    unsafe fn update_touch_device(&mut self, has_touch: bool) -> *mut WlProxy {
        if has_touch && self.touch.is_null() {
            let mut arguments = [WlArgument::new_id()];
            self.touch = unsafe {
                sys::marshal_new(
                    self.proxy,
                    op::WL_SEAT_GET_TOUCH,
                    &wl_touch_interface,
                    &mut arguments,
                )
            };
            return self.touch;
        } else if !has_touch && !self.touch.is_null() {
            unsafe {
                release_seat_device(&mut self.touch, self.version, op::WL_TOUCH_RELEASE);
            }
            self.touches.clear();
        }
        ptr::null_mut()
    }
}

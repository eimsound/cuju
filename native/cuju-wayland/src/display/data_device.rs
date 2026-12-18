//! Clipboard selection events and the platform clipboard handle.

use std::cell::RefCell;
use std::rc::Rc;

use cuju_platform::{Clipboard, PlatformError};

use super::dispatch::{ProxyTag, attach_dispatcher_raw};
use super::state::DisplayState;
use crate::sys::{WlArgument, WlProxy, op};

impl DisplayState {
    pub(super) unsafe fn on_data_device_event(&mut self, opcode: u32, arguments: *mut WlArgument) {
        match opcode {
            op::WL_DATA_DEVICE_EV_DATA_OFFER => {
                let offer = unsafe { (*arguments.add(0)).o };
                if !offer.is_null() {
                    if let Some(seat) = &mut self.seat
                        && let Some(clipboard) = &mut seat.clipboard
                    {
                        clipboard.on_data_offer(offer);
                    }
                    self.attach_dispatcher(offer, ProxyTag::DataOffer, 0);
                }
            }
            op::WL_DATA_DEVICE_EV_SELECTION => {
                let offer = unsafe { (*arguments.add(0)).o };
                if let Some(seat) = &mut self.seat
                    && let Some(clipboard) = &mut seat.clipboard
                {
                    unsafe {
                        clipboard.on_selection(offer);
                    }
                }
            }
            op::WL_DATA_DEVICE_EV_ENTER => {
                let offer = unsafe { (*arguments.add(4)).o };
                if let Some(seat) = &mut self.seat
                    && let Some(clipboard) = &mut seat.clipboard
                {
                    unsafe {
                        clipboard.on_dnd_enter(offer);
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) unsafe fn on_data_source_event(
        &mut self,
        proxy: *mut WlProxy,
        opcode: u32,
        arguments: *mut WlArgument,
    ) {
        if opcode == op::WL_DATA_SOURCE_EV_SEND {
            let fd = unsafe { (*arguments.add(1)).h };
            if let Some(seat) = &mut self.seat
                && let Some(clipboard) = &mut seat.clipboard
            {
                clipboard.on_source_send(proxy, fd);
                return;
            }
            if fd >= 0 {
                unsafe {
                    libc::close(fd);
                }
            }
        } else if opcode == op::WL_DATA_SOURCE_EV_CANCELLED
            && let Some(seat) = &mut self.seat
            && let Some(clipboard) = &mut seat.clipboard
        {
            unsafe {
                clipboard.on_source_cancelled(proxy);
            }
        }
    }

    pub(super) unsafe fn on_data_offer_event(
        &mut self,
        proxy: *mut WlProxy,
        opcode: u32,
        arguments: *mut WlArgument,
    ) {
        if opcode == op::WL_DATA_OFFER_EV_OFFER {
            let mime = unsafe { (*arguments.add(0)).s };
            if let Some(seat) = &mut self.seat
                && let Some(clipboard) = &mut seat.clipboard
            {
                unsafe {
                    clipboard.on_offer_mime(proxy, mime);
                }
            }
        }
    }
}

/// Clipboard handle borrowed from [`WaylandPlatform::clipboard`](cuju_platform::Platform::clipboard).
pub struct WaylandClipboardHandle {
    pub(super) state: Rc<RefCell<DisplayState>>,
}

impl Clipboard for WaylandClipboardHandle {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError> {
        let mut state = self.state.borrow_mut();
        let display = state.display;
        if state.disconnected || display.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "Wayland display is disconnected",
            )));
        }
        let Some(seat) = &mut state.seat else {
            return Ok(None);
        };
        let Some(clipboard) = &mut seat.clipboard else {
            return Ok(None);
        };
        unsafe { clipboard.get_text(display) }
    }

    fn set_text(&mut self, text: &str) -> Result<(), PlatformError> {
        let mut state = self.state.borrow_mut();
        let display = state.display;
        let data_device_manager = state.globals.data_device_manager;
        let dispatch_context = state.dispatch_context;
        if state.disconnected || display.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "Wayland display is disconnected",
            )));
        }
        let Some(seat) = &mut state.seat else {
            return Err(PlatformError::Unsupported(String::from(
                "no Wayland seat available for clipboard",
            )));
        };
        let serial = seat.last_input_serial;
        let Some(clipboard) = &mut seat.clipboard else {
            return Err(PlatformError::Unsupported(String::from(
                "wl_data_device is unavailable",
            )));
        };
        unsafe {
            clipboard.set_text(display, data_device_manager, serial, text, |source| {
                attach_dispatcher_raw(dispatch_context, source, ProxyTag::DataSource, 0);
            })?;
        }
        Ok(())
    }
}

//! libwayland dispatcher callback, proxy user-data tags, and per-proxy event routing.

use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::ptr;
use std::rc::Weak;

use super::state::DisplayState;
use crate::sys::{
    self, WlArgument, WlMessage, WlProxy, op, wl_proxy_add_dispatcher, wl_proxy_destroy,
    wl_proxy_get_user_data,
};

const TAG_SHIFT: u32 = usize::BITS - 8;
const ID_MASK: usize = (1usize << TAG_SHIFT) - 1;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProxyTag {
    Registry = 1,
    WmBase = 2,
    Seat = 3,
    Pointer = 4,
    Keyboard = 5,
    Touch = 6,
    TextInput = 7,
    DataDevice = 8,
    DataSource = 9,
    DataOffer = 10,
    BgEffectManager = 11,
    WindowSurface = 12,
    WindowXdgSurface = 13,
    WindowToplevel = 14,
    WindowDecoration = 15,
    WindowFractionalScale = 16,
    WindowFrameCallback = 17,
    WindowPopup = 18,
    WindowActivationToken = 19,
}

impl ProxyTag {
    fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Registry),
            2 => Some(Self::WmBase),
            3 => Some(Self::Seat),
            4 => Some(Self::Pointer),
            5 => Some(Self::Keyboard),
            6 => Some(Self::Touch),
            7 => Some(Self::TextInput),
            8 => Some(Self::DataDevice),
            9 => Some(Self::DataSource),
            10 => Some(Self::DataOffer),
            11 => Some(Self::BgEffectManager),
            12 => Some(Self::WindowSurface),
            13 => Some(Self::WindowXdgSurface),
            14 => Some(Self::WindowToplevel),
            15 => Some(Self::WindowDecoration),
            16 => Some(Self::WindowFractionalScale),
            17 => Some(Self::WindowFrameCallback),
            18 => Some(Self::WindowPopup),
            19 => Some(Self::WindowActivationToken),
            _ => None,
        }
    }
}

fn encode_tag(tag: ProxyTag, id: u64) -> *mut c_void {
    let encoded = ((tag as usize) << TAG_SHIFT) | ((id as usize) & ID_MASK);
    encoded as *mut c_void
}

fn decode_tag(data: *mut c_void) -> Option<(ProxyTag, u64)> {
    let raw = data as usize;
    let tag = ProxyTag::from_u8((raw >> TAG_SHIFT) as u8)?;
    let id = (raw & ID_MASK) as u64;
    Some((tag, id))
}

/// Stable heap-allocated context passed as `dispatcher_data` to `wl_proxy_add_dispatcher`.
///
/// Freed only AFTER `wl_display_disconnect` completes in the `Drop` of [`DisplayState`].
pub(super) struct DispatchContext {
    pub(super) state: Weak<RefCell<DisplayState>>,
}

pub(super) fn attach_dispatcher_raw(
    dispatch_context: *mut DispatchContext,
    proxy: *mut WlProxy,
    tag: ProxyTag,
    id: u64,
) {
    if proxy.is_null() {
        return;
    }
    // SAFETY: `dispatch_context` remains valid until after `wl_display_disconnect`.
    unsafe {
        wl_proxy_add_dispatcher(
            proxy,
            wayland_dispatcher,
            dispatch_context.cast::<c_void>(),
            encode_tag(tag, id),
        );
    }
}

impl DisplayState {
    pub(super) fn attach_dispatcher(&self, proxy: *mut WlProxy, tag: ProxyTag, id: u64) {
        attach_dispatcher_raw(self.dispatch_context, proxy, tag, id);
    }

    unsafe fn handle_event(
        &mut self,
        proxy: *mut WlProxy,
        tag: ProxyTag,
        id: u64,
        opcode: u32,
        arguments: *mut WlArgument,
    ) {
        match tag {
            ProxyTag::Registry => unsafe { self.on_registry_event(opcode, arguments) },
            ProxyTag::WmBase => {
                if opcode == op::XDG_WM_BASE_EV_PING {
                    let serial = unsafe { (*arguments).u };
                    let mut pong = [WlArgument::uint(serial)];
                    unsafe {
                        sys::marshal(proxy, op::XDG_WM_BASE_PONG, &mut pong);
                    }
                }
            }
            ProxyTag::Seat => unsafe { self.on_seat_event(opcode, arguments) },
            ProxyTag::Pointer => unsafe { self.on_pointer_event(opcode, arguments) },
            ProxyTag::Keyboard => unsafe { self.on_keyboard_event(opcode, arguments) },
            ProxyTag::Touch => unsafe { self.on_touch_event(opcode, arguments) },
            ProxyTag::TextInput => unsafe { self.on_text_input_event(opcode, arguments) },
            ProxyTag::DataDevice => unsafe { self.on_data_device_event(opcode, arguments) },
            ProxyTag::DataSource => unsafe { self.on_data_source_event(proxy, opcode, arguments) },
            ProxyTag::DataOffer => unsafe { self.on_data_offer_event(proxy, opcode, arguments) },
            ProxyTag::BgEffectManager => unsafe { self.on_bg_effect_event(opcode, arguments) },
            ProxyTag::WindowSurface => unsafe { self.on_surface_event(id, opcode, arguments) },
            ProxyTag::WindowXdgSurface => unsafe {
                self.on_xdg_surface_event(id, opcode, arguments);
            },
            ProxyTag::WindowToplevel => unsafe { self.on_toplevel_event(id, opcode, arguments) },
            ProxyTag::WindowDecoration => unsafe {
                self.on_decoration_event(id, opcode, arguments);
            },
            ProxyTag::WindowFractionalScale => unsafe {
                self.on_fractional_scale_event(id, opcode, arguments);
            },
            ProxyTag::WindowFrameCallback => {
                if opcode == op::WL_CALLBACK_EV_DONE
                    && let Some(window) = self.windows.get_mut(&id)
                    && window.frame_callback == proxy
                {
                    unsafe {
                        wl_proxy_destroy(proxy);
                    }
                    window.frame_callback = ptr::null_mut();
                    window.frame_throttled = false;
                    window.surface_mapped = true;
                }
            }
            ProxyTag::WindowPopup => unsafe { self.on_popup_event(id, opcode, arguments) },
            ProxyTag::WindowActivationToken => unsafe {
                self.on_activation_token_event(id, proxy, opcode, arguments);
            },
        }
    }
}

/// Unified C dispatcher callback registered with `wl_proxy_add_dispatcher`.
unsafe extern "C" fn wayland_dispatcher(
    dispatcher_data: *const c_void,
    target: *mut c_void,
    opcode: u32,
    _message: *const WlMessage,
    arguments: *mut WlArgument,
) -> c_int {
    if dispatcher_data.is_null() || target.is_null() {
        return 0;
    }
    let context = unsafe { &*dispatcher_data.cast::<DispatchContext>() };
    let Some(state_reference) = context.state.upgrade() else {
        return 0;
    };
    let proxy = target.cast::<WlProxy>();
    let user_data = unsafe { wl_proxy_get_user_data(proxy) };
    let Some((tag, id)) = decode_tag(user_data) else {
        return 0;
    };
    if let Ok(mut state) = state_reference.try_borrow_mut() {
        unsafe {
            state.handle_event(proxy, tag, id, opcode, arguments);
        }
    }
    0
}

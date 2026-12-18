//! Registry globals: version caps, binding, removal, and background-effect capabilities.

use std::ffi::CStr;
use std::ptr;

use cuju_platform::{MaterialSupport, WindowEvent};

use super::dispatch::ProxyTag;
use super::seat::SeatState;
use super::state::DisplayState;
use crate::sys::{
    self, WlArgument, WlInterface, WlProxy, ext_background_effect_manager_v1_interface, op,
    wl_compositor_interface, wl_data_device_manager_interface, wl_seat_interface, wl_shm_interface,
    wl_subcompositor_interface, wp_cursor_shape_manager_v1_interface,
    wp_fractional_scale_manager_v1_interface, wp_viewporter_interface, xdg_activation_v1_interface,
    xdg_wm_base_interface, zwp_text_input_manager_v3_interface,
    zxdg_decoration_manager_v1_interface,
};

// Protocol version caps matching ARCHITECTURE.md §4.1.
const COMPOSITOR_MIN_VERSION: u32 = 4;
const COMPOSITOR_MAX_VERSION: u32 = 6;
const SUBCOMPOSITOR_MAX_VERSION: u32 = 1;
const SHM_MAX_VERSION: u32 = 1;
const WM_BASE_MAX_VERSION: u32 = 6;
const SEAT_MAX_VERSION: u32 = 9;
const DECORATION_MAX_VERSION: u32 = 1;
const VIEWPORTER_MAX_VERSION: u32 = 1;
const FRACTIONAL_SCALE_MAX_VERSION: u32 = 1;
const CURSOR_SHAPE_MAX_VERSION: u32 = 1;
const TEXT_INPUT_MAX_VERSION: u32 = 1;
const DATA_DEVICE_MANAGER_MAX_VERSION: u32 = 3;
const ACTIVATION_MAX_VERSION: u32 = 1;
const BG_EFFECT_MAX_VERSION: u32 = 1;

/// Summary of discovered Wayland registry globals (useful for diagnostics & tests).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiscoveredGlobals {
    pub has_compositor: bool,
    pub compositor_version: u32,
    pub has_shm: bool,
    pub has_xdg_wm_base: bool,
    pub has_seat: bool,
    pub has_subcompositor: bool,
    pub has_decoration_manager: bool,
    pub has_viewporter: bool,
    pub has_fractional_scale: bool,
    pub has_cursor_shape: bool,
    pub has_text_input_v3: bool,
    pub has_data_device_manager: bool,
    pub has_xdg_activation: bool,
    pub has_background_effect: bool,
}

pub(super) struct Globals {
    pub(super) compositor: *mut WlProxy,
    compositor_version: u32,
    pub(super) subcompositor: *mut WlProxy,
    pub(super) shm: *mut WlProxy,
    pub(super) wm_base: *mut WlProxy,
    pub(super) decoration_manager: *mut WlProxy,
    pub(super) viewporter: *mut WlProxy,
    pub(super) fractional_scale_manager: *mut WlProxy,
    pub(super) cursor_shape_manager: *mut WlProxy,
    pub(super) text_input_manager: *mut WlProxy,
    pub(super) data_device_manager: *mut WlProxy,
    pub(super) activation: *mut WlProxy,
    pub(super) background_effect_manager: *mut WlProxy,
    background_effect_global_name: u32,
    background_effect_capabilities: u32,
}

impl Default for Globals {
    fn default() -> Self {
        Self {
            compositor: ptr::null_mut(),
            compositor_version: 0,
            subcompositor: ptr::null_mut(),
            shm: ptr::null_mut(),
            wm_base: ptr::null_mut(),
            decoration_manager: ptr::null_mut(),
            viewporter: ptr::null_mut(),
            fractional_scale_manager: ptr::null_mut(),
            cursor_shape_manager: ptr::null_mut(),
            text_input_manager: ptr::null_mut(),
            data_device_manager: ptr::null_mut(),
            activation: ptr::null_mut(),
            background_effect_manager: ptr::null_mut(),
            background_effect_global_name: 0,
            background_effect_capabilities: 0,
        }
    }
}

impl Globals {
    pub(super) fn summary(&self, has_seat: bool) -> DiscoveredGlobals {
        DiscoveredGlobals {
            has_compositor: !self.compositor.is_null(),
            compositor_version: self.compositor_version,
            has_shm: !self.shm.is_null(),
            has_xdg_wm_base: !self.wm_base.is_null(),
            has_seat,
            has_subcompositor: !self.subcompositor.is_null(),
            has_decoration_manager: !self.decoration_manager.is_null(),
            has_viewporter: !self.viewporter.is_null(),
            has_fractional_scale: !self.fractional_scale_manager.is_null(),
            has_cursor_shape: !self.cursor_shape_manager.is_null(),
            has_text_input_v3: !self.text_input_manager.is_null(),
            has_data_device_manager: !self.data_device_manager.is_null(),
            has_xdg_activation: !self.activation.is_null(),
            has_background_effect: !self.background_effect_manager.is_null(),
        }
    }

    pub(super) fn can_blur(&self) -> bool {
        !self.background_effect_manager.is_null()
            && (self.background_effect_capabilities & op::EXT_BG_EFFECT_CAP_BLUR) != 0
    }
}

impl DisplayState {
    fn bind_global(
        &self,
        name: u32,
        interface: &'static WlInterface,
        offered: u32,
        max_handled: u32,
    ) -> (*mut WlProxy, u32) {
        let interface_version = u32::try_from(interface.version).unwrap_or(1);
        let version = offered.min(max_handled).min(interface_version).max(1);
        let proxy = unsafe { sys::registry_bind(self.registry, name, interface, version) };
        (proxy, version)
    }

    pub(super) unsafe fn on_registry_event(&mut self, opcode: u32, arguments: *mut WlArgument) {
        if opcode == op::WL_REGISTRY_EV_GLOBAL {
            let name = unsafe { (*arguments.add(0)).u };
            let interface_pointer = unsafe { (*arguments.add(1)).s };
            let version = unsafe { (*arguments.add(2)).u };
            if interface_pointer.is_null() {
                return;
            }
            let interface = unsafe { CStr::from_ptr(interface_pointer) }.to_bytes();
            match interface {
                b"wl_compositor" | b"wl_subcompositor" | b"wl_shm" | b"xdg_wm_base"
                | b"wl_seat" => self.bind_core_global(name, interface, version),
                _ => self.bind_extension_global(name, interface, version),
            }
            self.ensure_seat_extensions();
        } else if opcode == op::WL_REGISTRY_EV_GLOBAL_REMOVE {
            let name = unsafe { (*arguments.add(0)).u };
            self.on_global_removed(name);
        }
    }

    /// Binds compositor, shell, and seat globals, each only the first time it is advertised.
    fn bind_core_global(&mut self, name: u32, interface: &[u8], version: u32) {
        match interface {
            b"wl_compositor"
                if version >= COMPOSITOR_MIN_VERSION && self.globals.compositor.is_null() =>
            {
                let (proxy, bound) = self.bind_global(
                    name,
                    unsafe { &wl_compositor_interface },
                    version,
                    COMPOSITOR_MAX_VERSION,
                );
                self.globals.compositor = proxy;
                self.globals.compositor_version = bound;
            }
            b"wl_subcompositor" if self.globals.subcompositor.is_null() => {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &wl_subcompositor_interface },
                    version,
                    SUBCOMPOSITOR_MAX_VERSION,
                );
                self.globals.subcompositor = proxy;
            }
            b"wl_shm" if self.globals.shm.is_null() => {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &wl_shm_interface },
                    version,
                    SHM_MAX_VERSION,
                );
                self.globals.shm = proxy;
            }
            b"xdg_wm_base" if self.globals.wm_base.is_null() => {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &xdg_wm_base_interface },
                    version,
                    WM_BASE_MAX_VERSION,
                );
                self.globals.wm_base = proxy;
                self.attach_dispatcher(proxy, ProxyTag::WmBase, 0);
            }
            b"wl_seat" if self.seat.is_none() => {
                let (proxy, bound) = self.bind_global(
                    name,
                    unsafe { &wl_seat_interface },
                    version,
                    SEAT_MAX_VERSION,
                );
                if !proxy.is_null()
                    && let Ok(seat) = SeatState::new(proxy, bound, name)
                {
                    self.seat = Some(seat);
                    self.attach_dispatcher(proxy, ProxyTag::Seat, 0);
                }
            }
            _ => {}
        }
    }

    /// Binds optional protocol extensions, each only the first time it is advertised.
    fn bind_extension_global(&mut self, name: u32, interface: &[u8], version: u32) {
        match interface {
            b"zxdg_decoration_manager_v1" if self.globals.decoration_manager.is_null() => {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &zxdg_decoration_manager_v1_interface },
                    version,
                    DECORATION_MAX_VERSION,
                );
                self.globals.decoration_manager = proxy;
            }
            b"wp_viewporter" if self.globals.viewporter.is_null() => {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &wp_viewporter_interface },
                    version,
                    VIEWPORTER_MAX_VERSION,
                );
                self.globals.viewporter = proxy;
            }
            b"wp_fractional_scale_manager_v1"
                if self.globals.fractional_scale_manager.is_null() =>
            {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &wp_fractional_scale_manager_v1_interface },
                    version,
                    FRACTIONAL_SCALE_MAX_VERSION,
                );
                self.globals.fractional_scale_manager = proxy;
            }
            b"wp_cursor_shape_manager_v1" if self.globals.cursor_shape_manager.is_null() => {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &wp_cursor_shape_manager_v1_interface },
                    version,
                    CURSOR_SHAPE_MAX_VERSION,
                );
                self.globals.cursor_shape_manager = proxy;
            }
            b"zwp_text_input_manager_v3" if self.globals.text_input_manager.is_null() => {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &zwp_text_input_manager_v3_interface },
                    version,
                    TEXT_INPUT_MAX_VERSION,
                );
                self.globals.text_input_manager = proxy;
            }
            b"wl_data_device_manager" if self.globals.data_device_manager.is_null() => {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &wl_data_device_manager_interface },
                    version,
                    DATA_DEVICE_MANAGER_MAX_VERSION,
                );
                self.globals.data_device_manager = proxy;
            }
            b"xdg_activation_v1" if self.globals.activation.is_null() => {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &xdg_activation_v1_interface },
                    version,
                    ACTIVATION_MAX_VERSION,
                );
                self.globals.activation = proxy;
            }
            b"ext_background_effect_manager_v1"
                if self.globals.background_effect_manager.is_null() =>
            {
                let (proxy, _) = self.bind_global(
                    name,
                    unsafe { &ext_background_effect_manager_v1_interface },
                    version,
                    BG_EFFECT_MAX_VERSION,
                );
                self.globals.background_effect_manager = proxy;
                self.globals.background_effect_global_name = name;
                self.attach_dispatcher(proxy, ProxyTag::BgEffectManager, 0);
            }
            _ => {}
        }
    }

    fn on_global_removed(&mut self, name: u32) {
        if name != 0 && name == self.globals.background_effect_global_name {
            if !self.globals.background_effect_manager.is_null() {
                unsafe {
                    sys::marshal_destroy(
                        self.globals.background_effect_manager,
                        op::EXT_BG_EFFECT_MGR_DESTROY,
                    );
                }
                self.globals.background_effect_manager = ptr::null_mut();
            }
            self.globals.background_effect_global_name = 0;
            self.globals.background_effect_capabilities = 0;
            let ids: Vec<u64> = self.windows.keys().copied().collect();
            for window_id in ids {
                self.pending_events.push_back((
                    window_id,
                    WindowEvent::MaterialSupportChanged(MaterialSupport::None),
                ));
            }
        }
        if self.seat.as_ref().is_some_and(|seat| seat.global_name == name)
            && let Some(mut seat) = self.seat.take()
        {
            unsafe {
                seat.destroy();
            }
        }
    }

    pub(super) unsafe fn on_bg_effect_event(&mut self, opcode: u32, arguments: *mut WlArgument) {
        if opcode != op::EXT_BG_EFFECT_MGR_EV_CAPABILITIES {
            return;
        }
        let capabilities = unsafe { (*arguments.add(0)).u };
        if capabilities == self.globals.background_effect_capabilities {
            return;
        }
        self.globals.background_effect_capabilities = capabilities;
        let support = if self.globals.can_blur() {
            MaterialSupport::Blur
        } else {
            MaterialSupport::None
        };
        let ids: Vec<u64> = self.windows.keys().copied().collect();
        for window_id in ids {
            self.pending_events
                .push_back((window_id, WindowEvent::MaterialSupportChanged(support)));
        }
    }
}

//! Pure native Linux Wayland client (`cuju-wayland`, zero `winit`, zero `wgpu`, zero X11/XCB)
//! implementing `cuju_platform`'s [`Platform`](cuju_platform::Platform),
//! [`PlatformWaker`](cuju_platform::PlatformWaker),
//! [`PlatformWindow`](cuju_platform::PlatformWindow),
//! [`PlatformPopup`](cuju_platform::PlatformPopup), and
//! [`Clipboard`](cuju_platform::Clipboard) contracts.

pub(crate) mod clever_ffi;
pub mod clipboard;
pub mod cursor;
pub mod display;
pub mod ime;
pub mod keyboard;
pub mod loop_fd;
pub mod popup;
pub mod sys;

pub use display::{
    DiscoveredGlobals, WaylandClipboardHandle, WaylandPlatform, WaylandPopup, WaylandWindow,
};
pub use loop_fd::{TimerFd, WaylandWaker};
pub use sys::{
    WlInterface, WlMessage, ext_background_effect_manager_v1_interface,
    wp_cursor_shape_manager_v1_interface, wp_fractional_scale_manager_v1_interface,
    wp_viewporter_interface, xdg_activation_v1_interface, xdg_wm_base_interface,
    zwp_text_input_manager_v3_interface, zxdg_decoration_manager_v1_interface,
};

/// Returns the protocol interface name stored in `xdg_wm_base_interface`.
pub fn xdg_wm_base_interface_name() -> &'static str {
    sys::interface_name(unsafe { &xdg_wm_base_interface })
}

#[cfg(test)]
mod tests;

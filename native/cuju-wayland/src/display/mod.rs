//! Core Wayland display connection, multi-reader `poll(2)` event loop, seat input routing,
//! top-level windows (`xdg_toplevel`), and owned popups (`xdg_popup`).

mod csd;
mod data_device;
mod dispatch;
mod event_loop;
mod globals;
mod keyboard;
mod platform;
mod pointer;
mod popup;
mod role_surface;
mod seat;
mod state;
mod surface_events;
mod text_input;
mod toplevel;
mod touch;
mod window;
mod window_actions;
mod window_entry;

pub use data_device::WaylandClipboardHandle;
pub use globals::DiscoveredGlobals;
pub use platform::WaylandPlatform;
pub use popup::WaylandPopup;
pub use window::WaylandWindow;

//! Top-level window creation: `xdg_toplevel` role, decorations, and the first configure.

use std::cell::RefCell;
use std::ffi::CString;
use std::ptr;
use std::rc::Rc;

use cuju_platform::{
    PlatformError, TitleBarStyle, WindowConfig, WindowEvent, WindowEvents, WindowMaterial,
    WindowState,
};

use super::dispatch::ProxyTag;
use super::role_surface::RoleSurface;
use super::state::{DisplayState, close_window_detached};
use super::window_entry::WindowEntry;
use crate::loop_fd::TimerFd;
use crate::sys::{
    self, WlArgument, WlDisplay, WlProxy, op, wl_display_roundtrip, xdg_toplevel_interface,
    zxdg_toplevel_decoration_v1_interface,
};

impl DisplayState {
    /// Creates the surface bundle and `xdg_toplevel` for window `id`.
    ///
    /// This is the only fallible part of window creation that runs under the display borrow. It
    /// never owns the `WindowEvents` handler, so a failure cannot drop user code while borrowed.
    pub(super) fn create_toplevel_role(
        &self,
        id: u64,
    ) -> Result<(RoleSurface, *mut WlProxy), PlatformError> {
        let role = self.create_role_surface(id, "")?;
        let mut toplevel_arguments = [WlArgument::new_id()];
        let toplevel = unsafe {
            sys::marshal_new(
                role.xdg_surface,
                op::XDG_SURFACE_GET_TOPLEVEL,
                &xdg_toplevel_interface,
                &mut toplevel_arguments,
            )
        };
        if toplevel.is_null() {
            unsafe {
                role.destroy();
            }
            return Err(PlatformError::Backend(String::from(
                "xdg_surface.get_toplevel failed",
            )));
        }
        self.attach_dispatcher(toplevel, ProxyTag::WindowToplevel, id);
        Ok((role, toplevel))
    }

    /// Sends the initial toplevel requests, registers the window, and makes the first commit.
    pub(super) fn register_toplevel(
        &mut self,
        id: u64,
        (role, toplevel): (RoleSurface, *mut WlProxy),
        config: &WindowConfig,
        frame_timer: TimerFd,
        events: Box<dyn WindowEvents>,
    ) {
        send_title_and_app_id(toplevel, config);
        let wants_server_side_decoration =
            config.decorated && config.title_bar == TitleBarStyle::System;
        let (decoration, client_side_decoration_active) =
            self.negotiate_decoration(id, toplevel, wants_server_side_decoration);

        let logical_width = (config.size.width as i32).max(1);
        let logical_height = (config.size.height as i32).max(1);
        let (min_size, max_size) = if config.resizable {
            (
                config
                    .minimum_size
                    .map(|size| (size.width as i32, size.height as i32)),
                config
                    .maximum_size
                    .map(|size| (size.width as i32, size.height as i32)),
            )
        } else {
            let fixed = Some((logical_width, logical_height));
            (fixed, fixed)
        };

        let mut entry = WindowEntry {
            toplevel,
            decoration,
            title: config.title.clone(),
            app_id: config.app_id.clone(),
            title_bar: config.title_bar,
            decorated: config.decorated,
            client_side_decoration_active,
            min_size,
            max_size,
            material: config.material,
            blur_radius: if matches!(config.material, WindowMaterial::Blur | WindowMaterial::Acrylic)
            {
                16.0
            } else {
                0.0
            },
            ..WindowEntry::new(id, role, (logical_width, logical_height), frame_timer, events)
        };

        self.send_size_limits(&entry);
        if entry.blur_radius > 0.0 {
            unsafe {
                entry.apply_blur_region(&self.globals);
            }
        }
        request_initial_state(toplevel, config.state);

        self.surface_to_window.insert(role.surface as usize, id);
        self.windows.insert(id, entry);

        // Initial empty commit requests the first `xdg_surface.configure`.
        unsafe {
            sys::marshal(role.surface, op::WL_SURFACE_COMMIT, &mut []);
        }
        self.flush();
    }

    /// Requests the decoration mode and returns the decoration proxy (null when unavailable) with
    /// whether client-side decorations are active.
    fn negotiate_decoration(
        &self,
        id: u64,
        toplevel: *mut WlProxy,
        wants_server_side_decoration: bool,
    ) -> (*mut WlProxy, bool) {
        if self.globals.decoration_manager.is_null() {
            return (ptr::null_mut(), true);
        }
        let mut decoration_arguments = [WlArgument::new_id(), WlArgument::object(toplevel)];
        let decoration = unsafe {
            sys::marshal_new(
                self.globals.decoration_manager,
                op::ZXDG_DECORATION_MGR_GET,
                &zxdg_toplevel_decoration_v1_interface,
                &mut decoration_arguments,
            )
        };
        if decoration.is_null() {
            return (decoration, true);
        }
        self.attach_dispatcher(decoration, ProxyTag::WindowDecoration, id);
        let mode = if wants_server_side_decoration {
            op::ZXDG_DECORATION_MODE_SERVER_SIDE
        } else {
            op::ZXDG_DECORATION_MODE_CLIENT_SIDE
        };
        unsafe {
            let mut mode_arguments = [WlArgument::uint(mode)];
            sys::marshal(
                decoration,
                op::ZXDG_TOPLEVEL_DECORATION_SET_MODE,
                &mut mode_arguments,
            );
        }
        (decoration, !wants_server_side_decoration)
    }

    /// Queues the resize event reflecting the configured surface size and scale.
    pub(super) fn queue_initial_resize(&mut self, id: u64) {
        if let Some(window) = self.windows.get(&id) {
            let pixels = window.pixel_size();
            let scale = window.scale_factor();
            self.pending_events.push_back((
                id,
                WindowEvent::Resize {
                    width_pixels: pixels.width,
                    height_pixels: pixels.height,
                    scale,
                },
            ));
        }
    }
}

fn send_title_and_app_id(toplevel: *mut WlProxy, config: &WindowConfig) {
    if let Ok(title_cstring) = CString::new(config.title.as_str()) {
        unsafe {
            let mut arguments = [WlArgument::string(title_cstring.as_ptr())];
            sys::marshal(toplevel, op::XDG_TOPLEVEL_SET_TITLE, &mut arguments);
        }
    }
    if let Ok(app_id_cstring) = CString::new(config.app_id.as_str()) {
        unsafe {
            let mut arguments = [WlArgument::string(app_id_cstring.as_ptr())];
            sys::marshal(toplevel, op::XDG_TOPLEVEL_SET_APP_ID, &mut arguments);
        }
    }
}

/// Requests the configured window state; must precede the initial commit.
fn request_initial_state(toplevel: *mut WlProxy, state: WindowState) {
    unsafe {
        match state {
            WindowState::Maximized => {
                sys::marshal(toplevel, op::XDG_TOPLEVEL_SET_MAXIMIZED, &mut []);
            }
            WindowState::Fullscreen => {
                let mut arguments = [WlArgument::object(ptr::null_mut())];
                sys::marshal(toplevel, op::XDG_TOPLEVEL_SET_FULLSCREEN, &mut arguments);
            }
            WindowState::Minimized => {
                sys::marshal(toplevel, op::XDG_TOPLEVEL_SET_MINIMIZED, &mut []);
            }
            WindowState::Normal => {}
        }
    }
}

/// Round-trips until window `id` receives its first `xdg_surface.configure`, closing it on failure.
///
/// The display state must not be borrowed by the caller: the dispatcher borrows it mutably.
pub(super) fn wait_for_first_configure(
    state: &Rc<RefCell<DisplayState>>,
    display: *mut WlDisplay,
    id: u64,
) -> Result<(), PlatformError> {
    let is_configured = || {
        state
            .borrow()
            .windows
            .get(&id)
            .is_some_and(|window| window.configured)
    };
    for _ in 0..16 {
        if is_configured() {
            break;
        }
        if unsafe { wl_display_roundtrip(display) } < 0 {
            close_window_detached(state, id);
            state.borrow_mut().check_display_error()?;
            return Err(PlatformError::SurfaceLost(String::from(
                "Wayland roundtrip failed waiting for initial configure",
            )));
        }
    }

    if !is_configured() {
        close_window_detached(state, id);
        return Err(PlatformError::SurfaceLost(String::from(
            "Wayland compositor did not send initial xdg_surface.configure",
        )));
    }
    Ok(())
}

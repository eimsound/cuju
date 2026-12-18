//! `wl_surface` bundle shared by top-level and popup roles, up to its `xdg_surface`.

use std::ptr;

use cuju_platform::PlatformError;

use super::dispatch::ProxyTag;
use super::state::DisplayState;
use crate::sys::{
    self, WlArgument, WlProxy, op, wl_surface_interface, wp_fractional_scale_v1_interface,
    wp_viewport_interface, xdg_surface_interface,
};

/// Proxies created for every window before its `xdg_toplevel` or `xdg_popup` role object.
#[derive(Clone, Copy)]
pub(super) struct RoleSurface {
    pub(super) surface: *mut WlProxy,
    /// Null when the compositor lacks `wp_viewporter`.
    pub(super) viewport: *mut WlProxy,
    /// Null when fractional scaling or the viewport is unavailable.
    pub(super) fractional_scale: *mut WlProxy,
    pub(super) xdg_surface: *mut WlProxy,
}

impl RoleSurface {
    /// Destroys the bundle in reverse creation order after a later creation step failed.
    ///
    /// # Safety
    /// Every non-null proxy must be live, and any role object must already be gone.
    pub(super) unsafe fn destroy(self) {
        unsafe {
            if !self.xdg_surface.is_null() {
                sys::marshal_destroy(self.xdg_surface, op::XDG_SURFACE_DESTROY);
            }
            if !self.fractional_scale.is_null() {
                sys::marshal_destroy(self.fractional_scale, op::WP_FRACTIONAL_SCALE_DESTROY);
            }
            if !self.viewport.is_null() {
                sys::marshal_destroy(self.viewport, op::WP_VIEWPORT_DESTROY);
            }
            sys::marshal_destroy(self.surface, op::WL_SURFACE_DESTROY);
        }
    }
}

impl DisplayState {
    /// Creates the surface bundle for window `id`, attaching each listener right after its proxy.
    ///
    /// `error_suffix` distinguishes popup failures in error messages.
    pub(super) fn create_role_surface(
        &self,
        id: u64,
        error_suffix: &str,
    ) -> Result<RoleSurface, PlatformError> {
        let mut surface_arguments = [WlArgument::new_id()];
        let surface = unsafe {
            sys::marshal_new(
                self.globals.compositor,
                op::WL_COMPOSITOR_CREATE_SURFACE,
                &wl_surface_interface,
                &mut surface_arguments,
            )
        };
        if surface.is_null() {
            return Err(PlatformError::Backend(format!(
                "wl_compositor.create_surface failed{error_suffix}"
            )));
        }
        self.attach_dispatcher(surface, ProxyTag::WindowSurface, id);

        let viewport = self.create_viewport(surface);
        let fractional_scale = self.create_fractional_scale(id, surface, viewport);

        let mut xdg_surface_arguments = [WlArgument::new_id(), WlArgument::object(surface)];
        let xdg_surface = unsafe {
            sys::marshal_new(
                self.globals.wm_base,
                op::XDG_WM_BASE_GET_XDG_SURFACE,
                &xdg_surface_interface,
                &mut xdg_surface_arguments,
            )
        };
        let role = RoleSurface {
            surface,
            viewport,
            fractional_scale,
            xdg_surface,
        };
        if xdg_surface.is_null() {
            unsafe {
                role.destroy();
            }
            return Err(PlatformError::Backend(format!(
                "xdg_wm_base.get_xdg_surface failed{error_suffix}"
            )));
        }
        self.attach_dispatcher(xdg_surface, ProxyTag::WindowXdgSurface, id);
        Ok(role)
    }

    fn create_viewport(&self, surface: *mut WlProxy) -> *mut WlProxy {
        if self.globals.viewporter.is_null() {
            return ptr::null_mut();
        }
        let mut viewport_arguments = [WlArgument::new_id(), WlArgument::object(surface)];
        unsafe {
            sys::marshal_new(
                self.globals.viewporter,
                op::WP_VIEWPORTER_GET_VIEWPORT,
                &wp_viewport_interface,
                &mut viewport_arguments,
            )
        }
    }

    fn create_fractional_scale(
        &self,
        id: u64,
        surface: *mut WlProxy,
        viewport: *mut WlProxy,
    ) -> *mut WlProxy {
        if self.globals.fractional_scale_manager.is_null() || viewport.is_null() {
            return ptr::null_mut();
        }
        let mut fractional_scale_arguments = [WlArgument::new_id(), WlArgument::object(surface)];
        let fractional_scale = unsafe {
            sys::marshal_new(
                self.globals.fractional_scale_manager,
                op::WP_FRACTIONAL_SCALE_MGR_GET,
                &wp_fractional_scale_v1_interface,
                &mut fractional_scale_arguments,
            )
        };
        self.attach_dispatcher(fractional_scale, ProxyTag::WindowFractionalScale, id);
        fractional_scale
    }
}

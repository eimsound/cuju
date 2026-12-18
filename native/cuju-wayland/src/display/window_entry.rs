//! Per-window state: size and scale math, surface scaling, blur region, and proxy teardown.

use std::ptr;

use cuju_platform::{
    CursorShape, FrameHit, PopupPlacement, PopupRequest, SurfaceSize, TextInputRect, TitleBarStyle,
    WindowEvents, WindowMaterial, WindowState,
};

use super::globals::Globals;
use super::role_surface::RoleSurface;
use crate::loop_fd::TimerFd;
use crate::sys::{
    self, WlArgument, WlProxy, ext_background_effect_surface_v1_interface, op, wl_proxy_destroy,
    wl_region_interface,
};

pub(super) struct PopupInner {
    pub(super) parent_id: u64,
    pub(super) xdg_popup: *mut WlProxy,
    pub(super) request: PopupRequest,
    pub(super) placement: PopupPlacement,
    pub(super) margin: i32,
    pub(super) pending_margin: i32,
    pub(super) content_width: i32,
    pub(super) content_height: i32,
    pub(super) reposition_token: u32,
    pub(super) pending_x: i32,
    pub(super) pending_y: i32,
    pub(super) pending_width: i32,
    pub(super) pending_height: i32,
}

pub(super) struct WindowEntry {
    pub(super) id: u64,
    pub(super) surface: *mut WlProxy,
    pub(super) xdg_surface: *mut WlProxy,
    pub(super) toplevel: *mut WlProxy,
    pub(super) decoration: *mut WlProxy,
    pub(super) viewport: *mut WlProxy,
    pub(super) fractional_scale: *mut WlProxy,
    pub(super) frame_callback: *mut WlProxy,
    pub(super) background_effect_surface: *mut WlProxy,
    pub(super) activation_token: *mut WlProxy,
    pub(super) popup: Option<PopupInner>,

    pub(super) frame_timer: TimerFd,
    pub(super) frame_pending: bool,
    pub(super) frame_throttled: bool,
    pub(super) surface_mapped: bool,
    pub(super) frame_committed_in_callback: bool,

    pub(super) logical_width: i32,
    pub(super) logical_height: i32,
    pub(super) normal_width: i32,
    pub(super) normal_height: i32,
    pub(super) scale120: u32,
    pub(super) buffer_scale: i32,

    pub(super) configured: bool,
    pub(super) pending_width: i32,
    pub(super) pending_height: i32,
    pub(super) pending_maximized: bool,
    pub(super) pending_fullscreen: bool,
    pub(super) pending_activated: bool,

    pub(super) state: WindowState,
    pub(super) focused: bool,
    pub(super) closed: bool,
    pub(super) title: String,
    pub(super) app_id: String,
    pub(super) cursor: CursorShape,
    pub(super) client_side_decoration_cursor_override: Option<CursorShape>,
    pub(super) title_bar: TitleBarStyle,
    pub(super) decorated: bool,
    pub(super) client_side_decoration_active: bool,
    pub(super) dark: bool,
    pub(super) min_size: Option<(i32, i32)>,
    pub(super) max_size: Option<(i32, i32)>,
    pub(super) ime_rectangle: TextInputRect,
    pub(super) material: WindowMaterial,
    pub(super) blur_radius: f32,
    pub(super) custom_frame_pressed: FrameHit,

    pub(super) events: Option<Box<dyn WindowEvents>>,
}

impl WindowEntry {
    /// Unconfigured entry without a role object, at scale 1 and with neutral window settings.
    pub(super) fn new(
        id: u64,
        role: RoleSurface,
        (logical_width, logical_height): (i32, i32),
        frame_timer: TimerFd,
        events: Box<dyn WindowEvents>,
    ) -> Self {
        Self {
            id,
            surface: role.surface,
            xdg_surface: role.xdg_surface,
            toplevel: ptr::null_mut(),
            decoration: ptr::null_mut(),
            viewport: role.viewport,
            fractional_scale: role.fractional_scale,
            frame_callback: ptr::null_mut(),
            background_effect_surface: ptr::null_mut(),
            activation_token: ptr::null_mut(),
            popup: None,
            frame_timer,
            frame_pending: false,
            frame_throttled: false,
            surface_mapped: false,
            frame_committed_in_callback: false,
            logical_width,
            logical_height,
            normal_width: logical_width,
            normal_height: logical_height,
            scale120: 0,
            buffer_scale: 1,
            configured: false,
            pending_width: 0,
            pending_height: 0,
            pending_maximized: false,
            pending_fullscreen: false,
            pending_activated: false,
            state: WindowState::Normal,
            focused: false,
            closed: false,
            title: String::new(),
            app_id: String::new(),
            cursor: CursorShape::Default,
            client_side_decoration_cursor_override: None,
            title_bar: TitleBarStyle::Custom,
            decorated: false,
            client_side_decoration_active: false,
            dark: false,
            min_size: None,
            max_size: None,
            ime_rectangle: TextInputRect::default(),
            material: WindowMaterial::None,
            blur_radius: 0.0,
            custom_frame_pressed: FrameHit::Client,
            events: Some(events),
        }
    }

    pub(super) fn scale_factor(&self) -> f32 {
        if self.scale120 > 0 {
            self.scale120 as f32 / 120.0
        } else {
            self.buffer_scale.max(1) as f32
        }
    }

    pub(super) fn cursor_scale(&self) -> i32 {
        (self.scale_factor() - 0.001).ceil().max(1.0) as i32
    }

    pub(super) fn pixel_size(&self) -> SurfaceSize {
        let width = self.logical_width.max(1);
        let height = self.logical_height.max(1);
        if self.scale120 > 0 {
            // wp_fractional_scale_v1: round half away from zero.
            let pixel_width =
                ((i64::from(width) * i64::from(self.scale120) + 60) / 120).max(1) as u32;
            let pixel_height =
                ((i64::from(height) * i64::from(self.scale120) + 60) / 120).max(1) as u32;
            SurfaceSize {
                width: pixel_width,
                height: pixel_height,
            }
        } else {
            let scale = self.buffer_scale.max(1) as u32;
            SurfaceSize {
                width: (width as u32).saturating_mul(scale).max(1),
                height: (height as u32).saturating_mul(scale).max(1),
            }
        }
    }

    pub(super) fn geometry_origin(&self) -> [f32; 2] {
        if let Some(popup) = &self.popup {
            [popup.margin as f32, popup.margin as f32]
        } else {
            [0.0, 0.0]
        }
    }

    pub(super) fn clamp_logical_size(&self, width: &mut i32, height: &mut i32) {
        if let Some((max_width, max_height)) = self.max_size {
            if max_width > 0 {
                *width = (*width).min(max_width);
            }
            if max_height > 0 {
                *height = (*height).min(max_height);
            }
        }
        let min_width = self.min_size.map_or(1, |(minimum_width, _)| minimum_width.max(1));
        let min_height = self.min_size.map_or(1, |(_, minimum_height)| minimum_height.max(1));
        *width = (*width).max(min_width);
        *height = (*height).max(min_height);
    }

    pub(super) unsafe fn apply_surface_scale(&self) {
        if self.surface.is_null() {
            return;
        }
        unsafe {
            if !self.viewport.is_null() {
                let mut scale_arguments = [WlArgument::int(1)];
                sys::marshal(
                    self.surface,
                    op::WL_SURFACE_SET_BUFFER_SCALE,
                    &mut scale_arguments,
                );
                let mut destination_arguments = [
                    WlArgument::int(self.logical_width.max(1)),
                    WlArgument::int(self.logical_height.max(1)),
                ];
                sys::marshal(
                    self.viewport,
                    op::WP_VIEWPORT_SET_DESTINATION,
                    &mut destination_arguments,
                );
            } else {
                let mut scale_arguments = [WlArgument::int(self.buffer_scale.max(1))];
                sys::marshal(
                    self.surface,
                    op::WL_SURFACE_SET_BUFFER_SCALE,
                    &mut scale_arguments,
                );
            }
        }
    }

    pub(super) unsafe fn apply_blur_region(&mut self, globals: &Globals) {
        let wants_blur = matches!(self.material, WindowMaterial::Blur | WindowMaterial::Acrylic)
            && self.blur_radius > 0.0;
        if wants_blur {
            if globals.background_effect_manager.is_null() || self.surface.is_null() {
                return;
            }
            if self.background_effect_surface.is_null() {
                let mut arguments = [WlArgument::new_id(), WlArgument::object(self.surface)];
                self.background_effect_surface = unsafe {
                    sys::marshal_new(
                        globals.background_effect_manager,
                        op::EXT_BG_EFFECT_MGR_GET,
                        &ext_background_effect_surface_v1_interface,
                        &mut arguments,
                    )
                };
            }
            if !self.background_effect_surface.is_null() && !globals.compositor.is_null() {
                unsafe {
                    let mut region_arguments = [WlArgument::new_id()];
                    let region = sys::marshal_new(
                        globals.compositor,
                        op::WL_COMPOSITOR_CREATE_REGION,
                        &wl_region_interface,
                        &mut region_arguments,
                    );
                    if !region.is_null() {
                        let mut add_arguments = [
                            WlArgument::int(0),
                            WlArgument::int(0),
                            WlArgument::int(self.logical_width.max(1)),
                            WlArgument::int(self.logical_height.max(1)),
                        ];
                        sys::marshal(region, op::WL_REGION_ADD, &mut add_arguments);

                        let mut set_arguments = [WlArgument::object(region)];
                        sys::marshal(
                            self.background_effect_surface,
                            op::EXT_BG_EFFECT_SURFACE_SET_BLUR_REGION,
                            &mut set_arguments,
                        );
                        sys::marshal_destroy(region, op::WL_REGION_DESTROY);
                    }
                }
            }
        } else if !self.background_effect_surface.is_null() {
            unsafe {
                let mut set_arguments = [WlArgument::object(ptr::null_mut())];
                sys::marshal(
                    self.background_effect_surface,
                    op::EXT_BG_EFFECT_SURFACE_SET_BLUR_REGION,
                    &mut set_arguments,
                );
            }
        }
    }

    pub(super) unsafe fn destroy_proxies(&mut self) {
        self.frame_timer.disarm();
        unsafe {
            if !self.activation_token.is_null() {
                sys::marshal_destroy(self.activation_token, op::XDG_ACTIVATION_TOKEN_DESTROY);
                self.activation_token = ptr::null_mut();
            }
            if !self.frame_callback.is_null() {
                wl_proxy_destroy(self.frame_callback);
                self.frame_callback = ptr::null_mut();
            }
            if !self.background_effect_surface.is_null() {
                sys::marshal_destroy(
                    self.background_effect_surface,
                    op::EXT_BG_EFFECT_SURFACE_DESTROY,
                );
                self.background_effect_surface = ptr::null_mut();
            }
            if let Some(popup) = &mut self.popup
                && !popup.xdg_popup.is_null()
            {
                sys::marshal_destroy(popup.xdg_popup, op::XDG_POPUP_DESTROY);
                popup.xdg_popup = ptr::null_mut();
            }
            if !self.decoration.is_null() {
                sys::marshal_destroy(self.decoration, op::ZXDG_TOPLEVEL_DECORATION_DESTROY);
                self.decoration = ptr::null_mut();
            }
            if !self.toplevel.is_null() {
                sys::marshal_destroy(self.toplevel, op::XDG_TOPLEVEL_DESTROY);
                self.toplevel = ptr::null_mut();
            }
            if !self.xdg_surface.is_null() {
                sys::marshal_destroy(self.xdg_surface, op::XDG_SURFACE_DESTROY);
                self.xdg_surface = ptr::null_mut();
            }
            if !self.fractional_scale.is_null() {
                sys::marshal_destroy(self.fractional_scale, op::WP_FRACTIONAL_SCALE_DESTROY);
                self.fractional_scale = ptr::null_mut();
            }
            if !self.viewport.is_null() {
                sys::marshal_destroy(self.viewport, op::WP_VIEWPORT_DESTROY);
                self.viewport = ptr::null_mut();
            }
            if !self.surface.is_null() {
                sys::marshal_destroy(self.surface, op::WL_SURFACE_DESTROY);
                self.surface = ptr::null_mut();
            }
        }
        self.closed = true;
    }
}

//! `WaylandPopup`: owned `xdg_popup` handle, creation, and repositioning.

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;
use std::rc::Rc;
use std::time::Duration;

use cuju_platform::{
    CursorShape, MaterialSupport, PlatformError, PlatformPopup, PlatformWaker, PlatformWindow,
    PopupPlacement, PopupRequest, SurfaceHandle, SurfaceSize, TextInputRect, WindowEvent,
    WindowEvents, WindowMaterial,
};

use super::dispatch::ProxyTag;
use super::role_surface::RoleSurface;
use super::state::{DisplayState, close_window_detached};
use super::window_entry::{PopupInner, WindowEntry};
use crate::loop_fd::TimerFd;
use crate::popup::{
    PositionerSpec, compute_positioner_spec, create_positioner, provisional_placement,
};
use crate::sys::{self, WlArgument, WlProxy, op, wl_proxy_get_version, xdg_popup_interface};

/// Owned native Wayland popup (`xdg_popup`) implementing [`cuju_platform::PlatformPopup`].
pub struct WaylandPopup {
    id: u64,
    popup_id: u64,
    state: Rc<RefCell<DisplayState>>,
}

impl WaylandPopup {
    /// Notifies the Wayland backend that a buffer has been presented/committed for this popup
    /// surface (for example via Vulkan `vkQueuePresentKHR`), marking the surface as mapped and
    /// avoiding a redundant post-frame empty commit for the current `WindowEvent::Frame` callback.
    pub fn notify_frame_presented(&mut self) {
        let mut state = self.state.borrow_mut();
        if let Some(window) = state.windows.get_mut(&self.id)
            && !window.closed
        {
            window.surface_mapped = true;
            window.frame_committed_in_callback = true;
            if !window.frame_callback.is_null() {
                window.frame_throttled = true;
            }
        }
    }
}

impl PlatformWindow for WaylandPopup {
    fn id(&self) -> u64 {
        self.id
    }

    fn surface_handle(&self) -> SurfaceHandle {
        let state = self.state.borrow();
        let surface = state
            .windows
            .get(&self.id)
            .map_or(ptr::null_mut(), |window| window.surface);
        SurfaceHandle::Wayland {
            display: state.display.cast::<c_void>(),
            surface: surface.cast::<c_void>(),
        }
    }

    fn surface_size(&self) -> SurfaceSize {
        self.state
            .borrow()
            .windows
            .get(&self.id)
            .map_or(SurfaceSize { width: 1, height: 1 }, WindowEntry::pixel_size)
    }

    fn scale_factor(&self) -> f32 {
        self.state
            .borrow()
            .windows
            .get(&self.id)
            .map_or(1.0, WindowEntry::scale_factor)
    }

    fn is_focused(&self) -> bool {
        // Popups never steal keyboard focus from the root owner window.
        false
    }

    fn request_frame(&mut self) {
        let mut state = self.state.borrow_mut();
        if let Some(window) = state.windows.get_mut(&self.id)
            && !window.closed
        {
            window.frame_timer.disarm();
            window.frame_pending = true;
        }
        let _ = state.waker.wake();
    }

    fn request_frame_after(&mut self, delay: Duration) {
        if delay.is_zero() {
            self.request_frame();
            return;
        }
        let mut state = self.state.borrow_mut();
        if let Some(window) = state.windows.get_mut(&self.id)
            && !window.closed
        {
            let _ = window.frame_timer.arm_once(delay);
        }
        let _ = state.waker.wake();
    }

    fn close(&mut self) {
        close_window_detached(&self.state, self.id);
    }

    fn set_title(&mut self, _title: &str) {}

    fn set_cursor(&mut self, shape: CursorShape) {
        let mut state = self.state.borrow_mut();
        let effective = if let Some(window) = state.windows.get_mut(&self.id) {
            window.cursor = shape;
            window.client_side_decoration_cursor_override.unwrap_or(shape)
        } else {
            shape
        };
        state.apply_cursor_for_window(self.id, effective);
    }

    fn set_ime_state(&mut self, rectangle: TextInputRect) {
        let root_id = self.state.borrow().focus_root_of(self.id);
        self.state
            .borrow_mut()
            .update_ime_for_window(root_id, rectangle);
    }

    fn material_support(&self, material: WindowMaterial) -> MaterialSupport {
        let state = self.state.borrow();
        if state.globals.can_blur()
            && matches!(material, WindowMaterial::Blur | WindowMaterial::Acrylic)
        {
            MaterialSupport::Blur
        } else {
            MaterialSupport::None
        }
    }

    fn set_window_material(&mut self, material: WindowMaterial, blur_radius: f32) {
        let mut state = self.state.borrow_mut();
        let globals_pointer = &raw const state.globals;
        if let Some(window) = state.windows.get_mut(&self.id) {
            if window.closed {
                return;
            }
            window.material = material;
            window.blur_radius = blur_radius;
            unsafe {
                window.apply_blur_region(&*globals_pointer);
                if !window.surface.is_null() {
                    sys::marshal(window.surface, op::WL_SURFACE_COMMIT, &mut []);
                }
            }
        }
        state.flush();
    }

    fn create_popup(
        &mut self,
        popup_id: u64,
        request: &PopupRequest,
        events: Box<dyn WindowEvents>,
    ) -> Result<Box<dyn PlatformPopup>, PlatformError> {
        create_popup_for_owner(&self.state, self.id, popup_id, request, events)
    }
}

impl PlatformPopup for WaylandPopup {
    fn popup_id(&self) -> u64 {
        self.popup_id
    }

    fn placement(&self) -> PopupPlacement {
        self.state
            .borrow()
            .windows
            .get(&self.id)
            .and_then(|window| window.popup.as_ref())
            .map_or_else(PopupPlacement::default, |popup| popup.placement)
    }

    fn reposition(&mut self, request: &PopupRequest) -> Result<(), PlatformError> {
        let mut state = self.state.borrow_mut();
        let parent_id = state
            .windows
            .get(&self.id)
            .and_then(|window| window.popup.as_ref())
            .map(|popup| popup.parent_id)
            .ok_or_else(|| PlatformError::SurfaceLost(String::from("popup is closed")))?;
        let owner_origin = state
            .windows
            .get(&parent_id)
            .map_or([0.0, 0.0], WindowEntry::geometry_origin);
        let wm_base = state.globals.wm_base;
        let specification = compute_positioner_spec(request, owner_origin);

        let mut fallback_resize: Option<WindowEvent> = None;
        if let Some(window) = state.windows.get_mut(&self.id) {
            if window.closed {
                return Err(PlatformError::SurfaceLost(String::from("popup is closed")));
            }
            if let Some(popup) = &mut window.popup {
                popup.request = *request;

                if !popup.xdg_popup.is_null()
                    && unsafe { wl_proxy_get_version(popup.xdg_popup) } >= 3
                {
                    // On xdg_popup v3+, defer updating committed dimensions, window geometry, and
                    // viewport until the compositor sends `xdg_popup.configure` +
                    // `xdg_surface.configure`, so `on_xdg_surface_event` compares against the
                    // previous committed size and preserves `WindowEvent::Resize`.
                    let positioner = unsafe { create_positioner(wm_base, &specification) };
                    if positioner.is_null() {
                        return Err(PlatformError::Backend(String::from(
                            "xdg_wm_base.create_positioner failed for reposition",
                        )));
                    }
                    popup.pending_margin = specification.margin;
                    popup.reposition_token = popup.reposition_token.wrapping_add(1);
                    unsafe {
                        let mut arguments = [
                            WlArgument::object(positioner),
                            WlArgument::uint(popup.reposition_token),
                        ];
                        sys::marshal(popup.xdg_popup, op::XDG_POPUP_REPOSITION, &mut arguments);
                        sys::marshal_destroy(positioner, op::XDG_POSITIONER_DESTROY);
                    }
                } else {
                    // Fallback for xdg_popup v1/v2 (no protocol `reposition` request): update
                    // committed state immediately and explicitly enqueue `WindowEvent::Resize`
                    // when dimensions change.
                    popup.placement = provisional_placement(request);
                    let new_logical_width = specification.content_width + 2 * specification.margin;
                    let new_logical_height =
                        specification.content_height + 2 * specification.margin;
                    let size_changed = popup.content_width != specification.content_width
                        || popup.content_height != specification.content_height
                        || popup.margin != specification.margin
                        || window.logical_width != new_logical_width
                        || window.logical_height != new_logical_height;
                    popup.margin = specification.margin;
                    popup.pending_margin = specification.margin;
                    popup.content_width = specification.content_width;
                    popup.content_height = specification.content_height;

                    if size_changed {
                        window.logical_width = new_logical_width;
                        window.logical_height = new_logical_height;
                        unsafe {
                            let mut geometry = [
                                WlArgument::int(specification.margin),
                                WlArgument::int(specification.margin),
                                WlArgument::int(specification.content_width),
                                WlArgument::int(specification.content_height),
                            ];
                            sys::marshal(
                                window.xdg_surface,
                                op::XDG_SURFACE_SET_WINDOW_GEOMETRY,
                                &mut geometry,
                            );
                            window.apply_surface_scale();
                        }
                        let pixels = window.pixel_size();
                        fallback_resize = Some(WindowEvent::Resize {
                            width_pixels: pixels.width,
                            height_pixels: pixels.height,
                            scale: window.scale_factor(),
                        });
                    }
                }
            }
        }
        if let Some(event) = fallback_resize {
            state.pending_events.push_back((self.id, event));
            let _ = state.waker.wake();
        }
        state.flush();
        Ok(())
    }
}

impl Drop for WaylandPopup {
    fn drop(&mut self) {
        close_window_detached(&self.state, self.id);
    }
}

/// Owner properties a new popup is positioned against and inherits.
struct PopupOwner {
    id: u64,
    xdg_surface: *mut WlProxy,
    geometry_origin: [f32; 2],
    scale120: u32,
    buffer_scale: i32,
    is_popup: bool,
    focus_root: u64,
}

pub(super) fn create_popup_for_owner(
    state: &Rc<RefCell<DisplayState>>,
    owner_id: u64,
    popup_id: u64,
    request: &PopupRequest,
    events: Box<dyn WindowEvents>,
) -> Result<Box<dyn PlatformPopup>, PlatformError> {
    let frame_timer = TimerFd::new()?;
    let mut display_state = state.borrow_mut();

    let owner = display_state.popup_owner(owner_id)?;
    let id = display_state.next_window_id;
    display_state.next_window_id += 1;

    let specification = compute_positioner_spec(request, owner.geometry_origin);
    // `events` stays owned by this function until creation can no longer fail, so it is never
    // dropped while the display state is borrowed.
    let (role, xdg_popup) = display_state.create_popup_role(id, &owner, &specification)?;
    if request.light_dismiss {
        display_state.grab_popup(id, xdg_popup, &owner);
    }
    let entry = WindowEntry {
        popup: Some(PopupInner {
            parent_id: owner_id,
            xdg_popup,
            request: *request,
            placement: provisional_placement(request),
            margin: specification.margin,
            pending_margin: specification.margin,
            content_width: specification.content_width,
            content_height: specification.content_height,
            reposition_token: 0,
            pending_x: 0,
            pending_y: 0,
            pending_width: specification.content_width,
            pending_height: specification.content_height,
        }),
        frame_throttled: true, // Wait for first xdg_surface.configure before drawing.
        scale120: owner.scale120,
        buffer_scale: owner.buffer_scale,
        ..WindowEntry::new(
            id,
            role,
            (
                specification.content_width + 2 * specification.margin,
                specification.content_height + 2 * specification.margin,
            ),
            frame_timer,
            events,
        )
    };
    display_state.commit_new_popup(entry);

    Ok(Box::new(WaylandPopup {
        id,
        popup_id,
        state: Rc::clone(state),
    }))
}

impl DisplayState {
    fn popup_owner(&self, owner_id: u64) -> Result<PopupOwner, PlatformError> {
        let owner = self.windows.get(&owner_id).ok_or_else(|| {
            PlatformError::SurfaceLost(String::from("popup owner window does not exist"))
        })?;
        if owner.closed || owner.xdg_surface.is_null() {
            return Err(PlatformError::SurfaceLost(String::from(
                "popup owner surface is closed",
            )));
        }
        Ok(PopupOwner {
            id: owner_id,
            xdg_surface: owner.xdg_surface,
            geometry_origin: owner.geometry_origin(),
            scale120: owner.scale120,
            buffer_scale: owner.buffer_scale,
            is_popup: owner.popup.is_some(),
            focus_root: self.focus_root_of(owner_id),
        })
    }

    /// Creates the surface bundle and `xdg_popup` for window `id`, then sets its window geometry.
    fn create_popup_role(
        &self,
        id: u64,
        owner: &PopupOwner,
        specification: &PositionerSpec,
    ) -> Result<(RoleSurface, *mut WlProxy), PlatformError> {
        let role = self.create_role_surface(id, " for popup")?;

        let positioner = unsafe { create_positioner(self.globals.wm_base, specification) };
        if positioner.is_null() {
            unsafe {
                role.destroy();
            }
            return Err(PlatformError::Backend(String::from(
                "xdg_wm_base.create_positioner failed",
            )));
        }

        let mut popup_arguments = [
            WlArgument::new_id(),
            WlArgument::object(owner.xdg_surface),
            WlArgument::object(positioner),
        ];
        let xdg_popup = unsafe {
            sys::marshal_new(
                role.xdg_surface,
                op::XDG_SURFACE_GET_POPUP,
                &xdg_popup_interface,
                &mut popup_arguments,
            )
        };
        unsafe {
            sys::marshal_destroy(positioner, op::XDG_POSITIONER_DESTROY);
        }
        if xdg_popup.is_null() {
            unsafe {
                role.destroy();
            }
            return Err(PlatformError::Backend(String::from(
                "xdg_surface.get_popup failed",
            )));
        }
        self.attach_dispatcher(xdg_popup, ProxyTag::WindowPopup, id);

        unsafe {
            let mut geometry = [
                WlArgument::int(specification.margin),
                WlArgument::int(specification.margin),
                WlArgument::int(specification.content_width),
                WlArgument::int(specification.content_height),
            ];
            sys::marshal(
                role.xdg_surface,
                op::XDG_SURFACE_SET_WINDOW_GEOMETRY,
                &mut geometry,
            );
        }
        Ok((role, xdg_popup))
    }

    /// Takes an explicit popup grab when the last input serial belongs to the owner chain.
    fn grab_popup(&mut self, id: u64, xdg_popup: *mut WlProxy, owner: &PopupOwner) {
        if let Some(seat) = &mut self.seat
            && seat.can_grab_on(owner.id, owner.is_popup, owner.focus_root)
        {
            unsafe {
                let mut grab_arguments = [
                    WlArgument::object(seat.proxy),
                    WlArgument::uint(seat.grab_serial),
                ];
                sys::marshal(xdg_popup, op::XDG_POPUP_GRAB, &mut grab_arguments);
            }
            seat.grabbing_popups.push(id);
        }
    }

    /// Applies the inherited scale, makes the initial commit, and registers the popup.
    fn commit_new_popup(&mut self, entry: WindowEntry) {
        unsafe {
            entry.apply_surface_scale();
            sys::marshal(entry.surface, op::WL_SURFACE_COMMIT, &mut []);
        }
        self.surface_to_window.insert(entry.surface as usize, entry.id);
        self.windows.insert(entry.id, entry);
        self.flush();
    }
}

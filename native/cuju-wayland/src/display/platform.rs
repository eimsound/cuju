//! `WaylandPlatform`: connection setup and top-level window creation.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::CString;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::{io, ptr};

use cuju_platform::{
    Clipboard, Platform, PlatformCaps, PlatformError, PlatformWaker, SystemAppearance, WindowConfig,
    WindowEvents,
};

use super::data_device::WaylandClipboardHandle;
use super::dispatch::{DispatchContext, ProxyTag};
use super::globals::{DiscoveredGlobals, Globals};
use super::state::DisplayState;
use super::toplevel::wait_for_first_configure;
use super::window::WaylandWindow;
use crate::loop_fd::{TimerFd, WaylandWaker};
use crate::sys::{
    self, WlArgument, WlDisplay, WlProxy, op, wl_display_connect, wl_display_disconnect,
    wl_display_get_fd, wl_display_roundtrip, wl_registry_interface,
};

/// Native Linux Wayland platform implementing [`cuju_platform::Platform`].
pub struct WaylandPlatform {
    pub(super) state: Rc<RefCell<DisplayState>>,
    clipboard_handle: WaylandClipboardHandle,
}

impl WaylandPlatform {
    /// Connects to the default Wayland compositor (`WAYLAND_DISPLAY`).
    pub fn connect() -> Result<Self, PlatformError> {
        Self::connect_named(None)
    }

    /// Connects to a specific Wayland socket name (or `WAYLAND_DISPLAY` when `None`).
    pub fn connect_named(name: Option<&str>) -> Result<Self, PlatformError> {
        let display = open_display(name)?;
        let wayland_fd = unsafe { wl_display_get_fd(display) };
        let waker = match WaylandWaker::new() {
            Ok(waker) => waker,
            Err(error) => {
                unsafe {
                    wl_display_disconnect(display);
                }
                return Err(error);
            }
        };

        let registry = unsafe { get_registry(display) };
        if registry.is_null() {
            unsafe {
                wl_display_disconnect(display);
            }
            return Err(PlatformError::InitializationFailed(String::from(
                "wl_display.get_registry returned NULL",
            )));
        }

        let dispatch_context = Box::into_raw(Box::new(DispatchContext { state: Weak::new() }));

        let state = Rc::new(RefCell::new(DisplayState {
            display,
            wayland_fd,
            registry,
            dispatch_context,
            waker,
            globals: Globals::default(),
            seat: None,
            windows: HashMap::new(),
            surface_to_window: HashMap::new(),
            pending_events: VecDeque::new(),
            next_window_id: 1,
            appearance: SystemAppearance::default(),
            quit_requested: false,
            disconnected: false,
            fatal_error: None,
        }));

        // Populate the Weak reference inside `DispatchContext` before installing the registry listener.
        unsafe {
            (*dispatch_context).state = Rc::downgrade(&state);
        }
        state
            .borrow()
            .attach_dispatcher(registry, ProxyTag::Registry, 0);

        discover_globals(&state, display)?;
        require_core_globals(&state.borrow())?;

        let clipboard_handle = WaylandClipboardHandle {
            state: Rc::clone(&state),
        };
        Ok(Self {
            state,
            clipboard_handle,
        })
    }

    /// Returns a snapshot of discovered Wayland globals.
    pub fn discovered_globals(&self) -> DiscoveredGlobals {
        let state = self.state.borrow();
        state.globals.summary(state.seat.is_some())
    }
}

impl Platform for WaylandPlatform {
    type Window = WaylandWindow;

    fn capabilities(&self) -> PlatformCaps {
        let state = self.state.borrow();
        let mut capabilities = PlatformCaps::WAYLAND_SURFACE;
        if !state.globals.text_input_manager.is_null() {
            capabilities |= PlatformCaps::TEXT_INPUT_V3;
        }
        if !state.globals.fractional_scale_manager.is_null() && !state.globals.viewporter.is_null()
        {
            capabilities |= PlatformCaps::FRACTIONAL_SCALE;
        }
        if !state.globals.decoration_manager.is_null() {
            capabilities |= PlatformCaps::SERVER_DECORATION;
        }
        if !state.globals.data_device_manager.is_null() {
            capabilities |= PlatformCaps::CLIPBOARD;
        }
        if state.globals.can_blur() {
            capabilities |= PlatformCaps::WINDOW_BLUR;
        }
        capabilities
    }

    fn create_window(
        &mut self,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
    ) -> Result<Self::Window, PlatformError> {
        let frame_timer = TimerFd::new()?;
        let (id, display) = {
            let mut state = self.state.borrow_mut();
            if state.disconnected || state.display.is_null() {
                return Err(PlatformError::SurfaceLost(String::from(
                    "Wayland display is disconnected",
                )));
            }
            let id = state.next_window_id;
            state.next_window_id += 1;

            let role = state.create_toplevel_role(id)?;
            state.register_toplevel(id, role, config, frame_timer, events);
            (id, state.display)
        };

        wait_for_first_configure(&self.state, display, id)?;
        self.state.borrow_mut().queue_initial_resize(id);

        Ok(WaylandWindow {
            id,
            state: Rc::clone(&self.state),
        })
    }

    fn appearance(&self) -> SystemAppearance {
        self.state.borrow().appearance
    }

    fn waker(&self) -> Arc<dyn PlatformWaker> {
        Arc::new(self.state.borrow().waker.clone())
    }

    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        self.state.borrow().waker.post(task)
    }

    fn run(&mut self) -> Result<(), PlatformError> {
        while self.poll_once(-1)? {}
        Ok(())
    }

    fn quit(&mut self) {
        let mut state = self.state.borrow_mut();
        state.quit_requested = true;
        let _ = state.waker.wake();
    }

    fn clipboard(&mut self) -> Option<&mut dyn Clipboard> {
        let available = {
            let state = self.state.borrow();
            state
                .seat
                .as_ref()
                .is_some_and(|seat| seat.clipboard.is_some())
        };
        if available {
            Some(&mut self.clipboard_handle)
        } else {
            None
        }
    }
}

/// Connects to the named socket, or to `WAYLAND_DISPLAY` when `name` is `None`.
fn open_display(name: Option<&str>) -> Result<*mut WlDisplay, PlatformError> {
    let display_name = match name {
        Some(value) => Some(CString::new(value).map_err(|_| {
            PlatformError::InvalidArgument(String::from("Wayland display name contains NUL"))
        })?),
        None => None,
    };
    let name_pointer = display_name
        .as_ref()
        .map_or(ptr::null(), |value| value.as_ptr());
    let display = unsafe { wl_display_connect(name_pointer) };
    if display.is_null() {
        return Err(PlatformError::InitializationFailed(format!(
            "cannot reach a Wayland compositor: {}",
            io::Error::last_os_error()
        )));
    }
    Ok(display)
}

/// # Safety
/// `display` must be a live connected display.
unsafe fn get_registry(display: *mut WlDisplay) -> *mut WlProxy {
    let mut registry_arguments = [WlArgument::new_id()];
    unsafe {
        sys::marshal_new_versioned(
            display.cast::<WlProxy>(),
            op::WL_DISPLAY_GET_REGISTRY,
            &wl_registry_interface,
            1,
            &mut registry_arguments,
        )
    }
}

/// Two roundtrips: discover globals, then receive initial events (seat capabilities, bg-effect caps).
fn discover_globals(
    state: &Rc<RefCell<DisplayState>>,
    display: *mut WlDisplay,
) -> Result<(), PlatformError> {
    let first_roundtrip = unsafe { wl_display_roundtrip(display) };
    let second_roundtrip = if first_roundtrip >= 0 {
        unsafe { wl_display_roundtrip(display) }
    } else {
        -1
    };
    if first_roundtrip < 0 || second_roundtrip < 0 {
        let error = state.borrow_mut().check_display_error();
        return Err(error.err().unwrap_or_else(|| {
            PlatformError::InitializationFailed(String::from(
                "initial Wayland roundtrip failed",
            ))
        }));
    }
    Ok(())
}

/// Verifies the required globals (wl_compositor >= 4, wl_shm, xdg_wm_base, wl_seat).
fn require_core_globals(state: &DisplayState) -> Result<(), PlatformError> {
    if state.globals.compositor.is_null() {
        return Err(PlatformError::InitializationFailed(String::from(
            "compositor does not advertise wl_compositor >= v4",
        )));
    }
    if state.globals.shm.is_null() {
        return Err(PlatformError::InitializationFailed(String::from(
            "compositor does not advertise wl_shm",
        )));
    }
    if state.globals.wm_base.is_null() {
        return Err(PlatformError::InitializationFailed(String::from(
            "compositor does not advertise xdg_wm_base",
        )));
    }
    if state.seat.is_none() {
        return Err(PlatformError::InitializationFailed(String::from(
            "compositor does not advertise wl_seat",
        )));
    }
    Ok(())
}

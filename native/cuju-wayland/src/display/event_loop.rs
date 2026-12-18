//! Multi-reader `poll(2)` loop, frame readiness, and window event delivery.

use std::os::fd::RawFd;
use std::{io, ptr};

use cuju_platform::{PlatformError, WindowEvent};

use super::csd::FrameHitOutcome;
use super::dispatch::ProxyTag;
use super::platform::WaylandPlatform;
use super::state::DisplayState;
use crate::loop_fd::monotonic_ms;
use crate::sys::{
    self, WlArgument, WlDisplay, op, wl_callback_interface, wl_display_cancel_read,
    wl_display_dispatch_pending, wl_display_flush, wl_display_prepare_read, wl_display_read_events,
    wl_proxy_destroy,
};

enum PollSlot {
    Wayland,
    Waker,
    RepeatTimer,
    WindowFrameTimer(u64),
    ClipboardWrite(RawFd),
}

/// `pollfd` list with the meaning of each entry; the Wayland fd is always first.
struct PollSet {
    poll_fds: Vec<libc::pollfd>,
    slots: Vec<PollSlot>,
}

impl PollSet {
    /// Collects wayland_fd, wake eventfd, repeat timerfd, clipboard writes, and window timerfds.
    fn collect(state: &DisplayState, wayland_events: libc::c_short) -> Self {
        let mut set = Self {
            poll_fds: Vec::new(),
            slots: Vec::new(),
        };
        set.push(state.wayland_fd, wayland_events, PollSlot::Wayland);
        set.push(state.waker.fd(), libc::POLLIN, PollSlot::Waker);

        if let Some(seat) = &state.seat {
            if seat.repeat_timer.is_armed() {
                set.push(seat.repeat_timer.fd(), libc::POLLIN, PollSlot::RepeatTimer);
            }
            if let Some(clipboard) = &seat.clipboard {
                for writer in clipboard.pending_writes() {
                    set.push(
                        writer.fd(),
                        libc::POLLOUT,
                        PollSlot::ClipboardWrite(writer.fd()),
                    );
                }
            }
        }

        for (&window_id, window) in &state.windows {
            if !window.closed && window.frame_timer.is_armed() {
                set.push(
                    window.frame_timer.fd(),
                    libc::POLLIN,
                    PollSlot::WindowFrameTimer(window_id),
                );
            }
        }
        set
    }

    fn push(&mut self, fd: RawFd, events: libc::c_short, slot: PollSlot) {
        self.poll_fds.push(libc::pollfd {
            fd,
            events,
            revents: 0,
        });
        self.slots.push(slot);
    }

    fn poll(&mut self, timeout_milliseconds: i32) -> libc::c_int {
        unsafe {
            libc::poll(
                self.poll_fds.as_mut_ptr(),
                self.poll_fds.len() as libc::nfds_t,
                timeout_milliseconds,
            )
        }
    }

    fn wayland_revents(&self) -> libc::c_short {
        self.poll_fds[0].revents
    }
}

impl WaylandPlatform {
    /// Runs a single iteration of the multi-reader Wayland + `poll(2)` loop with
    /// `timeout_milliseconds` (`-1` waits indefinitely until an event, timer, or waker arrives).
    ///
    /// Returns `Ok(true)` if the loop should continue or `Ok(false)` if `quit()` was requested.
    pub fn poll_once(&mut self, timeout_milliseconds: i32) -> Result<bool, PlatformError> {
        // 1. Run any already-queued waker closures and pending window events before sleeping.
        self.drain_waker_tasks();
        self.deliver_pending_events();
        self.dispatch_ready_frames();

        if self.state.borrow().quit_requested {
            return Ok(false);
        }

        // 2. Take the Wayland read lock, flush requests, and assemble the poll set.
        let display = self.state.borrow().display;
        if !self.prepare_read(display)? {
            return Ok(false);
        }
        let wayland_events = self.flush_before_poll(display)?;
        let mut poll_set = PollSet::collect(&self.state.borrow(), wayland_events);

        // 3. Block in `poll(2)`.
        let poll_result = poll_set.poll(timeout_milliseconds);
        if poll_result < 0 {
            let error = io::Error::last_os_error();
            unsafe {
                wl_display_cancel_read(display);
            }
            if error.raw_os_error() == Some(libc::EINTR) {
                return Ok(!self.state.borrow().quit_requested);
            }
            return Err(PlatformError::Backend(format!("poll failed: {error}")));
        }

        // 4. Read and dispatch Wayland events, then service the remaining file descriptors.
        self.complete_read(display, poll_set.wayland_revents())?;
        self.handle_ready_fds(&poll_set);

        // 5. Deliver queued window events and ready frames.
        self.deliver_pending_events();
        self.dispatch_ready_frames();

        Ok(!self.state.borrow().quit_requested)
    }

    /// Standard Wayland multi-reader prepare loop:
    /// `while wl_display_prepare_read(dpy) != 0 { wl_display_dispatch_pending(dpy); }`
    ///
    /// Returns `true` holding the read lock, or `false` without it if `quit()` was requested.
    fn prepare_read(&self, display: *mut WlDisplay) -> Result<bool, PlatformError> {
        loop {
            let prepare_result = unsafe { wl_display_prepare_read(display) };
            if prepare_result == 0 {
                return Ok(true);
            }
            if unsafe { wl_display_dispatch_pending(display) } < 0 {
                self.state.borrow_mut().check_display_error()?;
                return Err(PlatformError::SurfaceLost(String::from(
                    "wl_display_dispatch_pending failed",
                )));
            }
            self.deliver_pending_events();
            if self.state.borrow().quit_requested {
                return Ok(false);
            }
        }
    }

    /// Flushes outgoing requests and returns the events to poll the Wayland fd for: if the socket
    /// send buffer is full (`EAGAIN`), that includes `POLLOUT`. Hard errors cancel the read lock.
    fn flush_before_poll(&self, display: *mut WlDisplay) -> Result<libc::c_short, PlatformError> {
        let mut wayland_events = libc::POLLIN;
        if unsafe { wl_display_flush(display) } < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::EAGAIN) {
                wayland_events |= libc::POLLOUT;
            } else {
                unsafe {
                    wl_display_cancel_read(display);
                }
                self.state.borrow_mut().check_display_error()?;
                return Err(PlatformError::SurfaceLost(format!(
                    "wl_display_flush failed: {error}"
                )));
            }
        }
        Ok(wayland_events)
    }

    /// Completes or cancels the Wayland read lock, finishes a blocked flush, and dispatches events.
    fn complete_read(
        &self,
        display: *mut WlDisplay,
        wayland_returned_events: libc::c_short,
    ) -> Result<(), PlatformError> {
        if (wayland_returned_events & (libc::POLLIN | libc::POLLERR | libc::POLLHUP)) != 0 {
            if unsafe { wl_display_read_events(display) } < 0 {
                self.state.borrow_mut().check_display_error()?;
                return Err(PlatformError::SurfaceLost(String::from(
                    "wl_display_read_events failed",
                )));
            }
        } else {
            unsafe {
                wl_display_cancel_read(display);
            }
        }

        if (wayland_returned_events & libc::POLLOUT) != 0
            && unsafe { wl_display_flush(display) } < 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EAGAIN) {
                self.state.borrow_mut().check_display_error()?;
                return Err(PlatformError::SurfaceLost(format!(
                    "wl_display_flush failed: {error}"
                )));
            }
        }

        if unsafe { wl_display_dispatch_pending(display) } < 0 {
            self.state.borrow_mut().check_display_error()?;
            return Err(PlatformError::SurfaceLost(String::from(
                "wl_display_dispatch_pending failed",
            )));
        }
        Ok(())
    }

    /// Handles non-Wayland file descriptors: waker, key repeat, frame timers, clipboard writes.
    fn handle_ready_fds(&self, poll_set: &PollSet) {
        let mut waker_ready = false;
        let mut repeat_ready = false;
        let mut fired_timers = Vec::new();
        let mut ready_writes = Vec::new();

        for (poll_fd, slot) in poll_set.poll_fds.iter().zip(&poll_set.slots) {
            if poll_fd.revents == 0 {
                continue;
            }
            match *slot {
                PollSlot::Wayland => {}
                PollSlot::Waker => waker_ready = true,
                PollSlot::RepeatTimer => repeat_ready = true,
                PollSlot::WindowFrameTimer(window_id) => fired_timers.push(window_id),
                PollSlot::ClipboardWrite(fd) => ready_writes.push((fd, poll_fd.revents)),
            }
        }

        if waker_ready {
            self.drain_waker_tasks();
        }

        if repeat_ready {
            self.state.borrow_mut().dispatch_key_repeat();
        }

        if !fired_timers.is_empty() {
            self.state.borrow_mut().fire_frame_timers(fired_timers);
        }

        if !ready_writes.is_empty() {
            let mut state = self.state.borrow_mut();
            if let Some(seat) = &mut state.seat
                && let Some(clipboard) = &mut seat.clipboard
            {
                for (fd, returned_events) in ready_writes {
                    clipboard.pump_write_fd(fd, returned_events);
                }
            }
        }
    }

    fn drain_waker_tasks(&self) {
        let tasks = self.state.borrow().waker.drain_tasks();
        for task in tasks {
            task();
        }
    }

    fn dispatch_ready_frames(&self) {
        let ready_ids: Vec<u64> = {
            let mut state = self.state.borrow_mut();
            let mut ids = Vec::new();
            let mut callbacks_to_attach = Vec::new();
            for (&window_id, window) in &mut state.windows {
                if !window.closed
                    && window.configured
                    && window.frame_pending
                    && !window.frame_throttled
                {
                    window.frame_pending = false;
                    window.frame_committed_in_callback = false;
                    if !window.surface.is_null() && window.frame_callback.is_null() {
                        let mut arguments = [WlArgument::new_id()];
                        let callback = unsafe {
                            sys::marshal_new(
                                window.surface,
                                op::WL_SURFACE_FRAME,
                                &wl_callback_interface,
                                &mut arguments,
                            )
                        };
                        if !callback.is_null() {
                            window.frame_callback = callback;
                            // Throttle on `wl_callback.done` only once the surface is mapped
                            // (has committed a buffer). Unmapped surfaces never receive
                            // `wl_callback.done`, so throttling before mapping would deadlock
                            // subsequent `request_frame()` calls.
                            if window.surface_mapped {
                                window.frame_throttled = true;
                            }
                            callbacks_to_attach.push((callback, window_id));
                        }
                    }
                    ids.push(window_id);
                }
            }
            for (callback, window_id) in callbacks_to_attach {
                state.attach_dispatcher(callback, ProxyTag::WindowFrameCallback, window_id);
            }
            if !ids.is_empty() {
                state.flush();
            }
            ids
        };

        let now = monotonic_ms();
        for window_id in ready_ids {
            self.deliver_single_event(
                window_id,
                WindowEvent::Frame {
                    timestamp_milliseconds: now,
                },
            );

            // If the surface is mapped and armed `wl_surface.frame` without presenting/committing
            // during the callback (e.g., memo/no-damage frame), commit the surface so the
            // compositor processes the pending frame callback and fires `wl_callback.done`.
            let mut state = self.state.borrow_mut();
            let mut need_flush = false;
            if let Some(window) = state.windows.get_mut(&window_id)
                && !window.closed
                && !window.surface.is_null()
                && window.surface_mapped
                && window.frame_throttled
                && !window.frame_committed_in_callback
            {
                unsafe {
                    sys::marshal(window.surface, op::WL_SURFACE_COMMIT, &mut []);
                }
                need_flush = true;
            }
            if need_flush {
                state.flush();
            }
        }
    }

    fn deliver_pending_events(&self) {
        loop {
            let next = self.state.borrow_mut().pending_events.pop_front();
            let Some((window_id, event)) = next else {
                break;
            };
            self.deliver_single_event(window_id, event);
        }
    }

    fn deliver_single_event(&self, window_id: u64, event: WindowEvent) {
        // Temporarily take `Box<dyn WindowEvents>` out of `DisplayState` so callbacks can re-enter
        // `WaylandWindow` / `WaylandPopup` methods freely without triggering RefCell borrow panics.
        let (
            mut events,
            client_side_decoration_active,
            is_popup,
            previous_pressed,
            previous_client_side_decoration_cursor,
        ) = {
            let mut state = self.state.borrow_mut();
            let Some(window) = state.windows.get_mut(&window_id) else {
                return;
            };
            if window.closed {
                return;
            }
            let Some(window_events) = window.events.take() else {
                return;
            };
            (
                window_events,
                window.client_side_decoration_active,
                window.popup.is_some(),
                window.custom_frame_pressed,
                window.client_side_decoration_cursor_override,
            )
        };

        // Handle CSD / custom-titlebar frame hit-testing before delivering pointer events.
        let outcome = if client_side_decoration_active && !is_popup {
            self.route_frame_hit(
                window_id,
                &event,
                events.as_mut(),
                previous_pressed,
                previous_client_side_decoration_cursor,
            )
        } else {
            FrameHitOutcome::unhandled(previous_pressed)
        };

        if let Some(override_shape) = outcome.cursor_update {
            self.state
                .borrow_mut()
                .set_csd_cursor_override(window_id, override_shape);
        }

        if !outcome.consumed {
            events.on_event(window_id, event);
        }

        // Restore `events` handler and updated press state (unless window closed during callback).
        let mut events = Some(events);
        {
            let mut state = self.state.borrow_mut();
            if let Some(window) = state.windows.get_mut(&window_id) {
                window.custom_frame_pressed = outcome.pressed;
                if !window.closed {
                    window.events = events.take();
                }
            }
        }
        // Drop `events` (if window closed during callback) strictly AFTER releasing `RefMut`.
        drop(events);

        if let Some(action) = outcome.post_action {
            self.state
                .borrow_mut()
                .perform_window_action(window_id, action, 0);
        }
    }
}

impl DisplayState {
    /// Re-sends the held key for each repeat interval elapsed since the last poll, at most 3.
    fn dispatch_key_repeat(&mut self) {
        let repeat_details = self.seat.as_mut().and_then(|seat| {
            let expirations = seat.repeat_timer.read_expirations(false);
            seat.repeat_evdev_key
                .map(|key| (key, expirations.min(3)))
        });
        if let Some((evdev_code, count)) = repeat_details {
            for _ in 0..count {
                self.dispatch_key(evdev_code, true, true);
            }
        }
    }

    fn fire_frame_timers(&mut self, fired: Vec<u64>) {
        for window_id in fired {
            if let Some(window) = self.windows.get_mut(&window_id)
                && window.frame_timer.read_expirations(true) > 0
            {
                window.frame_pending = true;
                // Delayed timer expiration should emit a frame even if an earlier frame did
                // not attach a buffer to trigger wl_callback.done.
                if !window.frame_callback.is_null() {
                    unsafe {
                        wl_proxy_destroy(window.frame_callback);
                    }
                    window.frame_callback = ptr::null_mut();
                }
                window.frame_throttled = false;
            }
        }
    }
}

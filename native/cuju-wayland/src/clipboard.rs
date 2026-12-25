// SPDX-License-Identifier: MIT AND Apache-2.0
//
// SOURCE NOTICE: `TEXT_MIME_TYPES` and `WaylandClipboard`'s offer-bitmask state machine
// (`offers`, `selection_types`, `on_data_offer`, `on_offer_mime`, `on_selection`, `on_dnd_enter`,
// `trailing_zeros()` MIME selection in `get_text`, `destroy_offer`, `destroy_source` and
// version-checked `destroy`) are ported from `src/Fuju.Linux/Wayland/WaylandClipboard.cs` of Fuju
// (https://github.com/eimsound/Fuju; Fuju's NOTICE reads "Fuju / Copyright 2026 Tryanks"),
// modified (translated from C# to Rust by the Cuju contributors) and remaining under the Apache
// License, Version 2.0 (`LICENSES/Apache-2.0.txt`). Other code in this file (including
// `PendingPipeWrite`, `write_suppressing_sigpipe`, `create_clipboard_read_pipe` and
// `read_pipe_bounded`) is offered under the MIT License. See `NOTICE` and section 1.5 of
// `THIRD-PARTY-NOTICES.md`.

//! Wayland `wl_data_device` clipboard implementation (UTF-8 text read/write without blocking).

use std::collections::HashMap;
use std::ffi::CStr;
use std::io;
use std::os::fd::RawFd;
use std::ptr;
use std::time::{Duration, Instant};

use cuju_platform::PlatformError;

use crate::sys::{
    self, WlArgument, WlDisplay, WlProxy, op, wl_data_source_interface, wl_display_flush,
    wl_proxy_destroy, wl_proxy_get_version,
};

/// Text MIME types in preference order (matching Fuju `WaylandClipboard`).
pub const TEXT_MIME_TYPES: [&CStr; 5] = [
    c"text/plain;charset=utf-8",
    c"UTF8_STRING",
    c"text/plain",
    c"TEXT",
    c"STRING",
];

/// Bounded timeout when reading clipboard data from another Wayland client so a stalled
/// selection owner can never freeze our event loop indefinitely.
const CLIPBOARD_READ_TIMEOUT: Duration = Duration::from_millis(500);

/// Maximum clipboard text payload read into memory (16 MiB) to defend against runaway peers.
const MAX_CLIPBOARD_BYTES: usize = 16 * 1024 * 1024;

/// A non-blocking clipboard pipe write driven by the main `poll(2)` loop (`POLLOUT`).
pub struct PendingPipeWrite {
    fd: RawFd,
    data: Vec<u8>,
    written: usize,
}

impl PendingPipeWrite {
    /// Creates a non-blocking pipe writer taking ownership of `fd`.
    pub fn new(fd: RawFd, data: Vec<u8>) -> Self {
        set_nonblocking(fd);
        Self {
            fd,
            data,
            written: 0,
        }
    }

    pub fn fd(&self) -> RawFd {
        self.fd
    }

    /// Attempts to write remaining bytes without blocking. Returns `true` when finished or errored.
    pub fn pump(&mut self, returned_events: i16) -> bool {
        if self.fd < 0 {
            return true;
        }
        if (returned_events & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
            self.close_fd();
            return true;
        }
        while self.written < self.data.len() {
            let remaining = &self.data[self.written..];
            match write_suppressing_sigpipe(self.fd, remaining) {
                Ok(0) => {
                    self.close_fd();
                    return true;
                }
                Ok(bytes_written) => {
                    self.written += bytes_written;
                }
                Err(libc::EINTR) => continue,
                Err(libc::EAGAIN) => return false,
                Err(_) => {
                    // Includes `EPIPE` (peer closed read end) and any other fatal I/O error.
                    self.close_fd();
                    return true;
                }
            }
        }
        self.close_fd();
        true
    }

    fn close_fd(&mut self) {
        if self.fd >= 0 {
            // SAFETY: `self.fd` is exclusively owned by `PendingPipeWrite`.
            unsafe {
                libc::close(self.fd);
            }
            self.fd = -1;
        }
    }
}

impl Drop for PendingPipeWrite {
    fn drop(&mut self) {
        self.close_fd();
    }
}

/// Manages `wl_data_device`, active `wl_data_offer`s, owned `wl_data_source`, and async writers.
pub struct WaylandClipboard {
    device: *mut WlProxy,
    offers: HashMap<usize, u8>,
    selection: *mut WlProxy,
    selection_types: u8,
    source: *mut WlProxy,
    owned_text: Option<String>,
    pending_writes: Vec<PendingPipeWrite>,
}

impl WaylandClipboard {
    pub fn new(device: *mut WlProxy) -> Self {
        Self {
            device,
            offers: HashMap::new(),
            selection: ptr::null_mut(),
            selection_types: 0,
            source: ptr::null_mut(),
            owned_text: None,
            pending_writes: Vec::new(),
        }
    }

    pub fn device(&self) -> *mut WlProxy {
        self.device
    }

    pub fn pending_writes(&self) -> &[PendingPipeWrite] {
        &self.pending_writes
    }

    /// Pumps a pending pipe writer matching `fd` and removes it once complete.
    pub fn pump_write_fd(&mut self, fd: RawFd, returned_events: i16) {
        if let Some(position) = self
            .pending_writes
            .iter()
            .position(|writer| writer.fd() == fd)
            && self.pending_writes[position].pump(returned_events)
        {
            self.pending_writes.swap_remove(position);
        }
    }

    /// Registers a newly announced `wl_data_offer`.
    pub fn on_data_offer(&mut self, offer: *mut WlProxy) {
        if !offer.is_null() {
            self.offers.insert(offer as usize, 0);
        }
    }

    /// Records a MIME type announced on `offer`.
    ///
    /// # Safety
    /// `mime_pointer` must be null or a valid NUL-terminated C string.
    pub unsafe fn on_offer_mime(
        &mut self,
        offer: *mut WlProxy,
        mime_pointer: *const std::ffi::c_char,
    ) {
        if offer.is_null() || mime_pointer.is_null() {
            return;
        }
        let mime = unsafe { CStr::from_ptr(mime_pointer) };
        let Some(bits) = self.offers.get_mut(&(offer as usize)) else {
            return;
        };
        for (index, &candidate) in TEXT_MIME_TYPES.iter().enumerate() {
            if mime == candidate {
                *bits |= 1u8 << index;
            }
        }
        if offer == self.selection {
            self.selection_types = *bits;
        }
    }

    /// Updates the active selection offer from `wl_data_device.selection`.
    ///
    /// # Safety
    /// `offer` must be null or a live `wl_data_offer` proxy announced on this data device.
    pub unsafe fn on_selection(&mut self, offer: *mut WlProxy) {
        if !self.selection.is_null() && self.selection != offer {
            unsafe {
                self.destroy_offer(self.selection);
            }
        }
        self.selection = offer;
        self.selection_types = if offer.is_null() {
            0
        } else {
            self.offers.get(&(offer as usize)).copied().unwrap_or(0)
        };
    }

    /// Destroys a drag-and-drop offer we do not consume.
    ///
    /// # Safety
    /// `offer` must be null or a live `wl_data_offer` proxy announced on this data device.
    pub unsafe fn on_dnd_enter(&mut self, offer: *mut WlProxy) {
        if !offer.is_null() && offer != self.selection {
            unsafe {
                self.destroy_offer(offer);
            }
        }
    }

    /// Handles `wl_data_source.send(mime_type, fd)` by enqueueing a non-blocking pipe write.
    pub fn on_source_send(&mut self, source: *mut WlProxy, fd: RawFd) {
        if source != self.source || fd < 0 {
            if fd >= 0 {
                // SAFETY: `fd` was transferred to us by Wayland.
                unsafe {
                    libc::close(fd);
                }
            }
            return;
        }
        let Some(text) = self.owned_text.as_ref() else {
            unsafe {
                libc::close(fd);
            }
            return;
        };
        let mut writer = PendingPipeWrite::new(fd, text.as_bytes().to_vec());
        // Perform an immediate non-blocking write attempt; small payloads finish right away.
        if !writer.pump(libc::POLLOUT) {
            self.pending_writes.push(writer);
        }
    }

    /// Handles `wl_data_source.cancelled` when another client takes the selection.
    ///
    /// # Safety
    /// `source` must be a `wl_data_source` proxy created by this clipboard.
    pub unsafe fn on_source_cancelled(&mut self, source: *mut WlProxy) {
        if source == self.source {
            unsafe {
                self.destroy_source();
            }
        }
    }

    /// Takes ownership of the Wayland clipboard selection for `text`.
    ///
    /// Invokes `attach_dispatcher` on the newly created `wl_data_source` proxy BEFORE offering
    /// MIME types, setting the selection, or flushing the display.
    ///
    /// # Safety
    /// `display` and `data_device_manager` must be live Wayland objects on the active connection.
    pub unsafe fn set_text<F>(
        &mut self,
        display: *mut WlDisplay,
        data_device_manager: *mut WlProxy,
        serial: u32,
        text: &str,
        attach_dispatcher: F,
    ) -> Result<(), PlatformError>
    where
        F: FnOnce(*mut WlProxy),
    {
        if data_device_manager.is_null() || self.device.is_null() {
            return Err(PlatformError::Unsupported(String::from(
                "wl_data_device_manager is unavailable",
            )));
        }
        unsafe {
            self.destroy_source();
        }
        let mut create_arguments = [WlArgument::new_id()];
        let source = unsafe {
            sys::marshal_new(
                data_device_manager,
                op::WL_DATA_DEVICE_MANAGER_CREATE_DATA_SOURCE,
                &wl_data_source_interface,
                &mut create_arguments,
            )
        };
        if source.is_null() {
            return Err(PlatformError::Backend(String::from(
                "wl_data_device_manager.create_data_source failed",
            )));
        }
        attach_dispatcher(source);
        unsafe {
            for &mime in &TEXT_MIME_TYPES {
                let mut offer_arguments = [WlArgument::string(mime.as_ptr())];
                sys::marshal(source, op::WL_DATA_SOURCE_OFFER, &mut offer_arguments);
            }
            let mut selection_arguments = [WlArgument::object(source), WlArgument::uint(serial)];
            sys::marshal(
                self.device,
                op::WL_DATA_DEVICE_SET_SELECTION,
                &mut selection_arguments,
            );
            wl_display_flush(display);
        }
        self.source = source;
        self.owned_text = Some(text.to_owned());
        Ok(())
    }

    /// Reads UTF-8 plain text from the clipboard without blocking indefinitely.
    ///
    /// # Safety
    /// `display` must be a live `wl_display` matching this clipboard's `wl_data_device`.
    pub unsafe fn get_text(
        &mut self,
        display: *mut WlDisplay,
    ) -> Result<Option<String>, PlatformError> {
        if !self.source.is_null() {
            return Ok(self.owned_text.clone());
        }
        if self.selection.is_null() || self.selection_types == 0 {
            return Ok(None);
        }

        let mime_index = self.selection_types.trailing_zeros() as usize;
        let mime = TEXT_MIME_TYPES[mime_index];

        let (read_fd, write_fd) = create_clipboard_read_pipe()?;

        unsafe {
            let mut receive_arguments = [WlArgument::string(mime.as_ptr()), WlArgument::fd(write_fd)];
            sys::marshal(
                self.selection,
                op::WL_DATA_OFFER_RECEIVE,
                &mut receive_arguments,
            );
            wl_display_flush(display);
            libc::close(write_fd);
        }

        let result = read_pipe_bounded(read_fd, CLIPBOARD_READ_TIMEOUT);
        // SAFETY: `read_fd` is owned locally and closed here.
        unsafe {
            libc::close(read_fd);
        }
        result
    }

    unsafe fn destroy_offer(&mut self, offer: *mut WlProxy) {
        if self.offers.remove(&(offer as usize)).is_some() {
            unsafe {
                sys::marshal_destroy(offer, op::WL_DATA_OFFER_DESTROY);
            }
        }
    }

    unsafe fn destroy_source(&mut self) {
        if !self.source.is_null() {
            unsafe {
                sys::marshal_destroy(self.source, op::WL_DATA_SOURCE_DESTROY);
            }
            self.source = ptr::null_mut();
        }
        self.owned_text = None;
    }

    /// Destroys all clipboard Wayland objects cleanly before display disconnect.
    ///
    /// # Safety
    /// Must be called before `wl_display_disconnect`.
    pub unsafe fn destroy(&mut self) {
        self.pending_writes.clear();
        unsafe {
            self.destroy_source();
        }
        let offer_pointers: Vec<*mut WlProxy> = self
            .offers
            .drain()
            .map(|(address, _)| address as *mut WlProxy)
            .collect();
        for offer in offer_pointers {
            unsafe {
                sys::marshal_destroy(offer, op::WL_DATA_OFFER_DESTROY);
            }
        }
        self.selection = ptr::null_mut();
        self.selection_types = 0;
        if !self.device.is_null() {
            unsafe {
                if wl_proxy_get_version(self.device) >= 2 {
                    sys::marshal_destroy(self.device, op::WL_DATA_DEVICE_RELEASE);
                } else {
                    wl_proxy_destroy(self.device);
                }
            }
            self.device = ptr::null_mut();
        }
    }
}

impl Drop for WaylandClipboard {
    fn drop(&mut self) {
        // SAFETY: `destroy` is idempotent.
        unsafe {
            self.destroy();
        }
    }
}

fn write_suppressing_sigpipe(fd: RawFd, buffer: &[u8]) -> Result<usize, i32> {
    let mut pipe_set = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    let mut old_set = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigemptyset`, `sigaddset`, `pthread_sigmask`, and `sigismember` operate on
    // stack-allocated `sigset_t` values and adjust only the calling thread's signal mask.
    let (masked, was_blocked) = unsafe {
        libc::sigemptyset(pipe_set.as_mut_ptr());
        libc::sigaddset(pipe_set.as_mut_ptr(), libc::SIGPIPE);
        let succeeded = libc::pthread_sigmask(
            libc::SIG_BLOCK,
            pipe_set.as_ptr(),
            old_set.as_mut_ptr(),
        ) == 0;
        let already = succeeded && libc::sigismember(old_set.as_ptr(), libc::SIGPIPE) == 1;
        (succeeded, already)
    };

    // SAFETY: `fd` is a valid pipe fd and `buffer` is a valid byte slice.
    let bytes_written =
        unsafe { libc::write(fd, buffer.as_ptr().cast::<libc::c_void>(), buffer.len()) };
    let result = if bytes_written >= 0 {
        Ok(bytes_written as usize)
    } else {
        Err(io::Error::last_os_error().raw_os_error().unwrap_or(0))
    };

    if masked && !was_blocked {
        if result == Err(libc::EPIPE) {
            let zero_timestamp = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // Consume any thread-pending SIGPIPE caused by this write before restoring the mask.
            loop {
                // SAFETY: `pipe_set` and `zero_timestamp` are initialized; zero timeout never blocks.
                let signal = unsafe {
                    libc::sigtimedwait(pipe_set.as_ptr(), ptr::null_mut(), &zero_timestamp)
                };
                if signal < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
        }
        // SAFETY: `old_set` was populated by `pthread_sigmask` above.
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, old_set.as_ptr(), ptr::null_mut());
        }
    }

    result
}

/// Creates a `O_CLOEXEC` pipe for `wl_data_offer.receive` with `O_NONBLOCK` set strictly on
/// `read_fd` (`pipe_fds[0]`) so `write_fd` (`pipe_fds[1]`) stays blocking for external selection
/// owners transmitting payloads larger than the kernel pipe buffer (>64 KiB).
pub(crate) fn create_clipboard_read_pipe() -> Result<(RawFd, RawFd), PlatformError> {
    let mut pipe_fds = [-1 as libc::c_int; 2];
    // SAFETY: `pipe_fds` is a valid 2-element array for `pipe2`.
    if unsafe { libc::pipe2(pipe_fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(PlatformError::Backend(format!(
            "pipe2 failed for clipboard read: {}",
            io::Error::last_os_error()
        )));
    }
    let read_fd = pipe_fds[0];
    let write_fd = pipe_fds[1];
    set_nonblocking(read_fd);
    Ok((read_fd, write_fd))
}

fn set_nonblocking(fd: RawFd) {
    // SAFETY: Standard `fcntl` flag update on a valid fd.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
}

pub(crate) fn read_pipe_bounded(
    fd: RawFd,
    timeout: Duration,
) -> Result<Option<String>, PlatformError> {
    let deadline = Instant::now() + timeout;
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let timeout_milliseconds = remaining.as_millis().min(i32::MAX as u128) as i32;
        let mut poll_fd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `poll_fd` is a valid 1-element `pollfd`.
        let poll_result = unsafe { libc::poll(&mut poll_fd, 1, timeout_milliseconds) };
        if poll_result < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::EINTR) {
                if Instant::now() >= deadline {
                    return Ok(None);
                }
                continue;
            }
            return Err(PlatformError::Backend(format!(
                "clipboard poll failed: {error}"
            )));
        }
        if poll_result == 0 {
            // Timed out waiting for slow/hung selection owner without reaching EOF: discard any
            // truncated partial bytes instead of returning incomplete clipboard text.
            return Ok(None);
        }

        loop {
            // SAFETY: Reading into valid stack buffer from non-blocking `fd`.
            let bytes_read = unsafe {
                libc::read(
                    fd,
                    chunk.as_mut_ptr().cast::<libc::c_void>(),
                    chunk.len(),
                )
            };
            if bytes_read > 0 {
                let take =
                    (bytes_read as usize).min(MAX_CLIPBOARD_BYTES.saturating_sub(data.len()));
                data.extend_from_slice(&chunk[..take]);
                if data.len() >= MAX_CLIPBOARD_BYTES {
                    return Ok(Some(String::from_utf8_lossy(&data).into_owned()));
                }
                continue;
            }
            if bytes_read == 0 {
                if data.is_empty() {
                    return Ok(None);
                }
                return Ok(Some(String::from_utf8_lossy(&data).into_owned()));
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::EINTR) => continue,
                Some(libc::EAGAIN) => {
                    if (poll_fd.revents & libc::POLLERR) != 0 {
                        return Ok(None);
                    }
                    if Instant::now() >= deadline {
                        // Selection owner still holds pipe open past deadline without EOF.
                        return Ok(None);
                    }
                    break;
                }
                _ => {
                    return Err(PlatformError::Backend(format!(
                        "clipboard read failed: {error}"
                    )));
                }
            }
        }
    }
}

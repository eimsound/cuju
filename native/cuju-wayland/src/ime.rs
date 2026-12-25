//! Wayland `zwp_text_input_v3` IME client implementation.

use std::ffi::CStr;
use std::ptr;

use cuju_platform::{TextInputRect, WindowEvent};

use crate::clever_ffi;
use crate::sys::{self, WlArgument, WlProxy, op};

/// Manages the seat's `zwp_text_input_v3` proxy and double-buffered IME state.
pub struct WaylandTextInput {
    proxy: *mut WlProxy,
    /// Root window id that owns the text-input state (even if focus entered a grabbing popup).
    entered_root_id: Option<u64>,
    /// Actual surface id the compositor entered (differs from `entered_root_id` for popups).
    entered_surface_id: Option<u64>,
    enabled: bool,
    commits: u32,
    had_preedit: bool,

    // Pending double-buffered compositor events until `zwp_text_input_v3.done`.
    pending_preedit: Option<String>,
    pending_cursor_begin: i32,
    pending_cursor_end: i32,
    pending_commit: Option<String>,
    pending_delete_before: u32,
    pending_delete_after: u32,
}

impl WaylandTextInput {
    /// Creates a new `WaylandTextInput` wrapping a freshly acquired `zwp_text_input_v3` proxy.
    pub fn new(proxy: *mut WlProxy) -> Self {
        Self {
            proxy,
            entered_root_id: None,
            entered_surface_id: None,
            enabled: false,
            commits: 0,
            had_preedit: false,
            pending_preedit: None,
            pending_cursor_begin: 0,
            pending_cursor_end: 0,
            pending_commit: None,
            pending_delete_before: 0,
            pending_delete_after: 0,
        }
    }

    pub fn proxy(&self) -> *mut WlProxy {
        self.proxy
    }

    pub fn entered_root_id(&self) -> Option<u64> {
        self.entered_root_id
    }

    pub fn entered_surface_id(&self) -> Option<u64> {
        self.entered_surface_id
    }

    pub fn commits(&self) -> u32 {
        self.commits
    }

    /// Handles `zwp_text_input_v3.enter`, synchronizing `rectangle` immediately if active.
    ///
    /// # Safety
    /// The wrapped `zwp_text_input_v3` proxy (if non-null) must be live on the active display.
    pub unsafe fn on_enter(
        &mut self,
        root_id: u64,
        surface_id: u64,
        rectangle: TextInputRect,
        popup_offset: [f32; 2],
    ) {
        self.entered_root_id = Some(root_id);
        self.entered_surface_id = Some(surface_id);
        self.enabled = false;
        unsafe {
            self.update(root_id, rectangle, popup_offset);
        }
    }

    /// Handles `zwp_text_input_v3.leave`, clearing any active preedit composition.
    pub fn on_leave(&mut self) -> Option<(u64, WindowEvent)> {
        let previous = self.entered_root_id.take();
        self.entered_surface_id = None;
        self.enabled = false;
        self.pending_preedit = None;
        self.pending_commit = None;
        self.pending_delete_before = 0;
        self.pending_delete_after = 0;
        let had_preedit = self.had_preedit;
        self.had_preedit = false;
        if had_preedit {
            previous.map(|id| {
                (
                    id,
                    WindowEvent::ImePreedit {
                        cursor_start: 0,
                        cursor_end: 0,
                        text: String::new(),
                    },
                )
            })
        } else {
            None
        }
    }

    /// Clears references if a window or popup is destroyed.
    pub fn on_window_destroyed(&mut self, id: u64) {
        if self.entered_root_id == Some(id) {
            self.entered_root_id = None;
            self.entered_surface_id = None;
            self.enabled = false;
            self.had_preedit = false;
        } else if self.entered_surface_id == Some(id) {
            self.entered_surface_id = None;
        }
    }

    /// Updates `zwp_text_input_v3` enabled state, content type, and cursor rectangle.
    ///
    /// `popup_offset` is the entered surface's logical origin relative to the root window so that
    /// caret coordinates provided in root window space map accurately into a popup surface.
    ///
    /// # Safety
    /// The wrapped `zwp_text_input_v3` proxy (if non-null) must be live on the active display.
    pub unsafe fn update(
        &mut self,
        window_id: u64,
        rectangle: TextInputRect,
        popup_offset: [f32; 2],
    ) {
        if self.entered_root_id != Some(window_id) {
            return;
        }

        if rectangle.enabled {
            if !self.proxy.is_null() {
                unsafe {
                    if !self.enabled {
                        sys::marshal(self.proxy, op::ZWP_TEXT_INPUT_ENABLE, &mut []);
                    }
                    let mut content_arguments = [WlArgument::uint(0), WlArgument::uint(0)];
                    sys::marshal(
                        self.proxy,
                        op::ZWP_TEXT_INPUT_SET_CONTENT_TYPE,
                        &mut content_arguments,
                    );
                    let (cursor_x, cursor_y, cursor_width, cursor_height) =
                        clever_ffi::ime_cursor_rect(rectangle, popup_offset);
                    let mut rectangle_arguments = [
                        WlArgument::int(cursor_x),
                        WlArgument::int(cursor_y),
                        WlArgument::int(cursor_width),
                        WlArgument::int(cursor_height),
                    ];
                    sys::marshal(
                        self.proxy,
                        op::ZWP_TEXT_INPUT_SET_CURSOR_RECTANGLE,
                        &mut rectangle_arguments,
                    );
                    sys::marshal(self.proxy, op::ZWP_TEXT_INPUT_COMMIT, &mut []);
                }
            }
            self.enabled = true;
            self.commits = self.commits.wrapping_add(1);
        } else if self.enabled {
            if !self.proxy.is_null() {
                unsafe {
                    sys::marshal(self.proxy, op::ZWP_TEXT_INPUT_DISABLE, &mut []);
                    sys::marshal(self.proxy, op::ZWP_TEXT_INPUT_COMMIT, &mut []);
                }
            }
            self.commits = self.commits.wrapping_add(1);
            self.enabled = false;
            self.had_preedit = false;
        }
    }

    /// Records a pending `preedit_string` event until `done`.
    ///
    /// # Safety
    /// `text_pointer` must be null or a valid NUL-terminated C string.
    pub unsafe fn on_preedit_string(
        &mut self,
        text_pointer: *const std::ffi::c_char,
        cursor_begin: i32,
        cursor_end: i32,
    ) {
        self.pending_preedit = if text_pointer.is_null() {
            None
        } else {
            // SAFETY: Wayland guarantees valid NUL-terminated UTF-8 strings.
            Some(
                unsafe { CStr::from_ptr(text_pointer) }
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        self.pending_cursor_begin = cursor_begin;
        self.pending_cursor_end = cursor_end;
    }

    /// Records a pending `commit_string` event until `done`.
    ///
    /// # Safety
    /// `text_pointer` must be null or a valid NUL-terminated C string.
    pub unsafe fn on_commit_string(&mut self, text_pointer: *const std::ffi::c_char) {
        self.pending_commit = if text_pointer.is_null() {
            None
        } else {
            // SAFETY: Wayland guarantees valid NUL-terminated UTF-8 strings.
            Some(
                unsafe { CStr::from_ptr(text_pointer) }
                    .to_string_lossy()
                    .into_owned(),
            )
        };
    }

    /// Records a pending `delete_surrounding_text` event until `done`.
    pub fn on_delete_surrounding_text(&mut self, before_length: u32, after_length: u32) {
        self.pending_delete_before = before_length;
        self.pending_delete_after = after_length;
    }

    /// Applies accumulated IME events on `zwp_text_input_v3.done` in protocol order:
    /// 1. `delete_surrounding_text` -> `WindowEvent::ImeDeleteSurrounding`
    /// 2. `commit_string` -> `WindowEvent::TextInput`
    /// 3. `preedit_string` -> `WindowEvent::ImePreedit`
    ///
    /// Per `zwp_text_input_v3`, when `serial != self.commits`, stale `delete_surrounding_text` and
    /// `commit_string` from a previous commit/focus epoch are ignored while current `preedit_string`
    /// updates or clears cleanly.
    pub fn on_done(&mut self, serial: u32, ime_active: bool) -> Vec<(u64, WindowEvent)> {
        let commit = self.pending_commit.take();
        let preedit = self.pending_preedit.take();
        let begin = self.pending_cursor_begin;
        let end = self.pending_cursor_end;
        let delete_before = self.pending_delete_before;
        let delete_after = self.pending_delete_after;
        self.pending_delete_before = 0;
        self.pending_delete_after = 0;

        let mut output = Vec::new();
        let serial_matches = serial == self.commits;
        let has_commit = commit.as_ref().is_some_and(|text| !text.is_empty());
        let has_preedit = preedit.as_ref().is_some_and(|text| !text.is_empty());
        let preedit_length = preedit
            .as_ref()
            .map_or(0u32, |text| u32::try_from(text.len()).unwrap_or(u32::MAX));

        let plan = clever_ffi::ime_plan_done(
            self.entered_root_id.is_some(),
            ime_active,
            serial_matches,
            self.had_preedit,
            delete_before,
            delete_after,
            has_commit,
            has_preedit,
            preedit_length,
            begin,
            end,
        );
        self.had_preedit = plan.next_had_preedit;

        let Some(window_id) = self.entered_root_id else {
            return output;
        };
        if !ime_active {
            return output;
        }

        if plan.clear_before_delete {
            output.push((window_id, cleared_preedit()));
        }
        if plan.delete_before_bytes > 0 || plan.delete_after_bytes > 0 {
            output.push((
                window_id,
                WindowEvent::ImeDeleteSurrounding {
                    before_bytes: plan.delete_before_bytes,
                    after_bytes: plan.delete_after_bytes,
                },
            ));
        }
        if plan.clear_before_commit {
            output.push((window_id, cleared_preedit()));
        }
        if plan.emit_commit
            && let Some(text) = commit.filter(|text| !text.is_empty())
        {
            output.push((window_id, WindowEvent::TextInput { text }));
        }
        if plan.emit_preedit
            && let Some(text) = preedit.filter(|text| !text.is_empty())
        {
            output.push((
                window_id,
                WindowEvent::ImePreedit {
                    cursor_start: plan.cursor_start,
                    cursor_end: plan.cursor_end,
                    text,
                },
            ));
        } else if plan.clear_after {
            output.push((window_id, cleared_preedit()));
        }

        output
    }

    /// Destroys the underlying `zwp_text_input_v3` proxy.
    ///
    /// # Safety
    /// Must be called before `wl_display_disconnect`.
    pub unsafe fn destroy(&mut self) {
        if !self.proxy.is_null() {
            unsafe {
                sys::marshal_destroy(self.proxy, op::ZWP_TEXT_INPUT_DESTROY);
            }
            self.proxy = ptr::null_mut();
        }
        self.entered_root_id = None;
        self.entered_surface_id = None;
        self.enabled = false;
        self.had_preedit = false;
    }
}

fn cleared_preedit() -> WindowEvent {
    WindowEvent::ImePreedit {
        cursor_start: 0,
        cursor_end: 0,
        text: String::new(),
    }
}

impl Drop for WaylandTextInput {
    fn drop(&mut self) {
        // SAFETY: `destroy` is idempotent.
        unsafe {
            self.destroy();
        }
    }
}

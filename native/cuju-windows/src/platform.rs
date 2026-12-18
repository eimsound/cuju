//! Native Windows [`Platform`], lock-free `HWND_MESSAGE` [`PlatformWaker`], VBlank / DWM
//! [`FramePacer`] thread, [`Clipboard`], system appearance monitoring, and `ShellExecuteW` URL
//! launcher.

#![cfg(target_os = "windows")]

use core::ffi::c_void;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cuju_platform::{
    Clipboard, Platform, PlatformCaps, PlatformError, PlatformWaker, SystemAppearance,
    WindowConfig, WindowEvents,
};

use crate::abi::{
    BOOL, DWORD, HANDLE, HIGHCONTRASTW, HINSTANCE, HKEY, HWND, LPARAM, LRESULT, MSG, UINT,
    WNDCLASSEXW, WPARAM, wm,
};
use crate::com::{DynamicLibrary, GetModuleHandleW, from_wide, to_wide_null};
use crate::window::{Win32Window, WindowRegistry};

const HWND_MESSAGE: HWND = (-3isize) as HWND;
const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
const HKEY_CURRENT_USER: HKEY = 0x8000_0001_u32 as i32 as isize;
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
const SPI_GETHIGHCONTRAST: u32 = 0x0042;
const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;
const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const PM_REMOVE: u32 = 0x0001;
const SW_SHOWNORMAL: i32 = 1;

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(lpwcx: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: HWND,
        h_menu: *mut c_void,
        h_instance: HINSTANCE,
        lp_param: *mut c_void,
    ) -> HWND;
    fn DestroyWindow(h_wnd: HWND) -> BOOL;
    fn DefWindowProcW(h_wnd: HWND, msg: UINT, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
    fn GetMessageW(
        lp_msg: *mut MSG,
        h_wnd: HWND,
        w_msg_filter_min: UINT,
        w_msg_filter_max: UINT,
    ) -> BOOL;
    fn PeekMessageW(
        lp_msg: *mut MSG,
        h_wnd: HWND,
        w_msg_filter_min: UINT,
        w_msg_filter_max: UINT,
        w_remove_msg: UINT,
    ) -> BOOL;
    fn TranslateMessage(lp_msg: *const MSG) -> BOOL;
    fn DispatchMessageW(lp_msg: *const MSG) -> LRESULT;
    fn PostMessageW(h_wnd: HWND, msg: UINT, w_param: WPARAM, l_param: LPARAM) -> BOOL;
    fn PostQuitMessage(n_exit_code: i32);
    fn SystemParametersInfoW(
        ui_action: UINT,
        ui_param: UINT,
        pv_param: *mut c_void,
        f_win_ini: UINT,
    ) -> BOOL;
    fn OpenClipboard(h_wnd_new_owner: HWND) -> BOOL;
    fn CloseClipboard() -> BOOL;
    fn EmptyClipboard() -> BOOL;
    fn GetClipboardData(u_format: UINT) -> HANDLE;
    fn SetClipboardData(u_format: UINT, h_mem: HANDLE) -> HANDLE;
    fn IsClipboardFormatAvailable(format: UINT) -> BOOL;
    fn MsgWaitForMultipleObjectsEx(
        n_count: DWORD,
        p_handles: *const HANDLE,
        dw_milliseconds: DWORD,
        dw_wake_mask: DWORD,
        dw_flags: DWORD,
    ) -> DWORD;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(u_flags: UINT, dw_bytes: usize) -> HANDLE;
    fn GlobalLock(h_mem: HANDLE) -> *mut c_void;
    fn GlobalUnlock(h_mem: HANDLE) -> BOOL;
    fn GlobalFree(h_mem: HANDLE) -> HANDLE;
    fn GlobalSize(h_mem: HANDLE) -> usize;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        hkey: HKEY,
        lp_sub_key: *const u16,
        lp_value: *const u16,
        dw_flags: DWORD,
        pdw_type: *mut DWORD,
        pv_data: *mut c_void,
        pcb_data: *mut DWORD,
    ) -> i32;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmFlush() -> i32;
    fn DwmGetColorizationColor(pcr_colorization: *mut u32, pf_opaque_blend: *mut BOOL) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(
        hwnd: HWND,
        lp_operation: *const u16,
        lp_file: *const u16,
        lp_parameters: *const u16,
        lp_directory: *const u16,
        n_show_cmd: i32,
    ) -> HINSTANCE;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn OleInitialize(pv_reserved: *mut c_void) -> i32;
}

/// Thread-safe [`PlatformWaker`] backed by a hidden `HWND_MESSAGE` window and `PostMessageW`.
pub struct WindowsWaker {
    wake_hwnd_raw: Arc<AtomicU64>,
    tasks: Mutex<VecDeque<Box<dyn FnOnce() + Send>>>,
}

impl WindowsWaker {
    fn new(wake_hwnd_raw: Arc<AtomicU64>) -> Self {
        Self {
            wake_hwnd_raw,
            tasks: Mutex::new(VecDeque::new()),
        }
    }

    fn invalidate(&self) {
        self.wake_hwnd_raw.store(0, Ordering::Release);
    }

    fn drain_tasks(&self) -> Vec<Box<dyn FnOnce() + Send>> {
        let Ok(mut queue) = self.tasks.lock() else {
            return Vec::new();
        };
        queue.drain(..).collect()
    }
}

impl PlatformWaker for WindowsWaker {
    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        {
            let mut queue = self.tasks.lock().map_err(|_| {
                PlatformError::Backend(String::from("WindowsWaker task queue lock poisoned"))
            })?;
            queue.push_back(task);
        }
        self.wake()
    }

    fn wake(&self) -> Result<(), PlatformError> {
        let raw = self.wake_hwnd_raw.load(Ordering::Acquire);
        if raw == 0 {
            return Ok(());
        }
        let hwnd = raw as usize as HWND;
        let ok = unsafe { PostMessageW(hwnd, wm::WM_APP_WAKE, 0, 0) };
        if ok == 0 {
            return Err(PlatformError::Backend(String::from(
                "PostMessageW(WM_APP_WAKE) failed",
            )));
        }
        Ok(())
    }
}

/// Dedicated display-refresh pacer thread waiting on `DCompositionWaitForCompositorClock`,
/// `DwmFlush`, or a 60 Hz fallback timer before posting `WM_APP_FRAME_TICK`.
pub(crate) struct FramePacer {
    state: Arc<(Mutex<(bool, bool)>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl FramePacer {
    pub(crate) fn spawn(wake_hwnd_raw: Arc<AtomicU64>) -> Result<Self, PlatformError> {
        let state = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let bg_state = Arc::clone(&state);
        let epoch = Instant::now();

        let handle = thread::Builder::new()
            .name(String::from("cuju-win32-frame-pacer"))
            .spawn(move || {
                type WaitCompositorClockFn =
                    unsafe extern "system" fn(u32, *const HANDLE, u32) -> DWORD;
                let dcomp_lib = DynamicLibrary::load("dcomp.dll");
                let wait_clock: Option<WaitCompositorClockFn> = dcomp_lib
                    .as_ref()
                    .and_then(|lib| lib.get_symbol(c"DCompositionWaitForCompositorClock"))
                    .map(|p| unsafe {
                        core::mem::transmute::<*mut c_void, WaitCompositorClockFn>(p)
                    });

                loop {
                    let (lock, cvar) = &*bg_state;
                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while !guard.0 && !guard.1 {
                        guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                    }
                    if guard.1 {
                        break;
                    }
                    guard.0 = false;
                    drop(guard);

                    if let Some(wait_fn) = wait_clock {
                        let _ = unsafe { wait_fn(0, core::ptr::null(), 100) };
                    } else {
                        let before = Instant::now();
                        let hr = unsafe { DwmFlush() };
                        if hr < 0 || before.elapsed() < Duration::from_millis(1) {
                            thread::sleep(Duration::from_millis(16));
                        }
                    }

                    let raw = wake_hwnd_raw.load(Ordering::Acquire);
                    if raw == 0 {
                        continue;
                    }
                    let ts_ms = epoch.elapsed().as_millis() as usize;
                    unsafe {
                        PostMessageW(
                            raw as usize as HWND,
                            wm::WM_APP_FRAME_TICK,
                            0,
                            ts_ms as LPARAM,
                        );
                    }
                }
            })
            .map_err(|err| {
                PlatformError::InitializationFailed(format!(
                    "failed to spawn Windows FramePacer thread: {err}"
                ))
            })?;

        Ok(Self {
            state,
            thread: Some(handle),
        })
    }

    pub(crate) fn request_tick(&self) {
        let (lock, cvar) = &*self.state;
        if let Ok(mut guard) = lock.lock()
            && !guard.0
        {
            guard.0 = true;
            cvar.notify_one();
        }
    }

    pub(crate) fn stop(&mut self) {
        let (lock, cvar) = &*self.state;
        if let Ok(mut guard) = lock.lock() {
            guard.1 = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for FramePacer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Win32 `CF_UNICODETEXT` clipboard implementation.
pub struct Win32Clipboard {
    owner: HWND,
}

impl Clipboard for Win32Clipboard {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError> {
        if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } == 0 {
            return Ok(None);
        }
        if unsafe { OpenClipboard(self.owner) } == 0 {
            return Err(PlatformError::Backend(String::from("OpenClipboard failed")));
        }
        let result = (|| {
            let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
            if handle.is_null() {
                return Ok(None);
            }
            let ptr = unsafe { GlobalLock(handle) } as *const u16;
            if ptr.is_null() {
                return Ok(None);
            }
            let max_units = unsafe { GlobalSize(handle) } / core::mem::size_of::<u16>();
            let mut len = 0usize;
            while len < max_units && unsafe { *ptr.add(len) } != 0 {
                len += 1;
            }
            let slice = unsafe { core::slice::from_raw_parts(ptr, len) };
            let text = from_wide(slice);
            unsafe { GlobalUnlock(handle) };
            Ok(Some(text))
        })();
        unsafe { CloseClipboard() };
        result
    }

    fn set_text(&mut self, text: &str) -> Result<(), PlatformError> {
        let wide = to_wide_null(text);
        let bytes = wide.len() * core::mem::size_of::<u16>();
        let h_mem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
        if h_mem.is_null() {
            return Err(PlatformError::Backend(String::from(
                "GlobalAlloc for clipboard text failed",
            )));
        }
        let dst = unsafe { GlobalLock(h_mem) } as *mut u16;
        if dst.is_null() {
            unsafe { GlobalFree(h_mem) };
            return Err(PlatformError::Backend(String::from("GlobalLock failed")));
        }
        unsafe {
            core::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            GlobalUnlock(h_mem);
        }

        if unsafe { OpenClipboard(self.owner) } == 0 {
            unsafe { GlobalFree(h_mem) };
            return Err(PlatformError::Backend(String::from("OpenClipboard failed")));
        }
        unsafe { EmptyClipboard() };
        let set_ok = unsafe { SetClipboardData(CF_UNICODETEXT, h_mem) };
        unsafe { CloseClipboard() };
        if set_ok.is_null() {
            unsafe { GlobalFree(h_mem) };
            return Err(PlatformError::Backend(String::from(
                "SetClipboardData(CF_UNICODETEXT) failed",
            )));
        }
        Ok(())
    }
}

/// Native Windows [`Platform`] event loop, window factory, frame pacer, and clipboard host.
pub struct WindowsPlatform {
    hinstance: HINSTANCE,
    wake_hwnd: HWND,
    waker: Arc<WindowsWaker>,
    pacer: Arc<FramePacer>,
    windows: Rc<RefCell<WindowRegistry>>,
    clipboard: Win32Clipboard,
    next_window_id: u64,
    quit_requested: Arc<AtomicBool>,
}

impl WindowsPlatform {
    /// Initializes Per-Monitor DPI Awareness V2, OLE, hidden `HWND_MESSAGE` wake window,
    /// and VBlank/DWM [`FramePacer`] thread.
    pub fn new() -> Result<Self, PlatformError> {
        enable_per_monitor_dpi_v2();
        let _ = unsafe { OleInitialize(core::ptr::null_mut()) };

        let hinstance = unsafe { GetModuleHandleW(core::ptr::null()) };
        let class_name = to_wide_null("CujuWakeMessageWindow");
        let wc = WNDCLASSEXW {
            cb_size: core::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(wake_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinstance,
            h_icon: core::ptr::null_mut(),
            h_cursor: core::ptr::null_mut(),
            hbr_background: core::ptr::null_mut(),
            lpsz_menu_name: core::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: core::ptr::null_mut(),
        };
        let _ = unsafe { RegisterClassExW(&wc) };

        let wake_hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                core::ptr::null_mut(),
                hinstance,
                core::ptr::null_mut(),
            )
        };
        if wake_hwnd.is_null() {
            return Err(PlatformError::InitializationFailed(String::from(
                "CreateWindowExW(HWND_MESSAGE) failed",
            )));
        }

        let wake_hwnd_raw = Arc::new(AtomicU64::new(wake_hwnd as usize as u64));
        let waker = Arc::new(WindowsWaker::new(Arc::clone(&wake_hwnd_raw)));
        let pacer = Arc::new(FramePacer::spawn(wake_hwnd_raw)?);

        Ok(Self {
            hinstance,
            wake_hwnd,
            waker,
            pacer,
            windows: Rc::new(RefCell::new(WindowRegistry::default())),
            clipboard: Win32Clipboard { owner: wake_hwnd },
            next_window_id: 1,
            quit_requested: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Reads the current Windows system appearance (dark mode, accent color, high contrast,
    /// reduced motion).
    pub fn read_system_appearance() -> SystemAppearance {
        read_system_appearance()
    }

    /// Opens `url` in the user's default browser via `ShellExecuteW`.
    pub fn open_url(url: &str) -> Result<(), PlatformError> {
        let verb = to_wide_null("open");
        let target = to_wide_null(url);
        let rc = unsafe {
            ShellExecuteW(
                core::ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                core::ptr::null(),
                core::ptr::null(),
                SW_SHOWNORMAL,
            )
        } as isize;
        if rc <= 32 {
            return Err(PlatformError::Backend(format!(
                "ShellExecuteW failed with code {rc}"
            )));
        }
        Ok(())
    }

    /// Processes pending Win32 messages, waker tasks, and frame ticks, optionally blocking up to
    /// `timeout_ms` (`-1` waits indefinitely for the next OS event). Returns `Ok(false)` once
    /// `quit()` or `WM_QUIT` has been received.
    pub fn poll_once(&mut self, timeout_ms: i32) -> Result<bool, PlatformError> {
        self.drain_waker_tasks();
        if self.quit_requested.load(Ordering::Acquire) {
            return Ok(false);
        }

        let mut msg = unsafe { core::mem::zeroed::<MSG>() };
        let mut dispatched_any = false;
        while unsafe { PeekMessageW(&mut msg, core::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            dispatched_any = true;
            if msg.message == wm::WM_QUIT {
                self.quit_requested.store(true, Ordering::Release);
                return Ok(false);
            }
            if !self.handle_wake_message(&msg) {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }

        self.drain_waker_tasks();
        if self.quit_requested.load(Ordering::Acquire) {
            return Ok(false);
        }

        if !dispatched_any && timeout_ms != 0 {
            const QS_ALLINPUT: DWORD = 0x04FF;
            const MWMO_INPUTAVAILABLE: DWORD = 0x0004;
            let wait_ms = if timeout_ms < 0 {
                u32::MAX
            } else {
                timeout_ms as u32
            };
            unsafe {
                MsgWaitForMultipleObjectsEx(
                    0,
                    core::ptr::null(),
                    wait_ms,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
            while unsafe { PeekMessageW(&mut msg, core::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                if msg.message == wm::WM_QUIT {
                    self.quit_requested.store(true, Ordering::Release);
                    return Ok(false);
                }
                if !self.handle_wake_message(&msg) {
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            self.drain_waker_tasks();
        }

        Ok(!self.quit_requested.load(Ordering::Acquire))
    }

    fn drain_waker_tasks(&mut self) {
        let tasks = self.waker.drain_tasks();
        for task in tasks {
            task();
        }
    }

    fn handle_wake_message(&mut self, msg: &MSG) -> bool {
        if msg.hwnd != self.wake_hwnd {
            return false;
        }
        match msg.message {
            wm::WM_APP_WAKE => {
                self.drain_waker_tasks();
                true
            }
            wm::WM_APP_FRAME_TICK => {
                let ts_ms = msg.l_param as u64;
                let targets = self.windows.borrow().collect_live_windows();
                for target in targets {
                    target.deliver_frame_tick(ts_ms);
                }
                true
            }
            wm::WM_APP_QUIT => {
                self.quit_requested.store(true, Ordering::Release);
                unsafe { PostQuitMessage(0) };
                true
            }
            _ => false,
        }
    }
}

impl Platform for WindowsPlatform {
    type Window = Win32Window;

    fn capabilities(&self) -> PlatformCaps {
        PlatformCaps::ACCESSIBILITY
            | PlatformCaps::FRACTIONAL_SCALE
            | PlatformCaps::SERVER_DECORATION
            | PlatformCaps::CLIPBOARD
            | PlatformCaps::FILE_CHOOSER
            | PlatformCaps::WINDOW_BLUR
    }

    fn create_window(
        &mut self,
        config: &WindowConfig,
        events: Box<dyn WindowEvents>,
    ) -> Result<Self::Window, PlatformError> {
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.wrapping_add(1).max(1);
        Win32Window::create(
            id,
            self.hinstance,
            config,
            events,
            Arc::clone(&self.pacer),
            Rc::clone(&self.windows),
            read_system_appearance().dark,
        )
    }

    fn appearance(&self) -> SystemAppearance {
        read_system_appearance()
    }

    fn waker(&self) -> Arc<dyn PlatformWaker> {
        Arc::clone(&self.waker) as Arc<dyn PlatformWaker>
    }

    fn post(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), PlatformError> {
        self.waker.post(task)
    }

    fn run(&mut self) -> Result<(), PlatformError> {
        let mut msg = unsafe { core::mem::zeroed::<MSG>() };
        while !self.quit_requested.load(Ordering::Acquire) {
            self.drain_waker_tasks();
            let rc = unsafe { GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) };
            if rc <= 0 {
                break;
            }
            if !self.handle_wake_message(&msg) {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        Ok(())
    }

    fn quit(&mut self) {
        self.quit_requested.store(true, Ordering::Release);
        unsafe {
            PostMessageW(self.wake_hwnd, wm::WM_APP_QUIT, 0, 0);
        }
    }

    fn clipboard(&mut self) -> Option<&mut dyn Clipboard> {
        Some(&mut self.clipboard)
    }
}

impl Drop for WindowsPlatform {
    fn drop(&mut self) {
        // Zero the shared wake HWND atomic BEFORE DestroyWindow so neither WindowsWaker nor
        // FramePacer can ever post to a destroyed or recycled HWND.
        self.waker.invalidate();
        if !self.wake_hwnd.is_null() {
            unsafe {
                DestroyWindow(self.wake_hwnd);
            }
            self.wake_hwnd = core::ptr::null_mut();
        }
    }
}

unsafe extern "system" fn wake_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
}

fn enable_per_monitor_dpi_v2() {
    if let Some(user32) = DynamicLibrary::load("user32.dll")
        && let Some(sym) = user32.get_symbol(c"SetProcessDpiAwarenessContext")
    {
        type SetDpiCtxFn = unsafe extern "system" fn(isize) -> BOOL;
        let f: SetDpiCtxFn = unsafe { core::mem::transmute(sym) };
        let _ = unsafe { f(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    }
}

pub(crate) fn read_registry_dword(sub_key: &str, value_name: &str) -> Option<u32> {
    let sub = to_wide_null(sub_key);
    let val = to_wide_null(value_name);
    let mut data: u32 = 0;
    let mut size: DWORD = core::mem::size_of::<u32>() as DWORD;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_DWORD,
            core::ptr::null_mut(),
            (&raw mut data) as *mut c_void,
            &mut size,
        )
    };
    if status == 0 { Some(data) } else { None }
}

pub(crate) fn read_windows_build_number() -> u32 {
    type RtlGetVersionFn = unsafe extern "system" fn(*mut OsVersionInfoW) -> i32;
    #[repr(C)]
    struct OsVersionInfoW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
    }
    if let Some(ntdll) = DynamicLibrary::load("ntdll.dll")
        && let Some(sym) = ntdll.get_symbol(c"RtlGetVersion")
    {
        let f: RtlGetVersionFn = unsafe { core::mem::transmute(sym) };
        let mut info = OsVersionInfoW {
            dw_os_version_info_size: core::mem::size_of::<OsVersionInfoW>() as u32,
            dw_major_version: 0,
            dw_minor_version: 0,
            dw_build_number: 0,
            dw_platform_id: 0,
            sz_csd_version: [0; 128],
        };
        if unsafe { f(&mut info) } == 0 && info.dw_build_number > 0 {
            return info.dw_build_number;
        }
    }
    22621
}

/// Reads current Windows light/dark theme, accent color, high contrast, and reduced motion.
pub fn read_system_appearance() -> SystemAppearance {
    let dark = read_registry_dword(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "AppsUseLightTheme",
    )
    .is_some_and(|v| v == 0);

    let mut hc = HIGHCONTRASTW {
        cb_size: core::mem::size_of::<HIGHCONTRASTW>() as u32,
        dw_flags: 0,
        lpsz_default_scheme: core::ptr::null_mut(),
    };
    let high_contrast = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cb_size,
            (&raw mut hc) as *mut c_void,
            0,
        ) != 0
            && (hc.dw_flags & HCF_HIGHCONTRASTON) != 0
    };

    let mut anim: BOOL = 1;
    let reduced_motion = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&raw mut anim) as *mut c_void,
            0,
        ) != 0
            && anim == 0
    };

    let mut argb: u32 = 0;
    let mut opaque: BOOL = 0;
    let accent_rgba8 = if unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) } >= 0 {
        let r = (argb >> 16) & 0xFF;
        let g = (argb >> 8) & 0xFF;
        let b = argb & 0xFF;
        (r << 24) | (g << 16) | (b << 8) | 0xFF
    } else {
        0x0078_D4FF
    };

    SystemAppearance {
        dark,
        high_contrast,
        reduced_motion,
        accent_rgba8,
    }
}

/// Reads the Windows Accessibility text scale factor (`1.0` = 100%, `1.25` = 125%, etc.).
pub fn read_text_scale_factor() -> f32 {
    read_registry_dword("Software\\Microsoft\\Accessibility", "TextScaleFactor")
        .map(|pct| (pct.clamp(100, 225) as f32) / 100.0)
        .unwrap_or(1.0)
}

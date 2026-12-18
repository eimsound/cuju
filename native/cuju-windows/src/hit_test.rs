//! Win32 `WM_NCHITTEST` & `WM_NCCALCSIZE` custom title-bar / frame hit-testing math engine.
//!
//! Preserves Windows 11 Snap Layouts (`HTMAXBUTTON` hover), Aero Snap edge dragging (`HTCAPTION`
//! and `HTTOP`/`HTLEFT`/`HTRIGHT`/`HTBOTTOM` corners), system menu behavior, DPI-scaled resize
//! borders (`SM_CXFRAME + SM_CXPADDEDBORDER`), and maximized frame / auto-hide taskbar insets
//! without swallowing client controls.

use cuju_platform::FrameHit;

use crate::abi::RECT;

/// Standard Win32 `WM_NCHITTEST` return constants (`winuser.h`).
pub mod ht {
    pub const HTNOWHERE: isize = 0;
    pub const HTCLIENT: isize = 1;
    pub const HTCAPTION: isize = 2;
    pub const HTMINBUTTON: isize = 8;
    pub const HTMAXBUTTON: isize = 9;
    pub const HTLEFT: isize = 10;
    pub const HTRIGHT: isize = 11;
    pub const HTTOP: isize = 12;
    pub const HTTOPLEFT: isize = 13;
    pub const HTTOPRIGHT: isize = 14;
    pub const HTBOTTOM: isize = 15;
    pub const HTBOTTOMLEFT: isize = 16;
    pub const HTBOTTOMRIGHT: isize = 17;
    pub const HTCLOSE: isize = 20;
}

/// Edge where an auto-hide taskbar is docked on the window's monitor (if any).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AutoHideTaskbarEdge {
    #[default]
    None,
    Left,
    Top,
    Right,
    Bottom,
}

/// DPI-scaled Win32 frame border metrics (`GetSystemMetricsForDpi`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameMetrics {
    /// Horizontal sizing border thickness (`SM_CXSIZEFRAME` / `SM_CXFRAME`).
    pub cx_size_frame: i32,
    /// Vertical sizing border thickness (`SM_CYSIZEFRAME` / `SM_CYFRAME`).
    pub cy_size_frame: i32,
    /// Padded border width (`SM_CXPADDEDBORDER`).
    pub padded_border: i32,
    /// Window DPI (`96` at 100% scale, `144` at 150%, `192` at 200%, etc.).
    pub dpi: u32,
}

impl FrameMetrics {
    /// Computes standard Windows 10/11 DPI-scaled border metrics when OS metrics are not queried.
    ///
    /// At 96 DPI: `SM_CXSIZEFRAME = 4`, `SM_CYSIZEFRAME = 4`, `SM_CXPADDEDBORDER = 4` (total 8 px).
    pub fn for_dpi(dpi: u32) -> Self {
        let clamped_dpi = dpi.max(96);
        let scale = |base_96: i32| -> i32 {
            ((base_96 as i64 * clamped_dpi as i64 + 48) / 96).max(1) as i32
        };
        Self {
            cx_size_frame: scale(4),
            cy_size_frame: scale(4),
            padded_border: scale(4),
            dpi: clamped_dpi,
        }
    }

    /// Total horizontal resize border thickness (`SM_CXSIZEFRAME + SM_CXPADDEDBORDER`).
    #[inline]
    pub const fn border_x(self) -> i32 {
        self.cx_size_frame + self.padded_border
    }

    /// Total vertical resize border thickness (`SM_CYSIZEFRAME + SM_CXPADDEDBORDER`).
    #[inline]
    pub const fn border_y(self) -> i32 {
        self.cy_size_frame + self.padded_border
    }

    /// Display scale factor (`dpi / 96.0`).
    #[inline]
    pub fn scale(self) -> f32 {
        (self.dpi.max(96) as f32) / 96.0
    }
}

impl Default for FrameMetrics {
    fn default() -> Self {
        Self::for_dpi(96)
    }
}

/// Converts a Cuju [`FrameHit`] into its exact Win32 `HT*` code.
#[inline]
pub const fn frame_hit_to_ht(hit: FrameHit) -> isize {
    match hit {
        FrameHit::Client => ht::HTCLIENT,
        FrameHit::Caption => ht::HTCAPTION,
        FrameHit::Close => ht::HTCLOSE,
        FrameHit::Maximize => ht::HTMAXBUTTON,
        FrameHit::Minimize => ht::HTMINBUTTON,
        FrameHit::ResizeN => ht::HTTOP,
        FrameHit::ResizeS => ht::HTBOTTOM,
        FrameHit::ResizeE => ht::HTRIGHT,
        FrameHit::ResizeW => ht::HTLEFT,
        FrameHit::ResizeNe => ht::HTTOPRIGHT,
        FrameHit::ResizeNw => ht::HTTOPLEFT,
        FrameHit::ResizeSe => ht::HTBOTTOMRIGHT,
        FrameHit::ResizeSw => ht::HTBOTTOMLEFT,
    }
}

/// Converts a Win32 `HT*` code back to a Cuju [`FrameHit`].
#[inline]
pub const fn ht_to_frame_hit(code: isize) -> Option<FrameHit> {
    match code {
        ht::HTCLIENT => Some(FrameHit::Client),
        ht::HTCAPTION => Some(FrameHit::Caption),
        ht::HTCLOSE => Some(FrameHit::Close),
        ht::HTMAXBUTTON => Some(FrameHit::Maximize),
        ht::HTMINBUTTON => Some(FrameHit::Minimize),
        ht::HTTOP => Some(FrameHit::ResizeN),
        ht::HTBOTTOM => Some(FrameHit::ResizeS),
        ht::HTRIGHT => Some(FrameHit::ResizeE),
        ht::HTLEFT => Some(FrameHit::ResizeW),
        ht::HTTOPRIGHT => Some(FrameHit::ResizeNe),
        ht::HTTOPLEFT => Some(FrameHit::ResizeNw),
        ht::HTBOTTOMRIGHT => Some(FrameHit::ResizeSe),
        ht::HTBOTTOMLEFT => Some(FrameHit::ResizeSw),
        _ => None,
    }
}

/// Returns `true` when `ht_code` is one of the custom caption window buttons
/// (`HTMINBUTTON`, `HTMAXBUTTON`, `HTCLOSE`).
///
/// Clicking these must NOT be forwarded to `DefWindowProcW` on `WM_NCLBUTTONDOWN` (which would
/// paint classic Win32 caption buttons over the custom title bar); instead the window tracks the
/// press and posts the corresponding `WM_SYSCOMMAND` on release, while keeping `HTMAXBUTTON` hover
/// intact so Windows 11 Snap Layouts popup works natively.
#[inline]
pub const fn is_caption_button_ht(ht_code: isize) -> bool {
    matches!(ht_code, ht::HTMINBUTTON | ht::HTMAXBUTTON | ht::HTCLOSE)
}

/// Cuju resize edge bitmask flags matching Wayland `xdg_toplevel::resize_edge` (`1=N, 2=S, 4=W, 8=E`).
pub mod resize_edge {
    pub const NONE: u8 = 0;
    pub const NORTH: u8 = 1 << 0;
    pub const SOUTH: u8 = 1 << 1;
    pub const WEST: u8 = 1 << 2;
    pub const EAST: u8 = 1 << 3;
    pub const VALID_MASK: u8 = NORTH | SOUTH | WEST | EAST;
}

/// Maps a validated Cuju resize `edge_flags` bitmask (`1=N, 2=S, 4=W, 8=E`) to the Win32
/// `SC_SIZE + WMSZ_*` `WM_SYSCOMMAND` parameter, or `None` when `edge_flags` is `0`,
/// contains contradictory edges (`NORTH | SOUTH` or `WEST | EAST`), or sets unknown bits
/// (matching Wayland `csd_validate_resize_edge`).
#[inline]
pub const fn edge_flags_to_sc_size(edge_flags: u8) -> Option<usize> {
    if (edge_flags & !resize_edge::VALID_MASK) != 0 {
        return None;
    }

    // WMSZ_LEFT=1, RIGHT=2, TOP=3, TOPLEFT=4, TOPRIGHT=5, BOTTOM=6, BOTTOMLEFT=7, BOTTOMRIGHT=8
    let wmsz: usize = match (
        edge_flags & resize_edge::NORTH != 0,
        edge_flags & resize_edge::SOUTH != 0,
        edge_flags & resize_edge::WEST != 0,
        edge_flags & resize_edge::EAST != 0,
    ) {
        (true, false, true, false) => 4,  // WMSZ_TOPLEFT
        (true, false, false, true) => 5,  // WMSZ_TOPRIGHT
        (true, false, false, false) => 3, // WMSZ_TOP
        (false, true, true, false) => 7,  // WMSZ_BOTTOMLEFT
        (false, true, false, true) => 8,  // WMSZ_BOTTOMRIGHT
        (false, true, false, false) => 6, // WMSZ_BOTTOM
        (false, false, true, false) => 1, // WMSZ_LEFT
        (false, false, false, true) => 2, // WMSZ_RIGHT
        _ => return None,
    };
    Some(crate::abi::wm::SC_SIZE + wmsz)
}

/// Computes the client rectangle for a custom title bar in `WM_NCCALCSIZE` (`wParam != 0`).
///
/// - In normal (restored) state: `DefWindowProcW` trims left/right/bottom sizing borders and the
///   top caption; we restore `proposed_after_def.top = original_proposed.top` so the client area
///   reaches the very top pixel of the window while keeping native left/right/bottom shadows and
///   sizing borders.
/// - In maximized state: Windows extends the window past the monitor edges by the frame thickness,
///   so `top` is inset by `metrics.border_y()`. If an auto-hide taskbar is docked on an edge of
///   the monitor, that edge is inset by `1` physical pixel so hovering the edge can still reveal
///   the auto-hide taskbar.
/// - In fullscreen state: the full window rect is client area unchanged.
pub fn compute_custom_nccalcsize(
    original_proposed: RECT,
    after_def_window_proc: RECT,
    metrics: FrameMetrics,
    maximized: bool,
    fullscreen: bool,
    auto_hide_taskbar: AutoHideTaskbarEdge,
) -> RECT {
    if fullscreen {
        return original_proposed;
    }

    let mut result = after_def_window_proc;
    if maximized {
        result.top = original_proposed.top + metrics.border_y();
        match auto_hide_taskbar {
            AutoHideTaskbarEdge::None => {}
            AutoHideTaskbarEdge::Left => result.left += 1,
            AutoHideTaskbarEdge::Top => result.top += 1,
            AutoHideTaskbarEdge::Right => result.right -= 1,
            AutoHideTaskbarEdge::Bottom => result.bottom -= 1,
        }
    } else {
        result.top = original_proposed.top;
    }

    // Never return an inverted rect even on tiny degenerate windows.
    if result.right < result.left {
        result.right = result.left;
    }
    if result.bottom < result.top {
        result.bottom = result.top;
    }
    result
}

/// Context for resolving a single `WM_NCHITTEST` query on a custom title-bar window.
#[derive(Clone, Copy, Debug)]
pub struct HitTestFrame {
    /// Client area width in physical pixels.
    pub client_width_px: i32,
    /// Client area height in physical pixels.
    pub client_height_px: i32,
    /// DPI-scaled frame border metrics.
    pub metrics: FrameMetrics,
    /// Whether the window is currently resizable.
    pub resizable: bool,
    /// Whether the window is currently maximized (`IsZoomed`).
    pub maximized: bool,
    /// Whether the window is currently fullscreen.
    pub fullscreen: bool,
    /// Whether the window uses `TitleBarStyle::Custom`.
    pub custom_title_bar: bool,
}

impl HitTestFrame {
    /// Resolves `WM_NCHITTEST` given:
    /// - `def_ht`: result already returned by `DefWindowProcW(hwnd, WM_NCHITTEST, ...)`,
    /// - `(client_x_px, client_y_px)`: cursor position converted via `ScreenToClient`,
    /// - `hit_test_cb`: application callback (`WindowEvents::hit_test_frame`) taking logical `(x, y)`.
    ///
    /// Order of precedence:
    /// 1. Fullscreen or system title bar → return `def_ht` untouched.
    /// 2. If `def_ht != HTCLIENT` → preserve Win32's native side/bottom resize borders & corners.
    /// 3. If resizable and not maximized, check top resize border (`client_y_px < border_y`),
    ///    including top-left (`HTTOPLEFT`) and top-right (`HTTOPRIGHT`) corner grips.
    /// 4. Query `hit_test_cb(logical_x, logical_y)`:
    ///    - Client controls return `FrameHit::Client` → `HTCLIENT` (never swallowed).
    ///    - `FrameHit::Caption` → `HTCAPTION` (enables drag, double-click maximize, Aero Snap,
    ///      and right-click system menu).
    ///    - `FrameHit::Maximize` → `HTMAXBUTTON` (enables Windows 11 Snap Layouts on hover).
    ///    - `FrameHit::Minimize` / `Close` → `HTMINBUTTON` / `HTCLOSE`.
    ///    - Explicit `Resize*` → corresponding `HT*` (downgraded to `HTCLIENT` when non-resizable
    ///      or maximized).
    pub fn resolve<F>(
        &self,
        def_ht: isize,
        client_x_px: i32,
        client_y_px: i32,
        hit_test_cb: F,
    ) -> isize
    where
        F: FnOnce(f32, f32) -> FrameHit,
    {
        if !self.custom_title_bar || self.fullscreen {
            return def_ht;
        }
        if def_ht != ht::HTCLIENT {
            return def_ht;
        }

        let border_x = self.metrics.border_x();
        let border_y = self.metrics.border_y();

        if self.resizable && !self.maximized && client_y_px >= 0 && client_y_px < border_y {
            if client_x_px < border_x {
                return ht::HTTOPLEFT;
            }
            if client_x_px >= self.client_width_px.saturating_sub(border_x) {
                return ht::HTTOPRIGHT;
            }
            return ht::HTTOP;
        }

        let scale = self.metrics.scale();
        let logical_x = (client_x_px as f32) / scale;
        let logical_y = (client_y_px as f32) / scale;
        let hit = hit_test_cb(logical_x, logical_y);

        match hit {
            FrameHit::ResizeN
            | FrameHit::ResizeS
            | FrameHit::ResizeE
            | FrameHit::ResizeW
            | FrameHit::ResizeNe
            | FrameHit::ResizeNw
            | FrameHit::ResizeSe
            | FrameHit::ResizeSw
                if !self.resizable || self.maximized =>
            {
                ht::HTCLIENT
            }
            other => frame_hit_to_ht(other),
        }
    }
}

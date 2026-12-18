//! Host window extension trait and client-side-decoration resize hit classification.

#[cfg(target_os = "android")]
use cuju_android::AndroidWindow;
#[cfg(target_os = "ios")]
use cuju_ios::IosWindow;
#[cfg(target_os = "macos")]
use cuju_macos::MacWindow;
use cuju_platform::{FrameHit, PlatformWindow};
use cuju_testing::HeadlessWindow;
#[cfg(target_os = "linux")]
use cuju_wayland::WaylandWindow;
#[cfg(target_os = "windows")]
use cuju_windows::Win32Window;

/// Outer resize border thickness (in logical pixels) for `TitleBarStyle::Custom` CSD windows.
pub const CSD_RESIZE_EDGE_PX: f32 = 6.0;

/// Corner resize zone length along the border (in logical pixels) for `TitleBarStyle::Custom` CSD windows.
pub const CSD_RESIZE_CORNER_PX: f32 = 14.0;

/// Classifies a logical window coordinate `(x, y)` against the outer resize border and corners
/// of a client-side decorated (`TitleBarStyle::Custom`) window of logical size `(width, height)`.
///
/// Only the outer `CSD_RESIZE_EDGE_PX` (6px) strip produces resize hits, upgrading to diagonal
/// corner hits within `CSD_RESIZE_CORNER_PX` (14px) of a corner so interior titlebar controls
/// (search bars, caption buttons, menus) are never swallowed.
pub fn classify_csd_frame_hit(x: f32, y: f32, width: f32, height: f32) -> FrameHit {
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || x < 0.0
        || y < 0.0
        || x > width
        || y > height
    {
        return FrameHit::Client;
    }

    let edge = CSD_RESIZE_EDGE_PX.min(width * 0.5).min(height * 0.5);
    let corner = CSD_RESIZE_CORNER_PX.min(width * 0.5).min(height * 0.5);

    let near_left = x < edge;
    let near_right = x > width - edge;
    let near_top = y < edge;
    let near_bottom = y > height - edge;

    if near_top {
        if x < corner {
            FrameHit::ResizeNw
        } else if x > width - corner {
            FrameHit::ResizeNe
        } else {
            FrameHit::ResizeN
        }
    } else if near_bottom {
        if x < corner {
            FrameHit::ResizeSw
        } else if x > width - corner {
            FrameHit::ResizeSe
        } else {
            FrameHit::ResizeS
        }
    } else if near_left {
        if y < corner {
            FrameHit::ResizeNw
        } else if y > height - corner {
            FrameHit::ResizeSw
        } else {
            FrameHit::ResizeW
        }
    } else if near_right {
        if y < corner {
            FrameHit::ResizeNe
        } else if y > height - corner {
            FrameHit::ResizeSe
        } else {
            FrameHit::ResizeE
        }
    } else {
        FrameHit::Client
    }
}

/// Extension hook bridging backend-specific window presentation notifications to generic [`AppHost`].
///
/// [`AppHost`]: crate::AppHost
pub trait HostWindow: PlatformWindow {
    /// Notifies a Wayland window that a Vulkan buffer was presented on its surface.
    fn notify_frame_presented(&mut self) {}

    /// Brings the window to the front with a token that the window system gave for it.
    fn activate(&mut self, token: &str) {
        let _ = token;
    }
}

#[cfg(target_os = "linux")]
impl HostWindow for WaylandWindow {
    fn notify_frame_presented(&mut self) {
        WaylandWindow::notify_frame_presented(self);
    }

    fn activate(&mut self, token: &str) {
        WaylandWindow::activate(self, token);
    }
}

#[cfg(target_os = "windows")]
impl HostWindow for Win32Window {
    fn notify_frame_presented(&mut self) {
        Win32Window::notify_frame_presented(self);
    }
}

#[cfg(target_os = "macos")]
impl HostWindow for MacWindow {}

#[cfg(target_os = "android")]
impl HostWindow for AndroidWindow {
    fn notify_frame_presented(&mut self) {
        AndroidWindow::notify_frame_presented(self);
    }
}

#[cfg(target_os = "ios")]
impl HostWindow for IosWindow {
    fn notify_frame_presented(&mut self) {
        IosWindow::notify_frame_presented(self);
    }
}

impl HostWindow for HeadlessWindow {}

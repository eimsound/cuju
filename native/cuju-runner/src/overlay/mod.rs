//! Development Error Overlay and toggleable Performance HUD composed directly onto [`SceneData`].
//!
//! Renders crisp self-contained UI cards and 5x7 ASCII bitmap text using standard GPU [`Quad`]
//! primitives so both `VulkanRenderer` and `SoftwareRenderer` display overlays identically with
//! zero extra texture uploads or external dependencies.
//!
//! [`SceneData`]: cuju_platform::SceneData
//! [`Quad`]: cuju_platform::Quad

mod draw;
mod error;
mod perf_hud;

pub use error::{ActiveErrorOverlay, ErrorOverlayKind, ErrorOverlayState, compose_error_overlay};
pub use perf_hud::{PerfHudState, compose_perf_hud};

/// Virtual key code for `F12` (matching `cuju-wayland`'s DOM/VK key mapping).
pub const KEY_CODE_F12: u32 = 123;

/// Virtual key code for `'P'` (matching `src/core/ui/input.clvr` and `cuju-wayland`).
pub const KEY_CODE_P: u32 = b'P' as u32;

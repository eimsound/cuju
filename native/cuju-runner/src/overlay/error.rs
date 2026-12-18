//! Developer error overlay: state and scene composition backed by CleverLang
//! (`native/cuju-runner/clever/src/error_overlay.clvr`).

use cuju_platform::SceneData;

use crate::clever_ffi;
use crate::hot_reload::HotReloadEvent;
use crate::overlay::draw::next_scene_order;

/// Category of development error displayed by [`ErrorOverlayState`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorOverlayKind {
    /// Background `.clvr` hot-reload compilation failed.
    CompileError { generation: u64 },
    /// Clever `--trap=return` runtime trap occurred on a frame step.
    RuntimeTrap { code: u32 },
    /// Host or dynamic library reload error.
    HostError,
}

/// Active error payload rendered by [`compose_error_overlay`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveErrorOverlay {
    pub kind: ErrorOverlayKind,
    pub title: String,
    pub message: String,
    pub hint: String,
}

/// Tracks the currently displayed development Error Overlay (if any).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ErrorOverlayState {
    active: Option<ActiveErrorOverlay>,
}

impl ErrorOverlayState {
    /// Creates an inactive error overlay state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when an error overlay is currently visible.
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Returns the active error details, if any.
    pub fn active(&self) -> Option<&ActiveErrorOverlay> {
        self.active.as_ref()
    }

    /// Activates the overlay for a failed hot-reload compilation.
    pub fn set_compile_error(&mut self, generation: u64, error: impl Into<String>) {
        self.active = Some(ActiveErrorOverlay {
            kind: ErrorOverlayKind::CompileError { generation },
            title: format!("COMPILE ERROR (GEN {generation})"),
            message: error.into(),
            hint: String::from("FIX ERROR AND SAVE TO AUTO-RELOAD"),
        });
    }

    /// Activates the overlay for a recovered Clever `--trap=return` trap.
    pub fn set_runtime_trap(&mut self, code: u32, detail: impl Into<String>) {
        self.active = Some(ActiveErrorOverlay {
            kind: ErrorOverlayKind::RuntimeTrap { code },
            title: format!("RUNTIME TRAP (STATUS {code})"),
            message: detail.into(),
            hint: String::from("STATE RESTORED - SAVE FIX TO RECOVER"),
        });
    }

    /// Activates the overlay for a generic host / dynamic reload error.
    pub fn set_host_error(&mut self, title: impl Into<String>, message: impl Into<String>) {
        self.active = Some(ActiveErrorOverlay {
            kind: ErrorOverlayKind::HostError,
            title: title.into(),
            message: message.into(),
            hint: String::from("CHECK TERMINAL LOGS FOR FULL DETAILS"),
        });
    }

    /// Updates overlay state from a [`HotReloadEvent`]: activates on `CompileFailed` and
    /// auto-clears on `Compiled`.
    pub fn on_hot_reload_event(&mut self, event: &HotReloadEvent) {
        match event {
            HotReloadEvent::Compiled { .. } => self.clear(),
            HotReloadEvent::CompileFailed { generation, error } => {
                self.set_compile_error(*generation, error.clone());
            }
        }
    }

    /// Clears any active error overlay.
    pub fn clear(&mut self) {
        self.active = None;
    }
}

/// Composes the development Error Overlay directly onto `scene` when `state.is_active()`.
///
/// Returns `true` if overlay primitives were appended, or `false` if inactive or zero-sized.
pub fn compose_error_overlay(
    scene: &mut SceneData,
    width: u32,
    height: u32,
    scale: f32,
    state: &ErrorOverlayState,
) -> bool {
    let Some(active) = state.active() else {
        return false;
    };
    if width == 0 || height == 0 {
        return false;
    }

    let clip_index = scene.clips.len() as u32;
    let start_order = next_scene_order(scene);
    clever_ffi::compose_error_overlay(
        scene,
        width,
        height,
        scale,
        clip_index,
        start_order,
        &active.title,
        &active.message,
        &active.hint,
    )
}

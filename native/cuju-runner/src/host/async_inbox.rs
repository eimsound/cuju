//! Hot-reload event handling and async inbox delegation for push-driven [`HostCore`].

use std::path::Path;

use cuju_abi::AbiError;
use cuju_platform::{RenderMode, Renderer};

use crate::host::HostCore;
use crate::host::window::HostWindow;
use crate::hot_reload::HotReloadEvent;

impl<W: HostWindow, R: Renderer> HostCore<W, R> {
    pub(super) fn apply_hot_reload(&mut self, shared_library_path: &Path) -> Result<(), AbiError> {
        self.app.reload_dynamic(shared_library_path)?;
        self.engine.error_overlay_mut().clear();
        self.engine.invalidate_for_full_rebuild();
        self.high_flags_accepted = false;
        self.legacy_render_mode_only = false;
        self.engine.request_frame_if_alive();
        Ok(())
    }

    pub(super) fn handle_hot_reload_event(&mut self, event: HotReloadEvent) {
        match event {
            HotReloadEvent::Compiled {
                generation,
                shared_library_path,
            } => match self.apply_hot_reload(&shared_library_path) {
                Ok(()) => {
                    eprintln!(
                        "cuju-runner: hot-reloaded generation {generation} ({})",
                        shared_library_path.display()
                    );
                }
                Err(error) => {
                    let message =
                        format!("hot-reload load failed for generation {generation}: {error}");
                    eprintln!("cuju-runner: {message}");
                    self.engine
                        .error_overlay_mut()
                        .set_host_error(format!("RELOAD FAILED (GEN {generation})"), message);
                    self.engine.arm_force_full_damage();
                    if self.engine.base_render_mode() == RenderMode::GpuScene {
                        let _ = self.engine.render_overlay_frame();
                    }
                    self.engine.request_frame_if_alive();
                }
            },
            HotReloadEvent::CompileFailed { generation, error } => {
                eprintln!(
                    "cuju-runner: hot-reload compile failed (generation {generation}); keeping previous library:\n{error}"
                );
                self.engine
                    .error_overlay_mut()
                    .set_compile_error(generation, error);
                self.engine.arm_force_full_damage();
                if self.engine.base_render_mode() == RenderMode::GpuScene {
                    let _ = self.engine.render_overlay_frame();
                }
                self.engine.request_frame_if_alive();
            }
        }
    }

    pub(super) fn drain_async_messages(&mut self) {
        for message in self.engine.take_async_messages() {
            if let Some(hot_reload_event) = self.engine.handle_async_message(message) {
                self.handle_hot_reload_event(hot_reload_event);
            }
        }
    }
}

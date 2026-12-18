//! Window event folding, async inbox processing, appearance/font syncing, and CSD hit testing.

use cuju_platform::{FrameHit, InputEvent, Renderer, SurfaceSize, SystemAppearance, WindowEvent};

use crate::host::engine::{HostAsyncMessage, HostEngine};
use crate::host::window::HostWindow;
use crate::host::{
    DeferredPlatformOp, apply_desktop_fonts_to, hit_test_csd_frame, push_coalesced_input_event,
    upload_decoded_image_to, with_forced_dark,
};
use crate::hot_reload::HotReloadEvent;
use crate::overlay::PerfHudState;

impl<W: HostWindow, R: Renderer> HostEngine<W, R> {
    /// Routes a [`WindowEvent`] through shared host state transitions and input coalescing.
    ///
    /// Returns `Some(timestamp_milliseconds)` when `event` is [`WindowEvent::Frame`] (and quit has
    /// not been requested), allowing push-driven hosts to step immediately and pull-driven hosts to
    /// latch the ready timestamp.
    pub fn handle_window_event(&mut self, event: WindowEvent) -> Option<u64> {
        if self.quit_requested {
            return None;
        }

        match &event {
            WindowEvent::Frame {
                timestamp_milliseconds,
            } => {
                return Some(*timestamp_milliseconds);
            }
            WindowEvent::Resize {
                width_pixels,
                height_pixels,
                scale,
            } => {
                let new_size = SurfaceSize {
                    width: *width_pixels,
                    height: *height_pixels,
                };
                self.surface_size = new_size;
                if scale.is_finite() && *scale > 0.0 {
                    self.scale_factor = *scale;
                }
                self.invalidate_for_full_rebuild();
                if new_size.width > 0 && new_size.height > 0 {
                    self.consecutive_surface_lost = 0;
                    // Defer swapchain resize until `render_scene` so multiple configure events
                    // arriving before the next frame only trigger a single resize.
                    self.pending_renderer_resize = true;
                }
            }
            WindowEvent::KeyDown {
                key_code,
                modifiers,
                repeat,
            } => {
                if !*repeat
                    && PerfHudState::is_toggle_shortcut(
                        *key_code,
                        *modifiers,
                        self.services.shortcut_platform(),
                    )
                {
                    self.performance_hud.toggle();
                    self.invalidate_for_overlay_change();
                    self.request_frame_if_alive();
                    return None;
                }
            }
            WindowEvent::Focus { focused } => {
                self.services.set_window_focused(*focused);
            }
            WindowEvent::Appearance(appearance) => {
                self.apply_appearance(*appearance);
                return None;
            }
            WindowEvent::RendererReset => {
                // Synchronously drop the active swapchain/renderer when a lazy factory is present.
                // This upholds Android's `ANativeWindow` surface destruction safety contract
                // (dropping `VulkanRenderer` before `surfaceDestroyed` releases `ANativeWindow*`)
                // and lets D3D11/Metal/Vulkan recreate cleanly on the next live surface frame.
                if self.renderer_factory.is_some() {
                    self.glyph_atlas.invalidate_textures();
                    self.image_textures.clear();
                    self.renderer = None;
                }
                self.invalidate_for_full_rebuild();
                self.request_frame_if_alive();
                return None;
            }
            WindowEvent::Closed => {
                self.request_quit();
                return None;
            }
            WindowEvent::StateChanged(state) => {
                self.window_state = *state;
                return None;
            }
            WindowEvent::MaterialSupportChanged(_) => {
                return None;
            }
            _ => {}
        }

        if let Some(input_event) = event.to_input_event() {
            push_coalesced_input_event(&mut self.pending_inputs, input_event);
            self.request_frame_if_alive();
        }
        None
    }

    /// Drains any buffered re-entrant window events queued while the host was borrowed.
    pub fn take_reentrant_events(&self) -> Vec<(u64, WindowEvent)> {
        let Ok(mut queue) = self.reentrant_events.lock() else {
            return Vec::new();
        };
        if queue.is_empty() {
            return Vec::new();
        }
        queue.drain(..).collect()
    }

    /// Drains all currently queued [`HostAsyncMessage`]s from the background inbox.
    pub fn take_async_messages(&self) -> Vec<HostAsyncMessage> {
        let Ok(mut queue) = self.async_inbox.lock() else {
            return Vec::new();
        };
        if queue.is_empty() {
            return Vec::new();
        }
        queue.drain(..).collect()
    }

    /// Processes a single [`HostAsyncMessage`], returning `Some(HotReloadEvent)` for callers that
    /// manage dynamic library hot-reloading.
    pub fn handle_async_message(&mut self, message: HostAsyncMessage) -> Option<HotReloadEvent> {
        match message {
            HostAsyncMessage::AppearanceChanged(appearance) => {
                self.apply_appearance(appearance);
                None
            }
            HostAsyncMessage::DesktopFontsChanged => {
                if self.apply_desktop_fonts() {
                    self.invalidate_for_full_rebuild();
                    self.request_frame_if_alive();
                }
                None
            }
            HostAsyncMessage::FileDialogResult(event) => {
                self.pending_inputs.push(event);
                self.request_frame_if_alive();
                None
            }
            HostAsyncMessage::ImageDecoded { request_id, result } => {
                let event = match result {
                    Ok(image) => upload_decoded_image_to(
                        self.renderer.as_mut(),
                        &mut self.image_textures,
                        request_id,
                        image,
                        self.log_prefix,
                    ),
                    Err(error) => {
                        eprintln!(
                            "{}: image decode {request_id} failed: {error}",
                            self.log_prefix
                        );
                        InputEvent::ImageDecoded {
                            request_id,
                            bitmap_id: 0,
                            width: 0,
                            height: 0,
                            ok: false,
                        }
                    }
                };
                self.pending_inputs.push(event);
                self.request_frame_if_alive();
                None
            }
            HostAsyncMessage::HotReload(event) => Some(event),
            HostAsyncMessage::PopupClosed(popup_id) => {
                if let Some(popup) = self.popups.remove(&popup_id) {
                    self.popups_to_close.push(popup);
                }
                None
            }
            HostAsyncMessage::AutoQuit => {
                self.quit_requested = true;
                self.deferred_platform_operations
                    .push_back(DeferredPlatformOp::Quit);
                None
            }
        }
    }

    /// Drains and handles all queued async messages (ignoring any `HotReload` messages).
    pub fn drain_async_messages(&mut self) {
        for message in self.take_async_messages() {
            let _ = self.handle_async_message(message);
        }
    }

    /// Applies an updated system appearance (respecting `forced_dark` if set) to the window and
    /// enqueues the corresponding [`InputEvent::Appearance`].
    pub fn apply_appearance(&mut self, appearance: SystemAppearance) {
        let appearance = with_forced_dark(appearance, self.forced_dark);
        self.current_appearance = appearance;
        self.force_full_rebuild_next_frame = true;
        self.last_rendered_fingerprint = None;
        if let Some(window) = self.window.as_mut() {
            window.set_appearance(appearance.dark);
        }
        self.pending_inputs.push(InputEvent::Appearance {
            dark: appearance.dark,
            high_contrast: appearance.high_contrast,
            reduced_motion: appearance.reduced_motion,
            accent_rgba8: appearance.accent_rgba8,
        });
        self.request_frame_if_alive();
    }

    /// Applies the desktop's current system font families to the glyph atlas; returns whether
    /// they changed.
    pub fn apply_desktop_fonts(&mut self) -> bool {
        apply_desktop_fonts_to(&self.services, &mut self.glyph_atlas)
    }

    /// Performs CSD resize-edge/corner hit testing when custom title bar is active and resizable.
    pub fn hit_test_frame(&self, x: f32, y: f32) -> FrameHit {
        hit_test_csd_frame(
            self.title_bar,
            self.resizable,
            self.window_state,
            self.surface_size,
            self.scale_factor,
            x,
            y,
        )
    }
}

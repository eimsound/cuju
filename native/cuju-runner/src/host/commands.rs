//! `PlatformCmd` execution, including popup and child-window requests.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use cuju_platform::{
    CursorShape, DecodedImage, GlyphAtlas, InputEvent, POPUP_FLAG_LIGHT_DISMISS, POPUP_FLAG_OPAQUE,
    POPUP_PLACEMENT_ADJUSTMENTS_MASK, POPUP_PLACEMENT_ADJUSTMENTS_SHIFT,
    POPUP_PLACEMENT_ALIGN_MASK, POPUP_PLACEMENT_ALIGN_SHIFT, POPUP_PLACEMENT_SIDE_MASK,
    PlatformCmd, PlatformError, PlatformPopup, PlatformWaker, PopupAdjustments, PopupAlignment,
    PopupRequest, PopupSide, Renderer, TextInputRect, WindowActionKind, WindowEvent, WindowEvents,
    WindowMaterial,
};

use crate::host::window::HostWindow;
use crate::host::{DeferredPlatformOp, release_image_from};
use crate::services_bridge::{ImageDecodeRequest, ServicesBridge};

/// `WindowEvents` adapter that forwards popup close events through a caller-provided callback.
pub struct PopupCloseBridge<F> {
    pub popup_id: u64,
    pub on_close: F,
    pub waker: Arc<dyn PlatformWaker>,
}

impl<F: Fn(u64)> WindowEvents for PopupCloseBridge<F> {
    fn on_event(&mut self, _window_id: u64, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested | WindowEvent::Closed) {
            (self.on_close)(self.popup_id);
            let _ = self.waker.wake();
        }
    }
}

/// Borrowed host state mutated by [`execute_platform_cmds_shared`].
pub struct PlatformCmdState<'a, W: HostWindow, R: Renderer> {
    pub window: &'a mut Option<W>,
    pub renderer: &'a mut Option<R>,
    pub popups: &'a mut HashMap<u64, Box<dyn PlatformPopup>>,
    pub popups_to_close: &'a mut Vec<Box<dyn PlatformPopup>>,
    pub services: &'a ServicesBridge,
    pub glyph_atlas: &'a mut GlyphAtlas,
    pub image_textures: &'a mut HashSet<u32>,
    pub waker: &'a Arc<dyn PlatformWaker>,
    pub deferred_platform_operations: &'a mut VecDeque<DeferredPlatformOp>,
    pub pending_inputs: &'a mut Vec<InputEvent>,
    pub last_title: &'a mut String,
    pub force_full_damage_next_frame: &'a mut bool,
    pub force_full_rebuild_next_frame: &'a mut bool,
    pub quit_requested: &'a mut bool,
    pub log_prefix: &'static str,
}

impl<W: HostWindow, R: Renderer> PlatformCmdState<'_, W, R> {
    fn request_frame_if_alive(&mut self) {
        if !*self.quit_requested
            && let Some(window) = self.window.as_mut()
        {
            window.request_frame();
        }
    }
}

/// Executes a batch of [`PlatformCmd`]s against `state`, forwarding asynchronous popup-close,
/// file-dialog, and image-decode completions to the caller's callbacks.
pub fn execute_platform_cmds_shared<W, R, FPopup, FDialog, FImg>(
    state: &mut PlatformCmdState<'_, W, R>,
    commands: Vec<PlatformCmd>,
    on_popup_closed: FPopup,
    on_file_dialog: FDialog,
    on_image_decoded: FImg,
) where
    W: HostWindow,
    R: Renderer,
    FPopup: Fn(u64) + Clone + 'static,
    FDialog: Fn(InputEvent) + Clone + Send + 'static,
    FImg: Fn(u32, Result<DecodedImage, PlatformError>) + Clone + Send + 'static,
{
    for command in commands {
        match command {
            PlatformCmd::SetCursor { shape } => {
                let cursor = CursorShape::from_u32(shape).unwrap_or_default();
                if let Some(window) = state.window.as_mut() {
                    window.set_cursor(cursor);
                }
            }
            PlatformCmd::SetTitle { title } => {
                state.last_title.clone_from(&title);
                if let Some(window) = state.window.as_mut() {
                    window.set_title(&title);
                }
            }
            PlatformCmd::SetClipboard { text } => {
                state
                    .deferred_platform_operations
                    .push_back(DeferredPlatformOp::SetClipboard(text));
                let _ = state.waker.wake();
            }
            PlatformCmd::RequestClipboard => {
                state
                    .deferred_platform_operations
                    .push_back(DeferredPlatformOp::RequestClipboard);
                let _ = state.waker.wake();
            }
            PlatformCmd::SetImeEnabled {
                enabled,
                x,
                y,
                width,
                height,
            } => {
                if let Some(window) = state.window.as_mut() {
                    window.set_ime_state(TextInputRect {
                        enabled,
                        x,
                        y,
                        width,
                        height,
                    });
                }
            }
            PlatformCmd::OpenPopup {
                popup_id,
                anchor,
                width,
                height,
                placement,
            } => {
                let request = decode_popup_request(anchor, width, height, placement);
                if let Some(existing) = state.popups.get_mut(&popup_id) {
                    if let Err(error) = existing.reposition(&request) {
                        eprintln!(
                            "{}: popup {popup_id} reposition failed: {error}",
                            state.log_prefix
                        );
                    }
                } else if let Some(window) = state.window.as_mut() {
                    let popup_events = Box::new(PopupCloseBridge {
                        popup_id,
                        on_close: on_popup_closed.clone(),
                        waker: Arc::clone(state.waker),
                    });
                    match window.create_popup(popup_id, &request, popup_events) {
                        Ok(popup) => {
                            state.popups.insert(popup_id, popup);
                        }
                        Err(error) => {
                            eprintln!(
                                "{}: create_popup({popup_id}) failed: {error}",
                                state.log_prefix
                            );
                        }
                    }
                }
            }
            PlatformCmd::ClosePopup { popup_id } => {
                if let Some(popup) = state.popups.remove(&popup_id) {
                    state.popups_to_close.push(popup);
                    let _ = state.waker.wake();
                }
            }
            PlatformCmd::WindowAction { action, edge_flags } => {
                if let Some(kind) = WindowActionKind::from_u32(action) {
                    if let Some(window) = state.window.as_mut() {
                        window.perform_window_action(kind, edge_flags);
                    }
                    if kind == WindowActionKind::Close {
                        *state.quit_requested = true;
                        state
                            .deferred_platform_operations
                            .push_back(DeferredPlatformOp::Quit);
                        let _ = state.waker.wake();
                    }
                }
            }
            PlatformCmd::OpenFileDialog {
                request_id,
                mode,
                title,
            } => {
                let waker = Arc::clone(state.waker);
                let callback = on_file_dialog.clone();
                if let Err(error) = state
                    .services
                    .open_file_dialog(request_id, mode, title, waker, callback)
                {
                    eprintln!(
                        "{}: OpenFileDialog({request_id}) failed: {error}",
                        state.log_prefix
                    );
                    state.pending_inputs.push(InputEvent::FileDialogResult {
                        request_id,
                        accepted: false,
                        path: String::new(),
                    });
                    state.request_frame_if_alive();
                }
            }
            PlatformCmd::RequestImageDecode {
                request_id,
                kind,
                width_pixels,
                height_pixels,
                data,
            } => {
                let waker = Arc::clone(state.waker);
                let callback = on_image_decoded.clone();
                if let Err(error) = state.services.decode_image_async(
                    ImageDecodeRequest {
                        request_id,
                        kind,
                        width_pixels,
                        height_pixels,
                        data,
                    },
                    waker,
                    callback,
                ) {
                    eprintln!(
                        "{}: RequestImageDecode({request_id}) failed: {error}",
                        state.log_prefix
                    );
                    state.pending_inputs.push(InputEvent::ImageDecoded {
                        request_id,
                        bitmap_id: 0,
                        width: 0,
                        height: 0,
                        ok: false,
                    });
                    state.request_frame_if_alive();
                }
            }
            PlatformCmd::SetWindowMaterial {
                material,
                blur_radius,
            } => {
                let window_material = WindowMaterial::from_u32(material).unwrap_or_default();
                if let Some(window) = state.window.as_mut() {
                    window.set_window_material(window_material, blur_radius);
                }
            }
            PlatformCmd::SetFontConfig {
                family,
                monospace_family,
            } => {
                if state
                    .glyph_atlas
                    .set_font_config(&family, &monospace_family)
                {
                    *state.force_full_damage_next_frame = true;
                    *state.force_full_rebuild_next_frame = true;
                    state.request_frame_if_alive();
                }
            }
            PlatformCmd::ReleaseBitmap { bitmap_id } => release_image_from(
                state.renderer.as_mut(),
                state.image_textures,
                bitmap_id,
                state.log_prefix,
            ),
        }
    }
}

/// Decodes `PlatformCmd::OpenPopup`'s packed `placement` bitfield into a [`PopupRequest`].
pub fn decode_popup_request(
    anchor: [f32; 4],
    width: f32,
    height: f32,
    placement: u32,
) -> PopupRequest {
    let side =
        PopupSide::from_u32(placement & POPUP_PLACEMENT_SIDE_MASK).unwrap_or(PopupSide::Right);
    let alignment = PopupAlignment::from_u32(
        (placement >> POPUP_PLACEMENT_ALIGN_SHIFT) & POPUP_PLACEMENT_ALIGN_MASK,
    )
    .unwrap_or(PopupAlignment::Trailing);
    let light_dismiss = (placement & POPUP_FLAG_LIGHT_DISMISS) != 0;
    let opaque = (placement & POPUP_FLAG_OPAQUE) != 0;
    let adjustment_bits =
        ((placement >> POPUP_PLACEMENT_ADJUSTMENTS_SHIFT) & POPUP_PLACEMENT_ADJUSTMENTS_MASK) as u8;
    let adjustments = if adjustment_bits == 0 {
        PopupAdjustments::ALL
    } else {
        PopupAdjustments::from_bits_truncate(adjustment_bits)
    };
    let safe_anchor = [
        if anchor[0].is_finite() {
            anchor[0]
        } else {
            0.0
        },
        if anchor[1].is_finite() {
            anchor[1]
        } else {
            0.0
        },
        if anchor[2].is_finite() {
            anchor[2].max(0.0)
        } else {
            0.0
        },
        if anchor[3].is_finite() {
            anchor[3].max(0.0)
        } else {
            0.0
        },
    ];
    let safe_width = if width.is_finite() {
        width.max(1.0)
    } else {
        1.0
    };
    let safe_height = if height.is_finite() {
        height.max(1.0)
    } else {
        1.0
    };
    PopupRequest {
        anchor: safe_anchor,
        size: [safe_width, safe_height],
        side,
        alignment,
        gap: 0.0,
        offset: [0.0, 0.0],
        margin: 0.0,
        adjustments,
        opaque,
        light_dismiss,
    }
}

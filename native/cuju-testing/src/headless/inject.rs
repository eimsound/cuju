//! `HeadlessPlatform` synthetic input and window event injection.

use std::rc::Rc;

use cuju_platform::{KeyModifiers, PlatformError, PointerButton, SystemAppearance, WindowEvent};

use crate::headless::platform::HeadlessPlatform;
use crate::headless::registry::{inject_event_into_entry, WindowEntry};

impl HeadlessPlatform {
    /// Updates the platform system appearance and broadcasts [`WindowEvent::Appearance`] to all
    /// open windows and popups.
    pub fn inject_appearance_change(&mut self, appearance: SystemAppearance) {
        let targets: Vec<Rc<WindowEntry>> = {
            let mut shared = self.shared.borrow_mut();
            shared.appearance = appearance;
            shared
                .window_order
                .iter()
                .filter_map(|id| shared.windows.get(id))
                .filter(|window| !window.record.borrow().closed)
                .cloned()
                .collect()
        };
        for entry in targets {
            if entry.record.borrow().closed {
                continue;
            }
            entry.deliver(WindowEvent::Appearance(appearance));
        }
    }

    /// Delivers an arbitrary [`WindowEvent`] to `window_id`, updating mirrored window state
    /// (`Resize`, `Focus`, `Closed`) when appropriate.
    pub fn inject_event(&mut self, window_id: u64, event: WindowEvent) -> Result<(), PlatformError> {
        let entry = self
            .shared
            .borrow()
            .windows
            .get(&window_id)
            .cloned()
            .ok_or_else(|| {
                PlatformError::InvalidArgument(format!("unknown window_id {window_id}"))
            })?;
        inject_event_into_entry(&entry, event);
        Ok(())
    }

    /// Injects a pointer move event into `window_id`.
    pub fn inject_pointer_move(
        &mut self,
        window_id: u64,
        x: f32,
        y: f32,
        modifiers: KeyModifiers,
    ) -> Result<(), PlatformError> {
        self.inject_event(window_id, WindowEvent::PointerMove { x, y, modifiers })
    }

    /// Injects a pointer button press into `window_id`.
    pub fn inject_pointer_down(
        &mut self,
        window_id: u64,
        x: f32,
        y: f32,
        button: PointerButton,
        click_count: u32,
        modifiers: KeyModifiers,
    ) -> Result<(), PlatformError> {
        self.inject_event(
            window_id,
            WindowEvent::PointerDown {
                x,
                y,
                button,
                click_count,
                modifiers,
            },
        )
    }

    /// Injects a pointer button release into `window_id`.
    pub fn inject_pointer_up(
        &mut self,
        window_id: u64,
        x: f32,
        y: f32,
        button: PointerButton,
        modifiers: KeyModifiers,
    ) -> Result<(), PlatformError> {
        self.inject_event(
            window_id,
            WindowEvent::PointerUp {
                x,
                y,
                button,
                modifiers,
            },
        )
    }

    /// Injects a full click (`PointerMove` -> `PointerDown` -> `PointerUp`) at `(x, y)`.
    pub fn inject_click(
        &mut self,
        window_id: u64,
        x: f32,
        y: f32,
        button: PointerButton,
        modifiers: KeyModifiers,
    ) -> Result<(), PlatformError> {
        self.inject_pointer_move(window_id, x, y, modifiers)?;
        self.inject_pointer_down(window_id, x, y, button, 1, modifiers)?;
        self.inject_pointer_up(window_id, x, y, button, modifiers)
    }

    /// Injects a drag gesture (`PointerMove` -> `PointerDown` -> `steps` moves -> `PointerUp`).
    pub fn inject_drag(
        &mut self,
        window_id: u64,
        from: (f32, f32),
        to: (f32, f32),
        steps: u32,
        button: PointerButton,
        modifiers: KeyModifiers,
    ) -> Result<(), PlatformError> {
        let steps = steps.max(1);
        self.inject_pointer_move(window_id, from.0, from.1, modifiers)?;
        self.inject_pointer_down(window_id, from.0, from.1, button, 1, modifiers)?;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let x = from.0 + (to.0 - from.0) * t;
            let y = from.1 + (to.1 - from.1) * t;
            self.inject_pointer_move(window_id, x, y, modifiers)?;
        }
        self.inject_pointer_up(window_id, to.0, to.1, button, modifiers)
    }

    /// Injects a scroll event into `window_id`.
    pub fn inject_scroll(
        &mut self,
        window_id: u64,
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        modifiers: KeyModifiers,
    ) -> Result<(), PlatformError> {
        self.inject_event(
            window_id,
            WindowEvent::Scroll {
                x,
                y,
                dx,
                dy,
                modifiers,
            },
        )
    }

    /// Injects a key press into `window_id`.
    pub fn inject_key_down(
        &mut self,
        window_id: u64,
        key_code: u32,
        modifiers: KeyModifiers,
        repeat: bool,
    ) -> Result<(), PlatformError> {
        self.inject_event(
            window_id,
            WindowEvent::KeyDown {
                key_code,
                modifiers,
                repeat,
            },
        )
    }

    /// Injects a key release into `window_id`.
    pub fn inject_key_up(
        &mut self,
        window_id: u64,
        key_code: u32,
        modifiers: KeyModifiers,
    ) -> Result<(), PlatformError> {
        self.inject_event(
            window_id,
            WindowEvent::KeyUp {
                key_code,
                modifiers,
            },
        )
    }

    /// Injects committed UTF-8 text input into `window_id`.
    pub fn inject_text_input(
        &mut self,
        window_id: u64,
        text: impl Into<String>,
    ) -> Result<(), PlatformError> {
        self.inject_event(window_id, WindowEvent::TextInput { text: text.into() })
    }

    /// Injects an IME preedit composition update into `window_id`.
    pub fn inject_ime_preedit(
        &mut self,
        window_id: u64,
        cursor_start: u32,
        cursor_end: u32,
        text: impl Into<String>,
    ) -> Result<(), PlatformError> {
        self.inject_event(
            window_id,
            WindowEvent::ImePreedit {
                cursor_start,
                cursor_end,
                text: text.into(),
            },
        )
    }

    /// Injects a resize (and optional scale change) into `window_id`.
    pub fn inject_resize(
        &mut self,
        window_id: u64,
        width_pixels: u32,
        height_pixels: u32,
        scale: f32,
    ) -> Result<(), PlatformError> {
        self.inject_event(
            window_id,
            WindowEvent::Resize {
                width_pixels,
                height_pixels,
                scale,
            },
        )
    }

    /// Changes `window_id`'s scale factor while preserving logical size and emits `WindowEvent::Resize`.
    pub fn inject_scale_change(
        &mut self,
        window_id: u64,
        new_scale: f32,
    ) -> Result<(), PlatformError> {
        let (width_pixels, height_pixels) = {
            let shared = self.shared.borrow();
            let entry = shared.windows.get(&window_id).ok_or_else(|| {
                PlatformError::InvalidArgument(format!("unknown window_id {window_id}"))
            })?;
            let record = entry.record.borrow();
            let old_scale = record.scale_factor.max(0.01);
            let logical_width = record.surface_size.width as f32 / old_scale;
            let logical_height = record.surface_size.height as f32 / old_scale;
            (
                (logical_width * new_scale).round().max(1.0) as u32,
                (logical_height * new_scale).round().max(1.0) as u32,
            )
        };
        self.inject_resize(window_id, width_pixels, height_pixels, new_scale)
    }

    /// Injects a keyboard focus change into `window_id`.
    pub fn inject_focus(&mut self, window_id: u64, focused: bool) -> Result<(), PlatformError> {
        self.inject_event(window_id, WindowEvent::Focus { focused })
    }

    /// Injects a close request into `window_id`.
    pub fn inject_close_requested(&mut self, window_id: u64) -> Result<(), PlatformError> {
        self.inject_event(window_id, WindowEvent::CloseRequested)
    }
}

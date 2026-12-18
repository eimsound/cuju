//! Driving the app: frames, pointer, keyboard, scroll, resize, and theme.

use cuju_platform::{InputEvent, PointerButton};

use crate::ui_dsl::error::TestDslError;
use crate::ui_dsl::harness::{sanitize_scale, UiTestHarness};
use crate::ui_dsl::node::{FrameSummary, NodeHandle};

impl UiTestHarness {
    /// Steps one idle frame with empty input, updating A11y, PaintSink, and SoftwareRenderer pixels.
    pub fn pump_frame(&mut self) -> Result<FrameSummary, TestDslError> {
        self.send_events(&[])
    }

    /// Sends a custom batch of [`InputEvent`]s and advances one frame.
    pub fn send_events(&mut self, events: &[InputEvent]) -> Result<FrameSummary, TestDslError> {
        self.step_internal(events)
    }

    /// Clicks logical point `(x, y)` using primary mouse button (`PointerMove` -> `PointerDown` -> `PointerUp`).
    pub fn click_point(&mut self, x: f32, y: f32) -> Result<FrameSummary, TestDslError> {
        let button = PointerButton::Primary as u32;
        self.step_internal(&[
            InputEvent::PointerMove {
                x,
                y,
                modifiers: 0,
            },
            InputEvent::PointerDown {
                x,
                y,
                button,
                click_count: 1,
                modifiers: 0,
            },
            InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers: 0,
            },
        ])
    }

    /// Clicks the center of `target`.
    pub fn click(&mut self, target: &NodeHandle) -> Result<FrameSummary, TestDslError> {
        let (x, y) = target.center();
        self.click_point(x, y)
    }

    /// Finds a node matching `text` and clicks its center.
    pub fn click_by_text(&mut self, text: &str) -> Result<FrameSummary, TestDslError> {
        let target = self.find_by_text(text)?;
        self.click(&target)
    }

    /// Finds a node with exact `test_id` and clicks its center.
    pub fn click_by_test_id(&mut self, test_id: &str) -> Result<FrameSummary, TestDslError> {
        let target = self.find_by_test_id(test_id)?;
        self.click(&target)
    }

    /// Moves the pointer to the center of `target` and steps one frame.
    pub fn hover(&mut self, target: &NodeHandle) -> Result<FrameSummary, TestDslError> {
        let (x, y) = target.center();
        self.step_internal(&[InputEvent::PointerMove {
            x,
            y,
            modifiers: 0,
        }])
    }

    /// Emits a [`InputEvent::TextInput`] event with `text` and steps one frame.
    pub fn type_text(&mut self, text: &str) -> Result<FrameSummary, TestDslError> {
        self.step_internal(&[InputEvent::TextInput {
            text: text.to_owned(),
        }])
    }

    /// Emits [`InputEvent::KeyDown`] + [`InputEvent::KeyUp`] for `(key_code, modifiers)` and steps one frame.
    pub fn press_key(
        &mut self,
        key_code: u32,
        modifiers: u32,
    ) -> Result<FrameSummary, TestDslError> {
        self.step_internal(&[
            InputEvent::KeyDown {
                key_code,
                modifiers,
                repeat: false,
            },
            InputEvent::KeyUp {
                key_code,
                modifiers,
            },
        ])
    }

    /// Emits [`InputEvent::Scroll`] centered on `target` with delta `(dx, dy)` and steps one frame.
    pub fn scroll(
        &mut self,
        target: &NodeHandle,
        dx: f32,
        dy: f32,
    ) -> Result<FrameSummary, TestDslError> {
        let (x, y) = target.center();
        self.step_internal(&[InputEvent::Scroll {
            x,
            y,
            dx,
            dy,
            modifiers: 0,
        }])
    }

    /// Resizes the viewport to physical `(width, height)` at `scale` and steps one boundary frame.
    pub fn resize(
        &mut self,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<FrameSummary, TestDslError> {
        let safe_scale = sanitize_scale(scale);
        self.step_internal(&[InputEvent::Resize {
            width_pixels: width,
            height_pixels: height,
            scale: safe_scale,
        }])
    }

    /// Switches dark mode via [`InputEvent::Appearance`] and steps one boundary frame.
    pub fn set_dark_mode(&mut self, dark: bool) -> Result<FrameSummary, TestDslError> {
        self.force_full_rebuild_next = true;
        self.step_internal(&[InputEvent::Appearance {
            dark,
            high_contrast: false,
            reduced_motion: false,
            accent_rgba8: 0,
        }])
    }
}

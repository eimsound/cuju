//! Assertions: visibility, title, snapshots, and state roundtrip.

use crate::imaging::compare_images;
use crate::ui_dsl::a11y::A11yTreeState;
use crate::ui_dsl::error::TestDslError;
use crate::ui_dsl::harness::{ReplayOp, UiTestHarness, MAX_REPLAY_HISTORY};
use crate::ui_dsl::node::NodeHandle;

impl UiTestHarness {
    /// Asserts that `expected` text is visible somewhere in the live A11y or PaintSink tree.
    pub fn assert_text_visible(&self, expected: &str) -> Result<(), TestDslError> {
        self.find_by_text_contains(expected).map(|_| ()).map_err(|_| {
            TestDslError::AssertionFailed {
                message: format!("expected text {expected:?} to be visible in UI tree"),
            }
        })
    }

    /// Asserts that a live node with exact `test_id` exists and returns its [`NodeHandle`].
    pub fn assert_test_id_exists(&self, test_id: &str) -> Result<NodeHandle, TestDslError> {
        self.find_by_test_id(test_id)
    }

    /// Asserts that the latest window title equals `expected`.
    pub fn assert_window_title(&self, expected: &str) -> Result<(), TestDslError> {
        if self.window_title == expected {
            Ok(())
        } else {
            Err(TestDslError::WindowTitleMismatch {
                expected: expected.to_owned(),
                actual: self.window_title.clone(),
            })
        }
    }

    /// Returns the premultiplied RGBA8 framebuffer rendered by [`SoftwareRenderer`] on the last frame.
    ///
    /// [`SoftwareRenderer`]: crate::SoftwareRenderer
    pub fn capture_rgba(&self) -> &[u8] {
        &self.framebuffer
    }

    /// Compares the latest RGBA8 framebuffer against `expected_rgba` within per-channel `tolerance`.
    pub fn assert_snapshot_matches(
        &self,
        expected_rgba: &[u8],
        tolerance: u8,
    ) -> Result<(), TestDslError> {
        let expected_length = checked_rgba_len(self.surface_size.width, self.surface_size.height)?;
        if expected_rgba.len() != expected_length {
            return Err(TestDslError::AssertionFailed {
                message: format!(
                    "expected snapshot buffer length {expected_length} for {}x{} RGBA8, got {}",
                    self.surface_size.width,
                    self.surface_size.height,
                    expected_rgba.len()
                ),
            });
        }
        let report = compare_images(
            expected_rgba,
            &self.framebuffer,
            self.surface_size.width,
            self.surface_size.height,
            tolerance,
        );
        if report.is_match() {
            Ok(())
        } else {
            Err(TestDslError::SnapshotMismatch { report })
        }
    }

    /// Exercises `save_state` -> `load_state` -> `pump_frame` across the primary app (and shadow
    /// PaintSink / naive apps), verifying clean restoration with zero traps or regressions.
    pub fn assert_state_roundtrip(&mut self) -> Result<(), TestDslError> {
        let previous_title = self.window_title.clone();
        let saved =
            self.application
                .save_state()
                .map_err(|error| TestDslError::StateRoundtripFailed {
                    reason: format!("save_state failed: {error}"),
                })?;
        if saved.is_empty() {
            return Err(TestDslError::StateRoundtripFailed {
                reason: String::from("save_state returned an empty snapshot"),
            });
        }

        self.application
            .load_state(&saved)
            .map_err(|error| TestDslError::StateRoundtripFailed {
                reason: format!("load_state failed on primary app: {error}"),
            })?;
        self.paint_application
            .load_state(&saved)
            .map_err(|error| TestDslError::StateRoundtripFailed {
                reason: format!("load_state failed on PaintSink shadow app: {error}"),
            })?;
        if let Some(naive) = self.naive_application.as_mut() {
            naive
                .load_state(&saved)
                .map_err(|error| TestDslError::StateRoundtripFailed {
                    reason: format!("load_state failed on naive shadow app: {error}"),
                })?;
            self.naive_force_full_rebuild = true;
        } else if !self.replay_overflowed {
            if self.replay_history.len() < MAX_REPLAY_HISTORY {
                self.replay_history.push(ReplayOp::StateRoundtrip);
            } else {
                self.replay_overflowed = true;
                self.replay_history.clear();
            }
        }

        self.a11y_tree = A11yTreeState::default();
        self.force_full_rebuild_next = true;
        self.pump_frame()
            .map_err(|error| TestDslError::StateRoundtripFailed {
                reason: format!("post-load_state pump_frame failed: {error}"),
            })?;

        if !previous_title.is_empty() && self.window_title != previous_title {
            return Err(TestDslError::StateRoundtripFailed {
                reason: format!(
                    "window title changed across state roundtrip: expected {:?}, got {:?}",
                    previous_title, self.window_title
                ),
            });
        }

        Ok(())
    }
}

pub(super) fn checked_rgba_len(width: u32, height: u32) -> Result<usize, TestDslError> {
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixel_count| pixel_count.checked_mul(4))
        .ok_or(TestDslError::InvalidDimensions { width, height })
}

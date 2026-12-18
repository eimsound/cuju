//! Query inputs and results: node handles, queries, and frame summaries.

use cuju_platform::{FrameHeader, PlatformCmd, SurfaceSize};

/// Resolved handle to a live UI node combining semantic A11y metadata and retained PaintSink geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeHandle {
    pub node_id: u64,
    pub test_id: Option<String>,
    pub label: String,
    pub value: String,
    pub role: u32,
    /// Logical bounding rectangle `[x, y, width, height]`.
    pub bounds: [f32; 4],
}

/// Alias matching declarative DSL selector terminology.
pub type NodeRef = NodeHandle;

impl NodeHandle {
    /// Returns the logical center `(x, y)` of this node's bounding box.
    pub fn center(&self) -> (f32, f32) {
        (
            self.bounds[0] + self.bounds[2] * 0.5,
            self.bounds[1] + self.bounds[3] * 0.5,
        )
    }
}

/// Declarative node query selector used with [`UiTestHarness::find`] / [`UiTestHarness::find_all`].
///
/// [`UiTestHarness::find`]: crate::UiTestHarness::find
/// [`UiTestHarness::find_all`]: crate::UiTestHarness::find_all
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiQuery {
    /// Exact `testId` match.
    TestId(String),
    /// Exact or prefix `testId` match.
    TestIdPrefix(String),
    /// Exact-preferred text match across A11y label/value and `PaintOp::DrawGlyphSpan`.
    Text(String),
    /// Substring text match across A11y label/value and `PaintOp::DrawGlyphSpan`.
    TextContains(String),
    /// Accessibility wire role match (`src/core/protocol/a11y.clvr`).
    Role(u32),
}

/// Summary returned by each [`UiTestHarness`] frame step or user interaction.
///
/// [`UiTestHarness`]: crate::UiTestHarness
#[derive(Clone, Debug, PartialEq)]
pub struct FrameSummary {
    pub frame_id: u64,
    pub header: FrameHeader,
    pub surface_size: SurfaceSize,
    pub scale: f32,
    pub window_title: String,
    pub quad_count: usize,
    pub damage_rectangle_count: usize,
    pub a11y_difference_count: usize,
    pub paint_operation_count: usize,
    pub paint_retained_count: usize,
    pub platform_commands: Vec<PlatformCmd>,
    pub parity_checked: bool,
}

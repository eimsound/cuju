//! Public inspector data model: errors, node records, metrics, and snapshots.

use std::fmt;
use std::collections::BTreeMap;

use cuju_platform::DamageRect;

use crate::inspector::geometry::{hit_test_tree, node_contains_point};
use crate::inspector::heatmap::DamageHeatEntry;

/// Errors returned while ingesting a frame into [`UiInspector`].
///
/// [`UiInspector`]: crate::UiInspector
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InspectorError {
    /// A `PaintOp` stream violated nesting balance or scope rules.
    UnbalancedOp { index: usize, message: String },
    /// A `PaintOp::RetainNode` referenced a node that is not currently alive, or formed a cycle.
    InvalidRetain {
        index: usize,
        node_id: u64,
        message: String,
    },
    /// A `PaintOp::DropNode` attempted to drop an active open ancestor node.
    InvalidDrop {
        index: usize,
        node_id: u64,
        message: String,
    },
}

impl fmt::Display for InspectorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnbalancedOp { index, message } => {
                write!(
                    formatter,
                    "inspector paint stream error at op {index}: {message}"
                )
            }
            Self::InvalidRetain {
                index,
                node_id,
                message,
            } => write!(
                formatter,
                "inspector invalid RetainNode({node_id}) at op {index}: {message}"
            ),
            Self::InvalidDrop {
                index,
                node_id,
                message,
            } => write!(
                formatter,
                "inspector invalid DropNode({node_id}) at op {index}: {message}"
            ),
        }
    }
}

impl std::error::Error for InspectorError {}

/// Whether an [`InspectorNode`] was rebuilt (`BeginNode`) or reused (`RetainNode`) on the latest frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectorNodeStatus {
    /// Emitted freshly via [`PaintOp::BeginNode`] on the current frame.
    ///
    /// [`PaintOp::BeginNode`]: cuju_platform::PaintOp::BeginNode
    Rebuilt,
    /// Reused via [`PaintOp::RetainNode`] (or as a descendant of a retained subtree) on the current frame.
    ///
    /// [`PaintOp::RetainNode`]: cuju_platform::PaintOp::RetainNode
    Retained,
}

impl InspectorNodeStatus {
    /// Canonical uppercase tag used in text and JSON exports.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Rebuilt => "REBUILT",
            Self::Retained => "RETAINED",
        }
    }
}

/// Per-node count of drawing primitives emitted within a node's scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodePrimitiveCounts {
    pub quads: usize,
    pub shadows: usize,
    pub underlines: usize,
    pub text_runs: usize,
    pub paths: usize,
    pub images: usize,
    pub native_text_fields: usize,
}

impl NodePrimitiveCounts {
    /// Total number of recorded visual primitives on this node.
    pub const fn total(&self) -> usize {
        self.quads
            + self.shadows
            + self.underlines
            + self.text_runs
            + self.paths
            + self.images
            + self.native_text_fields
    }
}

/// Live reconstructed node in the [`UiInspector`] tree merging `PaintOp` and `A11yDiffOp` metadata.
///
/// [`UiInspector`]: crate::UiInspector
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorNode {
    pub node_id: u64,
    pub parent_id: Option<u64>,
    pub test_id: String,
    /// Logical bounding rectangle `[x, y, width, height]`.
    pub bounds: [f32; 4],
    /// Effective nested clip rectangle `[x, y, width, height]` intersecting enclosing `PushClip` ops.
    pub clip_bounds: Option<[f32; 4]>,
    /// Active `PushTransform` nesting depth at node entry.
    pub transform_depth: usize,
    /// Active `PushLayer` nesting depth at node entry.
    pub layer_depth: usize,
    pub status: InspectorNodeStatus,
    pub last_frame_id: u64,
    pub rebuild_count: u64,
    pub retain_count: u64,
    pub primitives: NodePrimitiveCounts,
    pub text_spans: Vec<String>,
    pub children: Vec<u64>,
    /// Merged A11y wire role (see `src/core/protocol/a11y.clvr`), if present for this `node_id`.
    pub role: Option<u32>,
    /// Merged A11y wire flags, if present.
    pub a11y_flags: u32,
    /// Merged A11y label.
    pub label: String,
    /// Merged A11y value.
    pub value: String,
    /// Whether this node currently holds accessibility focus.
    pub focused: bool,
}

impl InspectorNode {
    /// Returns `true` if this node was retained on the latest ingested frame.
    pub const fn is_retained(&self) -> bool {
        matches!(self.status, InspectorNodeStatus::Retained)
    }

    /// Returns `true` if logical point `(x, y)` lies inside `bounds` and any effective `clip_bounds`.
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        node_contains_point(self.bounds, self.clip_bounds, x, y)
    }
}

/// Per-frame telemetry computed by [`UiInspector::ingest_frame`].
///
/// [`UiInspector::ingest_frame`]: crate::UiInspector::ingest_frame
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InspectorMetrics {
    pub frame_id: u64,
    pub frame_time_milliseconds: f32,
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub total_nodes: usize,
    pub retained_nodes: usize,
    pub rebuilt_nodes: usize,
    pub dropped_nodes: usize,
    /// Fraction of live nodes retained (`0.0..=1.0`).
    pub retain_ratio: f32,
    pub damage_rectangle_count: usize,
    /// Fraction of viewport area covered by damage (`0.0..=1.0`).
    pub damage_area_ratio: f32,
    pub is_full_damage: bool,
}

/// Immutable snapshot of a single inspected frame returned by [`UiInspector::ingest_frame`].
///
/// [`UiInspector::ingest_frame`]: crate::UiInspector::ingest_frame
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorSnapshot {
    pub metrics: InspectorMetrics,
    pub root_children: Vec<u64>,
    pub nodes: BTreeMap<u64, InspectorNode>,
    pub focused_node_id: Option<u64>,
    pub damage_rectangles: Vec<DamageRect>,
    pub heatmap: Vec<DamageHeatEntry>,
}

impl InspectorSnapshot {
    /// Looks up a node in this snapshot by `node_id`.
    pub fn node(&self, node_id: u64) -> Option<&InspectorNode> {
        self.nodes.get(&node_id)
    }

    /// Performs deepest-first hit testing at logical point `(x, y)` against this snapshot.
    pub fn hit_test(&self, x: f32, y: f32) -> Vec<u64> {
        hit_test_tree(&self.root_children, &self.nodes, x, y)
    }
}

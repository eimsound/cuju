//! Non-invasive real-time UI Inspector driven by [`PaintOp`], [`A11yDiffOp`], and [`DamageRect`]
//! streams, with tree reconstruction, hit testing, rolling damage heatmap, text/JSON export, and
//! direct [`SceneData`] visual overlay composition.
//!
//! Pure tree reconstruction, hit testing, heatmap decay, formatting, JSON serialization, and
//! overlay composition algorithms live in `native/cuju-testing/clever/src/inspector/`.
//!
//! [`PaintOp`]: cuju_platform::PaintOp
//! [`A11yDiffOp`]: cuju_platform::A11yDiffOp
//! [`SceneData`]: cuju_platform::SceneData

mod a11y;
mod export;
mod geometry;
mod heatmap;
mod ingest;
mod model;
mod overlay;

pub use a11y::a11y_role_name;
pub use heatmap::{DamageHeatEntry, DamageHeatmap};
pub use model::{
    InspectorError, InspectorMetrics, InspectorNode, InspectorNodeStatus, InspectorSnapshot,
    NodePrimitiveCounts,
};
pub use overlay::compose_inspector_overlay;

use std::collections::BTreeMap;

use cuju_platform::DamageRect;

use crate::inspector::a11y::A11yEntry;
use crate::inspector::geometry::hit_test_tree;
use crate::inspector::ingest::NodeLocalState;

/// Real-time UI Inspector engine consuming [`PaintOp`], [`A11yDiffOp`], and [`DamageRect`] frames.
///
/// [`PaintOp`]: cuju_platform::PaintOp
/// [`A11yDiffOp`]: cuju_platform::A11yDiffOp
#[derive(Clone, Debug)]
pub struct UiInspector {
    root_children: Vec<u64>,
    nodes: BTreeMap<u64, InspectorNode>,
    node_local: BTreeMap<u64, NodeLocalState>,
    a11y_root_id: Option<u64>,
    a11y_focus_id: Option<u64>,
    a11y_entries: BTreeMap<u64, A11yEntry>,
    heatmap: DamageHeatmap,
    last_metrics: InspectorMetrics,
    last_damage_rectangles: Vec<DamageRect>,
}

impl Default for UiInspector {
    fn default() -> Self {
        Self::new()
    }
}

impl UiInspector {
    /// Creates a new empty [`UiInspector`] with default heatmap decay parameters.
    pub fn new() -> Self {
        Self::with_heatmap(DamageHeatmap::default())
    }

    /// Creates a new [`UiInspector`] with a custom [`DamageHeatmap`] configuration.
    pub fn with_heatmap(heatmap: DamageHeatmap) -> Self {
        Self {
            root_children: Vec::new(),
            nodes: BTreeMap::new(),
            node_local: BTreeMap::new(),
            a11y_root_id: None,
            a11y_focus_id: None,
            a11y_entries: BTreeMap::new(),
            heatmap,
            last_metrics: InspectorMetrics::default(),
            last_damage_rectangles: Vec::new(),
        }
    }

    /// Resets all retained tree state, accessibility mirror, metrics, and heatmap entries.
    pub fn reset(&mut self) {
        self.root_children.clear();
        self.nodes.clear();
        self.node_local.clear();
        self.a11y_root_id = None;
        self.a11y_focus_id = None;
        self.a11y_entries.clear();
        self.heatmap.clear();
        self.last_metrics = InspectorMetrics::default();
        self.last_damage_rectangles.clear();
    }

    /// Returns the metrics recorded for the most recently ingested frame.
    pub const fn last_metrics(&self) -> InspectorMetrics {
        self.last_metrics
    }

    /// Returns a reference to the rolling [`DamageHeatmap`].
    pub const fn heatmap(&self) -> &DamageHeatmap {
        &self.heatmap
    }

    /// Returns top-level root node IDs in paint order.
    pub fn root_children(&self) -> &[u64] {
        &self.root_children
    }

    /// Looks up a live [`InspectorNode`] by `node_id`.
    pub fn node(&self, node_id: u64) -> Option<&InspectorNode> {
        self.nodes.get(&node_id)
    }

    /// Returns all live nodes keyed by `node_id`.
    pub fn nodes(&self) -> &BTreeMap<u64, InspectorNode> {
        &self.nodes
    }

    /// Performs deepest-first hit testing at logical point `(x, y)`, returning the matching
    /// [`InspectorNode`] IDs from deepest leaf up to the enclosing root.
    pub fn hit_test(&self, x: f32, y: f32) -> Vec<u64> {
        hit_test_tree(&self.root_children, &self.nodes, x, y)
    }
}

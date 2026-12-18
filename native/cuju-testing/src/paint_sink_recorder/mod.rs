//! Retained semantic [`cuju_platform::PaintSink`] recorder for verifying `PaintOp` streams.
//!
//! Pure protocol validation, retained node tree transitions, and canonical tree formatting live in
//! `native/cuju-testing/clever/src/paint_sink_recorder/`. This module holds the public Rust state
//! and query API; `apply` marshals batches across the Clever FFI boundary.

use std::collections::BTreeMap;

use cuju_platform::{NativeTextFieldState, PaintOp};

mod apply;

/// Metadata about the last [`PaintOp::FrameClear`] recorded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecordedFrameClear {
    pub rgba8: u32,
    pub scale: f32,
    pub width_pixels: u32,
    pub height_pixels: u32,
}

/// Retained definition from [`PaintOp::DefinePath`].
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedPathDef {
    pub path_id: u32,
    pub fill_rule: u32,
    pub viewbox: [f32; 4],
    pub svg: String,
}

/// Retained node entry maintained across frames by [`PaintSinkRecorder`].
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedNode {
    pub node_id: u64,
    pub test_id: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub alive: bool,
    pub last_visited_frame: u64,
    pub begin_count: usize,
    pub retain_count: usize,
    pub children: Vec<u64>,
    pub previous_children: Vec<u64>,
    pub operations: Vec<PaintOp>,
}

/// Recording implementation of [`cuju_platform::PaintSink`] that validates balanced stacks,
/// tracks retained node trees (`BeginNode`/`EndNode`/`RetainNode`/`DropNode`), counts reuse,
/// and records `PlaceTextField` states.
#[derive(Clone, Debug)]
pub struct PaintSinkRecorder {
    max_image_size: u32,
    frame_count: u64,
    reset_count: usize,

    // Latest batch counts
    begin_node_count: usize,
    retain_node_count: usize,
    drop_node_count: usize,

    // Cumulative counts across all batches (cleared by `reset()`)
    total_begin_node_count: usize,
    total_retain_node_count: usize,
    total_drop_node_count: usize,

    last_clear: Option<RecordedFrameClear>,
    last_batch_operations: Vec<PaintOp>,
    all_operations: Vec<PaintOp>,

    root_children: Vec<u64>,
    root_previous_children: Vec<u64>,
    root_operations: Vec<PaintOp>,

    nodes: BTreeMap<u64, RecordedNode>,
    paths: BTreeMap<u32, RecordedPathDef>,
    released_bitmaps: Vec<u32>,
    text_fields: BTreeMap<u64, NativeTextFieldState>,
}

impl Default for PaintSinkRecorder {
    fn default() -> Self {
        Self::new(8192)
    }
}

impl PaintSinkRecorder {
    /// Creates a new recorder reporting `max_image_size`.
    pub fn new(max_image_size: u32) -> Self {
        Self {
            max_image_size: max_image_size.max(1),
            frame_count: 0,
            reset_count: 0,
            begin_node_count: 0,
            retain_node_count: 0,
            drop_node_count: 0,
            total_begin_node_count: 0,
            total_retain_node_count: 0,
            total_drop_node_count: 0,
            last_clear: None,
            last_batch_operations: Vec::new(),
            all_operations: Vec::new(),
            root_children: Vec::new(),
            root_previous_children: Vec::new(),
            root_operations: Vec::new(),
            nodes: BTreeMap::new(),
            paths: BTreeMap::new(),
            released_bitmaps: Vec::new(),
            text_fields: BTreeMap::new(),
        }
    }

    /// Number of [`PaintSink::apply_ops`] calls successfully applied.
    pub const fn frame_count(&self) -> u64 {
        self.frame_count
    }

    /// Number of [`PaintOp::Reset`] ops (or explicit [`PaintSink::reset`] calls) observed.
    pub const fn reset_count(&self) -> usize {
        self.reset_count
    }

    /// Number of [`PaintOp::BeginNode`] ops in the latest applied batch.
    pub const fn begin_node_count(&self) -> usize {
        self.begin_node_count
    }

    /// Number of [`PaintOp::RetainNode`] ops in the latest applied batch.
    pub const fn retain_node_count(&self) -> usize {
        self.retain_node_count
    }

    /// Number of [`PaintOp::DropNode`] ops in the latest applied batch.
    pub const fn drop_node_count(&self) -> usize {
        self.drop_node_count
    }

    /// Cumulative [`PaintOp::BeginNode`] count since creation or last [`PaintSink::reset`].
    pub const fn total_begin_node_count(&self) -> usize {
        self.total_begin_node_count
    }

    /// Cumulative [`PaintOp::RetainNode`] count since creation or last [`PaintSink::reset`].
    pub const fn total_retain_node_count(&self) -> usize {
        self.total_retain_node_count
    }

    /// Cumulative [`PaintOp::DropNode`] count since creation or last [`PaintSink::reset`].
    pub const fn total_drop_node_count(&self) -> usize {
        self.total_drop_node_count
    }

    /// Metadata of the latest [`PaintOp::FrameClear`].
    pub const fn last_clear(&self) -> Option<RecordedFrameClear> {
        self.last_clear
    }

    /// Every [`PaintOp`] applied in the latest [`PaintSink::apply_ops`] call.
    pub fn last_batch_ops(&self) -> &[PaintOp] {
        &self.last_batch_operations
    }

    /// All [`PaintOp`] values recorded across every batch since creation or [`PaintSink::reset`].
    pub fn all_ops(&self) -> &[PaintOp] {
        &self.all_operations
    }

    /// Returns `true` if `node_id` is currently retained and alive.
    pub fn holds_node(&self, node_id: u64) -> bool {
        self.nodes.get(&node_id).is_some_and(|node| node.alive)
    }

    /// Looks up a recorded node by `node_id` (whether currently alive or dropped).
    pub fn node(&self, node_id: u64) -> Option<&RecordedNode> {
        self.nodes.get(&node_id)
    }

    /// Returns all currently alive node IDs in ascending order.
    pub fn live_node_ids(&self) -> Vec<u64> {
        self.nodes
            .values()
            .filter(|node| node.alive)
            .map(|node| node.node_id)
            .collect()
    }

    /// Top-level retained root child node IDs in paint order.
    pub fn root_children(&self) -> &[u64] {
        &self.root_children
    }

    /// Finds the first currently alive node matching `test_id`.
    pub fn find_node_by_test_id(&self, test_id: &str) -> Option<&RecordedNode> {
        self.nodes
            .values()
            .find(|node| node.alive && node.test_id == test_id)
    }

    /// Looks up a defined vector path by `path_id`.
    pub fn path(&self, path_id: u32) -> Option<&RecordedPathDef> {
        self.paths.get(&path_id)
    }

    /// Bitmap IDs released via [`PaintOp::ReleaseBitmap`].
    pub fn released_bitmaps(&self) -> &[u32] {
        &self.released_bitmaps
    }

    /// Looks up the latest synchronized state for a native text field placed via [`PaintOp::PlaceTextField`].
    pub fn text_field(&self, field_id: u64) -> Option<&NativeTextFieldState> {
        self.text_fields.get(&field_id)
    }

    /// Returns all recorded native text field states keyed by `field_id`.
    pub fn text_fields(&self) -> &BTreeMap<u64, NativeTextFieldState> {
        &self.text_fields
    }

    /// Returns a canonical indented text dump of the retained node tree.
    pub fn describe(&self) -> String {
        self.describe_via_clever()
    }

    pub(super) fn clear_retained_state(&mut self) {
        self.root_children.clear();
        self.root_previous_children.clear();
        self.root_operations.clear();
        self.nodes.clear();
        self.paths.clear();
        self.text_fields.clear();
    }
}

//! Thin Rust FFI marshaling for [`UiInspector::ingest_frame`] and state wire encoding
//! backed by CleverLang (`native/cuju-testing/clever/src/inspector/ingest.clvr`).

use std::collections::BTreeMap;

use cuju_platform::{A11yDiffOp, DamageRect, PaintOp};

use crate::clever_ffi;
use crate::inspector::UiInspector;
use crate::inspector::a11y::A11yEntry;
use crate::inspector::heatmap::DamageHeatEntry;
use crate::inspector::model::{
    InspectorError, InspectorMetrics, InspectorNode, InspectorNodeStatus, InspectorSnapshot,
    NodePrimitiveCounts,
};

const IN_STATUS_REBUILT: u8 = 0;
const IN_STATUS_RETAINED: u8 = 1;

const IN_ERR_UNBALANCED: u8 = 0;
const IN_ERR_INVALID_RETAIN: u8 = 1;
const IN_ERR_INVALID_DROP: u8 = 2;

const IN_POP_RESET: u8 = 0;
const IN_POP_BEGIN_NODE: u8 = 1;
const IN_POP_END_NODE: u8 = 2;
const IN_POP_RETAIN_NODE: u8 = 3;
const IN_POP_DROP_NODE: u8 = 4;
const IN_POP_PUSH_CLIP: u8 = 5;
const IN_POP_POP_CLIP: u8 = 6;
const IN_POP_PUSH_LAYER: u8 = 7;
const IN_POP_POP_LAYER: u8 = 8;
const IN_POP_PUSH_TRANSFORM: u8 = 9;
const IN_POP_POP_TRANSFORM: u8 = 10;
const IN_POP_FILL_QUAD: u8 = 11;
const IN_POP_DRAW_SHADOW: u8 = 12;
const IN_POP_DRAW_UNDERLINE: u8 = 13;
const IN_POP_DRAW_GLYPH_SPAN: u8 = 14;
const IN_POP_DRAW_PATH: u8 = 15;
const IN_POP_DRAW_IMAGE: u8 = 16;
const IN_POP_PLACE_TEXT_FIELD: u8 = 17;
const IN_POP_IGNORE: u8 = 18;

const IN_A11Y_SET_ROOT: u8 = 0;
const IN_A11Y_UPSERT_NODE: u8 = 1;
const IN_A11Y_REMOVE_NODE: u8 = 2;
const IN_A11Y_SET_FOCUS: u8 = 3;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct NodeLocalState {
    pub(super) paint_origin: [f32; 2],
    /// Intersection of `PushClip` rects pushed inside this node's parent before entering
    /// this node, stored as `[clip_x - parent_paint_x, clip_y - parent_paint_y, w, h]`.
    pub(super) local_clip_offset: Option<[f32; 4]>,
    /// `PushTransform` nesting pushed inside the parent before entering this node.
    pub(super) relative_transform_depth: usize,
    /// `PushLayer` nesting pushed inside the parent before entering this node.
    pub(super) relative_layer_depth: usize,
}

fn push_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_i32(buffer: &mut Vec<u8>, value: i32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_u64(buffer: &mut Vec<u8>, value: u64) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_f32(buffer: &mut Vec<u8>, value: f32) {
    push_u32(buffer, value.to_bits());
}

fn push_lp_str(buffer: &mut Vec<u8>, text: &str) {
    push_u32(buffer, text.len() as u32);
    buffer.extend_from_slice(text.as_bytes());
}

fn push_u64_list(buffer: &mut Vec<u8>, list: &[u64]) {
    push_u32(buffer, list.len() as u32);
    for &id in list {
        push_u64(buffer, id);
    }
}

fn push_metrics(buffer: &mut Vec<u8>, metrics: InspectorMetrics) {
    push_u64(buffer, metrics.frame_id);
    push_f32(buffer, metrics.frame_time_milliseconds);
    push_u32(buffer, metrics.viewport_width);
    push_u32(buffer, metrics.viewport_height);
    push_u64(buffer, metrics.total_nodes as u64);
    push_u64(buffer, metrics.retained_nodes as u64);
    push_u64(buffer, metrics.rebuilt_nodes as u64);
    push_u64(buffer, metrics.dropped_nodes as u64);
    push_f32(buffer, metrics.retain_ratio);
    push_u64(buffer, metrics.damage_rectangle_count as u64);
    push_f32(buffer, metrics.damage_area_ratio);
    buffer.push(u8::from(metrics.is_full_damage));
}

struct WireReader<'a> {
    buffer: &'a [u8],
    position: usize,
}

impl<'a> WireReader<'a> {
    fn new(buffer: &'a [u8]) -> Self {
        Self {
            buffer,
            position: 0,
        }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], InspectorError> {
        let end = self
            .position
            .checked_add(count)
            .ok_or_else(|| InspectorError::UnbalancedOp {
                index: 0,
                message: String::from("inspector wire offset overflow"),
            })?;
        if end > self.buffer.len() {
            return Err(InspectorError::UnbalancedOp {
                index: 0,
                message: String::from("truncated inspector wire output"),
            });
        }
        let slice = &self.buffer[self.position..end];
        self.position = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, InspectorError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, InspectorError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn i32(&mut self) -> Result<i32, InspectorError> {
        let bytes = self.take(4)?;
        Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, InspectorError> {
        let bytes = self.take(8)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn f32(&mut self) -> Result<f32, InspectorError> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn lp_string(&mut self) -> Result<String, InspectorError> {
        let length = self.u32()? as usize;
        let bytes = self.take(length)?;
        String::from_utf8(bytes.to_vec()).map_err(|error| InspectorError::UnbalancedOp {
            index: 0,
            message: format!("invalid UTF-8 in inspector wire: {error}"),
        })
    }

    fn u64_list(&mut self) -> Result<Vec<u64>, InspectorError> {
        let count = self.u32()? as usize;
        let mut output = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            output.push(self.u64()?);
        }
        Ok(output)
    }

    fn metrics(&mut self) -> Result<InspectorMetrics, InspectorError> {
        Ok(InspectorMetrics {
            frame_id: self.u64()?,
            frame_time_milliseconds: self.f32()?,
            viewport_width: self.u32()?,
            viewport_height: self.u32()?,
            total_nodes: self.u64()? as usize,
            retained_nodes: self.u64()? as usize,
            rebuilt_nodes: self.u64()? as usize,
            dropped_nodes: self.u64()? as usize,
            retain_ratio: self.f32()?,
            damage_rectangle_count: self.u64()? as usize,
            damage_area_ratio: self.f32()?,
            is_full_damage: self.u8()? != 0,
        })
    }
}

impl UiInspector {
    pub(super) fn encode_state_wire(&self) -> Vec<u8> {
        self.encode_state_wire_with_debug_fields(false)
    }

    pub(super) fn encode_state_wire_with_debug_fields(
        &self,
        debug_escape_label_value: bool,
    ) -> Vec<u8> {
        let mut buffer = Vec::with_capacity(256 + self.nodes.len() * 192);
        match self.a11y_root_id {
            Some(id) => {
                buffer.push(1);
                push_u64(&mut buffer, id);
            }
            None => {
                buffer.push(0);
                push_u64(&mut buffer, 0);
            }
        }
        match self.a11y_focus_id {
            Some(id) => {
                buffer.push(1);
                push_u64(&mut buffer, id);
            }
            None => {
                buffer.push(0);
                push_u64(&mut buffer, 0);
            }
        }
        push_f32(&mut buffer, self.heatmap.decay_factor);
        push_f32(&mut buffer, self.heatmap.heat_step);
        push_f32(&mut buffer, self.heatmap.min_heat);
        push_u32(&mut buffer, self.heatmap.max_entries as u32);
        push_metrics(&mut buffer, self.last_metrics);

        push_u64_list(&mut buffer, &self.root_children);

        push_u32(&mut buffer, self.nodes.len() as u32);
        for (&node_id, node) in &self.nodes {
            push_u64(&mut buffer, node.node_id);
            match node.parent_id {
                Some(parent_id) => {
                    buffer.push(1);
                    push_u64(&mut buffer, parent_id);
                }
                None => {
                    buffer.push(0);
                    push_u64(&mut buffer, 0);
                }
            }
            push_lp_str(&mut buffer, &node.test_id);
            for &coordinate in &node.bounds {
                push_f32(&mut buffer, coordinate);
            }
            match node.clip_bounds {
                Some(clip) => {
                    buffer.push(1);
                    for &clip_value in &clip {
                        push_f32(&mut buffer, clip_value);
                    }
                }
                None => {
                    buffer.push(0);
                    buffer.extend_from_slice(&[0u8; 16]);
                }
            }
            push_u64(&mut buffer, node.transform_depth as u64);
            push_u64(&mut buffer, node.layer_depth as u64);
            buffer.push(match node.status {
                InspectorNodeStatus::Rebuilt => IN_STATUS_REBUILT,
                InspectorNodeStatus::Retained => IN_STATUS_RETAINED,
            });
            push_u64(&mut buffer, node.last_frame_id);
            push_u64(&mut buffer, node.rebuild_count);
            push_u64(&mut buffer, node.retain_count);
            push_u64(&mut buffer, node.primitives.quads as u64);
            push_u64(&mut buffer, node.primitives.shadows as u64);
            push_u64(&mut buffer, node.primitives.underlines as u64);
            push_u64(&mut buffer, node.primitives.text_runs as u64);
            push_u64(&mut buffer, node.primitives.paths as u64);
            push_u64(&mut buffer, node.primitives.images as u64);
            push_u64(&mut buffer, node.primitives.native_text_fields as u64);

            push_u32(&mut buffer, node.text_spans.len() as u32);
            for span in &node.text_spans {
                push_lp_str(&mut buffer, span);
            }
            push_u64_list(&mut buffer, &node.children);

            match node.role {
                Some(role) => {
                    buffer.push(1);
                    push_u32(&mut buffer, role);
                }
                None => {
                    buffer.push(0);
                    push_u32(&mut buffer, 0);
                }
            }
            push_u32(&mut buffer, node.a11y_flags);
            if debug_escape_label_value && !node.label.is_empty() {
                let escaped = format!("{:?}", node.label);
                push_lp_str(&mut buffer, &escaped);
            } else {
                push_lp_str(&mut buffer, &node.label);
            }
            if debug_escape_label_value && !node.value.is_empty() {
                let escaped = format!("{:?}", node.value);
                push_lp_str(&mut buffer, &escaped);
            } else {
                push_lp_str(&mut buffer, &node.value);
            }
            buffer.push(u8::from(node.focused));

            let local = self
                .node_local
                .get(&node_id)
                .copied()
                .unwrap_or(NodeLocalState {
                    paint_origin: [node.bounds[0], node.bounds[1]],
                    local_clip_offset: None,
                    relative_transform_depth: 0,
                    relative_layer_depth: 0,
                });
            push_f32(&mut buffer, local.paint_origin[0]);
            push_f32(&mut buffer, local.paint_origin[1]);
            match local.local_clip_offset {
                Some(local_clip) => {
                    buffer.push(1);
                    for &value in &local_clip {
                        push_f32(&mut buffer, value);
                    }
                }
                None => {
                    buffer.push(0);
                    buffer.extend_from_slice(&[0u8; 16]);
                }
            }
            push_u64(&mut buffer, local.relative_transform_depth as u64);
            push_u64(&mut buffer, local.relative_layer_depth as u64);
        }

        push_u32(&mut buffer, self.a11y_entries.len() as u32);
        for (&node_id, entry) in &self.a11y_entries {
            push_u64(&mut buffer, node_id);
            push_u32(&mut buffer, entry.role);
            push_u32(&mut buffer, entry.flags);
            for &coordinate in &entry.bounds {
                push_f32(&mut buffer, coordinate);
            }
            push_lp_str(&mut buffer, &entry.label);
            push_lp_str(&mut buffer, &entry.value);
        }

        push_u32(&mut buffer, self.heatmap.entries.len() as u32);
        for entry in &self.heatmap.entries {
            push_i32(&mut buffer, entry.rectangle.x);
            push_i32(&mut buffer, entry.rectangle.y);
            push_u32(&mut buffer, entry.rectangle.width);
            push_u32(&mut buffer, entry.rectangle.height);
            push_f32(&mut buffer, entry.heat);
            push_u32(&mut buffer, entry.hits);
            push_u64(&mut buffer, entry.last_frame_id);
        }

        buffer
    }

    /// Ingests one rendered frame's `paint_operations`, `a11y_operations`, and `damage_rectangles`
    /// transactionally, returning the resulting [`InspectorSnapshot`].
    #[allow(clippy::too_many_arguments)]
    pub fn ingest_frame(
        &mut self,
        frame_id: u64,
        frame_time_milliseconds: f32,
        viewport_width: u32,
        viewport_height: u32,
        paint_operations: &[PaintOp],
        a11y_operations: &[A11yDiffOp],
        damage_rectangles: &[DamageRect],
    ) -> Result<InspectorSnapshot, InspectorError> {
        let state_wire = self.encode_state_wire();
        let frame_wire = encode_frame_wire(
            frame_id,
            frame_time_milliseconds,
            viewport_width,
            viewport_height,
            paint_operations,
            a11y_operations,
            damage_rectangles,
        );
        let response =
            clever_ffi::insp_ingest_frame(&state_wire, &frame_wire).map_err(|message| {
                InspectorError::UnbalancedOp { index: 0, message }
            })?;

        let mut reader = WireReader::new(&response);
        let status = reader.u8()?;
        if status != 0 {
            let error_kind = reader.u8()?;
            let index = reader.u32()? as usize;
            let node_id = reader.u64()?;
            let message = reader.lp_string()?;
            return Err(match error_kind {
                IN_ERR_INVALID_RETAIN => InspectorError::InvalidRetain {
                    index,
                    node_id,
                    message,
                },
                IN_ERR_INVALID_DROP => InspectorError::InvalidDrop {
                    index,
                    node_id,
                    message,
                },
                IN_ERR_UNBALANCED => InspectorError::UnbalancedOp { index, message },
                _ => InspectorError::UnbalancedOp { index, message },
            });
        }

        let has_root = reader.u8()? != 0;
        let root_id = reader.u64()?;
        let a11y_root_id = has_root.then_some(root_id);
        let has_focus = reader.u8()? != 0;
        let focus_id = reader.u64()?;
        let a11y_focus_id = has_focus.then_some(focus_id);

        let heat_decay = reader.f32()?;
        let heat_step = reader.f32()?;
        let min_heat = reader.f32()?;
        let max_entries = reader.u32()? as usize;
        let metrics = reader.metrics()?;

        let root_children = reader.u64_list()?;

        let node_count = reader.u32()? as usize;
        let mut nodes = BTreeMap::new();
        let mut node_local = BTreeMap::new();
        for _ in 0..node_count {
            let node_id = reader.u64()?;
            let has_parent = reader.u8()? != 0;
            let parent_id_raw = reader.u64()?;
            let parent_id = has_parent.then_some(parent_id_raw);
            let test_id = reader.lp_string()?;
            let bounds = [
                reader.f32()?,
                reader.f32()?,
                reader.f32()?,
                reader.f32()?,
            ];
            let has_clip = reader.u8()? != 0;
            let clip_raw = [
                reader.f32()?,
                reader.f32()?,
                reader.f32()?,
                reader.f32()?,
            ];
            let clip_bounds = has_clip.then_some(clip_raw);
            let transform_depth = reader.u64()? as usize;
            let layer_depth = reader.u64()? as usize;
            let status_byte = reader.u8()?;
            let status = if status_byte == IN_STATUS_RETAINED {
                InspectorNodeStatus::Retained
            } else {
                InspectorNodeStatus::Rebuilt
            };
            let last_frame_id = reader.u64()?;
            let rebuild_count = reader.u64()?;
            let retain_count = reader.u64()?;
            let primitives = NodePrimitiveCounts {
                quads: reader.u64()? as usize,
                shadows: reader.u64()? as usize,
                underlines: reader.u64()? as usize,
                text_runs: reader.u64()? as usize,
                paths: reader.u64()? as usize,
                images: reader.u64()? as usize,
                native_text_fields: reader.u64()? as usize,
            };
            let span_count = reader.u32()? as usize;
            let mut text_spans = Vec::with_capacity(span_count.min(4096));
            for _ in 0..span_count {
                text_spans.push(reader.lp_string()?);
            }
            let children = reader.u64_list()?;
            let has_role = reader.u8()? != 0;
            let role_raw = reader.u32()?;
            let role = has_role.then_some(role_raw);
            let a11y_flags = reader.u32()?;
            let label = reader.lp_string()?;
            let value = reader.lp_string()?;
            let focused = reader.u8()? != 0;

            let paint_origin = [reader.f32()?, reader.f32()?];
            let has_local_clip = reader.u8()? != 0;
            let local_clip_raw = [
                reader.f32()?,
                reader.f32()?,
                reader.f32()?,
                reader.f32()?,
            ];
            let local_clip_offset = has_local_clip.then_some(local_clip_raw);
            let relative_transform_depth = reader.u64()? as usize;
            let relative_layer_depth = reader.u64()? as usize;

            node_local.insert(
                node_id,
                NodeLocalState {
                    paint_origin,
                    local_clip_offset,
                    relative_transform_depth,
                    relative_layer_depth,
                },
            );
            nodes.insert(
                node_id,
                InspectorNode {
                    node_id,
                    parent_id,
                    test_id,
                    bounds,
                    clip_bounds,
                    transform_depth,
                    layer_depth,
                    status,
                    last_frame_id,
                    rebuild_count,
                    retain_count,
                    primitives,
                    text_spans,
                    children,
                    role,
                    a11y_flags,
                    label,
                    value,
                    focused,
                },
            );
        }

        let a11y_count = reader.u32()? as usize;
        let mut a11y_entries = BTreeMap::new();
        for _ in 0..a11y_count {
            let node_id = reader.u64()?;
            let role = reader.u32()?;
            let flags = reader.u32()?;
            let bounds = [
                reader.f32()?,
                reader.f32()?,
                reader.f32()?,
                reader.f32()?,
            ];
            let label = reader.lp_string()?;
            let value = reader.lp_string()?;
            a11y_entries.insert(
                node_id,
                A11yEntry {
                    role,
                    flags,
                    bounds,
                    label,
                    value,
                },
            );
        }

        let heat_count = reader.u32()? as usize;
        let mut heat_entries = Vec::with_capacity(heat_count.min(4096));
        for _ in 0..heat_count {
            let rectangle = DamageRect {
                x: reader.i32()?,
                y: reader.i32()?,
                width: reader.u32()?,
                height: reader.u32()?,
            };
            let heat = reader.f32()?;
            let hits = reader.u32()?;
            let last_frame_id = reader.u64()?;
            heat_entries.push(DamageHeatEntry {
                rectangle,
                heat,
                hits,
                last_frame_id,
            });
        }

        // Commit transactionally after full decode succeeded.
        self.root_children = root_children.clone();
        self.nodes = nodes.clone();
        self.node_local = node_local;
        self.a11y_root_id = a11y_root_id;
        self.a11y_focus_id = a11y_focus_id;
        self.a11y_entries = a11y_entries;
        self.heatmap.decay_factor = heat_decay;
        self.heatmap.heat_step = heat_step;
        self.heatmap.min_heat = min_heat;
        self.heatmap.max_entries = max_entries;
        self.heatmap.entries = heat_entries.clone();
        self.last_metrics = metrics;
        self.last_damage_rectangles = damage_rectangles.to_vec();

        Ok(InspectorSnapshot {
            metrics,
            root_children,
            nodes,
            focused_node_id: a11y_focus_id,
            damage_rectangles: damage_rectangles.to_vec(),
            heatmap: heat_entries,
        })
    }
}

fn encode_frame_wire(
    frame_id: u64,
    frame_time_milliseconds: f32,
    viewport_width: u32,
    viewport_height: u32,
    paint_operations: &[PaintOp],
    a11y_operations: &[A11yDiffOp],
    damage_rectangles: &[DamageRect],
) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(
        32 + a11y_operations.len() * 48
            + paint_operations.len() * 24
            + damage_rectangles.len() * 16,
    );
    push_u64(&mut buffer, frame_id);
    push_f32(&mut buffer, frame_time_milliseconds);
    push_u32(&mut buffer, viewport_width);
    push_u32(&mut buffer, viewport_height);

    // A11yDiffOp list
    push_u32(&mut buffer, a11y_operations.len() as u32);
    for operation in a11y_operations {
        match operation {
            A11yDiffOp::SetRoot { root_id, focus_id } => {
                buffer.push(IN_A11Y_SET_ROOT);
                push_u64(&mut buffer, *root_id);
                push_u64(&mut buffer, *focus_id);
            }
            A11yDiffOp::UpsertNode {
                node_id,
                role,
                flags,
                bounds,
                label,
                value,
                ..
            } => {
                buffer.push(IN_A11Y_UPSERT_NODE);
                push_u64(&mut buffer, *node_id);
                push_u32(&mut buffer, *role);
                push_u32(&mut buffer, *flags);
                for &coordinate in bounds {
                    push_f32(&mut buffer, coordinate);
                }
                push_lp_str(&mut buffer, label);
                push_lp_str(&mut buffer, value);
            }
            A11yDiffOp::RemoveNode { node_id } => {
                buffer.push(IN_A11Y_REMOVE_NODE);
                push_u64(&mut buffer, *node_id);
            }
            A11yDiffOp::SetFocus { node_id } => {
                buffer.push(IN_A11Y_SET_FOCUS);
                push_u64(&mut buffer, *node_id);
            }
        }
    }

    // PaintOp list
    push_u32(&mut buffer, paint_operations.len() as u32);
    for operation in paint_operations {
        match operation {
            PaintOp::Reset => buffer.push(IN_POP_RESET),
            PaintOp::BeginNode {
                node_id,
                x,
                y,
                width,
                height,
                test_id,
            } => {
                buffer.push(IN_POP_BEGIN_NODE);
                push_u64(&mut buffer, *node_id);
                push_f32(&mut buffer, *x);
                push_f32(&mut buffer, *y);
                push_f32(&mut buffer, *width);
                push_f32(&mut buffer, *height);
                push_lp_str(&mut buffer, test_id);
            }
            PaintOp::EndNode => buffer.push(IN_POP_END_NODE),
            PaintOp::RetainNode { node_id, x, y } => {
                buffer.push(IN_POP_RETAIN_NODE);
                push_u64(&mut buffer, *node_id);
                push_f32(&mut buffer, *x);
                push_f32(&mut buffer, *y);
            }
            PaintOp::DropNode { node_id } => {
                buffer.push(IN_POP_DROP_NODE);
                push_u64(&mut buffer, *node_id);
            }
            PaintOp::PushClip { bounds, .. } => {
                buffer.push(IN_POP_PUSH_CLIP);
                for &coordinate in bounds {
                    push_f32(&mut buffer, coordinate);
                }
            }
            PaintOp::PopClip => buffer.push(IN_POP_POP_CLIP),
            PaintOp::PushLayer { .. } => buffer.push(IN_POP_PUSH_LAYER),
            PaintOp::PopLayer => buffer.push(IN_POP_POP_LAYER),
            PaintOp::PushTransform { .. } => buffer.push(IN_POP_PUSH_TRANSFORM),
            PaintOp::PopTransform => buffer.push(IN_POP_POP_TRANSFORM),
            PaintOp::FillQuad { .. } => buffer.push(IN_POP_FILL_QUAD),
            PaintOp::DrawShadow { .. } => buffer.push(IN_POP_DRAW_SHADOW),
            PaintOp::DrawUnderline { .. } => buffer.push(IN_POP_DRAW_UNDERLINE),
            PaintOp::DrawGlyphSpan { text, .. } => {
                buffer.push(IN_POP_DRAW_GLYPH_SPAN);
                push_lp_str(&mut buffer, text);
            }
            PaintOp::DrawPath { .. } => buffer.push(IN_POP_DRAW_PATH),
            PaintOp::DrawImage { .. } => buffer.push(IN_POP_DRAW_IMAGE),
            PaintOp::PlaceTextField { .. } => buffer.push(IN_POP_PLACE_TEXT_FIELD),
            PaintOp::FrameClear { .. }
            | PaintOp::DefinePath { .. }
            | PaintOp::ReleaseBitmap { .. } => buffer.push(IN_POP_IGNORE),
        }
    }

    // DamageRect list
    push_u32(&mut buffer, damage_rectangles.len() as u32);
    for rectangle in damage_rectangles {
        push_i32(&mut buffer, rectangle.x);
        push_i32(&mut buffer, rectangle.y);
        push_u32(&mut buffer, rectangle.width);
        push_u32(&mut buffer, rectangle.height);
    }

    buffer
}

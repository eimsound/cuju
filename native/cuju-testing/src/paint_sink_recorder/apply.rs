//! Thin Rust FFI marshaling for [`PaintSinkRecorder`] backed by CleverLang
//! (`native/cuju-testing/clever/src/paint_sink_recorder/`).

use std::collections::BTreeMap;

use cuju_platform::{NativeTextFieldState, PaintOp, PaintSink, PlatformError};

use crate::clever_ffi;

use super::{PaintSinkRecorder, RecordedFrameClear, RecordedNode, RecordedPathDef};

const PS_OP_RESET: u8 = 0;
const PS_OP_FRAME_CLEAR: u8 = 1;
const PS_OP_BEGIN_NODE: u8 = 2;
const PS_OP_END_NODE: u8 = 3;
const PS_OP_RETAIN_NODE: u8 = 4;
const PS_OP_DROP_NODE: u8 = 5;
const PS_OP_PUSH_CLIP: u8 = 6;
const PS_OP_POP_CLIP: u8 = 7;
const PS_OP_PUSH_LAYER: u8 = 8;
const PS_OP_POP_LAYER: u8 = 9;
const PS_OP_PUSH_TRANSFORM: u8 = 10;
const PS_OP_POP_TRANSFORM: u8 = 11;
const PS_OP_OTHER: u8 = 12;

fn push_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_u64(buffer: &mut Vec<u8>, value: u64) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_lp_str(buffer: &mut Vec<u8>, text: &str) {
    push_u32(buffer, text.len() as u32);
    buffer.extend_from_slice(text.as_bytes());
}

fn push_u64_list(buffer: &mut Vec<u8>, list: &[u64]) {
    push_u32(buffer, list.len() as u32);
    for &value in list {
        push_u64(buffer, value);
    }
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

    fn take(&mut self, count: usize) -> Result<&'a [u8], PlatformError> {
        let end = self.position.checked_add(count).ok_or_else(|| {
            PlatformError::Backend(String::from("paint_sink_recorder wire offset overflow"))
        })?;
        if end > self.buffer.len() {
            return Err(PlatformError::Backend(String::from(
                "truncated paint_sink_recorder wire output",
            )));
        }
        let slice = &self.buffer[self.position..end];
        self.position = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, PlatformError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, PlatformError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, PlatformError> {
        let bytes = self.take(8)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn lp_string(&mut self) -> Result<String, PlatformError> {
        let length = self.u32()? as usize;
        let bytes = self.take(length)?;
        String::from_utf8(bytes.to_vec()).map_err(|error| {
            PlatformError::Backend(format!("invalid UTF-8 in paint_sink_recorder wire: {error}"))
        })
    }

    fn u64_list(&mut self) -> Result<Vec<u64>, PlatformError> {
        let count = self.u32()? as usize;
        let mut output = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            output.push(self.u64()?);
        }
        Ok(output)
    }

    fn u32_list(&mut self) -> Result<Vec<u32>, PlatformError> {
        let count = self.u32()? as usize;
        let mut output = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            output.push(self.u32()?);
        }
        Ok(output)
    }
}

impl PaintSink for PaintSinkRecorder {
    fn max_image_size(&self) -> u32 {
        self.max_image_size
    }

    fn apply_ops(&mut self, operations: &[PaintOp]) -> Result<(), PlatformError> {
        let state_wire = self.encode_state_wire();
        let batch_wire = encode_batch_wire(operations);
        let response =
            clever_ffi::ps_apply_batch(&state_wire, &batch_wire).map_err(PlatformError::Backend)?;

        let mut reader = WireReader::new(&response);
        let status = reader.u8()?;
        if status != 0 {
            let message = reader.lp_string()?;
            return Err(PlatformError::InvalidArgument(message));
        }

        let frame_count = reader.u64()?;
        let reset_count = reader.u64()? as usize;
        let begin_node_count = reader.u64()? as usize;
        let retain_node_count = reader.u64()? as usize;
        let drop_node_count = reader.u64()? as usize;
        let total_begin_node_count = reader.u64()? as usize;
        let total_retain_node_count = reader.u64()? as usize;
        let total_drop_node_count = reader.u64()? as usize;

        let has_clear = reader.u8()? != 0;
        let last_clear = if has_clear {
            Some(RecordedFrameClear {
                rgba8: reader.u32()?,
                scale: f32::from_bits(reader.u32()?),
                width_pixels: reader.u32()?,
                height_pixels: reader.u32()?,
            })
        } else {
            None
        };

        let has_reset_in_batch = reader.u8()? != 0;
        let last_reset_operation_index = if has_reset_in_batch {
            Some(reader.u32()? as usize)
        } else {
            None
        };

        let root_children = reader.u64_list()?;
        let root_previous_children = reader.u64_list()?;
        let root_operation_indices = reader.u32_list()?;
        let root_operations: Vec<PaintOp> = root_operation_indices
            .into_iter()
            .filter_map(|index| operations.get(index as usize).cloned())
            .collect();

        let node_count = reader.u32()? as usize;
        let mut next_nodes = BTreeMap::new();
        for _ in 0..node_count {
            let node_id = reader.u64()?;
            let test_id = reader.lp_string()?;
            let x = f32::from_bits(reader.u32()?);
            let y = f32::from_bits(reader.u32()?);
            let width = f32::from_bits(reader.u32()?);
            let height = f32::from_bits(reader.u32()?);
            let alive = reader.u8()? != 0;
            let last_visited_frame = reader.u64()?;
            let begin_count = reader.u64()? as usize;
            let retain_count = reader.u64()? as usize;
            let operations_replaced = reader.u8()? != 0;
            let batch_operation_indices = reader.u32_list()?;
            let children = reader.u64_list()?;
            let previous_children = reader.u64_list()?;

            let node_operations = if operations_replaced || has_reset_in_batch {
                batch_operation_indices
                    .into_iter()
                    .filter_map(|index| operations.get(index as usize).cloned())
                    .collect()
            } else {
                let mut existing = self
                    .nodes
                    .get(&node_id)
                    .map(|node| node.operations.clone())
                    .unwrap_or_default();
                for index in batch_operation_indices {
                    if let Some(operation) = operations.get(index as usize) {
                        existing.push(operation.clone());
                    }
                }
                existing
            };

            next_nodes.insert(
                node_id,
                RecordedNode {
                    node_id,
                    test_id,
                    x,
                    y,
                    width,
                    height,
                    alive,
                    last_visited_frame,
                    begin_count,
                    retain_count,
                    children,
                    previous_children,
                    operations: node_operations,
                },
            );
        }

        // Commit transactional state only after decoding succeeded completely.
        self.frame_count = frame_count;
        self.reset_count = reset_count;
        self.begin_node_count = begin_node_count;
        self.retain_node_count = retain_node_count;
        self.drop_node_count = drop_node_count;
        self.total_begin_node_count = total_begin_node_count;
        self.total_retain_node_count = total_retain_node_count;
        self.total_drop_node_count = total_drop_node_count;
        self.last_clear = last_clear;
        self.last_batch_operations.clear();
        self.last_batch_operations.extend_from_slice(operations);
        self.all_operations.extend_from_slice(operations);
        self.root_children = root_children;
        self.root_previous_children = root_previous_children;
        self.root_operations = root_operations;
        self.nodes = next_nodes;

        // Sync resource side tables (`paths`, `text_fields`, `released_bitmaps`).
        let resource_start = if let Some(reset_index) = last_reset_operation_index {
            self.paths.clear();
            self.text_fields.clear();
            reset_index + 1
        } else {
            0
        };
        for (index, operation) in operations.iter().enumerate() {
            match operation {
                PaintOp::ReleaseBitmap { bitmap_id } => {
                    self.released_bitmaps.push(*bitmap_id);
                }
                PaintOp::DefinePath {
                    path_id,
                    fill_rule,
                    viewbox,
                    svg,
                } if index >= resource_start => {
                    self.paths.insert(
                        *path_id,
                        RecordedPathDef {
                            path_id: *path_id,
                            fill_rule: *fill_rule,
                            viewbox: *viewbox,
                            svg: svg.clone(),
                        },
                    );
                }
                PaintOp::PlaceTextField {
                    field_id,
                    bounds,
                    field_flags,
                    selection_start,
                    selection_end,
                    font_size,
                    text_color_rgba8,
                    text,
                } if index >= resource_start => {
                    self.text_fields.insert(
                        *field_id,
                        NativeTextFieldState {
                            field_id: *field_id,
                            bounds: *bounds,
                            field_flags: *field_flags,
                            selection_start: *selection_start,
                            selection_end: *selection_end,
                            font_size: *font_size,
                            text_color_rgba8: *text_color_rgba8,
                            text: text.clone(),
                        },
                    );
                }
                _ => {}
            }
        }

        Ok(())
    }

    fn reset(&mut self) -> Result<(), PlatformError> {
        self.reset_count += 1;
        self.begin_node_count = 0;
        self.retain_node_count = 0;
        self.drop_node_count = 0;
        self.total_begin_node_count = 0;
        self.total_retain_node_count = 0;
        self.total_drop_node_count = 0;
        self.last_clear = None;
        self.last_batch_operations.clear();
        self.all_operations.clear();
        self.released_bitmaps.clear();
        self.clear_retained_state();
        Ok(())
    }
}

impl PaintSinkRecorder {
    pub(super) fn encode_state_wire(&self) -> Vec<u8> {
        let mut buffer = Vec::with_capacity(128 + self.nodes.len() * 80);
        push_u64(&mut buffer, self.frame_count);
        push_u64(&mut buffer, self.reset_count as u64);
        push_u64(&mut buffer, self.total_begin_node_count as u64);
        push_u64(&mut buffer, self.total_retain_node_count as u64);
        push_u64(&mut buffer, self.total_drop_node_count as u64);
        if let Some(clear) = self.last_clear {
            buffer.push(1);
            push_u32(&mut buffer, clear.rgba8);
            push_u32(&mut buffer, clear.scale.to_bits());
            push_u32(&mut buffer, clear.width_pixels);
            push_u32(&mut buffer, clear.height_pixels);
        } else {
            buffer.push(0);
        }
        push_u64_list(&mut buffer, &self.root_children);
        push_u64_list(&mut buffer, &self.root_previous_children);
        push_u32(&mut buffer, self.nodes.len() as u32);
        for node in self.nodes.values() {
            push_u64(&mut buffer, node.node_id);
            push_lp_str(&mut buffer, &node.test_id);
            push_u32(&mut buffer, node.x.to_bits());
            push_u32(&mut buffer, node.y.to_bits());
            push_u32(&mut buffer, node.width.to_bits());
            push_u32(&mut buffer, node.height.to_bits());
            buffer.push(u8::from(node.alive));
            push_u64(&mut buffer, node.last_visited_frame);
            push_u64(&mut buffer, node.begin_count as u64);
            push_u64(&mut buffer, node.retain_count as u64);
            push_u32(&mut buffer, node.operations.len() as u32);
            push_u64_list(&mut buffer, &node.children);
            push_u64_list(&mut buffer, &node.previous_children);
        }
        buffer
    }

    pub(super) fn describe_via_clever(&self) -> String {
        let state_wire = self.encode_state_wire();
        let bytes = clever_ffi::ps_describe(&state_wire);
        let Some((&status, payload)) = bytes.split_first() else {
            panic!("paint_sink_recorder::describe returned empty wire response");
        };
        if status != 0 {
            let mut reader = WireReader::new(payload);
            let message = reader
                .lp_string()
                .unwrap_or_else(|error| format!("unknown describe error ({error})"));
            panic!("paint_sink_recorder::describe failed: {message}");
        }
        String::from_utf8(payload.to_vec()).unwrap_or_default()
    }
}

fn encode_batch_wire(operations: &[PaintOp]) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(4 + operations.len() * 16);
    push_u32(&mut buffer, operations.len() as u32);
    for operation in operations {
        match operation {
            PaintOp::Reset => buffer.push(PS_OP_RESET),
            PaintOp::FrameClear {
                rgba8,
                scale,
                width_pixels,
                height_pixels,
            } => {
                buffer.push(PS_OP_FRAME_CLEAR);
                push_u32(&mut buffer, *rgba8);
                push_u32(&mut buffer, scale.to_bits());
                push_u32(&mut buffer, *width_pixels);
                push_u32(&mut buffer, *height_pixels);
            }
            PaintOp::BeginNode {
                node_id,
                x,
                y,
                width,
                height,
                test_id,
            } => {
                buffer.push(PS_OP_BEGIN_NODE);
                push_u64(&mut buffer, *node_id);
                push_u32(&mut buffer, x.to_bits());
                push_u32(&mut buffer, y.to_bits());
                push_u32(&mut buffer, width.to_bits());
                push_u32(&mut buffer, height.to_bits());
                push_lp_str(&mut buffer, test_id);
            }
            PaintOp::EndNode => buffer.push(PS_OP_END_NODE),
            PaintOp::RetainNode { node_id, x, y } => {
                buffer.push(PS_OP_RETAIN_NODE);
                push_u64(&mut buffer, *node_id);
                push_u32(&mut buffer, x.to_bits());
                push_u32(&mut buffer, y.to_bits());
            }
            PaintOp::DropNode { node_id } => {
                buffer.push(PS_OP_DROP_NODE);
                push_u64(&mut buffer, *node_id);
            }
            PaintOp::PushClip { .. } => buffer.push(PS_OP_PUSH_CLIP),
            PaintOp::PopClip => buffer.push(PS_OP_POP_CLIP),
            PaintOp::PushLayer { .. } => buffer.push(PS_OP_PUSH_LAYER),
            PaintOp::PopLayer => buffer.push(PS_OP_POP_LAYER),
            PaintOp::PushTransform { .. } => buffer.push(PS_OP_PUSH_TRANSFORM),
            PaintOp::PopTransform => buffer.push(PS_OP_POP_TRANSFORM),
            _ => buffer.push(PS_OP_OTHER),
        }
    }
    buffer
}

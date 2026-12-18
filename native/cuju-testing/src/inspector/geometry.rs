//! Thin Rust FFI bridge to CleverLang hit testing and point containment
//! (`native/cuju-testing/clever/src/inspector/geometry.clvr`).

use std::collections::BTreeMap;

use crate::clever_ffi;
use crate::inspector::model::InspectorNode;

pub(super) fn node_contains_point(
    bounds: [f32; 4],
    clip_bounds: Option<[f32; 4]>,
    x: f32,
    y: f32,
) -> bool {
    clever_ffi::insp_rect_contains_point(bounds, clip_bounds, x, y)
}

pub(super) fn hit_test_tree(
    root_children: &[u64],
    nodes: &BTreeMap<u64, InspectorNode>,
    x: f32,
    y: f32,
) -> Vec<u64> {
    if root_children.is_empty() || nodes.is_empty() {
        return Vec::new();
    }
    let mut wire = Vec::with_capacity(8 + root_children.len() * 8 + nodes.len() * 56);
    wire.extend_from_slice(&(root_children.len() as u32).to_le_bytes());
    for &root_id in root_children {
        wire.extend_from_slice(&root_id.to_le_bytes());
    }
    wire.extend_from_slice(&(nodes.len() as u32).to_le_bytes());
    for node in nodes.values() {
        wire.extend_from_slice(&node.node_id.to_le_bytes());
        for &coordinate in &node.bounds {
            wire.extend_from_slice(&coordinate.to_bits().to_le_bytes());
        }
        if let Some(clip) = node.clip_bounds {
            wire.push(1);
            for &clip_value in &clip {
                wire.extend_from_slice(&clip_value.to_bits().to_le_bytes());
            }
        } else {
            wire.push(0);
            wire.extend_from_slice(&[0u8; 16]);
        }
        wire.extend_from_slice(&(node.children.len() as u32).to_le_bytes());
        for &child_id in &node.children {
            wire.extend_from_slice(&child_id.to_le_bytes());
        }
    }

    let output = clever_ffi::insp_hit_test(&wire, x, y);
    let Some((&status, payload)) = output.split_first() else {
        panic!("UiInspector::hit_test returned empty wire response");
    };
    if status != 0 {
        let message = if payload.len() >= 4 {
            let length =
                u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
            payload
                .get(4..4 + length)
                .and_then(|slice| std::str::from_utf8(slice).ok())
                .unwrap_or("malformed error payload")
                .to_string()
        } else {
            String::from("unknown hit_test error")
        };
        panic!("UiInspector::hit_test failed: {message}");
    }
    if payload.len() < 4 {
        return Vec::new();
    }
    let count = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
    if payload.len() < 4 + count * 8 {
        return Vec::new();
    }
    let mut hits = Vec::with_capacity(count);
    for i in 0..count {
        let offset = 4 + i * 8;
        hits.push(u64::from_le_bytes([
            payload[offset],
            payload[offset + 1],
            payload[offset + 2],
            payload[offset + 3],
            payload[offset + 4],
            payload[offset + 5],
            payload[offset + 6],
            payload[offset + 7],
        ]));
    }
    hits
}

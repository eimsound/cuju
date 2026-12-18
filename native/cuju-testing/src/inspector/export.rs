//! Text tree and JSON summary export backed by CleverLang
//! (`native/cuju-testing/clever/src/inspector/export.clvr`).

use crate::clever_ffi;
use crate::inspector::UiInspector;

fn decode_export_response(operation_name: &str, bytes: Vec<u8>) -> String {
    let Some((&status, payload)) = bytes.split_first() else {
        panic!("UiInspector::{operation_name} returned empty wire response");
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
            String::from("unknown export error")
        };
        panic!("UiInspector::{operation_name} failed: {message}");
    }
    String::from_utf8(payload.to_vec()).unwrap_or_default()
}

impl UiInspector {
    /// Formats a clean indented human-readable tree dump showing `[RETAINED]`/`[REBUILT]`,
    /// `testId`, bounds, role, label, and primitive count.
    pub fn format_tree_text(&self) -> String {
        let state_wire = self.encode_state_wire_with_debug_fields(true);
        let bytes = clever_ffi::insp_format_tree_text(&state_wire, true);
        decode_export_response("format_tree_text", bytes)
    }

    /// Serializes the current inspector state (metrics, heatmap, and node tree) to valid,
    /// properly escaped JSON with zero external dependencies.
    pub fn to_json_summary(&self) -> String {
        let state_wire = self.encode_state_wire();
        let bytes = clever_ffi::insp_to_json_summary(&state_wire);
        decode_export_response("to_json_summary", bytes)
    }
}

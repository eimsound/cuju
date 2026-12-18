//! Node lookup by test id, text, role, and focus.
//!
//! Pure selector matching, priority ordering, deduplication, and `NodeHandle` resolution live in
//! `native/cuju-testing/clever/src/ui_dsl/query.clvr`; this module marshals the live snapshot
//! across the Clever FFI boundary and preserves all public APIs and error diagnostics.

use cuju_platform::PaintOp;

use crate::clever_ffi;
use crate::ui_dsl::error::TestDslError;
use crate::ui_dsl::harness::UiTestHarness;
use crate::ui_dsl::node::{NodeHandle, UiQuery};

const UI_Q_FIND_TEST_ID_EXACT: u32 = 0;
const UI_Q_FIND_ALL_TEST_ID_EXACT: u32 = 1;
const UI_Q_FIND_ALL_TEST_ID_PREFIX: u32 = 2;
const UI_Q_FIND_TEXT: u32 = 3;
const UI_Q_FIND_ALL_TEXT: u32 = 4;
const UI_Q_FIND_TEXT_CONTAINS: u32 = 5;
const UI_Q_FIND_ALL_TEXT_CONTAINS: u32 = 6;
const UI_Q_FIND_ROLE: u32 = 7;
const UI_Q_FOCUSED: u32 = 8;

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

    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self
            .position
            .checked_add(count)
            .ok_or_else(|| String::from("ui_dsl query wire offset overflow"))?;
        if end > self.buffer.len() {
            return Err(String::from("truncated ui_dsl query wire output"));
        }
        let slice = &self.buffer[self.position..end];
        self.position = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, String> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, String> {
        let bytes = self.take(8)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn lp_string(&mut self) -> Result<String, String> {
        let length = self.u32()? as usize;
        let bytes = self.take(length)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|error| format!("invalid UTF-8 in ui_dsl query wire: {error}"))
    }
}

fn decode_node_handles(wire: &[u8]) -> Result<Vec<NodeHandle>, String> {
    let mut reader = WireReader::new(wire);
    let status = reader.u8()?;
    if status != 0 {
        return Err(format!("ui_dsl query returned error status {status}"));
    }
    let count = reader.u32()? as usize;
    let mut output = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let node_id = reader.u64()?;
        let has_test_id = reader.u8()? != 0;
        let test_id_raw = reader.lp_string()?;
        let test_id = has_test_id.then_some(test_id_raw);
        let label = reader.lp_string()?;
        let value = reader.lp_string()?;
        let role = reader.u32()?;
        let bounds = [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?];
        output.push(NodeHandle {
            node_id,
            test_id,
            label,
            value,
            role,
            bounds,
        });
    }
    Ok(output)
}

impl UiTestHarness {
    /// Executes a [`UiQuery`] and returns the first matching [`NodeHandle`].
    pub fn find(&self, query: &UiQuery) -> Result<NodeHandle, TestDslError> {
        match query {
            UiQuery::TestId(id) => self.find_by_test_id(id),
            UiQuery::TestIdPrefix(prefix) => self
                .find_all_by_test_id(prefix)
                .into_iter()
                .next()
                .ok_or_else(|| TestDslError::NodeNotFound {
                    query: format!("test_id_prefix={prefix:?}"),
                }),
            UiQuery::Text(text) => self.find_by_text(text),
            UiQuery::TextContains(substring) => self.find_by_text_contains(substring),
            UiQuery::Role(role) => self
                .find_by_role(*role)
                .into_iter()
                .next()
                .ok_or_else(|| TestDslError::NodeNotFound {
                    query: format!("role={role}"),
                }),
        }
    }

    /// Executes a [`UiQuery`] and returns all matching [`NodeHandle`]s.
    pub fn find_all(&self, query: &UiQuery) -> Vec<NodeHandle> {
        match query {
            UiQuery::TestId(id) => self.run_query(UI_Q_FIND_ALL_TEST_ID_EXACT, 0, id),
            UiQuery::TestIdPrefix(prefix) => self.find_all_by_test_id(prefix),
            UiQuery::Text(text) => self.run_query(UI_Q_FIND_ALL_TEXT, 0, text),
            UiQuery::TextContains(substring) => {
                self.run_query(UI_Q_FIND_ALL_TEXT_CONTAINS, 0, substring)
            }
            UiQuery::Role(role) => self.find_by_role(*role),
        }
    }

    /// Finds a currently live node by exact `test_id` from the maintained `PaintSinkRecorder`
    /// (preserving live retained `RetainNode` coordinates).
    pub fn find_by_test_id(&self, test_id: &str) -> Result<NodeHandle, TestDslError> {
        self.run_query(UI_Q_FIND_TEST_ID_EXACT, 0, test_id)
            .into_iter()
            .next()
            .ok_or_else(|| TestDslError::NodeNotFound {
                query: format!("test_id={test_id:?}"),
            })
    }

    /// Finds all currently live nodes whose `test_id` matches `prefix_or_exact` (exact matches first).
    pub fn find_all_by_test_id(&self, prefix_or_exact: &str) -> Vec<NodeHandle> {
        self.run_query(UI_Q_FIND_ALL_TEST_ID_PREFIX, 0, prefix_or_exact)
    }

    /// Finds a live node matching `text` across A11y `label`/`value` and `PaintOp::DrawGlyphSpan`
    /// text, strongly preferring exact matches before falling back to substring matches.
    pub fn find_by_text(&self, text: &str) -> Result<NodeHandle, TestDslError> {
        if text.is_empty() {
            return Err(TestDslError::NodeNotFound {
                query: String::from("text=\"\""),
            });
        }
        self.run_query(UI_Q_FIND_TEXT, 0, text)
            .into_iter()
            .next()
            .ok_or_else(|| TestDslError::NodeNotFound {
                query: format!("text={text:?}"),
            })
    }

    /// Finds the first live node whose A11y `label`/`value` or `PaintOp::DrawGlyphSpan` text
    /// contains `substring`.
    pub fn find_by_text_contains(&self, substring: &str) -> Result<NodeHandle, TestDslError> {
        if substring.is_empty() {
            return Err(TestDslError::NodeNotFound {
                query: String::from("text_contains=\"\""),
            });
        }
        self.run_query(UI_Q_FIND_TEXT_CONTAINS, 0, substring)
            .into_iter()
            .next()
            .ok_or_else(|| TestDslError::NodeNotFound {
                query: format!("text_contains={substring:?}"),
            })
    }

    /// Finds all live nodes matching `role` (Cuju wire role constant from `src/core/protocol/a11y.clvr`).
    pub fn find_by_role(&self, role: u32) -> Vec<NodeHandle> {
        self.run_query(UI_Q_FIND_ROLE, role, "")
    }

    /// Returns the currently focused node according to the live A11y tree, if any.
    pub fn focused_node(&self) -> Option<NodeHandle> {
        self.run_query(UI_Q_FOCUSED, 0, "").into_iter().next()
    }

    fn encode_query_snapshot(&self) -> Vec<u8> {
        let live_ids = self.paint_recorder.live_node_ids();
        let mut buffer =
            Vec::with_capacity(64 + live_ids.len() * 64 + self.a11y_tree.nodes.len() * 64);

        match self.a11y_tree.focus_id {
            Some(focus_id) => {
                buffer.push(1);
                push_u64(&mut buffer, focus_id);
            }
            None => {
                buffer.push(0);
                push_u64(&mut buffer, 0);
            }
        }

        // Collect alive paint nodes (in ascending node_id order).
        let live_nodes: Vec<_> = live_ids
            .into_iter()
            .filter_map(|id| self.paint_recorder.node(id).filter(|node| node.alive))
            .collect();
        push_u32(&mut buffer, live_nodes.len() as u32);
        for record in live_nodes {
            push_u64(&mut buffer, record.node_id);
            push_lp_str(&mut buffer, &record.test_id);
            push_u32(&mut buffer, record.x.to_bits());
            push_u32(&mut buffer, record.y.to_bits());
            push_u32(&mut buffer, record.width.to_bits());
            push_u32(&mut buffer, record.height.to_bits());

            let glyph_count = record
                .operations
                .iter()
                .filter(|operation| matches!(operation, PaintOp::DrawGlyphSpan { .. }))
                .count();
            push_u32(&mut buffer, glyph_count as u32);
            for operation in &record.operations {
                if let PaintOp::DrawGlyphSpan { text, .. } = operation {
                    push_lp_str(&mut buffer, text);
                }
            }

            let field_count = record
                .operations
                .iter()
                .filter(|operation| matches!(operation, PaintOp::PlaceTextField { .. }))
                .count();
            push_u32(&mut buffer, field_count as u32);
            for operation in &record.operations {
                if let PaintOp::PlaceTextField { text, .. } = operation {
                    push_lp_str(&mut buffer, text);
                }
            }
        }

        // Encode A11y nodes (in ascending node_id order).
        push_u32(&mut buffer, self.a11y_tree.nodes.len() as u32);
        for node in self.a11y_tree.nodes.values() {
            push_u64(&mut buffer, node.node_id);
            push_u32(&mut buffer, node.role);
            push_u32(&mut buffer, node.flags);
            for &coordinate in &node.bounds {
                push_u32(&mut buffer, coordinate.to_bits());
            }
            push_lp_str(&mut buffer, &node.label);
            push_lp_str(&mut buffer, &node.value);
        }

        buffer
    }

    fn run_query(&self, query_kind: u32, role_parameter: u32, needle: &str) -> Vec<NodeHandle> {
        let snapshot = self.encode_query_snapshot();
        let response =
            clever_ffi::ui_query(&snapshot, query_kind, role_parameter, needle.as_bytes())
                .expect("cuju_testing_ui_query FFI call failed");
        decode_node_handles(&response).expect("cuju_testing_ui_query returned invalid wire payload")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestPaintNode<'a> = (u64, &'a str, [f32; 4], &'a [&'a str], &'a [&'a str]);
    type TestA11yNode<'a> = (u64, u32, u32, [f32; 4], &'a str, &'a str);

    fn build_snapshot(
        focus_id: Option<u64>,
        paint_nodes: &[TestPaintNode<'_>],
        a11y_nodes: &[TestA11yNode<'_>],
    ) -> Vec<u8> {
        let mut buffer = Vec::new();
        match focus_id {
            Some(focused_id) => {
                buffer.push(1);
                push_u64(&mut buffer, focused_id);
            }
            None => {
                buffer.push(0);
                push_u64(&mut buffer, 0);
            }
        }
        push_u32(&mut buffer, paint_nodes.len() as u32);
        for &(node_id, test_id, bounds, spans, fields) in paint_nodes {
            push_u64(&mut buffer, node_id);
            push_lp_str(&mut buffer, test_id);
            for coordinate in bounds {
                push_u32(&mut buffer, coordinate.to_bits());
            }
            push_u32(&mut buffer, spans.len() as u32);
            for span in spans {
                push_lp_str(&mut buffer, span);
            }
            push_u32(&mut buffer, fields.len() as u32);
            for field in fields {
                push_lp_str(&mut buffer, field);
            }
        }
        push_u32(&mut buffer, a11y_nodes.len() as u32);
        for &(node_id, role, flags, bounds, label, value) in a11y_nodes {
            push_u64(&mut buffer, node_id);
            push_u32(&mut buffer, role);
            push_u32(&mut buffer, flags);
            for coordinate in bounds {
                push_u32(&mut buffer, coordinate.to_bits());
            }
            push_lp_str(&mut buffer, label);
            push_lp_str(&mut buffer, value);
        }
        buffer
    }

    #[test]
    fn clever_ui_query_priority_dedup_bounds_and_wire_safety() {
        let snapshot = build_snapshot(
            Some(20),
            &[
                (10, "item.alpha", [1.0, 2.0, 30.0, 15.0], &["He", "llo"], &[]),
                (20, "item.beta", [5.0, 6.0, 40.0, 20.0], &[], &["field-val"]),
                (30, "item", [7.0, 8.0, 50.0, 25.0], &["Submit"], &[]),
                (40, "", [0.0, 0.0, 10.0, 10.0], &["UTF8-你好"], &[]),
            ],
            &[
                // Degenerate zero-height A11y bounds -> must fall back to paint bounds [1,2,30,15]
                (10, 3, 0, [0.0, 0.0, 0.0, 0.0], "Submit", ""),
                // Interactive (flags=1) with valid post-layout bounds -> preferred over node 10
                (20, 4, 1, [12.0, 14.0, 80.0, 28.0], "Submit", ""),
                // A11y-only node (no paint node)
                (50, 4, 2, [f32::NAN, 0.0, 0.0, 0.0], "Ghost", "gval"),
            ],
        );

        // Prefix puts exact match (30) before prefix matches (10, 20) and skips empty test_id (40)
        let prefix_results = decode_node_handles(
            &clever_ffi::ui_query(&snapshot, UI_Q_FIND_ALL_TEST_ID_PREFIX, 0, b"item").unwrap(),
        )
        .unwrap();
        let prefix_ids: Vec<u64> = prefix_results.iter().map(|node| node.node_id).collect();
        assert_eq!(prefix_ids, vec![30, 10, 20]);

        // Empty prefix matches only empty test_id (40)
        let empty_prefix_results = decode_node_handles(
            &clever_ffi::ui_query(&snapshot, UI_Q_FIND_ALL_TEST_ID_PREFIX, 0, b"").unwrap(),
        )
        .unwrap();
        assert_eq!(empty_prefix_results.len(), 1);
        assert_eq!(empty_prefix_results[0].node_id, 40);
        assert_eq!(empty_prefix_results[0].test_id, None);

        // Text exact prefers interactive A11y node 20, using post-layout bounds and paint field fallback value
        let submit_results = decode_node_handles(
            &clever_ffi::ui_query(&snapshot, UI_Q_FIND_TEXT, 0, b"Submit").unwrap(),
        )
        .unwrap();
        assert_eq!(submit_results.len(), 1);
        assert_eq!(submit_results[0].node_id, 20);
        assert_eq!(submit_results[0].bounds, [12.0, 14.0, 80.0, 28.0]);
        assert_eq!(submit_results[0].value, "field-val");

        // Find all text orders: interactive exact (20), remaining exact A11y (10), exact paint (30)
        let all_submit_results = decode_node_handles(
            &clever_ffi::ui_query(&snapshot, UI_Q_FIND_ALL_TEXT, 0, b"Submit").unwrap(),
        )
        .unwrap();
        let all_submit_ids: Vec<u64> = all_submit_results.iter().map(|node| node.node_id).collect();
        assert_eq!(all_submit_ids, vec![20, 10, 30]);
        // Node 10 fell back to paint bounds because its A11y bounds were 0x0
        assert_eq!(all_submit_results[1].bounds, [1.0, 2.0, 30.0, 15.0]);

        // Joined DrawGlyphSpan ("He" + "llo" == "Hello") matches node 10
        let joined_results = decode_node_handles(
            &clever_ffi::ui_query(&snapshot, UI_Q_FIND_TEXT, 0, b"Hello").unwrap(),
        )
        .unwrap();
        assert_eq!(joined_results.len(), 1);
        assert_eq!(joined_results[0].node_id, 10);

        // Multi-byte UTF-8 substring match in PaintSink
        let utf8_results = decode_node_handles(
            &clever_ffi::ui_query(&snapshot, UI_Q_FIND_TEXT_CONTAINS, 0, "你好".as_bytes())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(utf8_results.len(), 1);
        assert_eq!(utf8_results[0].node_id, 40);
        assert_eq!(utf8_results[0].label, "UTF8-你好");

        // PlaceTextField value substring match
        let field_results = decode_node_handles(
            &clever_ffi::ui_query(&snapshot, UI_Q_FIND_TEXT_CONTAINS, 0, b"field-").unwrap(),
        )
        .unwrap();
        assert_eq!(field_results.len(), 1);
        assert_eq!(field_results[0].node_id, 20);

        // Role query returns A11y nodes 20 and 50
        let role_results = decode_node_handles(
            &clever_ffi::ui_query(&snapshot, UI_Q_FIND_ROLE, 4, b"").unwrap(),
        )
        .unwrap();
        let role_ids: Vec<u64> = role_results.iter().map(|node| node.node_id).collect();
        assert_eq!(role_ids, vec![20, 50]);
        assert!(role_results[1].bounds[0].is_nan());
        assert_eq!(role_results[1].value, "gval");

        // Focused query returns node 20
        let focused_results = decode_node_handles(
            &clever_ffi::ui_query(&snapshot, UI_Q_FOCUSED, 0, b"").unwrap(),
        )
        .unwrap();
        assert_eq!(focused_results.len(), 1);
        assert_eq!(focused_results[0].node_id, 20);

        // Truncated input wire returns status=1 cleanly without trapping
        let bad = clever_ffi::ui_query(&[1, 2, 3], UI_Q_FIND_TEXT, 0, b"x").unwrap();
        assert_eq!(bad, vec![1]);
        assert!(decode_node_handles(&bad).is_err());
    }
}

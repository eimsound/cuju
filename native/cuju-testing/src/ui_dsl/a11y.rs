//! Accessibility tree reconstructed from incremental diffs.

use std::collections::BTreeMap;

use cuju_platform::A11yDiffOp;

/// Persistent accessibility node entry accumulated from [`A11yDiffOp`] streams across frames.
#[derive(Clone, Debug, PartialEq)]
pub struct A11yNodeSnapshot {
    pub node_id: u64,
    pub parent_id: u64,
    pub role: u32,
    pub flags: u32,
    pub bounds: [f32; 4],
    pub label: String,
    pub value: String,
    pub children: Vec<u64>,
    pub focused: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct A11yTreeState {
    pub(super) root_id: Option<u64>,
    pub(super) focus_id: Option<u64>,
    pub(super) nodes: BTreeMap<u64, A11yNodeSnapshot>,
}

impl A11yTreeState {
    pub(super) fn apply_diff(&mut self, operations: &[A11yDiffOp]) {
        for operation in operations {
            match operation {
                A11yDiffOp::SetRoot { root_id, focus_id } => {
                    self.root_id = (*root_id != 0).then_some(*root_id);
                    self.set_focus((*focus_id != 0).then_some(*focus_id));
                }
                A11yDiffOp::UpsertNode {
                    node_id,
                    parent_id,
                    role,
                    flags,
                    bounds,
                    children,
                    label,
                    value,
                } => {
                    if *node_id == 0 {
                        continue;
                    }
                    let focused = self.focus_id == Some(*node_id);
                    self.nodes.insert(
                        *node_id,
                        A11yNodeSnapshot {
                            node_id: *node_id,
                            parent_id: *parent_id,
                            role: *role,
                            flags: *flags,
                            bounds: *bounds,
                            label: label.clone(),
                            value: value.clone(),
                            children: children.clone(),
                            focused,
                        },
                    );
                }
                A11yDiffOp::RemoveNode { node_id } => {
                    self.nodes.remove(node_id);
                    for node in self.nodes.values_mut() {
                        node.children.retain(|&child_id| child_id != *node_id);
                    }
                    if self.focus_id == Some(*node_id) {
                        self.set_focus(self.root_id);
                    }
                    if self.root_id == Some(*node_id) {
                        self.root_id = None;
                        self.set_focus(None);
                    }
                }
                A11yDiffOp::SetFocus { node_id } => {
                    self.set_focus((*node_id != 0).then_some(*node_id));
                }
            }
        }
    }

    fn set_focus(&mut self, new_focus: Option<u64>) {
        if let Some(previous) = self.focus_id
            && let Some(node) = self.nodes.get_mut(&previous)
        {
            node.focused = false;
        }
        self.focus_id = new_focus;
        if let Some(current) = self.focus_id
            && let Some(node) = self.nodes.get_mut(&current)
        {
            node.focused = true;
        }
    }
}

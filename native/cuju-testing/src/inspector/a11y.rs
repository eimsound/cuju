//! Accessibility metadata mirror record and canonical role name lookup.

#[derive(Clone, Debug)]
pub(super) struct A11yEntry {
    pub(super) role: u32,
    pub(super) flags: u32,
    pub(super) bounds: [f32; 4],
    pub(super) label: String,
    pub(super) value: String,
}

pub use cuju_platform::a11y_role_name;

//! High-level declarative UI testing DSL ([`UiTestHarness`]) built over [`CleverApp`],
//! [`SoftwareRenderer`], [`PaintSinkRecorder`], and incremental [`A11yDiffOp`] trees, with
//! built-in `stepFast == stepNaive` pixel parity verification (`ADR-007` / `ADR-013`).
//!
//! [`CleverApp`]: cuju_abi::CleverApp
//! [`SoftwareRenderer`]: crate::SoftwareRenderer
//! [`PaintSinkRecorder`]: crate::PaintSinkRecorder
//! [`A11yDiffOp`]: cuju_platform::A11yDiffOp

mod a11y;
mod actions;
mod assertions;
mod error;
mod harness;
mod node;
mod query;
mod step;

pub use a11y::A11yNodeSnapshot;
pub use error::TestDslError;
pub use harness::UiTestHarness;
pub use node::{FrameSummary, NodeHandle, NodeRef, UiQuery};

pub use cuju_platform::{
    RENDER_FLAG_DISABLE_MEMO, RENDER_FLAG_DISABLE_PATCH, RENDER_FLAG_FORCE_FULL_REBUILD,
};

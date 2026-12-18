//! `TestDslError` and its conversions.

use std::fmt;

use cuju_abi::AbiError;
use cuju_platform::{CodecError, PlatformError};

use crate::imaging::ImageDiffReport;

/// Errors produced by [`UiTestHarness`] operations, queries, assertions, or parity checks.
///
/// [`UiTestHarness`]: crate::UiTestHarness
#[derive(Clone, Debug, PartialEq)]
pub enum TestDslError {
    /// Underlying Clever ABI / dynamic library / trap error.
    Abi(AbiError),
    /// Wire protocol decoding error.
    Codec(CodecError),
    /// Renderer or PaintSink error.
    Platform(PlatformError),
    /// Invalid (zero) surface dimensions supplied to constructor or resize.
    InvalidDimensions { width: u32, height: u32 },
    /// A node selector matched no live node.
    NodeNotFound { query: String },
    /// A declarative UI assertion failed.
    AssertionFailed { message: String },
    /// Expected window title did not match the latest `PlatformCmd::SetTitle`.
    WindowTitleMismatch { expected: String, actual: String },
    /// Framebuffer RGBA snapshot differed from expected pixels beyond tolerance.
    SnapshotMismatch { report: ImageDiffReport },
    /// Built-in `stepFast == stepNaive` differential parity check detected a pixel mismatch.
    ParityMismatch {
        frame_id: u64,
        max_channel_difference: u8,
        mismatch_pixels: usize,
    },
    /// `save_state` -> `load_state` -> `pump_frame` state roundtrip assertion failed.
    StateRoundtripFailed { reason: String },
}

impl fmt::Display for TestDslError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Abi(error) => write!(formatter, "ABI error: {error}"),
            Self::Codec(error) => write!(formatter, "codec error: {error}"),
            Self::Platform(error) => write!(formatter, "platform error: {error}"),
            Self::InvalidDimensions { width, height } => {
                write!(formatter, "invalid viewport dimensions: {width}x{height}")
            }
            Self::NodeNotFound { query } => {
                write!(formatter, "UI node not found for query `{query}`")
            }
            Self::AssertionFailed { message } => {
                write!(formatter, "UI assertion failed: {message}")
            }
            Self::WindowTitleMismatch { expected, actual } => write!(
                formatter,
                "window title mismatch: expected {expected:?}, got {actual:?}"
            ),
            Self::SnapshotMismatch { report } => write!(formatter, "snapshot mismatch: {report}"),
            Self::ParityMismatch {
                frame_id,
                max_channel_difference,
                mismatch_pixels,
            } => write!(
                formatter,
                "stepFast == stepNaive parity mismatch on frame #{frame_id}: {mismatch_pixels} mismatched pixels (max_channel_diff={max_channel_difference})"
            ),
            Self::StateRoundtripFailed { reason } => {
                write!(formatter, "state roundtrip failed: {reason}")
            }
        }
    }
}

impl std::error::Error for TestDslError {}

impl From<AbiError> for TestDslError {
    fn from(error: AbiError) -> Self {
        Self::Abi(error)
    }
}

impl From<CodecError> for TestDslError {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

impl From<PlatformError> for TestDslError {
    fn from(error: PlatformError) -> Self {
        Self::Platform(error)
    }
}

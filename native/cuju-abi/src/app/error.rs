//! Error type shared by `CleverApp`, `.so` compilation/loading, and wire decoding.

use std::fmt;

use cuju_platform::CodecError;

use crate::TrapError;

/// Errors produced by [`CleverApp`](crate::CleverApp), dynamic `.so` compilation/loading, or wire decoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AbiError {
    /// A Clever exported function trapped under `--trap=return`; runtime state was reset.
    Trap(u32),
    /// A Clever exported function returned a non-zero application status code.
    AppError { function: &'static str, code: u32 },
    /// The loaded `.so` reported an incompatible `cuju_abi_version`.
    AbiVersionMismatch { expected: u32, actual: u32 },
    /// Loading the shared library or resolving a required ABI symbol failed.
    LibraryLoad(String),
    /// Compiling a `.clvr` entry point into a shared library failed.
    CompileFailed(String),
    /// Decoding an emitted binary frame stream failed.
    Codec(CodecError),
    /// `reload_dynamic` was called on a statically linked `CleverApp`.
    NotDynamic,
    /// An operation was invoked while no dynamic `.so` was loaded (e.g. after a failed reload).
    Unloaded,
}

impl fmt::Display for AbiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Trap(code) => write!(formatter, "clever runtime trapped with status {code}"),
            Self::AppError { function, code } => {
                write!(
                    formatter,
                    "{function} returned application error code {code}"
                )
            }
            Self::AbiVersionMismatch { expected, actual } => write!(
                formatter,
                "cuju ABI version mismatch: expected {expected}, got {actual}"
            ),
            Self::LibraryLoad(message) => {
                write!(
                    formatter,
                    "failed to load dynamic Clever library: {message}"
                )
            }
            Self::CompileFailed(message) => {
                write!(formatter, "failed to compile Clever library: {message}")
            }
            Self::Codec(error) => write!(formatter, "protocol decode error: {error}"),
            Self::NotDynamic => write!(formatter, "reload_dynamic requires a dynamic CleverApp"),
            Self::Unloaded => write!(formatter, "dynamic CleverApp has no loaded library"),
        }
    }
}

impl std::error::Error for AbiError {}

impl From<TrapError> for AbiError {
    fn from(error: TrapError) -> Self {
        Self::Trap(error.code)
    }
}

impl From<CodecError> for AbiError {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

//! `RunnerError` and its conversions.

use std::fmt;

use cuju_abi::AbiError;
use cuju_platform::{CodecError, PlatformError};

use crate::cli::CliError;

/// Unified error type returned by `cuju-runner` entry points.
#[derive(Debug)]
pub enum RunnerError {
    Cli(CliError),
    Abi(AbiError),
    Platform(PlatformError),
    Codec(CodecError),
    Io(std::io::Error),
    Message(String),
    /// A run without `--hot-reload` asked for the statically linked app, but this build of
    /// `cuju-runner` was compiled without its `static-app` feature.
    StaticAppNotLinked,
}

impl fmt::Display for RunnerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cli(error) => write!(formatter, "{error}"),
            Self::Abi(error) => write!(formatter, "{error}"),
            Self::Platform(error) => write!(formatter, "{error}"),
            Self::Codec(error) => write!(formatter, "{error}"),
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Message(message) => formatter.write_str(message),
            Self::StaticAppNotLinked => formatter.write_str(
                "this cuju-runner was built without the `static-app` feature, so it has no \
                 statically linked app; run with `--hot-reload` or rebuild with \
                 `--features static-app`",
            ),
        }
    }
}

impl std::error::Error for RunnerError {}

impl From<CliError> for RunnerError {
    fn from(error: CliError) -> Self {
        Self::Cli(error)
    }
}

impl From<AbiError> for RunnerError {
    fn from(error: AbiError) -> Self {
        Self::Abi(error)
    }
}

impl From<PlatformError> for RunnerError {
    fn from(error: PlatformError) -> Self {
        Self::Platform(error)
    }
}

impl From<CodecError> for RunnerError {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

impl From<std::io::Error> for RunnerError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

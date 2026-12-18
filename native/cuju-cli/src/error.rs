//! Unified error type for `cuju-cli`.

use std::fmt;
use std::path::PathBuf;

use cuju_abi::AbiError;
use cuju_platform::AssetError;
use cuju_testing::TestDslError;

/// Unified error type returned by `cuju` CLI parsing, manifest loading, codegen, and commands.
#[derive(Debug)]
pub enum CliError {
    /// Invalid CLI flag, missing argument, or unknown subcommand.
    Usage(String),
    /// Invalid or malformed `cuju.toml` or `clever.toml` manifest.
    Manifest {
        path: PathBuf,
        line: Option<usize>,
        message: String,
    },
    /// Validation error (e.g. path traversal, invalid app ID, invalid identifier).
    Validation(String),
    /// Filesystem or OS I/O error.
    Io {
        context: String,
        source: std::io::Error,
    },
    /// External toolchain subprocess (`clever`, `clang`, `ar`, `cargo`, `clever-i18n`) failed.
    Process {
        program: String,
        status: Option<i32>,
        stderr: String,
    },
    /// `clever-i18n` tool discovery or invocation error.
    I18n(String),
    /// ABI shim, AssetId, or packaging metadata generation error.
    Codegen(String),
    /// Underlying `cuju-abi` compile/load/trap error.
    Abi(AbiError),
    /// Underlying `cuju-testing` declarative UI harness error.
    Test(TestDslError),
    /// Underlying `cuju-platform` asset validation error.
    Asset(AssetError),
}

impl CliError {
    pub fn usage(message: impl Into<String>) -> Self {
        Self::Usage(message.into())
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::Validation(message.into())
    }

    pub fn manifest(
        path: impl Into<PathBuf>,
        line: Option<usize>,
        message: impl Into<String>,
    ) -> Self {
        Self::Manifest {
            path: path.into(),
            line,
            message: message.into(),
        }
    }

    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    pub fn process(
        program: impl Into<String>,
        status: Option<i32>,
        stderr: impl Into<String>,
    ) -> Self {
        Self::Process {
            program: program.into(),
            status,
            stderr: stderr.into(),
        }
    }

    pub fn i18n(message: impl Into<String>) -> Self {
        Self::I18n(message.into())
    }

    pub fn codegen(message: impl Into<String>) -> Self {
        Self::Codegen(message.into())
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message) => write!(formatter, "usage error: {message}"),
            Self::Manifest {
                path,
                line: Some(line),
                message,
            } => write!(formatter, "{}:{line}: {message}", path.display()),
            Self::Manifest {
                path,
                line: None,
                message,
            } => write!(formatter, "{}: {message}", path.display()),
            Self::Validation(message) => write!(formatter, "validation error: {message}"),
            Self::Io { context, source } => write!(formatter, "{context}: {source}"),
            Self::Process {
                program,
                status: Some(code),
                stderr,
            } => {
                if stderr.trim().is_empty() {
                    write!(formatter, "`{program}` exited with status {code}")
                } else {
                    write!(
                        formatter,
                        "`{program}` exited with status {code}:\n{}",
                        stderr.trim()
                    )
                }
            }
            Self::Process {
                program,
                status: None,
                stderr,
            } => {
                if stderr.trim().is_empty() {
                    write!(formatter, "`{program}` terminated abnormally")
                } else {
                    write!(
                        formatter,
                        "`{program}` terminated abnormally:\n{}",
                        stderr.trim()
                    )
                }
            }
            Self::I18n(message) => write!(formatter, "i18n error: {message}"),
            Self::Codegen(message) => write!(formatter, "codegen error: {message}"),
            Self::Abi(error) => write!(formatter, "ABI error: {error}"),
            Self::Test(error) => write!(formatter, "test error: {error}"),
            Self::Asset(error) => write!(formatter, "asset error: {error}"),
        }
    }
}

impl std::error::Error for CliError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Abi(error) => Some(error),
            Self::Test(error) => Some(error),
            Self::Asset(error) => Some(error),
            _ => None,
        }
    }
}

impl From<AbiError> for CliError {
    fn from(error: AbiError) -> Self {
        Self::Abi(error)
    }
}

impl From<TestDslError> for CliError {
    fn from(error: TestDslError) -> Self {
        Self::Test(error)
    }
}

impl From<AssetError> for CliError {
    fn from(error: AssetError) -> Self {
        Self::Asset(error)
    }
}

//! Decode errors shared by every Cuju binary wire codec.

use std::fmt;

/// Errors returned while decoding binary Cuju wire streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodecError {
    /// The byte stream ended before an expected field or payload completed.
    UnexpectedEof { needed: usize, remaining: usize },
    /// A stream header contained an unexpected magic value.
    InvalidMagic { expected: u32, actual: u32 },
    /// A stream header declared an unsupported format version.
    UnsupportedVersion { expected: u32, actual: u32 },
    /// A batch header declared an unexpected batch tag.
    InvalidBatchTag { expected: u32, actual: u32 },
    /// A framed record had an unrecognized opcode for its stream.
    UnknownOpcode { stream: &'static str, opcode: u8 },
    /// A framed record's declared `payload_len` did not match its decoded fields.
    InvalidPayloadLength {
        stream: &'static str,
        opcode: u8,
        expected: usize,
        actual: usize,
    },
    /// Unexpected bytes remained after the declared end of a stream.
    TrailingBytes { count: usize },
    /// A length-prefixed string payload was not valid UTF-8.
    InvalidUtf8 { stream: &'static str, opcode: u8 },
    /// A declared element count overflowed `usize` byte calculations.
    LengthOverflow { stream: &'static str },
    /// A field held a number that stands for nothing.
    InvalidValue { field: &'static str, value: u32 },
}

impl fmt::Display for CodecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof { needed, remaining } => write!(
                formatter,
                "unexpected end of stream: needed {needed} bytes, had {remaining}"
            ),
            Self::InvalidMagic { expected, actual } => write!(
                formatter,
                "invalid magic: expected 0x{expected:08x}, got 0x{actual:08x}"
            ),
            Self::UnsupportedVersion { expected, actual } => {
                write!(
                    formatter,
                    "unsupported version: expected {expected}, got {actual}"
                )
            }
            Self::InvalidBatchTag { expected, actual } => {
                write!(
                    formatter,
                    "invalid batch tag: expected {expected}, got {actual}"
                )
            }
            Self::UnknownOpcode { stream, opcode } => {
                write!(formatter, "unknown {stream} opcode: {opcode}")
            }
            Self::InvalidPayloadLength {
                stream,
                opcode,
                expected,
                actual,
            } => write!(
                formatter,
                "invalid payload length for {stream} opcode {opcode}: expected {expected} bytes, got {actual}"
            ),
            Self::TrailingBytes { count } => {
                write!(
                    formatter,
                    "unexpected {count} trailing bytes at end of stream"
                )
            }
            Self::InvalidUtf8 { stream, opcode } => {
                write!(
                    formatter,
                    "invalid UTF-8 string in {stream} opcode {opcode}"
                )
            }
            Self::LengthOverflow { stream } => {
                write!(
                    formatter,
                    "length calculation overflowed while decoding {stream}"
                )
            }
            Self::InvalidValue { field, value } => write!(formatter, "invalid {field}: {value}"),
        }
    }
}

impl std::error::Error for CodecError {}

//! `CJEF` batch header, record framing, and payload reader/writer primitives.

use crate::protocol::CodecError;

/// Wire magic for Cuju effect/event batches (`"CJEF"` in big-endian hex, written LE as `46 45 4A 43`).
pub const EFFECT_WIRE_MAGIC: u32 = 0x434A_4546;

/// Wire version for Cuju effect/event batches.
pub const EFFECT_WIRE_VERSION: u32 = 1;

/// Batch tag identifying a host-bound `EffectCmd` batch (`Clever -> Host`).
pub const EFFECT_BATCH_CMD: u32 = 1;

/// Batch tag identifying a core-bound `EffectEvent` batch (`Host -> Clever`).
pub const EFFECT_BATCH_EVENT: u32 = 2;

/// Fixed byte length of the effect wire header (`magic`, `version`, `batch_tag`, `count`).
pub const EFFECT_WIRE_HEADER_BYTES: usize = 16;

/// Minimum byte length of any valid effect/event record (6-byte header + 8-byte `task_id`).
pub const EFFECT_MIN_RECORD_BYTES: usize = 14;

/// Fixed byte length of each effect/event record header (`op: u8`, `flags: u8`, `payload_len: u32`).
const EFFECT_RECORD_HEADER_BYTES: usize = 6;

/// Hard upper bound on item count per batch to prevent OOM DoS on forged headers.
pub const EFFECT_MAX_BATCH_ITEMS: u32 = 65_536;

pub(super) fn push_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

pub(super) fn push_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_le_bytes());
}

pub(super) fn push_bytes(output: &mut Vec<u8>, data: &[u8]) {
    let length = u32::try_from(data.len()).expect("effect byte slice exceeds u32::MAX");
    push_u32(output, length);
    output.extend_from_slice(data);
}

pub(super) fn push_str(output: &mut Vec<u8>, text: &str) {
    push_bytes(output, text.as_bytes());
}

pub(super) fn write_record(
    output: &mut Vec<u8>,
    opcode: u8,
    flags: u8,
    write_body: impl FnOnce(&mut Vec<u8>),
) {
    let header_position = output.len();
    output.push(opcode);
    output.push(flags);
    output.extend_from_slice(&[0u8; 4]);
    let body_start = output.len();
    write_body(output);
    let payload_length =
        u32::try_from(output.len() - body_start).expect("effect record payload exceeds u32::MAX");
    output[header_position + 2..header_position + 6].copy_from_slice(&payload_length.to_le_bytes());
}

pub(super) fn read_batch_header<'a>(
    bytes: &'a [u8],
    expected_tag: u32,
    stream: &'static str,
) -> Result<(usize, EffectStreamReader<'a>), CodecError> {
    if bytes.len() < EFFECT_WIRE_HEADER_BYTES {
        return Err(CodecError::UnexpectedEof {
            needed: EFFECT_WIRE_HEADER_BYTES,
            remaining: bytes.len(),
        });
    }
    let magic = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    if magic != EFFECT_WIRE_MAGIC {
        return Err(CodecError::InvalidMagic {
            expected: EFFECT_WIRE_MAGIC,
            actual: magic,
        });
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if version != EFFECT_WIRE_VERSION {
        return Err(CodecError::UnsupportedVersion {
            expected: EFFECT_WIRE_VERSION,
            actual: version,
        });
    }
    let batch_tag = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    if batch_tag != expected_tag {
        return Err(CodecError::InvalidBatchTag {
            expected: expected_tag,
            actual: batch_tag,
        });
    }
    let count_u32 = u32::from_le_bytes(bytes[12..16].try_into().unwrap());
    if count_u32 > EFFECT_MAX_BATCH_ITEMS {
        return Err(CodecError::LengthOverflow { stream });
    }
    let count = count_u32 as usize;
    let remaining = bytes.len() - EFFECT_WIRE_HEADER_BYTES;
    if count > remaining / EFFECT_RECORD_HEADER_BYTES {
        return Err(CodecError::UnexpectedEof {
            needed: count.saturating_mul(EFFECT_RECORD_HEADER_BYTES),
            remaining,
        });
    }
    Ok((
        count,
        EffectStreamReader {
            bytes: &bytes[EFFECT_WIRE_HEADER_BYTES..],
            position: 0,
        },
    ))
}

pub(super) struct EffectStreamReader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> EffectStreamReader<'a> {
    pub(super) fn remaining(&self) -> usize {
        self.bytes.len() - self.position
    }

    pub(super) fn next_record(&mut self) -> Result<(u8, u8, EffectPayloadReader<'a>), CodecError> {
        let remaining = self.remaining();
        if remaining < 6 {
            return Err(CodecError::UnexpectedEof {
                needed: 6,
                remaining,
            });
        }
        let opcode = self.bytes[self.position];
        let flags = self.bytes[self.position + 1];
        let payload_length = u32::from_le_bytes(
            self.bytes[self.position + 2..self.position + 6]
                .try_into()
                .unwrap(),
        ) as usize;
        self.position += 6;
        let remaining_after_header = self.remaining();
        if payload_length > remaining_after_header {
            return Err(CodecError::UnexpectedEof {
                needed: payload_length,
                remaining: remaining_after_header,
            });
        }
        let slice = &self.bytes[self.position..self.position + payload_length];
        self.position += payload_length;
        Ok((opcode, flags, EffectPayloadReader::new(slice)))
    }
}

pub(super) struct EffectPayloadReader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> EffectPayloadReader<'a> {
    pub(super) const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    pub(super) fn remaining(&self) -> usize {
        self.bytes.len() - self.position
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], CodecError> {
        let remaining = self.remaining();
        if count > remaining {
            return Err(CodecError::UnexpectedEof {
                needed: count,
                remaining,
            });
        }
        let output = &self.bytes[self.position..self.position + count];
        self.position += count;
        Ok(output)
    }

    pub(super) fn read_u8(&mut self) -> Result<u8, CodecError> {
        Ok(self.take(1)?[0])
    }

    pub(super) fn read_u32(&mut self) -> Result<u32, CodecError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    pub(super) fn read_u64(&mut self) -> Result<u64, CodecError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    pub(super) fn read_bytes(&mut self) -> Result<Vec<u8>, CodecError> {
        let length = self.read_u32()? as usize;
        Ok(self.take(length)?.to_vec())
    }

    pub(super) fn read_str(
        &mut self,
        stream: &'static str,
        opcode: u8,
    ) -> Result<String, CodecError> {
        let length = self.read_u32()? as usize;
        let slice = self.take(length)?;
        std::str::from_utf8(slice)
            .map(str::to_owned)
            .map_err(|_| CodecError::InvalidUtf8 { stream, opcode })
    }

    pub(super) fn expect_empty(&self, stream: &'static str, opcode: u8) -> Result<(), CodecError> {
        if self.remaining() != 0 {
            return Err(CodecError::InvalidPayloadLength {
                stream,
                opcode,
                expected: self.position,
                actual: self.bytes.len(),
            });
        }
        Ok(())
    }
}

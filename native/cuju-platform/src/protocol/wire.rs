//! Framed record reader/writer primitives shared by all protocol streams.

use super::error::CodecError;

pub(super) struct StreamReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> StreamReader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    pub(super) fn next_record(
        &mut self,
    ) -> Result<Option<(u8, u8, PayloadReader<'a>)>, CodecError> {
        let remaining = self.bytes.len().saturating_sub(self.offset);
        if remaining == 0 {
            return Ok(None);
        }
        if remaining < 6 {
            return Err(CodecError::UnexpectedEof {
                needed: 6,
                remaining,
            });
        }
        let opcode = self.bytes[self.offset];
        let flags = self.bytes[self.offset + 1];
        let length = u32::from_le_bytes([
            self.bytes[self.offset + 2],
            self.bytes[self.offset + 3],
            self.bytes[self.offset + 4],
            self.bytes[self.offset + 5],
        ]) as usize;
        self.offset += 6;

        let payload_remaining = self.bytes.len().saturating_sub(self.offset);
        if payload_remaining < length {
            return Err(CodecError::UnexpectedEof {
                needed: length,
                remaining: payload_remaining,
            });
        }
        let payload = &self.bytes[self.offset..self.offset + length];
        self.offset += length;
        Ok(Some((opcode, flags, PayloadReader::new(payload))))
    }
}

pub(super) struct PayloadReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> PayloadReader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    pub(super) fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.offset)
    }

    pub(super) fn expect_len(
        &self,
        stream: &'static str,
        opcode: u8,
        expected: usize,
    ) -> Result<(), CodecError> {
        if self.bytes.len() != expected {
            return Err(CodecError::InvalidPayloadLength {
                stream,
                opcode,
                expected,
                actual: self.bytes.len(),
            });
        }
        Ok(())
    }

    pub(super) fn expect_empty(&self, stream: &'static str, opcode: u8) -> Result<(), CodecError> {
        if self.remaining() != 0 {
            return Err(CodecError::InvalidPayloadLength {
                stream,
                opcode,
                expected: self.offset,
                actual: self.bytes.len(),
            });
        }
        Ok(())
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], CodecError> {
        let remaining = self.remaining();
        if remaining < count {
            return Err(CodecError::UnexpectedEof {
                needed: count,
                remaining,
            });
        }
        let slice = &self.bytes[self.offset..self.offset + count];
        self.offset += count;
        Ok(slice)
    }

    pub(super) fn read_u8(&mut self) -> Result<u8, CodecError> {
        Ok(self.take(1)?[0])
    }

    pub(super) fn read_u32(&mut self) -> Result<u32, CodecError> {
        let slice = self.take(4)?;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    pub(super) fn read_u64(&mut self) -> Result<u64, CodecError> {
        let slice = self.take(8)?;
        Ok(u64::from_le_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]))
    }

    pub(super) fn read_f32(&mut self) -> Result<f32, CodecError> {
        Ok(f32::from_le_bytes(self.read_u32()?.to_le_bytes()))
    }

    pub(super) fn read_f32_arr<const N: usize>(&mut self) -> Result<[f32; N], CodecError> {
        let mut output = [0.0f32; N];
        for slot in &mut output {
            *slot = self.read_f32()?;
        }
        Ok(output)
    }

    pub(super) fn read_bytes_slice(&mut self) -> Result<&'a [u8], CodecError> {
        let length = self.read_u32()? as usize;
        self.take(length)
    }

    pub(super) fn read_bytes_prefixed(&mut self) -> Result<Vec<u8>, CodecError> {
        Ok(self.read_bytes_slice()?.to_vec())
    }

    pub(super) fn read_str(
        &mut self,
        stream: &'static str,
        opcode: u8,
    ) -> Result<String, CodecError> {
        let slice = self.read_bytes_slice()?;
        std::str::from_utf8(slice)
            .map(str::to_owned)
            .map_err(|_| CodecError::InvalidUtf8 { stream, opcode })
    }
}

pub(super) fn write_record(
    output: &mut Vec<u8>,
    opcode: u8,
    flags: u8,
    build_payload: impl FnOnce(&mut Vec<u8>),
) {
    output.push(opcode);
    output.push(flags);
    let length_offset = output.len();
    output.extend_from_slice(&0u32.to_le_bytes());
    let payload_start = output.len();
    build_payload(output);
    let payload_length =
        u32::try_from(output.len() - payload_start).expect("record payload exceeds u32::MAX");
    output[length_offset..length_offset + 4].copy_from_slice(&payload_length.to_le_bytes());
}

pub(super) fn push_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

pub(super) fn push_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_le_bytes());
}

pub(super) fn push_f32(output: &mut Vec<u8>, value: f32) {
    output.extend_from_slice(&value.to_le_bytes());
}

pub(super) fn push_f32_arr<const N: usize>(output: &mut Vec<u8>, values: &[f32; N]) {
    for &value in values {
        push_f32(output, value);
    }
}

pub(super) fn push_bytes(output: &mut Vec<u8>, bytes: &[u8]) {
    let length = u32::try_from(bytes.len()).expect("byte slice exceeds u32::MAX");
    push_u32(output, length);
    output.extend_from_slice(bytes);
}

pub(super) fn push_str(output: &mut Vec<u8>, text: &str) {
    push_bytes(output, text.as_bytes());
}

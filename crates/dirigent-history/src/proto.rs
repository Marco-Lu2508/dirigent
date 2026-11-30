//! A protobuf wire-format reader for stores that keep messages as binary blobs.
//!
//! The reader knows nothing about message schemas: it yields `(field number, value)` pairs and leaves the field
//! meanings to the caller, which matches on field numbers the way the agent's own schema does. Groups (wire
//! types 3 and 4) and any other malformed input are errors, never panics, and a varint longer than ten bytes is
//! rejected.

use std::fmt;

/// A decoded field value. The variant is the wire type; the caller decides what the bytes mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    /// Wire type 0: int32, int64, uint64, sint64 (zig-zag), bool, enum.
    Varint(u64),
    /// Wire type 1: fixed64, sfixed64, double (raw bits).
    Fixed64(u64),
    /// Wire type 2: string, bytes, embedded message, packed repeated field.
    Bytes(&'a [u8]),
    /// Wire type 5: fixed32, sfixed32, float (raw bits).
    Fixed32(u32),
}

/// Why a message could not be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProtoError {
    /// The buffer ended in the middle of a field.
    #[error("truncated protobuf field")]
    Truncated,
    /// A varint runs past its maximum length of ten bytes.
    #[error("protobuf varint longer than 10 bytes")]
    VarintTooLong,
    /// A group start or end (wire types 3 and 4), or a wire type that does not exist.
    #[error("unsupported protobuf wire type {0}")]
    UnsupportedWireType(u8),
    /// A field number of zero, or one that does not fit in 29 bits.
    #[error("invalid protobuf field number")]
    InvalidFieldNumber,
}

/// Iterates the fields of one encoded message in order. Yields `Err` once and then stops.
#[derive(Clone)]
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    failed: bool,
}

impl fmt::Debug for Reader<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reader").field("len", &self.buf.len()).field("pos", &self.pos).finish()
    }
}

impl<'a> Iterator for Reader<'a> {
    type Item = Result<(u32, Value<'a>), ProtoError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_field()
    }
}

impl<'a> Reader<'a> {
    /// A reader over one message's bytes.
    #[must_use]
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0, failed: false }
    }

    /// The next field, `None` at a clean end of the message, or the error that stopped decoding.
    pub fn next_field(&mut self) -> Option<Result<(u32, Value<'a>), ProtoError>> {
        if self.failed || self.pos >= self.buf.len() {
            return None;
        }
        let result = self.decode_field();
        if result.is_err() {
            self.failed = true;
        }
        Some(result)
    }

    fn decode_field(&mut self) -> Result<(u32, Value<'a>), ProtoError> {
        let key = self.varint()?;
        let wire_type = u8::try_from(key & 0x7).unwrap_or(u8::MAX);
        let field = u32::try_from(key >> 3).map_err(|_| ProtoError::InvalidFieldNumber)?;
        if field == 0 || field >= (1 << 29) {
            return Err(ProtoError::InvalidFieldNumber);
        }
        let value = match wire_type {
            0 => Value::Varint(self.varint()?),
            1 => Value::Fixed64(u64::from_le_bytes(self.take::<8>()?)),
            2 => {
                let len = usize::try_from(self.varint()?).map_err(|_| ProtoError::Truncated)?;
                Value::Bytes(self.slice(len)?)
            }
            5 => Value::Fixed32(u32::from_le_bytes(self.take::<4>()?)),
            other => return Err(ProtoError::UnsupportedWireType(other)),
        };
        Ok((field, value))
    }

    fn varint(&mut self) -> Result<u64, ProtoError> {
        let mut out: u64 = 0;
        for shift in (0..70).step_by(7) {
            let byte = *self.buf.get(self.pos).ok_or(ProtoError::Truncated)?;
            self.pos += 1;
            out |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(ProtoError::VarintTooLong)
    }

    fn slice(&mut self, len: usize) -> Result<&'a [u8], ProtoError> {
        let end = self.pos.checked_add(len).ok_or(ProtoError::Truncated)?;
        let bytes = self.buf.get(self.pos..end).ok_or(ProtoError::Truncated)?;
        self.pos = end;
        Ok(bytes)
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], ProtoError> {
        let bytes = self.slice(N)?;
        let mut out = [0u8; N];
        out.copy_from_slice(bytes);
        Ok(out)
    }
}

/// Every field of `buf` with number `field`, in order. A decode error ends the list; the fields read before it
/// are kept, so a truncated tail does not hide the fields before it.
pub fn all_fields(buf: &[u8], field: u32) -> impl Iterator<Item = Value<'_>> {
    Reader::new(buf)
        .map_while(Result::ok)
        .filter_map(move |(number, value)| (number == field).then_some(value))
}

/// The first length-delimited value of `field`, as bytes (an embedded message or a `bytes` field).
#[must_use]
pub fn first_bytes(buf: &[u8], field: u32) -> Option<&[u8]> {
    all_bytes(buf, field).next()
}

/// Every length-delimited value of `field`, in order (repeated messages, repeated strings).
pub fn all_bytes(buf: &[u8], field: u32) -> impl Iterator<Item = &[u8]> {
    all_fields(buf, field).filter_map(|value| match value {
        Value::Bytes(bytes) => Some(bytes),
        _ => None,
    })
}

/// The first length-delimited value of `field` read as UTF-8; `None` when it is not valid UTF-8.
#[must_use]
pub fn first_str(buf: &[u8], field: u32) -> Option<&str> {
    std::str::from_utf8(first_bytes(buf, field)?).ok()
}

/// The first varint of `field`.
#[must_use]
pub fn first_varint(buf: &[u8], field: u32) -> Option<u64> {
    all_fields(buf, field).find_map(|value| match value {
        Value::Varint(number) => Some(number),
        _ => None,
    })
}

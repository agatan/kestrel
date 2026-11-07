//! Minimal proto2 wire-format reader (only what the Kotlin metadata messages need).
//!
//! Semantics follow the protobuf-java 2.6 lite runtime that Kotlin uses:
//! - repeated scalar fields accept both packed and unpacked encodings,
//! - a known field number with an unexpected wire type is treated as unknown and skipped,
//! - unknown enum values leave the field unset,
//! - missing `required` fields are an error,
//! - strings are decoded as UTF-8 with replacement of malformed sequences (`new String(b, UTF_8)`),
//! - nesting is limited (protobuf-java's default recursion limit is 100).
//!
//! Deviation: a non-repeated message field occurring twice replaces the earlier value instead of
//! being merged into it. Kotlin's serializer never emits that.

use crate::error::{Error, Result};

pub(crate) const VARINT: u32 = 0;
pub(crate) const FIXED64: u32 = 1;
pub(crate) const LEN: u32 = 2;
const START_GROUP: u32 = 3;
const END_GROUP: u32 = 4;
pub(crate) const FIXED32: u32 = 5;

const RECURSION_LIMIT: u32 = 100;

/// A protobuf message decodable from bytes.
pub trait Message: Sized {
    #[doc(hidden)]
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self>;

    /// Parses a whole buffer as one message (`parseFrom`).
    fn parse_from(bytes: &[u8]) -> Result<Self> {
        Self::decode(&mut ProtoReader::new(bytes))
    }
}

#[doc(hidden)]
pub struct ProtoReader<'a> {
    data: &'a [u8],
    pos: usize,
    base: usize,
    depth: u32,
}

impl<'a> ProtoReader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        ProtoReader {
            data,
            pos: 0,
            base: 0,
            depth: 0,
        }
    }

    pub(crate) fn error(&self, reason: impl Into<String>) -> Error {
        Error::MalformedProtobuf {
            offset: self.base + self.pos,
            reason: reason.into(),
        }
    }

    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    pub(crate) fn is_at_end(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// Next field key, or `None` at end of the message.
    pub(crate) fn next_field(&mut self) -> Result<Option<(u32, u32)>> {
        if self.pos >= self.data.len() {
            return Ok(None);
        }
        let tag = self.varint()?;
        let tag = u32::try_from(tag).map_err(|_| self.error("invalid tag"))?;
        let field = tag >> 3;
        let wire_type = tag & 7;
        if field == 0 {
            return Err(self.error("invalid tag (zero field number)"));
        }
        Ok(Some((field, wire_type)))
    }

    pub(crate) fn varint(&mut self) -> Result<u64> {
        let mut result = 0u64;
        for i in 0..10 {
            let b = *self
                .data
                .get(self.pos)
                .ok_or_else(|| self.error("truncated varint"))?;
            self.pos += 1;
            result |= ((b & 0x7F) as u64) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(result);
            }
        }
        Err(self.error("malformed varint"))
    }

    pub(crate) fn int32(&mut self) -> Result<i32> {
        Ok(self.varint()? as i32)
    }

    pub(crate) fn sint64(&mut self) -> Result<i64> {
        let v = self.varint()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }

    pub(crate) fn bool(&mut self) -> Result<bool> {
        Ok(self.varint()? != 0)
    }

    fn raw(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or_else(|| self.error("truncated message"))?;
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    pub(crate) fn float(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(
            self.raw(4)?.try_into().expect("4 bytes"),
        ))
    }

    pub(crate) fn double(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(
            self.raw(8)?.try_into().expect("8 bytes"),
        ))
    }

    pub(crate) fn bytes(&mut self) -> Result<&'a [u8]> {
        let len = self.varint()?;
        let len = usize::try_from(len).map_err(|_| self.error("negative size"))?;
        self.raw(len)
    }

    pub(crate) fn string(&mut self) -> Result<String> {
        Ok(String::from_utf8_lossy(self.bytes()?).into_owned())
    }

    pub(crate) fn message<M: Message>(&mut self) -> Result<M> {
        if self.depth >= RECURSION_LIMIT {
            return Err(self.error("message nesting exceeds recursion limit"));
        }
        let mut sub = self.delimited()?;
        sub.depth += 1;
        M::decode(&mut sub)
    }

    /// One element of a repeated int32 field, or a packed run of them.
    pub(crate) fn repeated_int32(&mut self, wire_type: u32, out: &mut Vec<i32>) -> Result<()> {
        if wire_type == LEN {
            let mut sub = self.delimited()?;
            while !sub.is_at_end() {
                out.push(sub.int32()?);
            }
            Ok(())
        } else {
            out.push(self.int32()?);
            Ok(())
        }
    }

    pub(crate) fn skip(&mut self, wire_type: u32, field: u32) -> Result<()> {
        match wire_type {
            VARINT => {
                self.varint()?;
            }
            FIXED64 => {
                self.raw(8)?;
            }
            LEN => {
                self.bytes()?;
            }
            FIXED32 => {
                self.raw(4)?;
            }
            START_GROUP => {
                if self.depth >= RECURSION_LIMIT {
                    return Err(self.error("group nesting exceeds recursion limit"));
                }
                self.depth += 1;
                loop {
                    match self.next_field()? {
                        None => return Err(self.error("unterminated group")),
                        Some((f, END_GROUP)) if f == field => break,
                        Some((f, wt)) => self.skip(wt, f)?,
                    }
                }
                self.depth -= 1;
            }
            END_GROUP => return Err(self.error("unexpected end-group tag")),
            _ => return Err(self.error(format!("invalid wire type {wire_type}"))),
        }
        Ok(())
    }

    pub(crate) fn require(&self, present: bool, field: &str) -> Result<()> {
        if present {
            Ok(())
        } else {
            Err(self.error(format!("message missing required field {field}")))
        }
    }

    /// Reads a varint length prefix and returns a reader over that many bytes (`parseDelimitedFrom`).
    pub(crate) fn delimited(&mut self) -> Result<ProtoReader<'a>> {
        let data = self.bytes()?;
        Ok(ProtoReader {
            data,
            pos: 0,
            base: self.base + self.pos - data.len(),
            depth: self.depth,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_and_zigzag() {
        let mut r = ProtoReader::new(&[
            0x96, 0x01, 0x03, 0x04, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01,
        ]);
        assert_eq!(r.varint().unwrap(), 150);
        assert_eq!(r.sint64().unwrap(), -2);
        assert_eq!(r.sint64().unwrap(), 2);
        assert_eq!(r.int32().unwrap(), -1);
        assert!(r.is_at_end());
        assert!(ProtoReader::new(&[0x80]).varint().is_err());
        assert!(ProtoReader::new(&[0xFF; 11]).varint().is_err());
    }

    #[test]
    fn packed_and_unpacked() {
        let mut out = Vec::new();
        let mut r = ProtoReader::new(&[0x03, 0x01, 0x02, 0x03, 0x07]);
        r.repeated_int32(LEN, &mut out).unwrap();
        r.repeated_int32(VARINT, &mut out).unwrap();
        assert_eq!(out, [1, 2, 3, 7]);
    }

    #[test]
    fn skips_groups() {
        // field 1 start group, field 2 varint, field 1 end group, field 3 varint
        let mut r = ProtoReader::new(&[0x0B, 0x10, 0x05, 0x0C, 0x18, 0x01]);
        let (f, wt) = r.next_field().unwrap().unwrap();
        r.skip(wt, f).unwrap();
        assert_eq!(r.next_field().unwrap(), Some((3, VARINT)));
    }
}

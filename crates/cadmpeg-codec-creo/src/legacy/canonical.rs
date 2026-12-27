// SPDX-License-Identifier: Apache-2.0
//! Canonical native text of legacy persistence records driven by their
//! `serde::Serialize` implementations.
//!
//! The implementations emit `id` first on the record object and remaining keys
//! in byte order. The serializer writes directly to a buffer, normalizes
//! negative zero to zero, tracks container depth, and returns `Err` on
//! non-finite floats or out-of-order keys so callers can fall back to the
//! generic serializer.

use std::io::Write;

use serde::ser::{self, Serialize, SerializeSeq, SerializeStruct};

use super::{LegacyCode, ObjectRecord, SerializedOffsetId, ValueRecord};

pub(crate) struct CanonicalRecord {
    pub(crate) id: String,
    pub(crate) text: String,
    pub(crate) depth: usize,
}

impl<K: LegacyCode> ValueRecord<K>
where
    K::Payload: Serialize,
{
    pub(crate) fn canonical(&self) -> Option<CanonicalRecord> {
        canonical_record(&self.id(), self)
    }
}

impl ObjectRecord {
    pub(crate) fn canonical(&self) -> Option<CanonicalRecord> {
        canonical_record(&self.id(), self)
    }
}

fn canonical_record(id: &SerializedOffsetId, record: &impl Serialize) -> Option<CanonicalRecord> {
    let id = id.to_string();
    let mut out = Vec::with_capacity(128 + id.len());
    let depth = record
        .serialize(CanonicalSerializer {
            out: &mut out,
            root: true,
        })
        .ok()?;
    Some(CanonicalRecord {
        id,
        text: String::from_utf8(out).ok()?,
        depth,
    })
}

#[derive(Debug)]
struct Unsupported;

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("unsupported canonical legacy value")
    }
}

impl std::error::Error for Unsupported {}

impl ser::Error for Unsupported {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Self
    }
}

fn push_str(out: &mut Vec<u8>, text: &str) -> Result<(), Unsupported> {
    if text
        .bytes()
        .all(|byte| byte >= 0x20 && byte != b'"' && byte != b'\\')
    {
        out.push(b'"');
        out.extend_from_slice(text.as_bytes());
        out.push(b'"');
        return Ok(());
    }
    serde_json::to_writer(&mut *out, text).map_err(|_| Unsupported)
}

struct CanonicalSerializer<'a> {
    out: &'a mut Vec<u8>,
    root: bool,
}

impl<'a> ser::Serializer for CanonicalSerializer<'a> {
    type Ok = usize;
    type Error = Unsupported;
    type SerializeSeq = SeqWriter<'a>;
    type SerializeTuple = ser::Impossible<usize, Unsupported>;
    type SerializeTupleStruct = ser::Impossible<usize, Unsupported>;
    type SerializeTupleVariant = ser::Impossible<usize, Unsupported>;
    type SerializeMap = ser::Impossible<usize, Unsupported>;
    type SerializeStruct = StructWriter<'a>;
    type SerializeStructVariant = ser::Impossible<usize, Unsupported>;

    fn serialize_bool(self, value: bool) -> Result<usize, Unsupported> {
        self.out
            .extend_from_slice(if value { b"true" } else { b"false" });
        Ok(0)
    }

    fn serialize_i8(self, _: i8) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }
    fn serialize_i16(self, _: i16) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }
    fn serialize_i32(self, value: i32) -> Result<usize, Unsupported> {
        write!(self.out, "{value}").map_err(|_| Unsupported)?;
        Ok(0)
    }
    fn serialize_i64(self, _: i64) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }
    fn serialize_u8(self, _: u8) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }
    fn serialize_u16(self, _: u16) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }
    fn serialize_u32(self, value: u32) -> Result<usize, Unsupported> {
        write!(self.out, "{value}").map_err(|_| Unsupported)?;
        Ok(0)
    }
    fn serialize_u64(self, value: u64) -> Result<usize, Unsupported> {
        write!(self.out, "{value}").map_err(|_| Unsupported)?;
        Ok(0)
    }

    fn serialize_f32(self, _: f32) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }

    fn serialize_f64(self, value: f64) -> Result<usize, Unsupported> {
        if !value.is_finite() {
            return Err(Unsupported);
        }
        serde_json::to_writer(&mut *self.out, &(value + 0.0)).map_err(|_| Unsupported)?;
        Ok(0)
    }

    fn serialize_char(self, _: char) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }

    fn serialize_str(self, value: &str) -> Result<usize, Unsupported> {
        push_str(self.out, value)?;
        Ok(0)
    }

    fn serialize_bytes(self, _: &[u8]) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }

    fn serialize_none(self) -> Result<usize, Unsupported> {
        self.out.extend_from_slice(b"null");
        Ok(0)
    }

    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<usize, Unsupported> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }

    fn serialize_unit_struct(self, _: &'static str) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }

    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
    ) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: &T,
    ) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<usize, Unsupported> {
        Err(Unsupported)
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<SeqWriter<'a>, Unsupported> {
        self.out.push(b'[');
        Ok(SeqWriter {
            out: self.out,
            first: true,
            max_child: 0,
        })
    }

    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Unsupported> {
        Err(Unsupported)
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, Unsupported> {
        Err(Unsupported)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Unsupported> {
        Err(Unsupported)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Unsupported> {
        Err(Unsupported)
    }

    fn serialize_struct(self, _: &'static str, _: usize) -> Result<StructWriter<'a>, Unsupported> {
        self.out.push(b'{');
        Ok(StructWriter {
            out: self.out,
            root: self.root,
            index: 0,
            last_key: None,
            max_child: 0,
        })
    }

    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, Unsupported> {
        Err(Unsupported)
    }
}

struct SeqWriter<'a> {
    out: &'a mut Vec<u8>,
    first: bool,
    max_child: usize,
}

impl SerializeSeq for SeqWriter<'_> {
    type Ok = usize;
    type Error = Unsupported;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Unsupported> {
        if !self.first {
            self.out.push(b',');
        }
        self.first = false;
        let child = value.serialize(CanonicalSerializer {
            out: self.out,
            root: false,
        })?;
        self.max_child = self.max_child.max(child);
        Ok(())
    }

    fn end(self) -> Result<usize, Unsupported> {
        self.out.push(b']');
        Ok(1 + self.max_child)
    }
}

struct StructWriter<'a> {
    out: &'a mut Vec<u8>,
    root: bool,
    index: usize,
    last_key: Option<&'static str>,
    max_child: usize,
}

impl SerializeStruct for StructWriter<'_> {
    type Ok = usize;
    type Error = Unsupported;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Unsupported> {
        if self.root && self.index == 0 {
            if key != "id" {
                return Err(Unsupported);
            }
        } else if let Some(previous) = self.last_key {
            if key.as_bytes() <= previous.as_bytes() {
                return Err(Unsupported);
            }
        }
        if self.index > 0 {
            self.out.push(b',');
        }
        if !(self.root && self.index == 0) {
            self.last_key = Some(key);
        }
        self.index += 1;
        push_str(self.out, key)?;
        self.out.push(b':');
        let child = value.serialize(CanonicalSerializer {
            out: self.out,
            root: false,
        })?;
        self.max_child = self.max_child.max(child);
        Ok(())
    }

    fn end(self) -> Result<usize, Unsupported> {
        self.out.push(b'}');
        Ok(1 + self.max_child)
    }
}

#[cfg(test)]
mod tests;

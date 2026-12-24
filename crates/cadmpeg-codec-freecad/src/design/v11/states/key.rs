// SPDX-License-Identifier: Apache-2.0
//! Keys of typed records for full-snapshot matching (§5.4).
//!
//! A key holds a record's wire value with every string that the id map maps
//! replaced by its image, and every string that names an open record
//! replaced by a placeholder. Two values of one type have equal keys exactly
//! when their wire values are equal after these replacements.

use std::fmt;

use super::IdMap;
use cadmpeg_core::CodecError;
use serde::ser::{self, Serialize};

/// Resolves a string that names an open record to that record's node.
pub(super) type Open<'a> = &'a dyn Fn(&str) -> Option<usize>;

/// The key of one value, and the nodes of the open records it names in the
/// order it names them.
pub(super) struct Key<'a> {
    out: Vec<u8>,
    map: &'a IdMap,
    open: Option<Open<'a>>,
    held: Vec<usize>,
    skip: &'a [&'a str],
    depth: usize,
    skip_value: bool,
    raw: bool,
    /// Whether a zero of either sign is written as one value.
    unsigned_zero: bool,
    /// The strings the map held no image for, where the key records them.
    missed: Option<Vec<String>>,
}

impl<'a> Key<'a> {
    pub(super) fn new(map: &'a IdMap, open: Option<Open<'a>>) -> Self {
        Self {
            out: Vec::new(),
            map,
            open,
            held: Vec::new(),
            skip: &[],
            depth: 0,
            skip_value: false,
            raw: false,
            unsigned_zero: false,
            missed: None,
        }
    }

    /// A key under which values that differ only in the sign of a zero are
    /// equal.
    pub(super) fn equating_zeros(mut self) -> Self {
        self.unsigned_zero = true;
        self
    }

    /// A key that also records each string the map holds no image for: the
    /// key stays the same until the map gains an image for one of them.
    pub(super) fn recording_misses(map: &'a IdMap) -> Self {
        Self {
            missed: Some(Vec::new()),
            ..Self::new(map, None)
        }
    }

    /// Append a string under the replacements.
    pub(super) fn string(&mut self, text: &str) {
        if !self.raw {
            if let Some(node) = self.open.and_then(|open| open(text)) {
                self.held.push(node);
                self.out.push(b'#');
                return;
            }
            if let Some(image) = self.map.get(text) {
                self.literal(image.as_str());
                return;
            }
            if let Some(missed) = &mut self.missed {
                missed.push(text.to_owned());
            }
        }
        self.literal(text);
    }

    /// Append `value` without its top-level fields `skip`.
    pub(super) fn value(
        &mut self,
        value: &impl Serialize,
        skip: &'a [&'a str],
    ) -> Result<(), CodecError> {
        self.skip = skip;
        self.depth = 0;
        value
            .serialize(self)
            .map_err(|error| CodecError::malformed(error.to_string()))
    }

    /// Append a tag that separates the parts of a key.
    pub(super) fn tag(&mut self, tag: u8) {
        self.out.push(tag);
    }

    pub(super) fn finish(self) -> (Vec<u8>, Vec<usize>) {
        (self.out, self.held)
    }

    /// The key, and the strings it records as missed.
    pub(super) fn finish_with_misses(self) -> (Vec<u8>, Vec<String>) {
        (self.out, self.missed.unwrap_or_default())
    }

    fn literal(&mut self, text: &str) {
        self.out.push(b'"');
        self.out.extend_from_slice(&text.len().to_le_bytes());
        self.out.extend_from_slice(text.as_bytes());
    }

    fn integer(&mut self, value: i128) {
        self.out.push(b'd');
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    fn float(&mut self, value: f64) {
        if value.is_finite() {
            self.out.push(b'e');
            // Adding zero turns -0.0 into 0.0 and keeps every other value.
            let value = if self.unsigned_zero {
                value + 0.0
            } else {
                value
            };
            self.out.extend_from_slice(&value.to_bits().to_le_bytes());
        } else {
            self.out.push(b'n');
        }
    }

    fn open_compound(&mut self, tag: u8, levels: usize) {
        self.out.push(tag);
        self.depth += levels;
    }

    fn close_compound(&mut self, tags: &[u8], levels: usize) {
        self.out.extend_from_slice(tags);
        self.depth -= levels;
    }

    fn skipped(&self, name: &str) -> bool {
        self.depth == 1 && self.skip.contains(&name)
    }
}

#[derive(Debug)]
pub(super) struct KeyError(String);

impl fmt::Display for KeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for KeyError {}

impl ser::Error for KeyError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self(message.to_string())
    }
}

type Done = Result<(), KeyError>;

impl ser::Serializer for &mut Key<'_> {
    type Ok = ();
    type Error = KeyError;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, value: bool) -> Done {
        self.out.push(if value { b't' } else { b'f' });
        Ok(())
    }
    fn serialize_i8(self, value: i8) -> Done {
        self.integer(value.into());
        Ok(())
    }
    fn serialize_i16(self, value: i16) -> Done {
        self.integer(value.into());
        Ok(())
    }
    fn serialize_i32(self, value: i32) -> Done {
        self.integer(value.into());
        Ok(())
    }
    fn serialize_i64(self, value: i64) -> Done {
        self.integer(value.into());
        Ok(())
    }
    fn serialize_i128(self, value: i128) -> Done {
        self.integer(value);
        Ok(())
    }
    fn serialize_u8(self, value: u8) -> Done {
        self.integer(value.into());
        Ok(())
    }
    fn serialize_u16(self, value: u16) -> Done {
        self.integer(value.into());
        Ok(())
    }
    fn serialize_u32(self, value: u32) -> Done {
        self.integer(value.into());
        Ok(())
    }
    fn serialize_u64(self, value: u64) -> Done {
        self.integer(value.into());
        Ok(())
    }
    fn serialize_u128(self, value: u128) -> Done {
        match i128::try_from(value) {
            Ok(value) => self.integer(value),
            Err(_) => {
                self.out.push(b'D');
                self.out.extend_from_slice(&value.to_le_bytes());
            }
        }
        Ok(())
    }
    fn serialize_f32(self, value: f32) -> Done {
        self.float(value.into());
        Ok(())
    }
    fn serialize_f64(self, value: f64) -> Done {
        self.float(value);
        Ok(())
    }
    fn serialize_char(self, value: char) -> Done {
        self.string(value.encode_utf8(&mut [0; 4]));
        Ok(())
    }
    fn serialize_str(self, value: &str) -> Done {
        self.string(value);
        Ok(())
    }
    fn serialize_bytes(self, value: &[u8]) -> Done {
        self.out.push(b'[');
        for byte in value {
            self.integer((*byte).into());
        }
        self.out.push(b']');
        Ok(())
    }
    fn serialize_none(self) -> Done {
        self.out.push(b'n');
        Ok(())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Done {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Done {
        self.out.push(b'n');
        Ok(())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Done {
        self.out.push(b'n');
        Ok(())
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Done {
        self.literal(variant);
        Ok(())
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Done {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Done {
        self.open_compound(b'{', 1);
        self.literal(variant);
        value.serialize(&mut *self)?;
        self.close_compound(b"}", 1);
        Ok(())
    }
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self, KeyError> {
        self.open_compound(b'[', 1);
        Ok(self)
    }
    fn serialize_tuple(self, _len: usize) -> Result<Self, KeyError> {
        self.open_compound(b'[', 1);
        Ok(self)
    }
    fn serialize_tuple_struct(self, _name: &'static str, _len: usize) -> Result<Self, KeyError> {
        self.open_compound(b'[', 1);
        Ok(self)
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self, KeyError> {
        self.open_compound(b'{', 2);
        self.literal(variant);
        self.out.push(b'[');
        Ok(self)
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<Self, KeyError> {
        self.open_compound(b'{', 1);
        Ok(self)
    }
    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Self, KeyError> {
        self.open_compound(b'{', 1);
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self, KeyError> {
        self.open_compound(b'{', 2);
        self.literal(variant);
        self.out.push(b'{');
        Ok(self)
    }
}

impl ser::SerializeSeq for &mut Key<'_> {
    type Ok = ();
    type Error = KeyError;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        self.close_compound(b"]", 1);
        Ok(())
    }
}

impl ser::SerializeTuple for &mut Key<'_> {
    type Ok = ();
    type Error = KeyError;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        self.close_compound(b"]", 1);
        Ok(())
    }
}

impl ser::SerializeTupleStruct for &mut Key<'_> {
    type Ok = ();
    type Error = KeyError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        self.close_compound(b"]", 1);
        Ok(())
    }
}

impl ser::SerializeTupleVariant for &mut Key<'_> {
    type Ok = ();
    type Error = KeyError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        self.close_compound(b"]}", 2);
        Ok(())
    }
}

impl ser::SerializeMap for &mut Key<'_> {
    type Ok = ();
    type Error = KeyError;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Done {
        let start = self.out.len();
        self.raw = true;
        let written = key.serialize(&mut **self);
        self.raw = false;
        written?;
        if self.depth == 1 {
            let name = &self.out[start..];
            if self.skip.iter().any(|skipped| {
                let prefix = 1 + std::mem::size_of::<usize>();
                name.len() == prefix + skipped.len()
                    && name[0] == b'"'
                    && &name[prefix..] == skipped.as_bytes()
            }) {
                self.out.truncate(start);
                self.skip_value = true;
            }
        }
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        if std::mem::take(&mut self.skip_value) {
            return Ok(());
        }
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        self.close_compound(b"}", 1);
        Ok(())
    }
}

impl ser::SerializeStruct for &mut Key<'_> {
    type Ok = ();
    type Error = KeyError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, name: &'static str, value: &T) -> Done {
        if self.skipped(name) {
            return Ok(());
        }
        self.literal(name);
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        self.close_compound(b"}", 1);
        Ok(())
    }
}

impl ser::SerializeStructVariant for &mut Key<'_> {
    type Ok = ();
    type Error = KeyError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, name: &'static str, value: &T) -> Done {
        self.literal(name);
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        self.close_compound(b"}}", 2);
        Ok(())
    }
}

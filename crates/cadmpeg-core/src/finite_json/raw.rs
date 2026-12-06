// SPDX-License-Identifier: Apache-2.0
//! The walk writing a stored raw JSON value's text, as `serde_json` writes
//! one.

use std::fmt::Display;

use super::{JsonFloats, Mode, Walk, RAW_VALUE};
use crate::serde_erase::{
    ErasedSerialize, ErasedSerializeMap, ErasedSerializeSeq, ErasedSerializeStruct,
    ErasedSerializeStructVariant, ErasedSerializeTuple, ErasedSerializeTupleStruct,
    ErasedSerializeTupleVariant, ErasedSerializer, SerError,
};

/// The walk writing a stored raw JSON value: its text, given as a string.
/// A value of any other shape is refused after its level is entered.
pub(super) struct RawWalk<'a, 'w, 'c, 'i>(pub(super) &'a mut Walk<'w, 'c, 'i>);

impl RawWalk<'_, '_, '_, '_> {
    fn refused(&mut self) -> SerError {
        self.0.fail(expected_raw_value())
    }

    /// Enters one level and refuses the value.
    fn refuse<T>(&mut self) -> Result<T, SerError> {
        let _depth = self.0.enter()?;
        Err(self.refused())
    }
}

impl ErasedSerializer for RawWalk<'_, '_, '_, '_> {
    fn erased_serialize_bool(&mut self, _value: bool) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_i8(&mut self, _value: i8) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_i16(&mut self, _value: i16) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_i32(&mut self, _value: i32) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_i64(&mut self, _value: i64) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_i128(&mut self, _value: i128) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_u8(&mut self, _value: u8) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_u16(&mut self, _value: u16) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_u32(&mut self, _value: u32) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_u64(&mut self, _value: u64) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_u128(&mut self, _value: u128) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_f32(&mut self, value: f32) -> Result<(), SerError> {
        let _depth = self.0.enter()?;
        match self.0.floats {
            JsonFloats::Canonical if !value.is_finite() => Err(self.0.refuse(f64::from(value))),
            _ => Err(self.refused()),
        }
    }
    fn erased_serialize_f64(&mut self, value: f64) -> Result<(), SerError> {
        let _depth = self.0.enter()?;
        match self.0.floats {
            JsonFloats::Canonical if !value.is_finite() => Err(self.0.refuse(value)),
            _ => Err(self.refused()),
        }
    }
    fn erased_serialize_char(&mut self, _value: char) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_str(&mut self, value: &str) -> Result<(), SerError> {
        self.0.raw(value)
    }
    fn erased_serialize_bytes(&mut self, _value: &[u8]) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_none(&mut self) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_some(&mut self, _value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_unit(&mut self) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_unit_struct(&mut self, _name: &'static str) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_unit_variant(
        &mut self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
    ) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_newtype_struct(
        &mut self,
        name: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        if name == RAW_VALUE {
            return self.refuse();
        }
        let _depth = self.0.enter()?;
        self.0.call(Mode::Raw, value)?;
        self.0.done = true;
        Ok(())
    }
    fn erased_serialize_newtype_variant(
        &mut self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_seq(
        &mut self,
        _len: Option<usize>,
    ) -> Result<&mut dyn ErasedSerializeSeq, SerError> {
        self.refuse()
    }
    fn erased_serialize_tuple(
        &mut self,
        _len: usize,
    ) -> Result<&mut dyn ErasedSerializeTuple, SerError> {
        self.refuse()
    }
    fn erased_serialize_tuple_struct(
        &mut self,
        _name: &'static str,
        _len: usize,
    ) -> Result<&mut dyn ErasedSerializeTupleStruct, SerError> {
        self.refuse()
    }
    fn erased_serialize_tuple_variant(
        &mut self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<&mut dyn ErasedSerializeTupleVariant, SerError> {
        let _depth = self.0.enter()?;
        self.refuse()
    }
    fn erased_serialize_map(
        &mut self,
        _len: Option<usize>,
    ) -> Result<&mut dyn ErasedSerializeMap, SerError> {
        let _depth = self.0.enter()?;
        self.0.structs(|structs| structs.map())?;
        Err(self.refused())
    }
    fn erased_serialize_struct(
        &mut self,
        name: &'static str,
        _len: usize,
    ) -> Result<&mut dyn ErasedSerializeStruct, SerError> {
        let _depth = self.0.enter()?;
        self.0.structs(|structs| structs.begin(name))?;
        Err(self.refused())
    }
    fn erased_serialize_struct_variant(
        &mut self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<&mut dyn ErasedSerializeStructVariant, SerError> {
        let _depth = self.0.enter()?;
        self.refuse()
    }
    fn erased_collect_str(&mut self, value: &dyn Display) -> Result<(), SerError> {
        let text = value.to_string();
        self.0.raw(&text)
    }
    fn erased_is_human_readable(&self) -> bool {
        true
    }
}

fn expected_raw_value() -> serde_json::Error {
    <serde_json::Error as serde::ser::Error>::custom("expected RawValue")
}

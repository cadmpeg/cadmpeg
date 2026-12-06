// SPDX-License-Identifier: Apache-2.0
//! The walk writing a map key, as `serde_json` writes one.

use std::fmt::Display;

use serde::ser::Serializer as _;

use super::{serde_json_refusal, JsonFloats, Mode, Probe, Walk};
use crate::serde_erase::{
    ErasedSerialize, ErasedSerializeMap, ErasedSerializeSeq, ErasedSerializeStruct,
    ErasedSerializeStructVariant, ErasedSerializeTuple, ErasedSerializeTupleStruct,
    ErasedSerializeTupleVariant, ErasedSerializer, SerError,
};

/// The walk writing a map key: a string, or a number or boolean between
/// quotes. A key of any other shape is refused after its level is entered.
pub(super) struct KeyWalk<'a, 'w, 'c, 'i>(pub(super) &'a mut Walk<'w, 'c, 'i>);

impl KeyWalk<'_, '_, '_, '_> {
    fn refused(&mut self) -> SerError {
        self.0.fail(key_must_be_a_string())
    }

    /// Enters one level and refuses the key.
    fn refuse<T>(&mut self) -> Result<T, SerError> {
        let _depth = self.0.enter()?;
        Err(self.refused())
    }

    fn scalar(
        &mut self,
        write: impl FnOnce(&mut serde_json::Serializer<&mut Vec<u8>>) -> serde_json::Result<()>,
    ) -> Result<(), SerError> {
        let _depth = self.0.enter()?;
        self.0.quoted(write)
    }

    fn float(&mut self, value: f64) -> Result<(), SerError> {
        if value.is_finite() {
            self.0.quoted(|json| json.serialize_f64(value))
        } else {
            Err(self.0.fail(serde_json_refusal(Probe::KeyNotFinite)))
        }
    }
}

impl ErasedSerializer for KeyWalk<'_, '_, '_, '_> {
    fn erased_serialize_bool(&mut self, value: bool) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_bool(value))
    }
    fn erased_serialize_i8(&mut self, value: i8) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_i8(value))
    }
    fn erased_serialize_i16(&mut self, value: i16) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_i16(value))
    }
    fn erased_serialize_i32(&mut self, value: i32) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_i32(value))
    }
    fn erased_serialize_i64(&mut self, value: i64) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_i64(value))
    }
    fn erased_serialize_i128(&mut self, value: i128) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_i128(value))
    }
    fn erased_serialize_u8(&mut self, value: u8) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_u8(value))
    }
    fn erased_serialize_u16(&mut self, value: u16) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_u16(value))
    }
    fn erased_serialize_u32(&mut self, value: u32) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_u32(value))
    }
    fn erased_serialize_u64(&mut self, value: u64) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_u64(value))
    }
    fn erased_serialize_u128(&mut self, value: u128) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_u128(value))
    }
    fn erased_serialize_f32(&mut self, value: f32) -> Result<(), SerError> {
        let _depth = self.0.enter()?;
        match self.0.floats {
            JsonFloats::Canonical if !value.is_finite() => Err(self.0.refuse(f64::from(value))),
            JsonFloats::Value => self.float(f64::from(value) + 0.0),
            JsonFloats::Canonical | JsonFloats::SerdeJson => {
                let value = value + 0.0;
                if value.is_finite() {
                    self.0.quoted(|json| json.serialize_f32(value))
                } else {
                    Err(self.0.fail(serde_json_refusal(Probe::KeyNotFinite)))
                }
            }
        }
    }
    fn erased_serialize_f64(&mut self, value: f64) -> Result<(), SerError> {
        let _depth = self.0.enter()?;
        match self.0.floats {
            JsonFloats::Canonical if !value.is_finite() => Err(self.0.refuse(value)),
            _ => self.float(value + 0.0),
        }
    }
    fn erased_serialize_char(&mut self, value: char) -> Result<(), SerError> {
        self.0.scalar(|json| json.serialize_char(value))
    }
    fn erased_serialize_str(&mut self, value: &str) -> Result<(), SerError> {
        self.0.scalar(|json| json.serialize_str(value))
    }
    fn erased_serialize_bytes(&mut self, _value: &[u8]) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_none(&mut self) -> Result<(), SerError> {
        self.refuse()
    }
    fn erased_serialize_some(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        let _depth = self.0.enter()?;
        self.0.call(Mode::Key, value)?;
        self.0.done = true;
        Ok(())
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
        variant: &'static str,
    ) -> Result<(), SerError> {
        self.0.scalar(|json| json.serialize_str(variant))
    }
    fn erased_serialize_newtype_struct(
        &mut self,
        _name: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        let _depth = self.0.enter()?;
        self.0.call(Mode::Key, value)?;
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
        self.0.scalar(|json| json.collect_str(value))
    }
    fn erased_is_human_readable(&self) -> bool {
        true
    }
}

fn key_must_be_a_string() -> serde_json::Error {
    serde_json_refusal(Probe::KeyNotString)
}

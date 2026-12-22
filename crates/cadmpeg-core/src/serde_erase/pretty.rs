// SPDX-License-Identifier: Apache-2.0
//! Stack-based, concrete-buffer pretty JSON serializer for `cadmpeg-core`.
//!
//! Avoids per-container `Box<ConcreteCompound>` allocations and `&mut dyn Write`
//! virtual dispatch while delegating float, integer, and string escaping
//! directly to `serde_json::Serializer<&mut Vec<u8>>` for byte-exact parity.

use std::fmt;

use serde::ser::{self, Error as _, Serialize, Serializer as _};

use super::{SerAdapter, SerAdapterInner, SerError};
use crate::finite_json::JsonFloats;

const RAW_VALUE_TOKEN: &str = "$serde_json::private::RawValue";

static LINE: [u8; 2 + 2 * 128] = {
    let mut line = [b' '; 2 + 2 * 128];
    line[0] = b',';
    line[1] = b'\n';
    line
};

#[inline]
fn write_line(out: &mut Vec<u8>, level: usize, comma: bool) {
    let start = usize::from(!comma);
    let mut spaces = 2 * level;
    let first = spaces.min(LINE.len() - 2);
    out.extend_from_slice(&LINE[start..2 + first]);
    spaces -= first;
    while spaces > 0 {
        let part = spaces.min(LINE.len() - 2);
        out.extend_from_slice(&LINE[2..2 + part]);
        spaces -= part;
    }
}

#[derive(Clone, Copy)]
enum CompoundState {
    Container { has_value: bool },
    RawValue,
    Variant { has_value: bool },
}

/// Reusable direct-to-`Vec<u8>` pretty JSON serializer.
///
/// Reusing one instance across all records in a chunk avoids allocating the
/// container-state stack per record and eliminates all per-container heap
/// allocations and virtual writer calls.
pub(crate) struct PrettyVecRenderer {
    out: Vec<u8>,
    floats: JsonFloats,
    level: usize,
    depth: usize,
    peak: usize,
    refused: Option<f64>,
    json_error: Option<serde_json::Error>,
    state_stack: Vec<CompoundState>,
    raw_value: bool,
}

impl PrettyVecRenderer {
    pub(crate) fn new(floats: JsonFloats) -> Self {
        Self {
            out: Vec::new(),
            floats,
            level: 0,
            depth: 0,
            peak: 0,
            refused: None,
            json_error: None,
            state_stack: Vec::with_capacity(32),
            raw_value: false,
        }
    }

    pub(crate) fn render_into(
        &mut self,
        level: usize,
        out: &mut Vec<u8>,
        write: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
    ) -> Result<usize, RenderError> {
        std::mem::swap(&mut self.out, out);
        self.level = level;
        self.depth = 0;
        self.peak = 0;
        self.refused = None;
        self.json_error = None;
        self.state_stack.clear();
        self.raw_value = false;

        let outcome = write(SerAdapter(SerAdapterInner::Pretty(self)));
        std::mem::swap(&mut self.out, out);

        if let Some(value) = self.refused {
            return Err(RenderError::NonFinite(value));
        }
        if let Err(ser_error) = outcome {
            let err = self
                .json_error
                .take()
                .unwrap_or_else(|| ser::Error::custom(ser_error.to_string()));
            return Err(RenderError::Serialize(err));
        }
        Ok(self.peak)
    }

    #[inline]
    fn enter_depth(&mut self) {
        self.depth += 1;
        if self.depth > self.peak {
            self.peak = self.depth;
        }
    }

    #[inline]
    fn leave_depth(&mut self) {
        self.depth -= 1;
    }

    #[inline]
    fn record_json_error(&mut self, error: serde_json::Error) -> SerError {
        let ser_error = SerError::inner(&error);
        if self.json_error.is_none() {
            self.json_error = Some(error);
        }
        ser_error
    }

    #[inline]
    fn refuse_float(&mut self, value: f64) -> SerError {
        self.refused = Some(value);
        SerError::custom(format_args!("non-finite float {value}"))
    }

    #[inline]
    fn begin_element(&mut self) {
        let first = match self.state_stack.last() {
            Some(CompoundState::Container { has_value } | CompoundState::Variant { has_value }) => {
                !*has_value
            }
            Some(CompoundState::RawValue) | None => true,
        };
        write_line(&mut self.out, self.level, !first);
    }

    #[inline]
    fn end_element(&mut self) {
        if let Some(CompoundState::Container { has_value } | CompoundState::Variant { has_value }) =
            self.state_stack.last_mut()
        {
            *has_value = true;
        }
    }

    #[inline]
    fn open_container(&mut self, bracket: u8) {
        self.out.push(bracket);
        self.level += 1;
        self.state_stack
            .push(CompoundState::Container { has_value: false });
    }

    #[inline]
    fn close_container(&mut self, bracket: u8) {
        let state = self.state_stack.pop();
        match state {
            Some(CompoundState::Container { has_value }) => {
                self.level -= 1;
                if has_value {
                    write_line(&mut self.out, self.level, false);
                }
                self.out.push(bracket);
                self.leave_depth();
            }
            Some(CompoundState::Variant { has_value }) => {
                self.level -= 1;
                if has_value {
                    write_line(&mut self.out, self.level, false);
                }
                self.out.push(bracket);
                self.level -= 1;
                write_line(&mut self.out, self.level, false);
                self.out.push(b'}');
                self.leave_depth();
                self.leave_depth();
            }
            Some(CompoundState::RawValue) => {
                self.leave_depth();
            }
            None => {}
        }
    }

    #[inline]
    fn serialize_nested<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        value.serialize(SerAdapter(SerAdapterInner::Pretty(self)))
    }

    #[inline]
    pub(crate) fn write_bool(&mut self, value: bool) {
        self.enter_depth();
        self.out
            .extend_from_slice(if value { b"true" } else { b"false" });
        self.leave_depth();
    }

    #[inline]
    pub(crate) fn write_i8(&mut self, value: i8) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_i8(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_i16(&mut self, value: i16) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_i16(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_i32(&mut self, value: i32) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_i32(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_i64(&mut self, value: i64) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_i64(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_i128(&mut self, value: i128) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_i128(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_u8(&mut self, value: u8) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_u8(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_u16(&mut self, value: u16) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_u16(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_u32(&mut self, value: u32) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_u32(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_u64(&mut self, value: u64) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_u64(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_u128(&mut self, value: u128) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_u128(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_f32(&mut self, value: f32) -> Result<(), SerError> {
        self.enter_depth();
        let res = match self.floats {
            JsonFloats::SerdeJson => serde_json::Serializer::new(&mut self.out)
                .serialize_f32(value + 0.0)
                .map_err(|e| self.record_json_error(e)),
            JsonFloats::Value => serde_json::Serializer::new(&mut self.out)
                .serialize_f64(f64::from(value) + 0.0)
                .map_err(|e| self.record_json_error(e)),
            JsonFloats::Canonical if value.is_finite() => {
                serde_json::Serializer::new(&mut self.out)
                    .serialize_f32(value + 0.0)
                    .map_err(|e| self.record_json_error(e))
            }
            JsonFloats::Canonical => Err(self.refuse_float(f64::from(value))),
        };
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_f64(&mut self, value: f64) -> Result<(), SerError> {
        self.enter_depth();
        let res = match self.floats {
            JsonFloats::SerdeJson | JsonFloats::Value => serde_json::Serializer::new(&mut self.out)
                .serialize_f64(value + 0.0)
                .map_err(|e| self.record_json_error(e)),
            JsonFloats::Canonical if value.is_finite() => {
                serde_json::Serializer::new(&mut self.out)
                    .serialize_f64(value + 0.0)
                    .map_err(|e| self.record_json_error(e))
            }
            JsonFloats::Canonical => Err(self.refuse_float(value)),
        };
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_char(&mut self, value: char) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_char(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_str(&mut self, value: &str) -> Result<(), SerError> {
        self.enter_depth();
        let res = if self.raw_value {
            self.out.extend_from_slice(value.as_bytes());
            Ok(())
        } else {
            serde_json::Serializer::new(&mut self.out)
                .serialize_str(value)
                .map_err(|e| self.record_json_error(e))
        };
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_bytes(&mut self, value: &[u8]) -> Result<(), SerError> {
        self.enter_depth();
        self.open_container(b'[');
        for &byte in value {
            self.begin_element();
            if let Err(err) = self.write_u8(byte) {
                self.close_container(b']');
                return Err(err);
            }
            self.end_element();
        }
        self.close_container(b']');
        Ok(())
    }

    #[inline]
    pub(crate) fn write_null(&mut self) {
        self.enter_depth();
        self.out.extend_from_slice(b"null");
        self.leave_depth();
    }

    #[inline]
    pub(crate) fn write_some<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.enter_depth();
        let res = self.serialize_nested(value);
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_unit_variant(&mut self, variant: &'static str) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .serialize_str(variant)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_newtype_struct<T: ?Sized + Serialize>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.enter_depth();
        let res = if name == RAW_VALUE_TOKEN {
            let prev = self.raw_value;
            self.raw_value = true;
            let inner = self.serialize_nested(value);
            self.raw_value = prev;
            inner
        } else {
            self.serialize_nested(value)
        };
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_newtype_variant<T: ?Sized + Serialize>(
        &mut self,
        variant: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.enter_depth();
        self.open_container(b'{');
        self.begin_element();
        if let Err(err) = serde_json::Serializer::new(&mut self.out)
            .serialize_str(variant)
            .map_err(|e| self.record_json_error(e))
        {
            self.close_container(b'}');
            return Err(err);
        }
        self.out.extend_from_slice(b": ");
        let res = self.serialize_nested(value);
        if res.is_ok() {
            self.end_element();
        }
        self.close_container(b'}');
        res
    }

    #[inline]
    pub(crate) fn begin_seq(&mut self) {
        self.enter_depth();
        self.open_container(b'[');
    }

    #[inline]
    pub(crate) fn begin_map(&mut self) {
        self.enter_depth();
        self.open_container(b'{');
    }

    #[inline]
    pub(crate) fn begin_struct(&mut self, name: &'static str) {
        self.enter_depth();
        if name == RAW_VALUE_TOKEN {
            self.state_stack.push(CompoundState::RawValue);
        } else {
            self.open_container(b'{');
        }
    }

    #[inline]
    pub(crate) fn begin_variant_compound(
        &mut self,
        variant: &'static str,
        open: u8,
    ) -> Result<(), SerError> {
        self.enter_depth();
        self.enter_depth();
        self.out.push(b'{');
        self.level += 1;
        write_line(&mut self.out, self.level, false);
        if let Err(err) = serde_json::Serializer::new(&mut self.out)
            .serialize_str(variant)
            .map_err(|e| self.record_json_error(e))
        {
            self.level -= 1;
            self.leave_depth();
            self.leave_depth();
            return Err(err);
        }
        self.out.extend_from_slice(b": ");
        self.out.push(open);
        self.level += 1;
        self.state_stack
            .push(CompoundState::Variant { has_value: false });
        Ok(())
    }

    #[inline]
    pub(crate) fn seq_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.begin_element();
        self.serialize_nested(value)?;
        self.end_element();
        Ok(())
    }

    #[inline]
    pub(crate) fn map_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), SerError> {
        self.begin_element();
        key.serialize(PrettyMapKeySerializer { renderer: self })?;
        self.out.extend_from_slice(b": ");
        Ok(())
    }

    #[inline]
    pub(crate) fn map_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.serialize_nested(value)?;
        self.end_element();
        Ok(())
    }

    #[inline]
    pub(crate) fn struct_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        if matches!(self.state_stack.last(), Some(CompoundState::RawValue)) {
            if key != RAW_VALUE_TOKEN {
                let err = ser::Error::custom("raw value expected");
                return Err(self.record_json_error(err));
            }
            let prev = self.raw_value;
            self.raw_value = true;
            let res = self.serialize_nested(value);
            self.raw_value = prev;
            return res;
        }
        self.begin_element();
        serde_json::Serializer::new(&mut self.out)
            .serialize_str(key)
            .map_err(|e| self.record_json_error(e))?;
        self.out.extend_from_slice(b": ");
        self.serialize_nested(value)?;
        self.end_element();
        Ok(())
    }

    #[inline]
    pub(crate) fn end_seq(&mut self) {
        self.close_container(b']');
    }

    #[inline]
    pub(crate) fn end_object(&mut self) {
        self.close_container(b'}');
    }

    #[inline]
    pub(crate) fn write_collect_str<T: ?Sized + fmt::Display>(
        &mut self,
        value: &T,
    ) -> Result<(), SerError> {
        self.enter_depth();
        let res = serde_json::Serializer::new(&mut self.out)
            .collect_str(value)
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }
}

pub(crate) enum RenderError {
    NonFinite(f64),
    Serialize(serde_json::Error),
}

struct PrettyMapKeySerializer<'a> {
    renderer: &'a mut PrettyVecRenderer,
}

impl PrettyMapKeySerializer<'_> {
    fn key_must_be_string(&mut self) -> SerError {
        let err: serde_json::Error = ser::Error::custom("key must be a string");
        self.renderer.record_json_error(err)
    }

    fn write_quoted_display(&mut self, value: impl fmt::Display) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let res = serde_json::Serializer::new(&mut self.renderer.out)
            .collect_str(&value)
            .map_err(|e| self.renderer.record_json_error(e));
        self.renderer.leave_depth();
        res
    }
}

impl ser::Serializer for PrettyMapKeySerializer<'_> {
    type Ok = ();
    type Error = SerError;
    type SerializeSeq = ser::Impossible<(), SerError>;
    type SerializeTuple = ser::Impossible<(), SerError>;
    type SerializeTupleStruct = ser::Impossible<(), SerError>;
    type SerializeTupleVariant = ser::Impossible<(), SerError>;
    type SerializeMap = ser::Impossible<(), SerError>;
    type SerializeStruct = ser::Impossible<(), SerError>;
    type SerializeStructVariant = ser::Impossible<(), SerError>;

    fn serialize_bool(mut self, value: bool) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_i8(mut self, value: i8) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_i16(mut self, value: i16) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_i32(mut self, value: i32) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_i64(mut self, value: i64) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_i128(mut self, value: i128) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_u8(mut self, value: u8) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_u16(mut self, value: u16) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_u32(mut self, value: u32) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_u64(mut self, value: u64) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_u128(mut self, value: u128) -> Result<(), SerError> {
        self.write_quoted_display(value)
    }
    fn serialize_f32(mut self, value: f32) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let err = if self.renderer.floats == JsonFloats::Canonical && !value.is_finite() {
            self.renderer.refuse_float(f64::from(value))
        } else {
            self.key_must_be_string()
        };
        self.renderer.leave_depth();
        Err(err)
    }
    fn serialize_f64(mut self, value: f64) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let err = if self.renderer.floats == JsonFloats::Canonical && !value.is_finite() {
            self.renderer.refuse_float(value)
        } else {
            self.key_must_be_string()
        };
        self.renderer.leave_depth();
        Err(err)
    }
    fn serialize_char(self, value: char) -> Result<(), SerError> {
        self.renderer.write_char(value)
    }
    fn serialize_str(self, value: &str) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let res = serde_json::Serializer::new(&mut self.renderer.out)
            .serialize_str(value)
            .map_err(|e| self.renderer.record_json_error(e));
        self.renderer.leave_depth();
        res
    }
    fn serialize_bytes(mut self, _value: &[u8]) -> Result<(), SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_none(mut self) -> Result<(), SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let res = value.serialize(PrettyMapKeySerializer {
            renderer: &mut *self.renderer,
        });
        self.renderer.leave_depth();
        res
    }
    fn serialize_unit(mut self) -> Result<(), SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_unit_struct(mut self, _name: &'static str) -> Result<(), SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<(), SerError> {
        self.renderer.write_unit_variant(variant)
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let res = value.serialize(PrettyMapKeySerializer {
            renderer: &mut *self.renderer,
        });
        self.renderer.leave_depth();
        res
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        mut self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<(), SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_seq(mut self, _len: Option<usize>) -> Result<Self::SerializeSeq, SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_tuple(mut self, _len: usize) -> Result<Self::SerializeTuple, SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_tuple_struct(
        mut self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_tuple_variant(
        mut self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_map(mut self, _len: Option<usize>) -> Result<Self::SerializeMap, SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_struct(
        mut self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_struct_variant(
        mut self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, SerError> {
        Err(self.key_must_be_string())
    }
    fn collect_str<T: ?Sized + fmt::Display>(self, value: &T) -> Result<(), SerError> {
        self.renderer.write_collect_str(value)
    }
    fn is_human_readable(&self) -> bool {
        true
    }
}

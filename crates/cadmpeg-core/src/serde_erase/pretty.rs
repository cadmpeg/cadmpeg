// SPDX-License-Identifier: Apache-2.0
//! Stack-based, concrete-buffer pretty JSON serializer for `cadmpeg-core`.
//!
//! Avoids per-container `Box<ConcreteCompound>` allocations and `&mut dyn Write`
//! virtual dispatch while delegating float, integer, and string escaping
//! directly to `serde_json::Serializer<&mut Vec<u8>>` for byte-exact parity.

use std::convert::Infallible;
use std::fmt;

use serde::ser::{self, Error as _, Serialize, Serializer as _};

use super::{SerAdapter, SerAdapterInner, SerError};
const RAW_VALUE_TOKEN: &str = "$serde_json::private::RawValue";

/// How a pretty-JSON walk writes floating-point numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonFloats {
    /// Refuse a non-finite float and write negative zero as zero.
    Canonical,
    /// Write every float as `serde_json` writes it, negative zero as zero.
    SerdeJson,
    /// Write every float as `serde_json::to_value` stores it, negative zero as
    /// zero: an `f32` as the `f64` it widens to.
    Value,
}

/// Static separator, newline, and indentation string for `line_break_str`.
const LINE_STR: &str = ",\n                                                                                                                                                                                                                                                                ";

static LINE: [u8; 2 + 2 * 128] = {
    let mut line = [b' '; 2 + 2 * 128];
    line[0] = b',';
    line[1] = b'\n';
    line
};

const _: () = assert!(LINE_STR.len() == LINE.len());

/// Emits a line break and the indent of `level` as `&'static str`, after a
/// comma where `comma`.
#[inline]
pub fn line_break_str<E>(
    level: usize,
    comma: bool,
    mut emit: impl FnMut(&'static str) -> Result<(), E>,
) -> Result<(), E> {
    let start = usize::from(!comma);
    let mut spaces = 2 * level;
    let first = spaces.min(LINE_STR.len() - 2);
    emit(&LINE_STR[start..2 + first])?;
    spaces -= first;
    while spaces > 0 {
        let part = spaces.min(LINE_STR.len() - 2);
        emit(&LINE_STR[2..2 + part])?;
        spaces -= part;
    }
    Ok(())
}

#[inline]
pub(crate) fn line_break<E>(
    level: usize,
    comma: bool,
    mut emit: impl FnMut(&'static [u8]) -> Result<(), E>,
) -> Result<(), E> {
    let start = usize::from(!comma);
    let mut spaces = 2 * level;
    let first = spaces.min(LINE.len() - 2);
    emit(&LINE[start..2 + first])?;
    spaces -= first;
    while spaces > 0 {
        let part = spaces.min(LINE.len() - 2);
        emit(&LINE[2..2 + part])?;
        spaces -= part;
    }
    Ok(())
}

#[inline]
fn write_line(out: &mut Vec<u8>, level: usize, comma: bool) {
    let Ok(()) = line_break(level, comma, |part| {
        out.extend_from_slice(part);
        Ok::<(), Infallible>(())
    });
}

#[inline]
fn write_line_str(out: &mut String, level: usize, comma: bool) {
    let Ok(()) = line_break_str(level, comma, |part| {
        out.push_str(part);
        Ok::<(), Infallible>(())
    });
}

/// Lookup table marking bytes that require JSON string escaping
/// (`0x00..=0x1F`, `"` and `\`).
const JSON_NEEDS_ESCAPE: [bool; 256] = {
    let mut table = [false; 256];
    let mut i = 0;
    while i < 0x20 {
        table[i] = true;
        i += 1;
    }
    table[34] = true; // `"`
    table[92] = true; // `\`
    table
};

#[inline]
fn needs_json_escape(bytes: &[u8]) -> bool {
    let mut any = false;
    for &b in bytes {
        any |= JSON_NEEDS_ESCAPE[usize::from(b)];
    }
    any
}

/// Writes `value` as a JSON string literal into `out`, skipping
/// `serde_json::Serializer` entirely when no escaping is needed.
#[inline]
fn write_json_str_bytes(out: &mut Vec<u8>, value: &str) -> Result<(), serde_json::Error> {
    if !needs_json_escape(value.as_bytes()) {
        out.reserve(value.len() + 2);
        out.push(b'"');
        out.extend_from_slice(value.as_bytes());
        out.push(b'"');
        return Ok(());
    }
    serde_json::Serializer::new(out).serialize_str(value)
}

/// Writes `value` as a JSON string literal directly into a `String`, keeping
/// UTF-8 validity without whole-buffer `from_utf8` re-validation or `unsafe`.
#[inline]
fn write_json_str_utf8(out: &mut String, value: &str) {
    let bytes = value.as_bytes();
    if !needs_json_escape(bytes) {
        out.reserve(bytes.len() + 2);
        out.push('"');
        out.push_str(value);
        out.push('"');
        return;
    }
    write_json_str_utf8_escaped(out, value);
}

#[cold]
#[inline(never)]
fn write_json_str_utf8_escaped(out: &mut String, value: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    let bytes = value.as_bytes();
    let mut start = 0;
    for (idx, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            0x08 => "\\b",
            0x09 => "\\t",
            0x0A => "\\n",
            0x0C => "\\f",
            0x0D => "\\r",
            0x00..=0x1F => {
                if idx > start {
                    out.push_str(&value[start..idx]);
                }
                let code = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[usize::from(b >> 4)],
                    HEX[usize::from(b & 0x0f)],
                ];
                if let Ok(s) = std::str::from_utf8(&code) {
                    out.push_str(s);
                }
                start = idx + 1;
                continue;
            }
            _ => continue,
        };
        if idx > start {
            out.push_str(&value[start..idx]);
        }
        out.push_str(esc);
        start = idx + 1;
    }
    if start < bytes.len() {
        out.push_str(&value[start..]);
    }
    out.push('"');
}

#[derive(Clone, Copy)]
enum CompoundState {
    Container { has_value: bool },
    RawValue,
    Variant { has_value: bool },
}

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
    scratch: Vec<u8>,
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
            scratch: Vec::with_capacity(64),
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

    pub(crate) fn render_serialize_into<T: Serialize + ?Sized>(
        &mut self,
        level: usize,
        out: &mut Vec<u8>,
        value: &T,
    ) -> Result<usize, RenderError> {
        std::mem::swap(&mut self.out, out);
        self.level = level;
        self.depth = 0;
        self.peak = 0;
        self.refused = None;
        self.json_error = None;
        self.state_stack.clear();
        self.raw_value = false;

        let outcome = value.serialize(PrettyDirectSerializer { renderer: self });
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

    pub(crate) fn render_serialize_str_into<T: Serialize + ?Sized>(
        &mut self,
        level: usize,
        out: &mut String,
        value: &T,
    ) -> Result<usize, RenderError> {
        let mut renderer = PrettyStrRenderer {
            out,
            floats: self.floats,
            level,
            depth: 0,
            peak: 0,
            refused: None,
            json_error: None,
            state_stack: std::mem::take(&mut self.state_stack),
            raw_value: false,
            scratch: std::mem::take(&mut self.scratch),
        };
        renderer.state_stack.clear();
        let outcome = value.serialize(PrettyDirectStrSerializer {
            renderer: &mut renderer,
        });
        let refused = renderer.refused;
        let json_error = renderer.json_error.take();
        let peak = renderer.peak;
        self.state_stack = renderer.state_stack;
        self.scratch = renderer.scratch;

        if let Some(value) = refused {
            return Err(RenderError::NonFinite(value));
        }
        if let Err(ser_error) = outcome {
            let err = json_error.unwrap_or_else(|| ser::Error::custom(ser_error.to_string()));
            return Err(RenderError::Serialize(err));
        }
        Ok(peak)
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
    pub(crate) fn write_scalar<T: Serialize>(&mut self, value: T) -> Result<(), SerError> {
        self.enter_depth();
        let res = value
            .serialize(&mut serde_json::Serializer::new(&mut self.out))
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    pub(crate) fn write_f32(&mut self, value: f32) -> Result<(), SerError> {
        match self.floats {
            JsonFloats::Value => self.write_scalar(f64::from(value) + 0.0),
            JsonFloats::Canonical if !value.is_finite() => Err(self.refuse_float(f64::from(value))),
            JsonFloats::SerdeJson | JsonFloats::Canonical => self.write_scalar(value + 0.0),
        }
    }

    #[inline]
    pub(crate) fn write_f64(&mut self, value: f64) -> Result<(), SerError> {
        match self.floats {
            JsonFloats::Canonical if !value.is_finite() => Err(self.refuse_float(value)),
            JsonFloats::SerdeJson | JsonFloats::Value | JsonFloats::Canonical => {
                self.write_scalar(value + 0.0)
            }
        }
    }

    #[inline]
    pub(crate) fn write_str(&mut self, value: &str) -> Result<(), SerError> {
        self.enter_depth();
        let res = if self.raw_value {
            self.out.extend_from_slice(value.as_bytes());
            Ok(())
        } else {
            write_json_str_bytes(&mut self.out, value).map_err(|e| self.record_json_error(e))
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
            if let Err(err) = self.write_scalar(byte) {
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
        write_json_str_bytes(&mut self.out, key).map_err(|e| self.record_json_error(e))?;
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

    fn serialize_bool(self, value: bool) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_i8(self, value: i8) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_i16(self, value: i16) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_i32(self, value: i32) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_i64(self, value: i64) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_i128(self, value: i128) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_u8(self, value: u8) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_u16(self, value: u16) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_u32(self, value: u32) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_u64(self, value: u64) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_u128(self, value: u128) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_f32(self, value: f32) -> Result<(), SerError> {
        self.serialize_f64(f64::from(value))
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
        self.renderer.write_scalar(value)
    }
    fn serialize_str(self, value: &str) -> Result<(), SerError> {
        self.renderer.write_scalar(value)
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
        self.renderer.write_scalar(variant)
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.serialize_some(value)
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

/// Direct monomorphized serializer driving [`PrettyVecRenderer`] without
/// `SerAdapterInner` / `CompoundInner` enum dispatch.
struct PrettyDirectSerializer<'a> {
    renderer: &'a mut PrettyVecRenderer,
}

macro_rules! forward_direct_scalar {
    ($($method:ident($ty:ty) => $write:ident;)*) => {$(
        #[inline]
        fn $method(self, value: $ty) -> Result<(), SerError> {
            self.renderer.$write(value)
        }
    )*};
}

impl<'a> ser::Serializer for PrettyDirectSerializer<'a> {
    type Ok = ();
    type Error = SerError;
    type SerializeSeq = PrettyDirectCompound<'a>;
    type SerializeTuple = PrettyDirectCompound<'a>;
    type SerializeTupleStruct = PrettyDirectCompound<'a>;
    type SerializeTupleVariant = PrettyDirectCompound<'a>;
    type SerializeMap = PrettyDirectCompound<'a>;
    type SerializeStruct = PrettyDirectCompound<'a>;
    type SerializeStructVariant = PrettyDirectCompound<'a>;

    #[inline]
    fn serialize_bool(self, value: bool) -> Result<(), SerError> {
        self.renderer.write_bool(value);
        Ok(())
    }
    forward_direct_scalar! {
        serialize_i8(i8) => write_scalar;
        serialize_i16(i16) => write_scalar;
        serialize_i32(i32) => write_scalar;
        serialize_i64(i64) => write_scalar;
        serialize_i128(i128) => write_scalar;
        serialize_u8(u8) => write_scalar;
        serialize_u16(u16) => write_scalar;
        serialize_u32(u32) => write_scalar;
        serialize_u64(u64) => write_scalar;
        serialize_u128(u128) => write_scalar;
        serialize_f32(f32) => write_f32;
        serialize_f64(f64) => write_f64;
        serialize_char(char) => write_scalar;
        serialize_str(&str) => write_str;
        serialize_bytes(&[u8]) => write_bytes;
    }
    #[inline]
    fn serialize_none(self) -> Result<(), SerError> {
        self.renderer.write_null();
        Ok(())
    }
    #[inline]
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let res = value.serialize(PrettyDirectSerializer {
            renderer: self.renderer,
        });
        self.renderer.leave_depth();
        res
    }
    #[inline]
    fn serialize_unit(self) -> Result<(), SerError> {
        self.renderer.write_null();
        Ok(())
    }
    #[inline]
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), SerError> {
        self.renderer.write_null();
        Ok(())
    }
    #[inline]
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<(), SerError> {
        self.renderer.write_str(variant)
    }
    #[inline]
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let res = if name == RAW_VALUE_TOKEN {
            let prev = self.renderer.raw_value;
            self.renderer.raw_value = true;
            let inner = value.serialize(PrettyDirectSerializer {
                renderer: self.renderer,
            });
            self.renderer.raw_value = prev;
            inner
        } else {
            value.serialize(PrettyDirectSerializer {
                renderer: self.renderer,
            })
        };
        self.renderer.leave_depth();
        res
    }
    #[inline]
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.renderer.enter_depth();
        self.renderer.open_container(b'{');
        self.renderer.begin_element();
        if let Err(err) = write_json_str_bytes(&mut self.renderer.out, variant)
            .map_err(|e| self.renderer.record_json_error(e))
        {
            self.renderer.close_container(b'}');
            return Err(err);
        }
        self.renderer.out.extend_from_slice(b": ");
        let res = value.serialize(PrettyDirectSerializer {
            renderer: self.renderer,
        });
        if res.is_ok() {
            self.renderer.end_element();
        }
        self.renderer.close_container(b'}');
        res
    }
    #[inline]
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, SerError> {
        self.renderer.begin_seq();
        Ok(PrettyDirectCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, SerError> {
        self.renderer.begin_seq();
        Ok(PrettyDirectCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, SerError> {
        self.renderer.begin_seq();
        Ok(PrettyDirectCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, SerError> {
        self.renderer.begin_variant_compound(variant, b'[')?;
        Ok(PrettyDirectCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, SerError> {
        self.renderer.begin_map();
        Ok(PrettyDirectCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_struct(
        self,
        name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, SerError> {
        self.renderer.begin_struct(name);
        Ok(PrettyDirectCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, SerError> {
        self.renderer.begin_variant_compound(variant, b'{')?;
        Ok(PrettyDirectCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn collect_str<T: ?Sized + fmt::Display>(self, value: &T) -> Result<(), SerError> {
        self.renderer.write_collect_str(value)
    }
    #[inline]
    fn is_human_readable(&self) -> bool {
        true
    }
}

struct PrettyDirectCompound<'a> {
    renderer: &'a mut PrettyVecRenderer,
}

impl PrettyDirectCompound<'_> {
    #[inline]
    fn direct_seq_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.renderer.begin_element();
        value.serialize(PrettyDirectSerializer {
            renderer: self.renderer,
        })?;
        self.renderer.end_element();
        Ok(())
    }

    #[inline]
    fn direct_struct_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        if matches!(
            self.renderer.state_stack.last(),
            Some(CompoundState::RawValue)
        ) {
            if key != RAW_VALUE_TOKEN {
                let err = ser::Error::custom("raw value expected");
                return Err(self.renderer.record_json_error(err));
            }
            let prev = self.renderer.raw_value;
            self.renderer.raw_value = true;
            let res = value.serialize(PrettyDirectSerializer {
                renderer: self.renderer,
            });
            self.renderer.raw_value = prev;
            return res;
        }
        self.renderer.begin_element();
        write_json_str_bytes(&mut self.renderer.out, key)
            .map_err(|e| self.renderer.record_json_error(e))?;
        self.renderer.out.extend_from_slice(b": ");
        value.serialize(PrettyDirectSerializer {
            renderer: self.renderer,
        })?;
        self.renderer.end_element();
        Ok(())
    }
}

impl ser::SerializeSeq for PrettyDirectCompound<'_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.direct_seq_element(value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.end_seq();
        Ok(())
    }
}

impl ser::SerializeTuple for PrettyDirectCompound<'_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.direct_seq_element(value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.end_seq();
        Ok(())
    }
}

impl ser::SerializeTupleStruct for PrettyDirectCompound<'_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.direct_seq_element(value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.end_seq();
        Ok(())
    }
}

impl ser::SerializeTupleVariant for PrettyDirectCompound<'_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.direct_seq_element(value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.end_seq();
        Ok(())
    }
}

impl ser::SerializeMap for PrettyDirectCompound<'_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), SerError> {
        self.renderer.map_key(key)
    }
    #[inline]
    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        value.serialize(PrettyDirectSerializer {
            renderer: self.renderer,
        })?;
        self.renderer.end_element();
        Ok(())
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.end_object();
        Ok(())
    }
}

impl ser::SerializeStruct for PrettyDirectCompound<'_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.direct_struct_field(key, value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.end_object();
        Ok(())
    }
}

impl ser::SerializeStructVariant for PrettyDirectCompound<'_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.direct_struct_field(key, value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.end_object();
        Ok(())
    }
}

/// Direct-to-`String` pretty JSON renderer avoiding both `serde_erase` enum
/// dispatch and whole-buffer `String::from_utf8` re-validation.
struct PrettyStrRenderer<'o> {
    out: &'o mut String,
    floats: JsonFloats,
    level: usize,
    depth: usize,
    peak: usize,
    refused: Option<f64>,
    json_error: Option<serde_json::Error>,
    state_stack: Vec<CompoundState>,
    raw_value: bool,
    scratch: Vec<u8>,
}

impl PrettyStrRenderer<'_> {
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
        write_line_str(self.out, self.level, !first);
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
    fn open_container(&mut self, bracket: char) {
        self.out.push(bracket);
        self.level += 1;
        self.state_stack
            .push(CompoundState::Container { has_value: false });
    }

    #[inline]
    fn close_container(&mut self, bracket: char) {
        let state = self.state_stack.pop();
        match state {
            Some(CompoundState::Container { has_value }) => {
                self.level -= 1;
                if has_value {
                    write_line_str(self.out, self.level, false);
                }
                self.out.push(bracket);
                self.leave_depth();
            }
            Some(CompoundState::Variant { has_value }) => {
                self.level -= 1;
                if has_value {
                    write_line_str(self.out, self.level, false);
                }
                self.out.push(bracket);
                self.level -= 1;
                write_line_str(self.out, self.level, false);
                self.out.push('}');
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
    fn write_scalar<T: Serialize>(&mut self, value: T) -> Result<(), SerError> {
        self.enter_depth();
        self.scratch.clear();
        let res = value
            .serialize(&mut serde_json::Serializer::new(&mut self.scratch))
            .and_then(|()| {
                let text = std::str::from_utf8(&self.scratch)
                    .map_err(|_| ser::Error::custom("serde_json emitted non-UTF-8 scalar"))?;
                self.out.push_str(text);
                Ok(())
            })
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    fn write_f32(&mut self, value: f32) -> Result<(), SerError> {
        match self.floats {
            JsonFloats::Value => self.write_scalar(f64::from(value) + 0.0),
            JsonFloats::Canonical if !value.is_finite() => Err(self.refuse_float(f64::from(value))),
            JsonFloats::SerdeJson | JsonFloats::Canonical => self.write_scalar(value + 0.0),
        }
    }

    #[inline]
    fn write_f64(&mut self, value: f64) -> Result<(), SerError> {
        match self.floats {
            JsonFloats::Canonical if !value.is_finite() => Err(self.refuse_float(value)),
            JsonFloats::SerdeJson | JsonFloats::Value | JsonFloats::Canonical => {
                self.write_scalar(value + 0.0)
            }
        }
    }

    #[inline]
    fn write_str(&mut self, value: &str) {
        self.enter_depth();
        if self.raw_value {
            self.out.push_str(value);
        } else {
            write_json_str_utf8(self.out, value);
        }
        self.leave_depth();
    }

    #[inline]
    fn write_bytes(&mut self, value: &[u8]) -> Result<(), SerError> {
        self.enter_depth();
        self.open_container('[');
        for &byte in value {
            self.begin_element();
            if let Err(err) = self.write_scalar(byte) {
                self.close_container(']');
                return Err(err);
            }
            self.end_element();
        }
        self.close_container(']');
        Ok(())
    }

    #[inline]
    fn write_collect_str<T: ?Sized + fmt::Display>(&mut self, value: &T) -> Result<(), SerError> {
        self.enter_depth();
        self.scratch.clear();
        let res = serde_json::Serializer::new(&mut self.scratch)
            .collect_str(value)
            .and_then(|()| {
                let text = std::str::from_utf8(&self.scratch)
                    .map_err(|_| ser::Error::custom("serde_json emitted non-UTF-8 display text"))?;
                self.out.push_str(text);
                Ok(())
            })
            .map_err(|e| self.record_json_error(e));
        self.leave_depth();
        res
    }

    #[inline]
    fn begin_variant_compound(&mut self, variant: &'static str, open: char) {
        self.enter_depth();
        self.enter_depth();
        self.out.push('{');
        self.level += 1;
        write_line_str(self.out, self.level, false);
        write_json_str_utf8(self.out, variant);
        self.out.push_str(": ");
        self.out.push(open);
        self.level += 1;
        self.state_stack
            .push(CompoundState::Variant { has_value: false });
    }
}

struct PrettyDirectStrSerializer<'a, 'o> {
    renderer: &'a mut PrettyStrRenderer<'o>,
}

impl<'a, 'o> ser::Serializer for PrettyDirectStrSerializer<'a, 'o> {
    type Ok = ();
    type Error = SerError;
    type SerializeSeq = PrettyDirectStrCompound<'a, 'o>;
    type SerializeTuple = PrettyDirectStrCompound<'a, 'o>;
    type SerializeTupleStruct = PrettyDirectStrCompound<'a, 'o>;
    type SerializeTupleVariant = PrettyDirectStrCompound<'a, 'o>;
    type SerializeMap = PrettyDirectStrCompound<'a, 'o>;
    type SerializeStruct = PrettyDirectStrCompound<'a, 'o>;
    type SerializeStructVariant = PrettyDirectStrCompound<'a, 'o>;

    #[inline]
    fn serialize_bool(self, value: bool) -> Result<(), SerError> {
        self.renderer.enter_depth();
        self.renderer
            .out
            .push_str(if value { "true" } else { "false" });
        self.renderer.leave_depth();
        Ok(())
    }
    forward_direct_scalar! {
        serialize_i8(i8) => write_scalar;
        serialize_i16(i16) => write_scalar;
        serialize_i32(i32) => write_scalar;
        serialize_i64(i64) => write_scalar;
        serialize_i128(i128) => write_scalar;
        serialize_u8(u8) => write_scalar;
        serialize_u16(u16) => write_scalar;
        serialize_u32(u32) => write_scalar;
        serialize_u64(u64) => write_scalar;
        serialize_u128(u128) => write_scalar;
        serialize_f32(f32) => write_f32;
        serialize_f64(f64) => write_f64;
        serialize_char(char) => write_scalar;
        serialize_bytes(&[u8]) => write_bytes;
    }
    #[inline]
    fn serialize_str(self, value: &str) -> Result<(), SerError> {
        self.renderer.write_str(value);
        Ok(())
    }
    #[inline]
    fn serialize_none(self) -> Result<(), SerError> {
        self.renderer.enter_depth();
        self.renderer.out.push_str("null");
        self.renderer.leave_depth();
        Ok(())
    }
    #[inline]
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let res = value.serialize(PrettyDirectStrSerializer {
            renderer: self.renderer,
        });
        self.renderer.leave_depth();
        res
    }
    #[inline]
    fn serialize_unit(self) -> Result<(), SerError> {
        self.serialize_none()
    }
    #[inline]
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), SerError> {
        self.serialize_none()
    }
    #[inline]
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<(), SerError> {
        self.renderer.write_str(variant);
        Ok(())
    }
    #[inline]
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let res = if name == RAW_VALUE_TOKEN {
            let prev = self.renderer.raw_value;
            self.renderer.raw_value = true;
            let inner = value.serialize(PrettyDirectStrSerializer {
                renderer: self.renderer,
            });
            self.renderer.raw_value = prev;
            inner
        } else {
            value.serialize(PrettyDirectStrSerializer {
                renderer: self.renderer,
            })
        };
        self.renderer.leave_depth();
        res
    }
    #[inline]
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.renderer.enter_depth();
        self.renderer.open_container('{');
        self.renderer.begin_element();
        write_json_str_utf8(self.renderer.out, variant);
        self.renderer.out.push_str(": ");
        let res = value.serialize(PrettyDirectStrSerializer {
            renderer: self.renderer,
        });
        if res.is_ok() {
            self.renderer.end_element();
        }
        self.renderer.close_container('}');
        res
    }
    #[inline]
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, SerError> {
        self.renderer.enter_depth();
        self.renderer.open_container('[');
        Ok(PrettyDirectStrCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, SerError> {
        self.serialize_seq(None)
    }
    #[inline]
    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, SerError> {
        self.serialize_seq(None)
    }
    #[inline]
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, SerError> {
        self.renderer.begin_variant_compound(variant, '[');
        Ok(PrettyDirectStrCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, SerError> {
        self.renderer.enter_depth();
        self.renderer.open_container('{');
        Ok(PrettyDirectStrCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_struct(
        self,
        name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, SerError> {
        self.renderer.enter_depth();
        if name == RAW_VALUE_TOKEN {
            self.renderer.state_stack.push(CompoundState::RawValue);
        } else {
            self.renderer.open_container('{');
        }
        Ok(PrettyDirectStrCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, SerError> {
        self.renderer.begin_variant_compound(variant, '{');
        Ok(PrettyDirectStrCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn collect_str<T: ?Sized + fmt::Display>(self, value: &T) -> Result<(), SerError> {
        self.renderer.write_collect_str(value)
    }
    #[inline]
    fn is_human_readable(&self) -> bool {
        true
    }
}

struct PrettyDirectStrCompound<'a, 'o> {
    renderer: &'a mut PrettyStrRenderer<'o>,
}

impl PrettyDirectStrCompound<'_, '_> {
    #[inline]
    fn direct_seq_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.renderer.begin_element();
        value.serialize(PrettyDirectStrSerializer {
            renderer: self.renderer,
        })?;
        self.renderer.end_element();
        Ok(())
    }

    #[inline]
    fn direct_struct_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        if matches!(
            self.renderer.state_stack.last(),
            Some(CompoundState::RawValue)
        ) {
            if key != RAW_VALUE_TOKEN {
                let err = ser::Error::custom("raw value expected");
                return Err(self.renderer.record_json_error(err));
            }
            let prev = self.renderer.raw_value;
            self.renderer.raw_value = true;
            let res = value.serialize(PrettyDirectStrSerializer {
                renderer: self.renderer,
            });
            self.renderer.raw_value = prev;
            return res;
        }
        self.renderer.begin_element();
        write_json_str_utf8(self.renderer.out, key);
        self.renderer.out.push_str(": ");
        value.serialize(PrettyDirectStrSerializer {
            renderer: self.renderer,
        })?;
        self.renderer.end_element();
        Ok(())
    }
}

impl ser::SerializeSeq for PrettyDirectStrCompound<'_, '_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.direct_seq_element(value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.close_container(']');
        Ok(())
    }
}

impl ser::SerializeTuple for PrettyDirectStrCompound<'_, '_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.direct_seq_element(value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.close_container(']');
        Ok(())
    }
}

impl ser::SerializeTupleStruct for PrettyDirectStrCompound<'_, '_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.direct_seq_element(value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.close_container(']');
        Ok(())
    }
}

impl ser::SerializeTupleVariant for PrettyDirectStrCompound<'_, '_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.direct_seq_element(value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.close_container(']');
        Ok(())
    }
}

impl ser::SerializeMap for PrettyDirectStrCompound<'_, '_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), SerError> {
        self.renderer.begin_element();
        key.serialize(PrettyStrMapKeySerializer {
            renderer: self.renderer,
        })?;
        self.renderer.out.push_str(": ");
        Ok(())
    }
    #[inline]
    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        value.serialize(PrettyDirectStrSerializer {
            renderer: self.renderer,
        })?;
        self.renderer.end_element();
        Ok(())
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.close_container('}');
        Ok(())
    }
}

impl ser::SerializeStruct for PrettyDirectStrCompound<'_, '_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.direct_struct_field(key, value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.close_container('}');
        Ok(())
    }
}

impl ser::SerializeStructVariant for PrettyDirectStrCompound<'_, '_> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.direct_struct_field(key, value)
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.close_container('}');
        Ok(())
    }
}

struct PrettyStrMapKeySerializer<'a, 'o> {
    renderer: &'a mut PrettyStrRenderer<'o>,
}

impl PrettyStrMapKeySerializer<'_, '_> {
    fn key_must_be_string(&mut self) -> SerError {
        let err: serde_json::Error = ser::Error::custom("key must be a string");
        self.renderer.record_json_error(err)
    }
}

impl ser::Serializer for PrettyStrMapKeySerializer<'_, '_> {
    type Ok = ();
    type Error = SerError;
    type SerializeSeq = ser::Impossible<(), SerError>;
    type SerializeTuple = ser::Impossible<(), SerError>;
    type SerializeTupleStruct = ser::Impossible<(), SerError>;
    type SerializeTupleVariant = ser::Impossible<(), SerError>;
    type SerializeMap = ser::Impossible<(), SerError>;
    type SerializeStruct = ser::Impossible<(), SerError>;
    type SerializeStructVariant = ser::Impossible<(), SerError>;

    fn serialize_bool(self, value: bool) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_i8(self, value: i8) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_i16(self, value: i16) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_i32(self, value: i32) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_i64(self, value: i64) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_i128(self, value: i128) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_u8(self, value: u8) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_u16(self, value: u16) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_u32(self, value: u32) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_u64(self, value: u64) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_u128(self, value: u128) -> Result<(), SerError> {
        self.renderer.write_collect_str(&value)
    }
    fn serialize_f32(self, value: f32) -> Result<(), SerError> {
        self.serialize_f64(f64::from(value))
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
        self.renderer.write_scalar(value)
    }
    fn serialize_str(self, value: &str) -> Result<(), SerError> {
        self.renderer.write_str(value);
        Ok(())
    }
    fn serialize_bytes(mut self, _value: &[u8]) -> Result<(), SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_none(mut self) -> Result<(), SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), SerError> {
        self.renderer.enter_depth();
        let res = value.serialize(PrettyStrMapKeySerializer {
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
        self.renderer.write_str(variant);
        Ok(())
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.serialize_some(value)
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

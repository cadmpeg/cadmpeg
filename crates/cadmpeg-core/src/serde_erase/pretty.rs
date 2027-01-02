// SPDX-License-Identifier: Apache-2.0
//! Stack-based, generic-sink pretty JSON serializer for `cadmpeg-core`.
//!
//! One serializer drives the erased `write_pretty_json_erased` writer
//! (`IoSink` + `FiniteHooks`), the erased chunk renderer (`Vec<u8>`), the
//! direct byte renderer (`Vec<u8>`), and the direct `String` renderer
//! (`StrSink`) without per-container `Box<ConcreteCompound>` allocations or
//! whole-buffer `String::from_utf8` re-validation.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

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

/// A string of at least this many bytes that needs escapes is escaped once
/// per [`EscapedTexts`].
const KEPT_TEXT_BYTES: usize = 64 * 1024;

/// The strings and escaped literals one [`EscapedTexts`] holds, in bytes.
const KEPT_BYTES: usize = 64 << 20;

/// The JSON string literals of the long strings a walk has escaped, so that a
/// value it writes many times is escaped once. Each is found by the text of
/// the string, and one walk's threads share them.
#[derive(Default)]
pub struct EscapedTexts(Mutex<Kept>);

#[derive(Default)]
struct Kept {
    // Ordered, so that a lookup reads the text only as far as it must.
    literals: BTreeMap<Box<str>, Arc<String>>,
    bytes: usize,
}

impl EscapedTexts {
    /// The literal of `value`, where this holds it or has room for its
    /// longest form.
    fn literal(&self, value: &str) -> Option<Arc<String>> {
        {
            let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(literal) = kept.literals.get(value) {
                return Some(Arc::clone(literal));
            }
            // Every byte can take an escape of six, and the text is held too.
            if value.len().checked_mul(7)? > KEPT_BYTES.checked_sub(kept.bytes)? {
                return None;
            }
        }
        let mut literal = String::with_capacity(value.len() + value.len() / 8);
        write_json_str_utf8_escaped(&mut literal, value);
        literal.shrink_to_fit();
        let bytes = value.len() + literal.capacity();
        let literal = Arc::new(literal);
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let held = kept.bytes + bytes;
        if held <= KEPT_BYTES && !kept.literals.contains_key(value) {
            kept.literals.insert(value.into(), Arc::clone(&literal));
            kept.bytes = held;
        }
        Some(literal)
    }
}

pub(crate) trait PrettySink {
    fn push_str(&mut self, text: &str) -> Result<(), serde_json::Error>;
    fn write_scalar<T: Serialize>(&mut self, value: T) -> Result<(), serde_json::Error>;
    fn write_json_str(&mut self, value: &str) -> Result<(), serde_json::Error>;
    fn write_collect_str<T: ?Sized + fmt::Display>(
        &mut self,
        value: &T,
    ) -> Result<(), serde_json::Error>;
}

impl PrettySink for Vec<u8> {
    #[inline]
    fn push_str(&mut self, text: &str) -> Result<(), serde_json::Error> {
        self.extend_from_slice(text.as_bytes());
        Ok(())
    }

    #[inline]
    fn write_scalar<T: Serialize>(&mut self, value: T) -> Result<(), serde_json::Error> {
        value.serialize(&mut serde_json::Serializer::new(self))
    }

    #[inline]
    fn write_json_str(&mut self, value: &str) -> Result<(), serde_json::Error> {
        if !needs_json_escape(value.as_bytes()) {
            drop(self.try_reserve(value.len() + 2));
            self.push(b'"');
            self.extend_from_slice(value.as_bytes());
            self.push(b'"');
            return Ok(());
        }
        serde_json::Serializer::new(self).serialize_str(value)
    }

    #[inline]
    fn write_collect_str<T: ?Sized + fmt::Display>(
        &mut self,
        value: &T,
    ) -> Result<(), serde_json::Error> {
        serde_json::Serializer::new(self).collect_str(value)
    }
}

struct StrSink<'a> {
    out: &'a mut String,
    scratch: &'a mut Vec<u8>,
}

impl StrSink<'_> {
    #[inline]
    fn write_via_scratch(
        &mut self,
        label: &'static str,
        emit: impl FnOnce(&mut serde_json::Serializer<&mut Vec<u8>>) -> Result<(), serde_json::Error>,
    ) -> Result<(), serde_json::Error> {
        self.scratch.clear();
        emit(&mut serde_json::Serializer::new(&mut *self.scratch))?;
        let text = std::str::from_utf8(self.scratch).map_err(|_| ser::Error::custom(label))?;
        self.out.push_str(text);
        Ok(())
    }
}

impl PrettySink for StrSink<'_> {
    #[inline]
    fn push_str(&mut self, text: &str) -> Result<(), serde_json::Error> {
        self.out.push_str(text);
        Ok(())
    }

    #[inline]
    fn write_scalar<T: Serialize>(&mut self, value: T) -> Result<(), serde_json::Error> {
        self.write_via_scratch("serde_json emitted non-UTF-8 scalar", |s| {
            value.serialize(s)
        })
    }

    #[inline]
    fn write_json_str(&mut self, value: &str) -> Result<(), serde_json::Error> {
        write_json_str_utf8(self.out, value);
        Ok(())
    }

    #[inline]
    fn write_collect_str<T: ?Sized + fmt::Display>(
        &mut self,
        value: &T,
    ) -> Result<(), serde_json::Error> {
        self.write_via_scratch("serde_json emitted non-UTF-8 display text", |s| {
            s.collect_str(value)
        })
    }
}

pub(crate) struct IoSink<'a> {
    pub(crate) writer: &'a mut dyn std::io::Write,
}

impl PrettySink for IoSink<'_> {
    #[inline]
    fn push_str(&mut self, text: &str) -> Result<(), serde_json::Error> {
        self.writer
            .write_all(text.as_bytes())
            .map_err(serde_json::Error::io)
    }

    #[inline]
    fn write_scalar<T: Serialize>(&mut self, value: T) -> Result<(), serde_json::Error> {
        value.serialize(&mut serde_json::Serializer::new(&mut *self.writer))
    }

    #[inline]
    fn write_json_str(&mut self, value: &str) -> Result<(), serde_json::Error> {
        if !needs_json_escape(value.as_bytes()) {
            self.push_str("\"")?;
            self.push_str(value)?;
            return self.push_str("\"");
        }
        serde_json::Serializer::new(&mut *self.writer).serialize_str(value)
    }

    #[inline]
    fn write_collect_str<T: ?Sized + fmt::Display>(
        &mut self,
        value: &T,
    ) -> Result<(), serde_json::Error> {
        serde_json::Serializer::new(&mut *self.writer).collect_str(value)
    }
}

pub(crate) trait PrettyHooks {
    fn enter(&mut self) -> Result<(), SerError> {
        Ok(())
    }
    fn leave(&mut self) {}
    fn set_level(&mut self, _level: usize) {}
    fn begin_map(&mut self) {}
    fn begin_struct(&mut self, _name: &'static str) {}
    fn end_struct(&mut self) {}
}

impl PrettyHooks for () {}

#[derive(Clone, Copy)]
enum CompoundState {
    Container { has_value: bool },
    Struct { has_value: bool },
    RawValue,
    Variant { has_value: bool },
}

#[derive(Clone, Copy)]
enum Float {
    F32(f32),
    F64(f64),
}

pub(crate) enum RenderError {
    NonFinite(f64),
    Serialize(serde_json::Error),
}

pub(crate) struct PrettyRenderer<S, H = ()> {
    pub(crate) sink: S,
    pub(crate) hooks: H,
    floats: JsonFloats,
    level: usize,
    depth: usize,
    peak: usize,
    refused: Option<f64>,
    json_error: Option<serde_json::Error>,
    state_stack: Vec<CompoundState>,
    raw_value: bool,
    scratch: Vec<u8>,
    pub(crate) texts: Option<Arc<EscapedTexts>>,
}

pub(crate) type PrettyVecRenderer = PrettyRenderer<Vec<u8>, ()>;

impl<S: PrettySink, H: PrettyHooks> PrettyRenderer<S, H> {
    pub(crate) fn with_sink(sink: S, floats: JsonFloats, hooks: H, level: usize) -> Self {
        Self {
            sink,
            hooks,
            floats,
            level,
            depth: 0,
            peak: 0,
            refused: None,
            json_error: None,
            state_stack: Vec::new(),
            raw_value: false,
            scratch: Vec::new(),
            texts: None,
        }
    }

    pub(crate) fn finish_result(
        &mut self,
        outcome: Result<(), SerError>,
    ) -> Result<usize, RenderError> {
        if let Some(value) = self.refused {
            return Err(RenderError::NonFinite(value));
        }
        if let Err(ser_error) = outcome {
            return Err(self.finish_error(&ser_error));
        }
        Ok(self.peak)
    }

    pub(crate) fn finish_error(&mut self, ser_error: &SerError) -> RenderError {
        if let Some(value) = self.refused {
            return RenderError::NonFinite(value);
        }
        let err = self
            .json_error
            .take()
            .unwrap_or_else(|| ser::Error::custom(ser_error.to_string()));
        RenderError::Serialize(err)
    }

    #[inline]
    fn enter_depth(&mut self) -> Result<(), SerError> {
        self.hooks.enter()?;
        self.depth += 1;
        if self.depth > self.peak {
            self.peak = self.depth;
        }
        Ok(())
    }

    #[inline]
    fn leave_depth(&mut self) {
        self.depth -= 1;
        self.hooks.leave();
    }

    #[inline]
    fn with_depth<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, SerError>,
    ) -> Result<T, SerError> {
        self.enter_depth()?;
        let res = f(self);
        self.leave_depth();
        res
    }

    #[inline]
    fn set_level(&mut self, level: usize) {
        self.level = level;
        self.hooks.set_level(level);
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
    fn push_str(&mut self, text: &str) -> Result<(), SerError> {
        self.sink
            .push_str(text)
            .map_err(|e| self.record_json_error(e))
    }

    #[inline]
    fn write_json_key(&mut self, key: &str) -> Result<(), SerError> {
        self.sink
            .write_json_str(key)
            .map_err(|e| self.record_json_error(e))
    }

    #[inline]
    fn write_sink(
        &mut self,
        emit: impl FnOnce(&mut S) -> Result<(), serde_json::Error>,
    ) -> Result<(), SerError> {
        self.with_depth(|this| emit(&mut this.sink).map_err(|e| this.record_json_error(e)))
    }

    #[inline]
    fn write_line(&mut self, level: usize, comma: bool) -> Result<(), SerError> {
        line_break_str(level, comma, |part| self.sink.push_str(part))
            .map_err(|e| self.record_json_error(e))
    }

    #[inline]
    fn begin_element(&mut self) -> Result<(), SerError> {
        let first = match self.state_stack.last() {
            Some(
                CompoundState::Container { has_value }
                | CompoundState::Struct { has_value }
                | CompoundState::Variant { has_value },
            ) => !*has_value,
            Some(CompoundState::RawValue) | None => true,
        };
        self.write_line(self.level, !first)
    }

    #[inline]
    fn end_element(&mut self) {
        if let Some(
            CompoundState::Container { has_value }
            | CompoundState::Struct { has_value }
            | CompoundState::Variant { has_value },
        ) = self.state_stack.last_mut()
        {
            *has_value = true;
        }
    }

    #[inline]
    fn open_container(&mut self, bracket: &str, state: CompoundState) -> Result<(), SerError> {
        self.push_str(bracket)?;
        self.set_level(self.level + 1);
        self.state_stack.push(state);
        Ok(())
    }

    #[inline]
    fn close_container(&mut self, bracket: &str) -> Result<(), SerError> {
        let state = self.state_stack.pop();
        match state {
            Some(CompoundState::Container { has_value }) => {
                self.set_level(self.level - 1);
                if has_value {
                    self.write_line(self.level, false)?;
                }
                self.push_str(bracket)?;
                self.leave_depth();
            }
            Some(CompoundState::Struct { has_value }) => {
                self.set_level(self.level - 1);
                if has_value {
                    self.write_line(self.level, false)?;
                }
                self.push_str(bracket)?;
                self.hooks.end_struct();
                self.leave_depth();
            }
            Some(CompoundState::Variant { has_value }) => {
                self.set_level(self.level - 1);
                if has_value {
                    self.write_line(self.level, false)?;
                }
                self.push_str(bracket)?;
                self.set_level(self.level - 1);
                self.write_line(self.level, false)?;
                self.push_str("}")?;
                self.leave_depth();
                self.leave_depth();
            }
            Some(CompoundState::RawValue) => {
                self.hooks.end_struct();
                self.leave_depth();
            }
            None => {}
        }
        Ok(())
    }

    #[inline]
    fn write_scalar_checked<T: Serialize>(&mut self, value: T) -> Result<(), SerError> {
        self.write_sink(|sink| sink.write_scalar(value))
    }

    #[inline]
    fn write_float(&mut self, value: Float) -> Result<(), SerError> {
        let wide = match value {
            Float::F32(v) => f64::from(v),
            Float::F64(v) => v,
        };
        match self.floats {
            JsonFloats::Canonical if !wide.is_finite() => {
                self.with_depth(|this| Err(this.refuse_float(wide)))
            }
            JsonFloats::Value => self.write_scalar_checked(wide + 0.0),
            JsonFloats::Canonical | JsonFloats::SerdeJson => match value {
                Float::F32(v) => self.write_scalar_checked(v + 0.0),
                Float::F64(v) => self.write_scalar_checked(v + 0.0),
            },
        }
    }

    #[inline]
    fn write_bool_checked(&mut self, value: bool) -> Result<(), SerError> {
        self.with_depth(|this| this.push_str(if value { "true" } else { "false" }))
    }

    #[inline]
    fn write_null_checked(&mut self) -> Result<(), SerError> {
        self.with_depth(|this| this.push_str("null"))
    }

    #[inline]
    fn write_json_str_checked(&mut self, value: &str) -> Result<(), SerError> {
        if value.len() >= KEPT_TEXT_BYTES && needs_json_escape(value.as_bytes()) {
            if let Some(text) = self.texts.as_ref().and_then(|texts| texts.literal(value)) {
                return self.write_sink(|sink| sink.push_str(&text));
            }
        }
        self.write_sink(|sink| sink.write_json_str(value))
    }

    #[inline]
    fn write_str_checked(&mut self, value: &str) -> Result<(), SerError> {
        if self.raw_value {
            self.with_depth(|this| this.push_str(value))
        } else {
            self.write_json_str_checked(value)
        }
    }

    fn abort_container(&mut self, bracket: &str, err: SerError) -> SerError {
        match self.close_container(bracket) {
            Ok(()) | Err(_) => err,
        }
    }

    #[inline]
    fn write_bytes_checked(&mut self, value: &[u8]) -> Result<(), SerError> {
        self.enter_depth()?;
        self.open_container("[", CompoundState::Container { has_value: false })?;
        for &byte in value {
            self.begin_element()?;
            if let Err(err) = self
                .sink
                .write_scalar(byte)
                .map_err(|e| self.record_json_error(e))
            {
                return Err(self.abort_container("]", err));
            }
            self.end_element();
        }
        self.close_container("]")
    }

    #[inline]
    fn write_collect_str_checked<T: ?Sized + fmt::Display>(
        &mut self,
        value: &T,
    ) -> Result<(), SerError> {
        self.write_sink(|sink| sink.write_collect_str(value))
    }

    #[inline]
    fn seq_element_with(
        &mut self,
        emit: impl FnOnce(&mut Self) -> Result<(), SerError>,
    ) -> Result<(), SerError> {
        self.begin_element()?;
        emit(self)?;
        self.end_element();
        Ok(())
    }

    #[inline]
    fn write_newtype_variant_checked<T: ?Sized + Serialize>(
        &mut self,
        variant: &'static str,
        value: &T,
        serialize: impl FnOnce(&mut Self, &T) -> Result<(), SerError>,
    ) -> Result<(), SerError> {
        self.enter_depth()?;
        self.open_container("{", CompoundState::Container { has_value: false })?;
        self.begin_element()?;
        if let Err(err) = self.write_json_key(variant) {
            return Err(self.abort_container("}", err));
        }
        if let Err(err) = self.push_str(": ") {
            return Err(self.abort_container("}", err));
        }
        let res = serialize(self, value);
        if res.is_ok() {
            self.end_element();
        }
        self.close_container("}")?;
        res
    }

    #[inline]
    fn begin_seq_checked(&mut self) -> Result<(), SerError> {
        self.enter_depth()?;
        self.open_container("[", CompoundState::Container { has_value: false })
    }

    #[inline]
    fn begin_map_checked(&mut self) -> Result<(), SerError> {
        self.enter_depth()?;
        self.hooks.begin_map();
        self.open_container("{", CompoundState::Container { has_value: false })
    }

    #[inline]
    fn begin_struct_checked(&mut self, name: &'static str) -> Result<(), SerError> {
        self.enter_depth()?;
        self.hooks.begin_struct(name);
        if name == RAW_VALUE_TOKEN {
            self.state_stack.push(CompoundState::RawValue);
            Ok(())
        } else {
            self.open_container("{", CompoundState::Struct { has_value: false })
        }
    }

    #[inline]
    fn begin_variant_compound_checked(
        &mut self,
        variant: &'static str,
        open: &str,
    ) -> Result<(), SerError> {
        self.enter_depth()?;
        if let Err(err) = self.enter_depth() {
            self.leave_depth();
            return Err(err);
        }
        if let Err(err) = self.push_str("{") {
            self.leave_depth();
            self.leave_depth();
            return Err(err);
        }
        self.set_level(self.level + 1);
        let level = self.level;
        if let Err(err) = self
            .write_line(level, false)
            .and_then(|()| self.write_json_key(variant))
            .and_then(|()| self.push_str(": "))
            .and_then(|()| self.push_str(open))
        {
            self.set_level(self.level - 1);
            self.leave_depth();
            self.leave_depth();
            return Err(err);
        }
        self.set_level(self.level + 1);
        self.state_stack
            .push(CompoundState::Variant { has_value: false });
        Ok(())
    }

    #[inline]
    fn struct_field_checked<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
        serialize: impl FnOnce(&mut Self, &T) -> Result<(), SerError>,
    ) -> Result<(), SerError> {
        if matches!(self.state_stack.last(), Some(CompoundState::RawValue)) {
            if key != RAW_VALUE_TOKEN {
                let err = ser::Error::custom("raw value expected");
                return Err(self.record_json_error(err));
            }
            let prev = self.raw_value;
            self.raw_value = true;
            let res = serialize(self, value);
            self.raw_value = prev;
            return res;
        }
        self.begin_element()?;
        self.write_json_key(key)?;
        self.push_str(": ")?;
        serialize(self, value)?;
        self.end_element();
        Ok(())
    }

    #[inline]
    fn map_key_checked<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), SerError> {
        self.begin_element()?;
        key.serialize(PrettyMapKeySerializer { renderer: self })?;
        self.push_str(": ")
    }
}

impl PrettyVecRenderer {
    pub(crate) fn new(floats: JsonFloats) -> Self {
        Self::with_sink(Vec::new(), floats, (), 0)
    }

    fn reset(&mut self, level: usize) {
        self.level = level;
        self.depth = 0;
        self.peak = 0;
        self.refused = None;
        self.json_error = None;
        self.state_stack.clear();
        self.raw_value = false;
    }

    fn finish_vec(
        &mut self,
        out: &mut Vec<u8>,
        outcome: Result<(), SerError>,
    ) -> Result<usize, RenderError> {
        std::mem::swap(&mut self.sink, out);
        self.finish_result(outcome)
    }

    fn expect_infallible(result: &Result<(), SerError>) {
        debug_assert!(
            result.is_ok(),
            "Vec<u8> sink and () hooks are infallible: {result:?}"
        );
    }

    fn render_with(
        &mut self,
        level: usize,
        out: &mut Vec<u8>,
        run: impl FnOnce(&mut Self) -> Result<(), SerError>,
    ) -> Result<usize, RenderError> {
        std::mem::swap(&mut self.sink, out);
        self.reset(level);
        let outcome = run(self);
        self.finish_vec(out, outcome)
    }

    pub(crate) fn render_into(
        &mut self,
        level: usize,
        out: &mut Vec<u8>,
        write: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
    ) -> Result<usize, RenderError> {
        self.render_with(level, out, |this| {
            write(SerAdapter(SerAdapterInner::Pretty(this)))
        })
    }

    pub(crate) fn render_serialize_into<T: Serialize + ?Sized>(
        &mut self,
        level: usize,
        out: &mut Vec<u8>,
        value: &T,
    ) -> Result<usize, RenderError> {
        self.render_with(level, out, |this| {
            value.serialize(PrettyDirectSerializer::new(this))
        })
    }

    pub(crate) fn render_serialize_str_into<T: Serialize + ?Sized>(
        &mut self,
        level: usize,
        out: &mut String,
        value: &T,
    ) -> Result<usize, RenderError> {
        let mut renderer = PrettyRenderer::with_sink(
            StrSink {
                out,
                scratch: &mut self.scratch,
            },
            self.floats,
            (),
            level,
        );
        renderer.state_stack = std::mem::take(&mut self.state_stack);
        renderer.state_stack.clear();
        renderer.texts.clone_from(&self.texts);
        let outcome = value.serialize(PrettyDirectSerializer::new(&mut renderer));
        let result = renderer.finish_result(outcome);
        self.state_stack = renderer.state_stack;
        result
    }

    #[inline]
    fn serialize_nested<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        value.serialize(SerAdapter(SerAdapterInner::Pretty(self)))
    }

    #[inline]
    pub(crate) fn write_bool(&mut self, value: bool) {
        Self::expect_infallible(&self.write_bool_checked(value));
    }

    #[inline]
    pub(crate) fn write_scalar<T: Serialize>(&mut self, value: T) -> Result<(), SerError> {
        self.write_scalar_checked(value)
    }

    #[inline]
    pub(crate) fn write_f32(&mut self, value: f32) -> Result<(), SerError> {
        self.write_float(Float::F32(value))
    }

    #[inline]
    pub(crate) fn write_f64(&mut self, value: f64) -> Result<(), SerError> {
        self.write_float(Float::F64(value))
    }

    #[inline]
    pub(crate) fn write_str(&mut self, value: &str) -> Result<(), SerError> {
        self.write_str_checked(value)
    }

    #[inline]
    pub(crate) fn write_bytes(&mut self, value: &[u8]) -> Result<(), SerError> {
        self.write_bytes_checked(value)
    }

    #[inline]
    pub(crate) fn write_null(&mut self) {
        Self::expect_infallible(&self.write_null_checked());
    }

    #[inline]
    pub(crate) fn write_some<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.with_depth(|this| this.serialize_nested(value))
    }

    #[inline]
    pub(crate) fn write_newtype_struct<T: ?Sized + Serialize>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.with_depth(|this| {
            if name == RAW_VALUE_TOKEN {
                let prev = this.raw_value;
                this.raw_value = true;
                let inner = this.serialize_nested(value);
                this.raw_value = prev;
                inner
            } else {
                this.serialize_nested(value)
            }
        })
    }

    #[inline]
    pub(crate) fn write_newtype_variant<T: ?Sized + Serialize>(
        &mut self,
        variant: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.write_newtype_variant_checked(variant, value, Self::serialize_nested)
    }

    #[inline]
    pub(crate) fn begin_seq(&mut self) {
        Self::expect_infallible(&self.begin_seq_checked());
    }

    #[inline]
    pub(crate) fn begin_map(&mut self) {
        Self::expect_infallible(&self.begin_map_checked());
    }

    #[inline]
    pub(crate) fn begin_struct(&mut self, name: &'static str) {
        Self::expect_infallible(&self.begin_struct_checked(name));
    }

    #[inline]
    pub(crate) fn begin_variant_compound(
        &mut self,
        variant: &'static str,
        open: u8,
    ) -> Result<(), SerError> {
        self.begin_variant_compound_checked(variant, if open == b'[' { "[" } else { "{" })
    }

    #[inline]
    pub(crate) fn seq_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.seq_element_with(|this| this.serialize_nested(value))
    }

    #[inline]
    pub(crate) fn map_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), SerError> {
        self.map_key_checked(key)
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
        self.struct_field_checked(key, value, Self::serialize_nested)
    }

    #[inline]
    pub(crate) fn end_seq(&mut self) {
        Self::expect_infallible(&self.close_container("]"));
    }

    #[inline]
    pub(crate) fn end_object(&mut self) {
        Self::expect_infallible(&self.close_container("}"));
    }

    #[inline]
    pub(crate) fn write_collect_str<T: ?Sized + fmt::Display>(
        &mut self,
        value: &T,
    ) -> Result<(), SerError> {
        self.write_collect_str_checked(value)
    }
}

pub(crate) struct PrettyDirectSerializer<'a, S, H> {
    renderer: &'a mut PrettyRenderer<S, H>,
}

impl<'a, S, H> PrettyDirectSerializer<'a, S, H> {
    pub(crate) fn new(renderer: &'a mut PrettyRenderer<S, H>) -> Self {
        Self { renderer }
    }
}

macro_rules! forward_direct_scalar {
    ($($method:ident($ty:ty) => $write:ident;)*) => {$(
        #[inline]
        fn $method(self, value: $ty) -> Result<(), SerError> {
            self.renderer.$write(value)
        }
    )*};
}

impl<'a, S: PrettySink, H: PrettyHooks> ser::Serializer for PrettyDirectSerializer<'a, S, H> {
    type Ok = ();
    type Error = SerError;
    type SerializeSeq = PrettyDirectCompound<'a, S, H>;
    type SerializeTuple = PrettyDirectCompound<'a, S, H>;
    type SerializeTupleStruct = PrettyDirectCompound<'a, S, H>;
    type SerializeTupleVariant = PrettyDirectCompound<'a, S, H>;
    type SerializeMap = PrettyDirectCompound<'a, S, H>;
    type SerializeStruct = PrettyDirectCompound<'a, S, H>;
    type SerializeStructVariant = PrettyDirectCompound<'a, S, H>;

    #[inline]
    fn serialize_bool(self, value: bool) -> Result<(), SerError> {
        self.renderer.write_bool_checked(value)
    }
    forward_direct_scalar! {
        serialize_i8(i8) => write_scalar_checked;
        serialize_i16(i16) => write_scalar_checked;
        serialize_i32(i32) => write_scalar_checked;
        serialize_i64(i64) => write_scalar_checked;
        serialize_i128(i128) => write_scalar_checked;
        serialize_u8(u8) => write_scalar_checked;
        serialize_u16(u16) => write_scalar_checked;
        serialize_u32(u32) => write_scalar_checked;
        serialize_u64(u64) => write_scalar_checked;
        serialize_u128(u128) => write_scalar_checked;
        serialize_char(char) => write_scalar_checked;
        serialize_str(&str) => write_str_checked;
        serialize_bytes(&[u8]) => write_bytes_checked;
    }
    #[inline]
    fn serialize_f32(self, value: f32) -> Result<(), SerError> {
        self.renderer.write_float(Float::F32(value))
    }
    #[inline]
    fn serialize_f64(self, value: f64) -> Result<(), SerError> {
        self.renderer.write_float(Float::F64(value))
    }
    #[inline]
    fn serialize_none(self) -> Result<(), SerError> {
        self.renderer.write_null_checked()
    }
    #[inline]
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), SerError> {
        self.renderer
            .with_depth(|renderer| value.serialize(PrettyDirectSerializer::new(renderer)))
    }
    #[inline]
    fn serialize_unit(self) -> Result<(), SerError> {
        self.renderer.write_null_checked()
    }
    #[inline]
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), SerError> {
        self.renderer.write_null_checked()
    }
    #[inline]
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<(), SerError> {
        self.renderer.write_str_checked(variant)
    }
    #[inline]
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.serialize_some(value)
    }
    #[inline]
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.renderer
            .write_newtype_variant_checked(variant, value, |renderer, value| {
                value.serialize(PrettyDirectSerializer::new(renderer))
            })
    }
    #[inline]
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, SerError> {
        self.renderer.begin_seq_checked()?;
        Ok(PrettyDirectCompound {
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
        self.renderer.begin_variant_compound_checked(variant, "[")?;
        Ok(PrettyDirectCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, SerError> {
        self.renderer.begin_map_checked()?;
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
        self.renderer.begin_struct_checked(name)?;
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
        self.renderer.begin_variant_compound_checked(variant, "{")?;
        Ok(PrettyDirectCompound {
            renderer: self.renderer,
        })
    }
    #[inline]
    fn collect_str<T: ?Sized + fmt::Display>(self, value: &T) -> Result<(), SerError> {
        self.renderer.write_collect_str_checked(value)
    }
    #[inline]
    fn is_human_readable(&self) -> bool {
        true
    }
}

pub(crate) struct PrettyDirectCompound<'a, S, H> {
    renderer: &'a mut PrettyRenderer<S, H>,
}

impl<S: PrettySink, H: PrettyHooks> PrettyDirectCompound<'_, S, H> {
    #[inline]
    fn seq_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        self.renderer
            .seq_element_with(|renderer| value.serialize(PrettyDirectSerializer::new(renderer)))
    }

    #[inline]
    fn struct_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.renderer
            .struct_field_checked(key, value, |renderer, value| {
                value.serialize(PrettyDirectSerializer::new(renderer))
            })
    }
}

macro_rules! seq_compound {
    ($trait:ident :: $method:ident) => {
        impl<S: PrettySink, H: PrettyHooks> ser::$trait for PrettyDirectCompound<'_, S, H> {
            type Ok = ();
            type Error = SerError;
            #[inline]
            fn $method<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
                self.seq_element(value)
            }
            #[inline]
            fn end(self) -> Result<(), SerError> {
                self.renderer.close_container("]")
            }
        }
    };
}

macro_rules! struct_compound {
    ($trait:ident) => {
        impl<S: PrettySink, H: PrettyHooks> ser::$trait for PrettyDirectCompound<'_, S, H> {
            type Ok = ();
            type Error = SerError;
            #[inline]
            fn serialize_field<T: ?Sized + Serialize>(
                &mut self,
                key: &'static str,
                value: &T,
            ) -> Result<(), SerError> {
                self.struct_field(key, value)
            }
            #[inline]
            fn end(self) -> Result<(), SerError> {
                self.renderer.close_container("}")
            }
        }
    };
}

seq_compound!(SerializeSeq::serialize_element);
seq_compound!(SerializeTuple::serialize_element);
seq_compound!(SerializeTupleStruct::serialize_field);
seq_compound!(SerializeTupleVariant::serialize_field);
struct_compound!(SerializeStruct);
struct_compound!(SerializeStructVariant);

impl<S: PrettySink, H: PrettyHooks> ser::SerializeMap for PrettyDirectCompound<'_, S, H> {
    type Ok = ();
    type Error = SerError;
    #[inline]
    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), SerError> {
        self.renderer.map_key_checked(key)
    }
    #[inline]
    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), SerError> {
        value.serialize(PrettyDirectSerializer::new(self.renderer))?;
        self.renderer.end_element();
        Ok(())
    }
    #[inline]
    fn end(self) -> Result<(), SerError> {
        self.renderer.close_container("}")
    }
}

struct PrettyMapKeySerializer<'a, S, H> {
    renderer: &'a mut PrettyRenderer<S, H>,
}

impl<S: PrettySink, H: PrettyHooks> PrettyMapKeySerializer<'_, S, H> {
    fn key_must_be_string(&mut self) -> SerError {
        let err: serde_json::Error = ser::Error::custom("key must be a string");
        self.renderer.record_json_error(err)
    }
}

macro_rules! forward_key_display {
    ($($method:ident($ty:ty);)*) => {$(
        fn $method(self, value: $ty) -> Result<(), SerError> {
            self.renderer.write_collect_str_checked(&value)
        }
    )*};
}

macro_rules! reject_key {
    ($($method:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {$(
        fn $method(mut self $(, $arg: $ty)*) -> Result<$ret, SerError> {
            Err(self.key_must_be_string())
        }
    )*};
}

impl<S: PrettySink, H: PrettyHooks> ser::Serializer for PrettyMapKeySerializer<'_, S, H> {
    type Ok = ();
    type Error = SerError;
    type SerializeSeq = ser::Impossible<(), SerError>;
    type SerializeTuple = ser::Impossible<(), SerError>;
    type SerializeTupleStruct = ser::Impossible<(), SerError>;
    type SerializeTupleVariant = ser::Impossible<(), SerError>;
    type SerializeMap = ser::Impossible<(), SerError>;
    type SerializeStruct = ser::Impossible<(), SerError>;
    type SerializeStructVariant = ser::Impossible<(), SerError>;

    forward_key_display! {
        serialize_bool(bool);
        serialize_i8(i8);
        serialize_i16(i16);
        serialize_i32(i32);
        serialize_i64(i64);
        serialize_i128(i128);
        serialize_u8(u8);
        serialize_u16(u16);
        serialize_u32(u32);
        serialize_u64(u64);
        serialize_u128(u128);
    }
    fn serialize_f32(self, value: f32) -> Result<(), SerError> {
        self.serialize_f64(f64::from(value))
    }
    fn serialize_f64(self, value: f64) -> Result<(), SerError> {
        self.renderer.with_depth(|renderer| {
            let err = if renderer.floats == JsonFloats::Canonical && !value.is_finite() {
                renderer.refuse_float(value)
            } else {
                let err: serde_json::Error = ser::Error::custom("key must be a string");
                renderer.record_json_error(err)
            };
            Err(err)
        })
    }
    fn serialize_char(self, value: char) -> Result<(), SerError> {
        self.renderer.write_scalar_checked(value)
    }
    fn serialize_str(self, value: &str) -> Result<(), SerError> {
        self.renderer.write_json_str_checked(value)
    }
    fn serialize_some<T: ?Sized + Serialize>(mut self, _value: &T) -> Result<(), SerError> {
        Err(self.key_must_be_string())
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<(), SerError> {
        self.renderer.write_json_str_checked(variant)
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), SerError> {
        self.renderer
            .with_depth(|renderer| value.serialize(PrettyMapKeySerializer { renderer }))
    }
    reject_key! {
        serialize_bytes(_value: &[u8]) -> ();
        serialize_none() -> ();
        serialize_unit() -> ();
        serialize_unit_struct(_name: &'static str) -> ();
        serialize_seq(_len: Option<usize>) -> Self::SerializeSeq;
        serialize_tuple(_len: usize) -> Self::SerializeTuple;
        serialize_tuple_struct(_name: &'static str, _len: usize) -> Self::SerializeTupleStruct;
        serialize_map(_len: Option<usize>) -> Self::SerializeMap;
        serialize_struct(_name: &'static str, _len: usize) -> Self::SerializeStruct;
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
    fn serialize_tuple_variant(
        mut self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, SerError> {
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
        self.renderer.write_collect_str_checked(value)
    }
    fn is_human_readable(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{EscapedTexts, KEPT_BYTES, KEPT_TEXT_BYTES};

    #[test]
    fn equal_strings_take_one_literal_and_a_string_past_the_bound_takes_none() {
        let texts = EscapedTexts::default();
        let value = "a\n".repeat(1 << 16);
        let first = texts.literal(&value).expect("below the bound");

        assert!(Arc::ptr_eq(
            &first,
            &texts.literal(&value.clone()).expect("held")
        ));
        assert!(texts.literal(&"\n".repeat(KEPT_BYTES / 7 + 1)).is_none());
    }

    #[test]
    fn many_distinct_long_strings_stay_inside_the_bound() {
        let texts = EscapedTexts::default();
        let tail = "\n".repeat(KEPT_TEXT_BYTES / 2);
        let count = KEPT_BYTES / KEPT_TEXT_BYTES;
        let taken = (0..count)
            .filter(|index| texts.literal(&format!("{index}{tail}")).is_some())
            .count();

        let kept = texts.0.lock().expect("no test thread panicked");
        let bytes = kept
            .literals
            .iter()
            .map(|(value, literal)| value.len() + literal.capacity())
            .sum::<usize>();
        assert_eq!(kept.bytes, bytes);
        assert!(bytes <= KEPT_BYTES);
        assert_eq!(kept.literals.len(), taken);
        assert!(taken < count);
    }
}

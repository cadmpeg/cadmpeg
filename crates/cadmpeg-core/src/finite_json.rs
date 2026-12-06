// SPDX-License-Identifier: Apache-2.0
//! Pretty-printing JSON writer with float filtering, depth admission, and
//! struct-walk callbacks.
//!
//! The walk is one erased serializer compiled once in `cadmpeg-core`: each
//! value's `Serialize` implementation drives it through
//! [`crate::serde_erase::SerAdapter`], and it writes the text
//! `serde_json::to_writer_pretty` writes into a buffer it owns, so no JSON
//! formatting is monomorphized in a downstream crate and no token passes
//! through a `dyn Write` call of its own.

use std::fmt::Display;
use std::io::Write as _;

use serde::ser::{Error as _, Serialize, SerializeMap as _, SerializeStruct as _, Serializer};
use sha2::{Digest as _, Sha256};

use crate::decode::{DecodeContext, DepthGuard, ResourceLimit};
use crate::serde_erase::{
    ErasedSerialize, ErasedSerializeMap, ErasedSerializeSeq, ErasedSerializeStruct,
    ErasedSerializeStructVariant, ErasedSerializeTuple, ErasedSerializeTupleStruct,
    ErasedSerializeTupleVariant, ErasedSerializer, SerAdapter, SerError,
};
use crate::CodecError;

mod key;
mod raw;

use key::KeyWalk;
use raw::RawWalk;

/// How a pretty-JSON walk writes floating-point numbers.
#[derive(Clone, Copy)]
pub enum JsonFloats {
    /// Refuse a non-finite float and write negative zero as zero.
    Canonical,
    /// Write every float as `serde_json` writes it, negative zero as zero.
    SerdeJson,
    /// Write every float as `serde_json::to_value` stores it, negative zero as
    /// zero: an `f32` as the `f64` it widens to.
    Value,
}

/// Receives the structs and maps a pretty-JSON walk writes, in writing order.
pub trait JsonStructs {
    /// A struct named `name` begins: its JSON text follows.
    fn begin(&self, name: &'static str);
    /// The innermost struct that began has ended: its JSON text precedes.
    fn end(&self);
    /// A map begins: its JSON text follows.
    fn map(&self) {}
}

/// Outcome of a pretty-JSON serialization walk.
#[derive(Debug)]
pub enum FiniteJsonError {
    /// The caller's resource policy refused traversal depth.
    Resource(ResourceLimit),
    /// A float on the value is not finite.
    NonFinite(f64),
    /// Serialization or I/O failed.
    Serialize(serde_json::Error),
    /// Flushing the digest buffer failed.
    Write(std::io::Error),
}

struct DigestWriter(Sha256);

impl std::io::Write for DigestWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The most bytes a walk holds before it hands them to its writer. A
/// scalar whose text is longer reaches the writer as it is written.
pub const DIGEST_BUFFER_BYTES: usize = 64 * 1024;

/// Computes the SHA-256 of canonical pretty JSON for an erased value, keeping
/// the JSON writer compiled inside `cadmpeg-core`.
pub fn canonical_json_sha256_erased(
    admission: Option<(&DecodeContext<'_>, &'static str)>,
    write: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
) -> Result<[u8; 32], FiniteJsonError> {
    let mut digest = DigestWriter(Sha256::new());
    walk(
        admission,
        JsonFloats::Canonical,
        None,
        &mut digest,
        Handoff::Full,
        write,
    )?;
    Ok(digest.0.finalize().into())
}

/// Writes an erased value as pretty JSON through `writer` with float policy
/// `floats`, optional depth admission `admission`, and optional struct callbacks.
///
/// `writer` receives the bytes written before each call into a value's
/// `Serialize` implementation, and before each callback of `structs`, ahead
/// of that call, and a stored raw JSON value's text in one write of its own.
/// A writer that reads state a value's serialization sets therefore sees the
/// same bytes before and after it as when each token was a write of its own.
pub fn write_pretty_json_erased(
    admission: Option<(&DecodeContext<'_>, &'static str)>,
    floats: JsonFloats,
    structs: Option<&dyn JsonStructs>,
    writer: &mut dyn std::io::Write,
    write: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
) -> Result<(), FiniteJsonError> {
    walk(
        admission,
        floats,
        structs,
        writer,
        Handoff::EachValue,
        write,
    )
}

fn walk(
    admission: Option<(&DecodeContext<'_>, &'static str)>,
    floats: JsonFloats,
    structs: Option<&dyn JsonStructs>,
    writer: &mut dyn std::io::Write,
    handoff: Handoff,
    write: &dyn Fn(SerAdapter<'_>) -> Result<(), SerError>,
) -> Result<(), FiniteJsonError> {
    let mut walk = Walk {
        held: Vec::new(),
        writer,
        handoff,
        lines: PrettyLines::default(),
        admission,
        floats,
        structs,
        frames: Vec::new(),
        done: false,
        error: None,
        resource: None,
        refused: None,
    };
    let mut outcome = write(SerAdapter(&mut walk));
    if outcome.is_ok() && !walk.done {
        outcome = Err(walk.fail(serde_json::Error::custom(
            "erased serializer produced no value",
        )));
    }
    // A refused walk still hands on what it wrote before the refusal.
    let handed = walk.hand_off();
    let Walk {
        error,
        resource,
        refused,
        ..
    } = walk;
    if let Some(limit) = resource {
        return Err(FiniteJsonError::Resource(limit));
    }
    if let Some(value) = refused {
        return Err(FiniteJsonError::NonFinite(value));
    }
    match outcome.and(handed) {
        Ok(()) => Ok(()),
        Err(refusal) => Err(FiniteJsonError::Serialize(refusal.into_error(error))),
    }
}

/// When a walk hands the bytes it holds to its writer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Handoff {
    /// Before each call into a value's `Serialize` implementation and each
    /// struct callback, and at the end.
    EachValue,
    /// Once [`DIGEST_BUFFER_BYTES`] are held, and at the end.
    Full,
}

/// The bytes a walk holds, in front of its writer. Bytes past
/// [`DIGEST_BUFFER_BYTES`] send what is held on to the writer, so that a long
/// string is never held whole.
struct Held<'a> {
    held: &'a mut Vec<u8>,
    writer: &'a mut dyn std::io::Write,
}

impl std::io::Write for Held<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.write_all(buf)?;
        Ok(buf.len())
    }

    #[inline]
    fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
        if self.held.len() + buf.len() <= DIGEST_BUFFER_BYTES {
            self.held.extend_from_slice(buf);
            return Ok(());
        }
        let handed = self.writer.write_all(self.held);
        self.held.clear();
        handed?;
        if buf.len() < DIGEST_BUFFER_BYTES {
            self.held.extend_from_slice(buf);
            Ok(())
        } else {
            self.writer.write_all(buf)
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `serde_json`'s compact writer over the bytes a walk holds.
type Json<'a> = serde_json::Serializer<Held<'a>>;

/// The token `serde_json` names a stored raw JSON value's struct and field
/// with.
const RAW_VALUE: &str = "$serde_json::private::RawValue";

/// The text of `serde_json::ser::PrettyFormatter` with its two-space indent.
/// Each line break goes out with its separator and indentation in one copy,
/// where `PrettyFormatter` writes each indentation level apart.
#[derive(Default)]
struct PrettyLines {
    level: usize,
    has_value: bool,
}

/// A separator, a line break, and the indentation of the deepest line one
/// copy states; a deeper line takes more copies.
static LINE: [u8; 2 + 2 * 128] = {
    let mut line = [b' '; 2 + 2 * 128];
    line[0] = b',';
    line[1] = b'\n';
    line
};

impl PrettyLines {
    /// Writes a line break at the current level, after a comma where
    /// `comma`.
    fn line(&self, out: &mut Vec<u8>, comma: bool) {
        let start = usize::from(!comma);
        let mut spaces = 2 * self.level;
        let first = spaces.min(LINE.len() - 2);
        out.extend_from_slice(&LINE[start..2 + first]);
        spaces -= first;
        while spaces > 0 {
            let part = spaces.min(LINE.len() - 2);
            out.extend_from_slice(&LINE[2..2 + part]);
            spaces -= part;
        }
    }

    /// Opens a container with `bracket`.
    fn open(&mut self, out: &mut Vec<u8>, bracket: u8) {
        self.level += 1;
        self.has_value = false;
        out.push(bracket);
    }

    /// Closes the innermost container with `bracket`.
    fn close(&mut self, out: &mut Vec<u8>, bracket: u8) {
        self.level -= 1;
        if self.has_value {
            self.line(out, false);
        }
        out.push(bracket);
    }
}

/// Where a container is in its members, as `serde_json` tracks it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Opened with no members and closed at once.
    Empty,
    /// Its first member is next.
    First,
    /// A member was written.
    Rest,
}

/// What an open container writes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A sequence, tuple or tuple struct: an array.
    Seq,
    /// The array of a tuple variant, inside the object that names it.
    TupleVariant,
    /// A map: an object.
    Map,
    /// A struct: an object.
    Struct,
    /// The object of a struct variant, inside the object that names it.
    StructVariant,
    /// A stored raw JSON value, written as its text.
    Raw,
}

/// An open container and the depth it holds.
struct Frame<'c> {
    kind: Kind,
    state: State,
    _depth: Option<DepthGuard<'c>>,
    _variant_depth: Option<DepthGuard<'c>>,
}

/// How a value's `Serialize` implementation writes through the walk.
#[derive(Clone, Copy)]
enum Mode {
    /// As a JSON value.
    Value,
    /// As an object key, as `serde_json` writes a map key.
    Key,
    /// As a stored raw JSON value's text.
    Raw,
}

struct Walk<'w, 'c, 'i> {
    /// Bytes written and not yet handed to `writer`.
    held: Vec<u8>,
    writer: &'w mut dyn std::io::Write,
    handoff: Handoff,
    lines: PrettyLines,
    admission: Option<(&'c DecodeContext<'i>, &'static str)>,
    floats: JsonFloats,
    structs: Option<&'c dyn JsonStructs>,
    /// The open containers, innermost last.
    frames: Vec<Frame<'c>>,
    /// The value being written is complete.
    done: bool,
    /// The error the walk last refused with.
    error: Option<serde_json::Error>,
    resource: Option<ResourceLimit>,
    refused: Option<f64>,
}

impl<'c> Walk<'_, 'c, '_> {
    fn fail(&mut self, error: serde_json::Error) -> SerError {
        let refusal = SerError::inner(&error);
        self.error = Some(error);
        refusal
    }

    /// Enters one nesting level of the caller's depth admission.
    #[inline]
    fn enter(&mut self) -> Result<Option<DepthGuard<'c>>, SerError> {
        let Some((ctx, operation)) = self.admission else {
            return Ok(None);
        };
        match ctx.enter_nested(operation) {
            Ok(depth) => Ok(Some(depth)),
            Err(error) => {
                if let CodecError::ResourceLimit(limit) = error {
                    self.resource.get_or_insert(limit);
                }
                Err(self.fail(serde_json::Error::custom(
                    "canonical JSON resource admission refused",
                )))
            }
        }
    }

    fn refuse(&mut self, value: f64) -> SerError {
        self.refused = Some(value);
        self.fail(serde_json::Error::custom(format_args!(
            "non-finite float {value}"
        )))
    }

    /// Hands the held bytes to the writer.
    fn hand_off(&mut self) -> Result<(), SerError> {
        if self.held.is_empty() {
            return Ok(());
        }
        let handed = self.writer.write_all(&self.held);
        self.held.clear();
        handed.map_err(|error| self.fail(serde_json::Error::io(error)))
    }

    /// Hands the held bytes on and calls `call` with the struct callbacks,
    /// where the walk has them.
    fn structs(&mut self, call: impl FnOnce(&dyn JsonStructs)) -> Result<(), SerError> {
        if let Some(structs) = self.structs {
            self.hand_off()?;
            call(structs);
        }
        Ok(())
    }

    /// Writes one value through its `Serialize` implementation in `mode`.
    fn call(&mut self, mode: Mode, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        if self.handoff == Handoff::EachValue || self.held.len() >= DIGEST_BUFFER_BYTES {
            self.hand_off()?;
        }
        let frames = self.frames.len();
        self.done = false;
        let written = match mode {
            Mode::Value => value.erased_serialize(self),
            Mode::Key => value.erased_serialize(&mut KeyWalk(self)),
            Mode::Raw => value.erased_serialize(&mut RawWalk(self)),
        };
        // A container the value left open closes with no text, as
        // `serde_json` leaves a compound that is dropped.
        self.frames.truncate(frames);
        written?;
        if !self.done {
            return Err(self.fail(serde_json::Error::custom(
                "erased serializer produced no value",
            )));
        }
        self.done = false;
        Ok(())
    }

    fn json(&mut self) -> Json<'_> {
        serde_json::Serializer::new(Held {
            held: &mut self.held,
            writer: &mut *self.writer,
        })
    }

    /// Completes a value with what `write` writes with `serde_json`.
    #[inline]
    fn written(
        &mut self,
        write: impl FnOnce(&mut Json<'_>) -> serde_json::Result<()>,
    ) -> Result<(), SerError> {
        match write(&mut self.json()) {
            Ok(()) => {
                self.done = true;
                Ok(())
            }
            Err(error) => Err(self.fail(error)),
        }
    }

    /// Enters one level and writes a scalar with `serde_json`.
    #[inline]
    fn scalar(
        &mut self,
        write: impl FnOnce(&mut Json<'_>) -> serde_json::Result<()>,
    ) -> Result<(), SerError> {
        let _depth = self.enter()?;
        self.written(write)
    }

    /// Writes `text` as a JSON string that is no value of its own: a
    /// struct field's key or a variant's tag.
    fn text(&mut self, text: &str) -> Result<(), SerError> {
        serde::Serializer::serialize_str(&mut self.json(), text).map_err(|error| self.fail(error))
    }

    /// Writes a scalar map key between quotes, as `serde_json` writes a
    /// number or boolean key.
    fn quoted(
        &mut self,
        write: impl FnOnce(&mut Json<'_>) -> serde_json::Result<()>,
    ) -> Result<(), SerError> {
        self.held.push(b'"');
        self.written(write)?;
        self.held.push(b'"');
        Ok(())
    }

    /// Opens the object of an externally tagged variant and writes its tag.
    fn variant(&mut self, variant: &str) -> Result<(), SerError> {
        self.lines.open(&mut self.held, b'{');
        self.lines.line(&mut self.held, false);
        self.text(variant)?;
        self.held.extend_from_slice(b": ");
        Ok(())
    }

    /// Opens a container of `kind`, holding `depth`.
    fn open(
        &mut self,
        kind: Kind,
        len: Option<usize>,
        depth: Option<DepthGuard<'c>>,
        variant_depth: Option<DepthGuard<'c>>,
    ) -> &mut Self {
        let state = if kind == Kind::Raw {
            State::First
        } else {
            let [open, close] = match kind {
                Kind::Seq | Kind::TupleVariant => *b"[]",
                _ => *b"{}",
            };
            self.lines.open(&mut self.held, open);
            if len == Some(0) {
                self.lines.close(&mut self.held, close);
                State::Empty
            } else {
                State::First
            }
        };
        self.frames.push(Frame {
            kind,
            state,
            _depth: depth,
            _variant_depth: variant_depth,
        });
        self
    }

    /// Starts the next member of the innermost container, after a comma
    /// unless it is the first.
    fn member(&mut self) -> Result<Kind, SerError> {
        let frame = self.frames.last_mut().ok_or_else(SerError::consumed)?;
        let first = frame.state == State::First;
        frame.state = State::Rest;
        let kind = frame.kind;
        if kind != Kind::Raw {
            self.lines.line(&mut self.held, !first);
        }
        Ok(kind)
    }

    fn element(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.member()?;
        self.call(Mode::Value, value)?;
        self.lines.has_value = true;
        Ok(())
    }

    fn key(&mut self, key: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.member()?;
        self.call(Mode::Key, key)
    }

    fn value(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.held.extend_from_slice(b": ");
        self.call(Mode::Value, value)?;
        self.lines.has_value = true;
        Ok(())
    }

    fn field(&mut self, key: &'static str, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        if self
            .frames
            .last()
            .is_some_and(|frame| frame.kind == Kind::Raw)
        {
            return if key == RAW_VALUE {
                self.call(Mode::Raw, value)
            } else {
                Err(self.fail(invalid_raw_value()))
            };
        }
        self.member()?;
        self.text(key)?;
        self.value(value)
    }

    /// Closes the innermost container.
    fn end(&mut self) -> Result<(), SerError> {
        let frame = self.frames.pop().ok_or_else(SerError::consumed)?;
        let open = frame.state != State::Empty;
        match frame.kind {
            Kind::Seq if open => self.lines.close(&mut self.held, b']'),
            Kind::Map | Kind::Struct if open => self.lines.close(&mut self.held, b'}'),
            Kind::TupleVariant | Kind::StructVariant => {
                if open {
                    let bracket = if frame.kind == Kind::TupleVariant {
                        b']'
                    } else {
                        b'}'
                    };
                    self.lines.close(&mut self.held, bracket);
                }
                self.lines.has_value = true;
                self.lines.close(&mut self.held, b'}');
            }
            _ => {}
        }
        if matches!(frame.kind, Kind::Struct | Kind::Raw) {
            self.structs(|structs| structs.end())?;
        }
        self.done = true;
        Ok(())
    }

    /// Writes a stored raw JSON value's text, in one write of its own where
    /// the writer is handed each value.
    fn raw(&mut self, text: &str) -> Result<(), SerError> {
        let _depth = self.enter()?;
        if self.handoff == Handoff::EachValue {
            self.hand_off()?;
            if let Err(error) = self.writer.write_all(text.as_bytes()) {
                return Err(self.fail(serde_json::Error::io(error)));
            }
        } else {
            let mut held = Held {
                held: &mut self.held,
                writer: &mut *self.writer,
            };
            if let Err(error) = held.write_all(text.as_bytes()) {
                return Err(self.fail(serde_json::Error::io(error)));
            }
        }
        self.done = true;
        Ok(())
    }

    fn f64_value(&mut self, value: f64) -> Result<(), SerError> {
        let _depth = self.enter()?;
        match self.floats {
            JsonFloats::Canonical if !value.is_finite() => Err(self.refuse(value)),
            _ => self.written(|json| json.serialize_f64(value + 0.0)),
        }
    }

    fn f32_value(&mut self, value: f32) -> Result<(), SerError> {
        let _depth = self.enter()?;
        match self.floats {
            JsonFloats::Canonical if !value.is_finite() => Err(self.refuse(f64::from(value))),
            JsonFloats::Value => self.written(|json| json.serialize_f64(f64::from(value) + 0.0)),
            JsonFloats::Canonical | JsonFloats::SerdeJson => {
                self.written(|json| json.serialize_f32(value + 0.0))
            }
        }
    }
}

/// The errors `serde_json` refuses a value with that it gives no constructor
/// for, taken from `serde_json` itself so that they are its own.
fn serde_json_refusal(probe: Probe) -> serde_json::Error {
    serde_json::to_vec(&probe)
        .err()
        .unwrap_or_else(|| serde_json::Error::custom("serde_json accepted a refused value"))
}

/// A value `serde_json` refuses.
#[derive(Clone, Copy)]
enum Probe {
    /// A map whose key is not a string.
    KeyNotString,
    /// A map whose key is a non-finite float.
    KeyNotFinite,
    /// A raw JSON value with a field other than its own.
    RawField,
}

impl Serialize for Probe {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::KeyNotString => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_key(&())?;
                map.end()
            }
            Self::KeyNotFinite => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_key(&f64::NAN)?;
                map.end()
            }
            Self::RawField => {
                let mut raw = serializer.serialize_struct(RAW_VALUE, 1)?;
                raw.serialize_field("", "")?;
                raw.end()
            }
        }
    }
}

fn invalid_raw_value() -> serde_json::Error {
    serde_json_refusal(Probe::RawField)
}

impl ErasedSerializer for Walk<'_, '_, '_> {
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
        self.f32_value(value)
    }
    fn erased_serialize_f64(&mut self, value: f64) -> Result<(), SerError> {
        self.f64_value(value)
    }
    fn erased_serialize_char(&mut self, value: char) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_char(value))
    }
    fn erased_serialize_str(&mut self, value: &str) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_str(value))
    }
    fn erased_serialize_bytes(&mut self, value: &[u8]) -> Result<(), SerError> {
        let _depth = self.enter()?;
        self.lines.open(&mut self.held, b'[');
        for (index, &byte) in value.iter().enumerate() {
            self.lines.line(&mut self.held, index > 0);
            self.written(|json| json.serialize_u8(byte))?;
            self.lines.has_value = true;
        }
        self.lines.close(&mut self.held, b']');
        self.done = true;
        Ok(())
    }
    fn erased_serialize_none(&mut self) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_unit())
    }
    fn erased_serialize_some(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        let _depth = self.enter()?;
        self.call(Mode::Value, value)?;
        self.done = true;
        Ok(())
    }
    fn erased_serialize_unit(&mut self) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_unit())
    }
    fn erased_serialize_unit_struct(&mut self, _name: &'static str) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_unit())
    }
    fn erased_serialize_unit_variant(
        &mut self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<(), SerError> {
        self.scalar(|json| json.serialize_str(variant))
    }
    fn erased_serialize_newtype_struct(
        &mut self,
        _name: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        let _depth = self.enter()?;
        self.call(Mode::Value, value)?;
        self.done = true;
        Ok(())
    }
    fn erased_serialize_newtype_variant(
        &mut self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        let _depth = self.enter()?;
        self.variant(variant)?;
        self.call(Mode::Value, value)?;
        self.lines.has_value = true;
        self.lines.close(&mut self.held, b'}');
        self.done = true;
        Ok(())
    }
    fn erased_serialize_seq(
        &mut self,
        len: Option<usize>,
    ) -> Result<&mut dyn ErasedSerializeSeq, SerError> {
        let depth = self.enter()?;
        Ok(self.open(Kind::Seq, len, depth, None))
    }
    fn erased_serialize_tuple(
        &mut self,
        len: usize,
    ) -> Result<&mut dyn ErasedSerializeTuple, SerError> {
        let depth = self.enter()?;
        Ok(self.open(Kind::Seq, Some(len), depth, None))
    }
    fn erased_serialize_tuple_struct(
        &mut self,
        _name: &'static str,
        len: usize,
    ) -> Result<&mut dyn ErasedSerializeTupleStruct, SerError> {
        let depth = self.enter()?;
        Ok(self.open(Kind::Seq, Some(len), depth, None))
    }
    fn erased_serialize_tuple_variant(
        &mut self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<&mut dyn ErasedSerializeTupleVariant, SerError> {
        let depth = self.enter()?;
        let variant_depth = self.enter()?;
        self.variant(variant)?;
        Ok(self.open(Kind::TupleVariant, Some(len), depth, variant_depth))
    }
    fn erased_serialize_map(
        &mut self,
        len: Option<usize>,
    ) -> Result<&mut dyn ErasedSerializeMap, SerError> {
        let depth = self.enter()?;
        self.structs(|structs| structs.map())?;
        Ok(self.open(Kind::Map, len, depth, None))
    }
    fn erased_serialize_struct(
        &mut self,
        name: &'static str,
        len: usize,
    ) -> Result<&mut dyn ErasedSerializeStruct, SerError> {
        let depth = self.enter()?;
        self.structs(|structs| structs.begin(name))?;
        let kind = if name == RAW_VALUE {
            Kind::Raw
        } else {
            Kind::Struct
        };
        Ok(self.open(kind, Some(len), depth, None))
    }
    fn erased_serialize_struct_variant(
        &mut self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<&mut dyn ErasedSerializeStructVariant, SerError> {
        let depth = self.enter()?;
        let variant_depth = self.enter()?;
        self.variant(variant)?;
        Ok(self.open(Kind::StructVariant, Some(len), depth, variant_depth))
    }
    fn erased_collect_str(&mut self, value: &dyn Display) -> Result<(), SerError> {
        self.scalar(|json| json.collect_str(value))
    }
    fn erased_is_human_readable(&self) -> bool {
        true
    }
}

impl ErasedSerializeSeq for Walk<'_, '_, '_> {
    fn erased_serialize_element(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.element(value)
    }
    fn erased_end(&mut self) -> Result<(), SerError> {
        self.end()
    }
}

impl ErasedSerializeTuple for Walk<'_, '_, '_> {
    fn erased_serialize_element(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.element(value)
    }
    fn erased_end(&mut self) -> Result<(), SerError> {
        self.end()
    }
}

impl ErasedSerializeTupleStruct for Walk<'_, '_, '_> {
    fn erased_serialize_field(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.element(value)
    }
    fn erased_end(&mut self) -> Result<(), SerError> {
        self.end()
    }
}

impl ErasedSerializeTupleVariant for Walk<'_, '_, '_> {
    fn erased_serialize_field(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.element(value)
    }
    fn erased_end(&mut self) -> Result<(), SerError> {
        self.end()
    }
}

impl ErasedSerializeMap for Walk<'_, '_, '_> {
    fn erased_serialize_key(&mut self, key: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.key(key)
    }
    fn erased_serialize_value(&mut self, value: &dyn ErasedSerialize) -> Result<(), SerError> {
        self.value(value)
    }
    fn erased_serialize_entry(
        &mut self,
        key: &dyn ErasedSerialize,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        self.key(key)?;
        self.value(value)
    }
    fn erased_end(&mut self) -> Result<(), SerError> {
        self.end()
    }
}

impl ErasedSerializeStruct for Walk<'_, '_, '_> {
    fn erased_serialize_field(
        &mut self,
        key: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        self.field(key, value)
    }
    fn erased_skip_field(&mut self, _key: &'static str) -> Result<(), SerError> {
        Ok(())
    }
    fn erased_end(&mut self) -> Result<(), SerError> {
        self.end()
    }
}

impl ErasedSerializeStructVariant for Walk<'_, '_, '_> {
    fn erased_serialize_field(
        &mut self,
        key: &'static str,
        value: &dyn ErasedSerialize,
    ) -> Result<(), SerError> {
        self.field(key, value)
    }
    fn erased_skip_field(&mut self, _key: &'static str) -> Result<(), SerError> {
        Ok(())
    }
    fn erased_end(&mut self) -> Result<(), SerError> {
        self.end()
    }
}

#[cfg(test)]
mod tests;

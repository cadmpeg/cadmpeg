// SPDX-License-Identifier: Apache-2.0
//! The records of a document past a bound of §2.5, found from the calls that
//! write its canonical JSON instead of from the text.
//!
//! The decode wrapper finds them with [`Measure`](super::Measure) while it
//! writes the canonical JSON for the content digest. A decode whose caller
//! reads no digest still gives them up, and [`probe`] finds them without the
//! text: it takes the same walk through the same `Serialize` code, opens and
//! closes the JSON containers each call writes as `serde_json` writes them,
//! and enters the walk's depth admission at each call as the canonical writer
//! does. It therefore finds the records and values that [`Measure`] finds,
//! and stops with the error the writer stops with, without formatting a
//! number or hashing a byte.
//!
//! [`Measure`]: super::Measure

use std::cell::Cell;

use cadmpeg_core::decode::{DecodeContext, DepthGuard, ResourceLimit};
use serde::ser::{self, Error as _, Serialize};

use super::{Bound, Level, Measured, Places, FOLLOWED, KEYED, MAX_DOCUMENT_DEPTH};
use crate::hash::finite_json::admission::CanonicalAdmission;
use crate::hash::finite_json::CanonicalJsonError;

/// The struct name and field through which `serde_json` writes stored JSON
/// text as it is.
const RAW_VALUE: &str = "$serde_json::private::RawValue";

thread_local! {
    static PROBING: Cell<bool> = const { Cell::new(false) };
}

/// Whether a [`probe`] is walking a document on this thread. A value that
/// formats text only for the writer (a native record's pretty text) writes
/// what it stores instead.
pub(crate) fn probing() -> bool {
    PROBING.with(Cell::get)
}

/// Marks this thread as probing until dropped.
struct Probing(bool);

impl Probing {
    fn start() -> Self {
        Self(PROBING.with(|probing| probing.replace(true)))
    }
}

impl Drop for Probing {
    fn drop(&mut self) {
        PROBING.with(|probing| probing.set(self.0));
    }
}

/// How a probe treats a float that is not finite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Floats {
    /// Refused, as canonical JSON refuses it.
    Refused,
    /// Written as `null`, as `serde_json` writes it.
    Null,
}

/// Walks `write`'s value as the canonical pretty writer walks it under
/// `admission`, and returns how the walk ended and what it found past a
/// bound. A walk that stops returns what it found before it stopped, as
/// [`Measure`](super::Measure) does.
pub(crate) fn probe(
    admission: CanonicalAdmission<'_, '_>,
    floats: Floats,
    write: &dyn Fn(
        cadmpeg_core::serde_erase::SerAdapter<'_>,
    ) -> Result<(), cadmpeg_core::serde_erase::SerError>,
) -> (Result<(), CanonicalJsonError>, Measured) {
    let _probing = Probing::start();
    super::take_expression_past();
    super::clear_balanced();
    let mut probe = Probe {
        admission: admission.context(),
        floats,
        depth: 0,
        places: Places {
            levels: Vec::with_capacity(FOLLOWED),
            found: Measured::default(),
        },
        open: Vec::new(),
        guards: Vec::new(),
        refused: None,
        resource: None,
    };
    let outcome = cadmpeg_core::serde_erase::serialize_with(&mut probe, write);
    drop(probe.guards.drain(..));
    let Probe {
        places,
        refused,
        resource,
        ..
    } = probe;
    let mut measured = places.found;
    if super::take_expression_past() {
        measured
            .outside
            .entry(super::Outside {
                field: String::new(),
                entry: None,
            })
            .or_insert(Bound::Expression);
    }
    let result = if let Some(limit) = resource {
        Err(CanonicalJsonError::Resource(limit.into()))
    } else if let Some(value) = refused {
        Err(CanonicalJsonError::NonFinite { value })
    } else {
        outcome.map_err(CanonicalJsonError::Serialize)
    };
    (result, measured)
}

/// One compound value open in the walk.
#[derive(Debug)]
struct Open {
    /// The admission levels the compound holds while open.
    guards: usize,
    /// The compound is a variant, which `serde_json` writes inside an object
    /// that holds the variant's name.
    variant: bool,
    body: Body,
    /// The elements or members written so far.
    written: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Body {
    Array,
    Object,
    /// Stored JSON text written as it is.
    Raw,
}

struct Probe<'c, 'i> {
    admission: Option<(&'c DecodeContext<'i>, &'static str)>,
    floats: Floats,
    /// The JSON containers open at this point.
    depth: usize,
    places: Places,
    open: Vec<Open>,
    guards: Vec<DepthGuard<'c>>,
    refused: Option<f64>,
    resource: Option<ResourceLimit>,
}

impl<'c> Probe<'c, '_> {
    /// Enters one level of the walk's depth admission, as the canonical
    /// writer enters one for each serializer call.
    fn enter(&mut self) -> Result<Option<DepthGuard<'c>>, serde_json::Error> {
        let Some((ctx, operation)) = self.admission else {
            return Ok(None);
        };
        match ctx.enter_nested_limit(operation) {
            Ok(guard) => Ok(Some(guard)),
            Err(limit) => {
                self.resource.get_or_insert(limit);
                Err(serde_json::Error::custom(
                    "canonical JSON resource admission refused",
                ))
            }
        }
    }

    /// Enters `levels` levels of admission and holds them until the compound
    /// that [`Self::begin`] opens next ends.
    fn hold(&mut self, levels: usize) -> Result<usize, serde_json::Error> {
        let mut held = 0;
        for _ in 0..levels {
            if let Some(guard) = self.enter()? {
                self.guards.push(guard);
                held += 1;
            }
        }
        Ok(held)
    }

    fn float(&mut self, value: f64) -> Result<(), serde_json::Error> {
        let _level = self.enter()?;
        if self.floats == Floats::Refused && !value.is_finite() {
            self.refused = Some(value);
            return Err(serde_json::Error::custom(format_args!(
                "non-finite float {value}"
            )));
        }
        Ok(())
    }

    fn scalar(&mut self) -> Result<(), serde_json::Error> {
        self.enter().map(drop)
    }

    /// Opens a compound that holds `guards` admission levels: an array or
    /// object body, inside an object naming `variant` where it is a variant.
    fn begin(&mut self, guards: usize, variant: Option<&'static str>, body: Body) {
        if let Some(variant) = variant {
            self.places.open(&mut self.depth, false);
            self.places.key(self.depth, variant);
        }
        match body {
            Body::Array => self.places.open(&mut self.depth, true),
            Body::Object => self.places.open(&mut self.depth, false),
            Body::Raw => {}
        }
        self.open.push(Open {
            guards,
            variant: variant.is_some(),
            body,
            written: 0,
        });
    }

    /// Starts the next element or member of the innermost compound.
    fn next(&mut self) {
        if let Some(open) = self.open.last_mut() {
            if open.written > 0 && open.body != Body::Raw {
                self.places.comma(self.depth);
            }
            open.written += 1;
        }
    }

    fn end(&mut self) {
        let Some(open) = self.open.pop() else {
            return;
        };
        match open.body {
            Body::Array => self.places.close(&mut self.depth, true),
            Body::Object => self.places.close(&mut self.depth, false),
            Body::Raw => {}
        }
        if open.variant {
            self.places.close(&mut self.depth, false);
        }
        for _ in 0..open.guards {
            self.guards.pop();
        }
    }

    /// The key of the member being written, where a walk of the text would
    /// read it: in an object of the first [`KEYED`] levels.
    fn keyed(&self) -> bool {
        self.places.levels.len() == self.depth && self.depth <= KEYED
    }

    /// Stored JSON text written as it is at this point.
    fn raw(&mut self, text: &str) {
        let containers = match super::take_balanced(text.len()) {
            Some(super::Balanced::Value { depth }) => depth,
            Some(super::Balanced::Records { .. }) | None => super::text_depth(text),
        };
        if self.depth + containers > MAX_DOCUMENT_DEPTH {
            self.places.mark(Bound::Document);
        }
    }
}

impl Places {
    /// A container opens: one more level, past the bound or followed.
    fn open(&mut self, depth: &mut usize, array: bool) {
        *depth += 1;
        if *depth > MAX_DOCUMENT_DEPTH {
            self.mark(Bound::Document);
        }
        if self.levels.len() + 1 == *depth && self.levels.len() < FOLLOWED {
            self.levels.push(Level {
                array,
                key: Vec::new(),
                index: 0,
                expect_key: !array,
            });
        }
    }

    /// The innermost container closes.
    fn close(&mut self, depth: &mut usize, array: bool) {
        let closed = *depth;
        *depth -= 1;
        if self.levels.len() == closed {
            if array {
                self.element_ends(closed);
            } else {
                self.member_ends(closed);
            }
            self.levels.pop();
        }
    }

    /// The separator before the next element or member of the innermost
    /// container.
    fn comma(&mut self, depth: usize) {
        if self.levels.len() != depth {
            return;
        }
        self.element_ends(depth);
        self.member_ends(depth);
        if let Some(level) = self.levels.last_mut() {
            if level.array {
                level.index += 1;
            } else {
                level.expect_key = true;
            }
        }
    }

    /// The key of the next member of the innermost container at `depth`, as
    /// JSON text spells it between its quotes.
    fn key(&mut self, depth: usize, key: &str) {
        if self.levels.len() != depth || depth > KEYED {
            return;
        }
        if let Some(level) = self.levels.last_mut().filter(|level| level.expect_key) {
            level.expect_key = false;
            level.key.clear();
            push_escaped(&mut level.key, key);
        }
    }
}

/// Appends `text` as `serde_json` spells it inside a string.
fn push_escaped(out: &mut Vec<u8>, text: &str) {
    if text
        .bytes()
        .any(|byte| byte < 0x20 || byte == b'"' || byte == b'\\')
    {
        let quoted = serde_json::to_string(text).unwrap_or_default();
        out.extend_from_slice(quoted.trim_matches('"').as_bytes());
    } else {
        out.extend_from_slice(text.as_bytes());
    }
}

impl ser::Serializer for &mut Probe<'_, '_> {
    type Ok = ();
    type Error = serde_json::Error;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, _: bool) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_i8(self, _: i8) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_i16(self, _: i16) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_i32(self, _: i32) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_i64(self, _: i64) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_i128(self, _: i128) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_u8(self, _: u8) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_u16(self, _: u16) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_u32(self, _: u32) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_u64(self, _: u64) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_u128(self, _: u128) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_f32(self, value: f32) -> Result<(), Self::Error> {
        self.float(f64::from(value))
    }
    fn serialize_f64(self, value: f64) -> Result<(), Self::Error> {
        self.float(value)
    }
    fn serialize_char(self, _: char) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_str(self, value: &str) -> Result<(), Self::Error> {
        let _level = self.enter()?;
        if self.open.last().is_some_and(|open| open.body == Body::Raw) {
            self.raw(value);
        }
        Ok(())
    }
    /// `serde_json` writes bytes as an array of numbers.
    fn serialize_bytes(self, value: &[u8]) -> Result<(), Self::Error> {
        let _level = self.enter()?;
        self.places.open(&mut self.depth, true);
        for _ in value.iter().skip(1) {
            self.places.comma(self.depth);
        }
        self.places.close(&mut self.depth, true);
        Ok(())
    }
    fn serialize_none(self) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), Self::Error> {
        let _level = self.enter()?;
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
    ) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let _level = self.enter()?;
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let _level = self.enter()?;
        self.places.open(&mut self.depth, false);
        self.places.key(self.depth, variant);
        value.serialize(&mut *self)?;
        self.places.close(&mut self.depth, false);
        Ok(())
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self, Self::Error> {
        let guards = self.hold(1)?;
        self.begin(guards, None, Body::Array);
        Ok(self)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self, Self::Error> {
        let guards = self.hold(1)?;
        self.begin(guards, None, Body::Array);
        Ok(self)
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self, Self::Error> {
        let guards = self.hold(1)?;
        self.begin(guards, None, Body::Array);
        Ok(self)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self, Self::Error> {
        let guards = self.hold(2)?;
        self.begin(guards, Some(variant), Body::Array);
        Ok(self)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self, Self::Error> {
        let guards = self.hold(1)?;
        self.begin(guards, None, Body::Object);
        Ok(self)
    }
    fn serialize_struct(self, name: &'static str, _: usize) -> Result<Self, Self::Error> {
        let guards = self.hold(1)?;
        let body = if name == RAW_VALUE {
            Body::Raw
        } else {
            Body::Object
        };
        self.begin(guards, None, body);
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self, Self::Error> {
        let guards = self.hold(2)?;
        self.begin(guards, Some(variant), Body::Object);
        Ok(self)
    }
    fn collect_str<T: ?Sized + std::fmt::Display>(self, _: &T) -> Result<(), Self::Error> {
        self.scalar()
    }
}

impl ser::SerializeSeq for &mut Probe<'_, '_> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.next();
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        Probe::end(self);
        Ok(())
    }
}

impl ser::SerializeTuple for &mut Probe<'_, '_> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.next();
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        Probe::end(self);
        Ok(())
    }
}

impl ser::SerializeTupleStruct for &mut Probe<'_, '_> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.next();
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        Probe::end(self);
        Ok(())
    }
}

impl ser::SerializeTupleVariant for &mut Probe<'_, '_> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.next();
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        Probe::end(self);
        Ok(())
    }
}

impl ser::SerializeMap for &mut Probe<'_, '_> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), Self::Error> {
        self.next();
        let keyed = self.keyed();
        key.serialize(Key { probe: self, keyed })
    }
    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        Probe::end(self);
        Ok(())
    }
}

impl ser::SerializeStruct for &mut Probe<'_, '_> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.next();
        if self.keyed()
            && self
                .open
                .last()
                .is_some_and(|open| open.body == Body::Object)
        {
            self.places.key(self.depth, name);
        }
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        Probe::end(self);
        Ok(())
    }
}

impl ser::SerializeStructVariant for &mut Probe<'_, '_> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.next();
        if self.keyed() {
            self.places.key(self.depth, name);
        }
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        Probe::end(self);
        Ok(())
    }
}

/// A map key, which `serde_json` writes as a string. Where `keyed`, the walk
/// of the text would read the key, so the probe keeps it.
struct Key<'a, 'c, 'i> {
    probe: &'a mut Probe<'c, 'i>,
    keyed: bool,
}

impl Key<'_, '_, '_> {
    fn text(self, text: impl FnOnce() -> String) -> Result<(), serde_json::Error> {
        let _level = self.probe.enter()?;
        if self.keyed {
            let key = text();
            self.probe.places.key(self.probe.depth, &key);
        }
        Ok(())
    }
}

fn key_must_be_a_string() -> serde_json::Error {
    serde_json::Error::custom("key must be a string")
}

impl ser::Serializer for Key<'_, '_, '_> {
    type Ok = ();
    type Error = serde_json::Error;
    type SerializeSeq = ser::Impossible<(), serde_json::Error>;
    type SerializeTuple = ser::Impossible<(), serde_json::Error>;
    type SerializeTupleStruct = ser::Impossible<(), serde_json::Error>;
    type SerializeTupleVariant = ser::Impossible<(), serde_json::Error>;
    type SerializeMap = ser::Impossible<(), serde_json::Error>;
    type SerializeStruct = ser::Impossible<(), serde_json::Error>;
    type SerializeStructVariant = ser::Impossible<(), serde_json::Error>;

    fn serialize_bool(self, value: bool) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_i8(self, value: i8) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_i16(self, value: i16) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_i32(self, value: i32) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_i64(self, value: i64) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_i128(self, value: i128) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_u8(self, value: u8) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_u16(self, value: u16) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_u32(self, value: u32) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_u64(self, value: u64) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_u128(self, value: u128) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_f32(self, value: f32) -> Result<(), Self::Error> {
        self.probe.float(f64::from(value))?;
        Err(key_must_be_a_string())
    }
    fn serialize_f64(self, value: f64) -> Result<(), Self::Error> {
        self.probe.float(value)?;
        Err(key_must_be_a_string())
    }
    fn serialize_char(self, value: char) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
    fn serialize_str(self, value: &str) -> Result<(), Self::Error> {
        self.text(|| value.to_owned())
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<(), Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_none(self) -> Result<(), Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_some<T: ?Sized + Serialize>(self, _: &T) -> Result<(), Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_unit(self) -> Result<(), Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<(), Self::Error> {
        self.text(|| variant.to_owned())
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let _level = self.probe.enter()?;
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<(), Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        let _level = self.probe.enter()?;
        Err(key_must_be_a_string())
    }
    fn collect_str<T: ?Sized + std::fmt::Display>(self, value: &T) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
}

#[cfg(test)]
mod tests;

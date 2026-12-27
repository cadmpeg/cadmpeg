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

use crate::arena_records::probe::{
    key_must_be_a_string, Floats, ProbeRun, Probing, PENDING_ARENA, PROBE_RUN, RAW_VALUE,
};
use crate::bounds::{clear_balanced, take_balanced, take_expression_past, text_depth, Balanced};

use cadmpeg_core::decode::{DecodeContext, DepthGuard, ResourceLimit};
use serde::ser::{self, Error as _, Serialize};

use super::{Bound, Level, Measured, Places, FOLLOWED, KEYED, MAX_DOCUMENT_DEPTH};
use crate::hash::finite_json::admission::CanonicalAdmission;
use crate::hash::finite_json::CanonicalJsonError;

pub(crate) fn probe(
    admission: CanonicalAdmission<'_, '_>,
    floats: Floats,
    write: &dyn Fn(
        cadmpeg_core::serde_erase::SerAdapter<'_>,
    ) -> Result<(), cadmpeg_core::serde_erase::SerError>,
) -> (Result<(), CanonicalJsonError>, Measured) {
    probe_with_workers(admission, floats, cadmpeg_core::parallelism(), write)
}

pub(crate) fn probe_with_workers(
    admission: CanonicalAdmission<'_, '_>,
    floats: Floats,
    workers: usize,
    write: &dyn Fn(
        cadmpeg_core::serde_erase::SerAdapter<'_>,
    ) -> Result<(), cadmpeg_core::serde_erase::SerError>,
) -> (Result<(), CanonicalJsonError>, Measured) {
    let headroom = admission.context().map(|(ctx, _)| ctx.nesting_headroom());
    let _probing = Probing::start_with_run(ProbeRun {
        workers,
        floats,
        initial_headroom: headroom,
        depth_at_arena: 0,
        local_depth_at_arena: 0,
    });
    take_expression_past();
    clear_balanced();
    let mut probe = Probe {
        admission: admission.context(),
        floats,
        headroom,
        local_depth: 0,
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
    if take_expression_past() {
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

#[derive(Debug)]
struct Open {
    guards: usize,
    /// The compound is a variant, which `serde_json` writes inside an object
    /// that holds the variant's name.
    variant: bool,
    body: Body,
    written: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Body {
    Array,
    Object,
    Raw,
}

struct Probe<'c, 'i> {
    admission: Option<(&'c DecodeContext<'i>, &'static str)>,
    floats: Floats,
    headroom: Option<u64>,
    local_depth: u64,
    depth: usize,
    places: Places,
    open: Vec<Open>,
    guards: Vec<DepthGuard<'c>>,
    refused: Option<f64>,
    resource: Option<ResourceLimit>,
}

impl Probe<'_, '_> {
    fn sync_arena_state(&self) {
        if self.depth <= 4 {
            PROBE_RUN.with(|slot| {
                if let Some(mut run) = slot.get() {
                    run.depth_at_arena = self.depth;
                    run.local_depth_at_arena = self.local_depth;
                    slot.set(Some(run));
                }
            });
        }
    }

    fn apply_pending_parallel(&mut self) {
        PENDING_ARENA.with(|slot| {
            let mut pending = slot.borrow_mut();
            if pending.0.is_empty() && pending.1 == 0 {
                return;
            }
            let findings = std::mem::take(&mut pending.0);
            let advance = std::mem::replace(&mut pending.1, 0);
            if self.places.record_level() == Some(self.depth)
                && self.places.levels.len() == self.depth
            {
                for (idx, bound) in findings {
                    if let Some(level) = self.places.levels.last_mut() {
                        level.index = idx;
                    }
                    self.places.mark(bound);
                }
                if advance > 0 {
                    if let Some(level) = self.places.levels.last_mut() {
                        level.index = advance - 1;
                    }
                    if let Some(open) = self.open.last_mut() {
                        open.written = advance;
                    }
                }
            }
        });
    }

    fn push_level(&mut self) -> Result<(), serde_json::Error> {
        let Some(headroom) = self.headroom else {
            self.local_depth += 1;
            return Ok(());
        };
        if self.local_depth < headroom {
            self.local_depth += 1;
            return Ok(());
        }
        let Some((ctx, operation)) = self.admission else {
            self.local_depth += 1;
            return Ok(());
        };
        while cadmpeg_core::decode::u64_from_index(self.guards.len()) < headroom {
            match ctx.enter_nested_limit(operation) {
                Ok(guard) => self.guards.push(guard),
                Err(limit) => {
                    self.resource.get_or_insert(limit);
                    return Err(serde_json::Error::custom(
                        "canonical JSON resource admission refused",
                    ));
                }
            }
        }
        match ctx.enter_nested_limit(operation) {
            Ok(guard) => {
                self.guards.push(guard);
                self.local_depth += 1;
                Ok(())
            }
            Err(limit) => {
                self.resource.get_or_insert(limit);
                Err(serde_json::Error::custom(
                    "canonical JSON resource admission refused",
                ))
            }
        }
    }

    fn pop_levels(&mut self, levels: usize) {
        self.local_depth -= cadmpeg_core::decode::u64_from_index(levels);
        while cadmpeg_core::decode::u64_from_index(self.guards.len()) > self.local_depth {
            self.guards.pop();
        }
    }

    fn hold(&mut self, levels: usize) -> Result<usize, serde_json::Error> {
        for i in 0..levels {
            if let Err(err) = self.push_level() {
                self.pop_levels(i);
                return Err(err);
            }
        }
        Ok(levels)
    }

    fn float(&mut self, value: f64) -> Result<(), serde_json::Error> {
        self.push_level()?;
        self.pop_levels(1);
        if self.floats == Floats::Refused && !value.is_finite() {
            self.refused = Some(value);
            return Err(serde_json::Error::custom(format_args!(
                "non-finite float {value}"
            )));
        }
        Ok(())
    }

    fn scalar(&mut self) -> Result<(), serde_json::Error> {
        self.push_level()?;
        self.pop_levels(1);
        Ok(())
    }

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
        self.sync_arena_state();
    }

    fn next(&mut self) {
        if let Some(open) = self.open.last_mut() {
            if open.written > 0 && open.body != Body::Raw {
                self.places.comma(self.depth);
            }
            open.written += 1;
        }
    }

    fn end(&mut self) {
        self.apply_pending_parallel();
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
        self.pop_levels(open.guards);
        self.sync_arena_state();
    }

    fn keyed(&self) -> bool {
        self.places.levels.len() == self.depth && self.depth <= KEYED
    }

    fn raw(&mut self, text: &str) {
        let containers = match take_balanced(text.len()) {
            Some(Balanced::Value { depth }) => depth,
            Some(Balanced::Records { .. }) | None => text_depth(text),
        };
        if self.depth + containers > MAX_DOCUMENT_DEPTH {
            self.places.mark(Bound::Document);
        }
    }
}

impl Places {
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
        self.push_level()?;
        if self.open.last().is_some_and(|open| open.body == Body::Raw) {
            self.raw(value);
        }
        self.pop_levels(1);
        Ok(())
    }
    fn serialize_bytes(self, value: &[u8]) -> Result<(), Self::Error> {
        self.push_level()?;
        self.places.open(&mut self.depth, true);
        for _ in value.iter().skip(1) {
            self.places.comma(self.depth);
        }
        self.places.close(&mut self.depth, true);
        self.pop_levels(1);
        Ok(())
    }
    fn serialize_none(self) -> Result<(), Self::Error> {
        self.scalar()
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), Self::Error> {
        self.push_level()?;
        let res = value.serialize(&mut *self);
        self.pop_levels(1);
        res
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
        self.serialize_some(value)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.push_level()?;
        self.places.open(&mut self.depth, false);
        self.places.key(self.depth, variant);
        let res = value.serialize(&mut *self);
        self.places.close(&mut self.depth, false);
        self.pop_levels(1);
        res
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
        self.apply_pending_parallel();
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

struct Key<'a, 'c, 'i> {
    probe: &'a mut Probe<'c, 'i>,
    keyed: bool,
}

impl Key<'_, '_, '_> {
    fn refuse<T>(self) -> Result<T, serde_json::Error> {
        self.probe.push_level()?;
        self.probe.pop_levels(1);
        Err(key_must_be_a_string())
    }

    fn text(self, text: impl FnOnce() -> String) -> Result<(), serde_json::Error> {
        self.probe.push_level()?;
        if self.keyed {
            let key = text();
            self.probe.places.key(self.probe.depth, &key);
        }
        self.probe.pop_levels(1);
        Ok(())
    }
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
        self.refuse()
    }
    fn serialize_none(self) -> Result<(), Self::Error> {
        self.refuse()
    }
    fn serialize_some<T: ?Sized + Serialize>(self, _: &T) -> Result<(), Self::Error> {
        self.refuse()
    }
    fn serialize_unit(self) -> Result<(), Self::Error> {
        self.refuse()
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), Self::Error> {
        self.refuse()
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
        let probe = &mut *self.probe;
        let keyed = self.keyed;
        probe.push_level()?;
        let res = value.serialize(Key { probe, keyed });
        probe.pop_levels(1);
        res
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<(), Self::Error> {
        self.refuse()
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        self.refuse()
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Self::Error> {
        self.refuse()
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        self.refuse()
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        self.refuse()
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        self.refuse()
    }
    fn serialize_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        self.refuse()
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        self.refuse()
    }
    fn collect_str<T: ?Sized + std::fmt::Display>(self, value: &T) -> Result<(), Self::Error> {
        self.text(|| value.to_string())
    }
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! The records of one arena past a bound of §2.5, found on worker threads from
//! the calls that write their canonical JSON.

use crate::bounds::{clear_balanced, take_balanced, take_expression_past, text_depth, Balanced};
use std::cell::{Cell, RefCell};

use cadmpeg_core::parallelism::Schedule;
use serde::ser::{self, Error as _, Serialize};

use crate::bounds::{Bound, MAX_DOCUMENT_DEPTH};

pub(crate) const RAW_VALUE: &str = "$serde_json::private::RawValue";

#[derive(Clone, Copy)]
pub(crate) struct ProbeRun {
    pub(crate) workers: usize,
    pub(crate) floats: Floats,
    pub(crate) initial_headroom: Option<u64>,
    pub(crate) depth_at_arena: usize,
    pub(crate) local_depth_at_arena: u64,
}

thread_local! {
    static PROBING: Cell<bool> = const { Cell::new(false) };
    pub(crate) static PROBE_RUN: Cell<Option<ProbeRun>> = const { Cell::new(None) };
    pub(crate) static PENDING_ARENA: RefCell<(Vec<(usize, Bound)>, usize)> = const { RefCell::new((Vec::new(), 0)) };
}

pub(crate) fn probing() -> bool {
    PROBING.with(Cell::get)
}

pub(crate) fn current_headroom() -> Option<u64> {
    let run = PROBE_RUN.with(Cell::get)?;
    let limit = run.initial_headroom?;
    if let Some(rem) = limit.checked_sub(run.local_depth_at_arena) {
        Some(rem)
    } else {
        Some(0)
    }
}

pub(crate) fn can_parallel_arena() -> bool {
    PROBE_RUN.with(|run| {
        run.get()
            .is_some_and(|r| r.workers > 1 && r.depth_at_arena == 2)
    })
}

pub(crate) fn probe_arena_chunks<T: Serialize + Sync>(
    records: &[T],
    workers: usize,
    chunk_size: usize,
) -> Option<usize> {
    let run = PROBE_RUN.with(Cell::get)?;
    if run.depth_at_arena != 2 || workers <= 1 {
        return None;
    }
    let remaining_headroom = match run.initial_headroom {
        Some(limit) => Some(limit.checked_sub(run.local_depth_at_arena)?),
        None => None,
    };
    if records.len() <= chunk_size {
        return None;
    }
    let chunks: Vec<&[T]> = records.chunks(chunk_size).collect();
    let floats = run.floats;
    let results = Schedule::at_once(workers).map(chunks.len(), |at| {
        probe_chunk(chunks[at], at * chunk_size, floats, remaining_headroom)
    });

    let mut findings = Vec::new();
    let mut first_error_start = records.len();
    for (at, (chunk_findings, err_offset)) in results.into_iter().enumerate() {
        if err_offset.is_some() {
            first_error_start = at * chunk_size;
            break;
        }
        findings.extend(chunk_findings);
    }
    PENDING_ARENA.with(|slot| {
        *slot.borrow_mut() = (findings, first_error_start);
    });
    Some(first_error_start)
}

fn probe_chunk<T: Serialize>(
    chunk: &[T],
    base_idx: usize,
    floats: Floats,
    headroom: Option<u64>,
) -> (Vec<(usize, Bound)>, Option<usize>) {
    let _probing = Probing::start();
    let mut findings = Vec::new();
    let mut local = LocalProbe {
        floats,
        depth: 3,
        local_depth: 0,
        headroom,
        open: Vec::new(),
        found_doc: false,
        refused: false,
    };
    for (offset, record) in chunk.iter().enumerate() {
        take_expression_past();
        clear_balanced();
        local.depth = 3;
        local.local_depth = 0;
        local.open.clear();
        local.found_doc = false;
        local.refused = false;
        if record.serialize(&mut local).is_err() || local.refused {
            take_expression_past();
            clear_balanced();
            return (findings, Some(offset));
        }
        let expr_past = take_expression_past();
        clear_balanced();
        if local.found_doc {
            findings.push((base_idx + offset, Bound::Document));
        } else if expr_past {
            findings.push((base_idx + offset, Bound::Expression));
        }
    }
    (findings, None)
}

pub(crate) struct Probing {
    prev_probing: bool,
    prev_run: Option<ProbeRun>,
}

impl Probing {
    fn start() -> Self {
        Self {
            prev_probing: PROBING.with(|probing| probing.replace(true)),
            prev_run: PROBE_RUN.with(|run| run.replace(None)),
        }
    }

    pub(crate) fn start_with_run(run: ProbeRun) -> Self {
        Self {
            prev_probing: PROBING.with(|probing| probing.replace(true)),
            prev_run: PROBE_RUN.with(|slot| slot.replace(Some(run))),
        }
    }
}

impl Drop for Probing {
    fn drop(&mut self) {
        PROBING.with(|probing| probing.set(self.prev_probing));
        PROBE_RUN.with(|slot| slot.set(self.prev_run));
        PENDING_ARENA.with(|slot| {
            let mut b = slot.borrow_mut();
            b.0.clear();
            b.1 = 0;
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Floats {
    Refused,
    Null,
}

pub(crate) fn key_must_be_a_string() -> serde_json::Error {
    serde_json::Error::custom("key must be a string")
}

struct LocalProbe {
    floats: Floats,
    depth: usize,
    local_depth: u64,
    headroom: Option<u64>,
    open: Vec<(u8, bool, u8)>,
    found_doc: bool,
    refused: bool,
}

impl LocalProbe {
    #[inline]
    fn push_level(&mut self) -> Result<(), serde_json::Error> {
        if self
            .headroom
            .is_some_and(|headroom| self.local_depth >= headroom)
        {
            self.refused = true;
            return Err(serde_json::Error::custom(
                "canonical JSON resource admission refused",
            ));
        }
        self.local_depth += 1;
        Ok(())
    }

    #[inline]
    fn pop_levels(&mut self, levels: u8) {
        self.local_depth -= u64::from(levels);
    }

    fn begin(&mut self, guards: u8, is_raw: bool, depth_delta: u8) {
        self.depth += usize::from(depth_delta);
        if depth_delta > 0 && self.depth > MAX_DOCUMENT_DEPTH {
            self.found_doc = true;
        }
        self.open.push((guards, is_raw, depth_delta));
    }

    fn end(&mut self) {
        if let Some((guards, _, depth_delta)) = self.open.pop() {
            self.depth -= usize::from(depth_delta);
            self.pop_levels(guards);
        }
    }

    fn float(&mut self, value: f64) -> Result<(), serde_json::Error> {
        self.push_level()?;
        self.pop_levels(1);
        if self.floats == Floats::Refused && !value.is_finite() {
            return Err(serde_json::Error::custom("non-finite float"));
        }
        Ok(())
    }

    fn scalar(&mut self) -> Result<(), serde_json::Error> {
        self.push_level()?;
        self.pop_levels(1);
        Ok(())
    }
}

impl ser::Serializer for &mut LocalProbe {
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
        if self.open.last().is_some_and(|&(_, is_raw, _)| is_raw) {
            let containers = match take_balanced(value.len()) {
                Some(Balanced::Value { depth }) => depth,
                Some(Balanced::Records { .. }) | None => text_depth(value),
            };
            if self.depth + containers > MAX_DOCUMENT_DEPTH {
                self.found_doc = true;
            }
        }
        self.pop_levels(1);
        Ok(())
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<(), Self::Error> {
        self.push_level()?;
        if self.depth + 1 > MAX_DOCUMENT_DEPTH {
            self.found_doc = true;
        }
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
        _: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.push_level()?;
        self.depth += 1;
        if self.depth > MAX_DOCUMENT_DEPTH {
            self.found_doc = true;
        }
        let res = value.serialize(&mut *self);
        self.depth -= 1;
        self.pop_levels(1);
        res
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self, Self::Error> {
        self.push_level()?;
        self.begin(1, false, 1);
        Ok(self)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self, Self::Error> {
        self.push_level()?;
        self.begin(1, false, 1);
        Ok(self)
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self, Self::Error> {
        self.push_level()?;
        self.begin(1, false, 1);
        Ok(self)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self, Self::Error> {
        self.push_level()?;
        if let Err(err) = self.push_level() {
            self.pop_levels(1);
            return Err(err);
        }
        self.begin(2, false, 2);
        Ok(self)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self, Self::Error> {
        self.push_level()?;
        self.begin(1, false, 1);
        Ok(self)
    }
    fn serialize_struct(self, name: &'static str, _: usize) -> Result<Self, Self::Error> {
        self.push_level()?;
        let is_raw = name == RAW_VALUE;
        self.begin(1, is_raw, u8::from(!is_raw));
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        name: &'static str,
        variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self, Self::Error> {
        self.serialize_tuple_variant(name, variant_index, variant, len)
    }
    fn collect_str<T: ?Sized + std::fmt::Display>(self, _: &T) -> Result<(), Self::Error> {
        self.scalar()
    }
}

impl ser::SerializeSeq for &mut LocalProbe {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        LocalProbe::end(self);
        Ok(())
    }
}

impl ser::SerializeTuple for &mut LocalProbe {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        LocalProbe::end(self);
        Ok(())
    }
}

impl ser::SerializeTupleStruct for &mut LocalProbe {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        LocalProbe::end(self);
        Ok(())
    }
}

impl ser::SerializeTupleVariant for &mut LocalProbe {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        LocalProbe::end(self);
        Ok(())
    }
}

impl ser::SerializeMap for &mut LocalProbe {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), Self::Error> {
        key.serialize(LocalKey { probe: self })
    }
    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        LocalProbe::end(self);
        Ok(())
    }
}

impl ser::SerializeStruct for &mut LocalProbe {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        _: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        LocalProbe::end(self);
        Ok(())
    }
}

impl ser::SerializeStructVariant for &mut LocalProbe {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        _: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        LocalProbe::end(self);
        Ok(())
    }
}

struct LocalKey<'a> {
    probe: &'a mut LocalProbe,
}

impl LocalKey<'_> {
    fn refuse<T>(self) -> Result<T, serde_json::Error> {
        self.probe.scalar()?;
        Err(key_must_be_a_string())
    }
}

impl ser::Serializer for LocalKey<'_> {
    type Ok = ();
    type Error = serde_json::Error;
    type SerializeSeq = ser::Impossible<(), serde_json::Error>;
    type SerializeTuple = ser::Impossible<(), serde_json::Error>;
    type SerializeTupleStruct = ser::Impossible<(), serde_json::Error>;
    type SerializeTupleVariant = ser::Impossible<(), serde_json::Error>;
    type SerializeMap = ser::Impossible<(), serde_json::Error>;
    type SerializeStruct = ser::Impossible<(), serde_json::Error>;
    type SerializeStructVariant = ser::Impossible<(), serde_json::Error>;

    fn serialize_bool(self, _: bool) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_i8(self, _: i8) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_i16(self, _: i16) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_i32(self, _: i32) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_i64(self, _: i64) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_i128(self, _: i128) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_u8(self, _: u8) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_u16(self, _: u16) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_u32(self, _: u32) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_u64(self, _: u64) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_u128(self, _: u128) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_f32(self, value: f32) -> Result<(), Self::Error> {
        self.probe.float(f64::from(value))?;
        Err(key_must_be_a_string())
    }
    fn serialize_f64(self, value: f64) -> Result<(), Self::Error> {
        self.probe.float(value)?;
        Err(key_must_be_a_string())
    }
    fn serialize_char(self, _: char) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_str(self, _: &str) -> Result<(), Self::Error> {
        self.probe.scalar()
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
        _: &'static str,
    ) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let probe = &mut *self.probe;
        probe.push_level()?;
        let res = value.serialize(LocalKey { probe });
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
    fn collect_str<T: ?Sized + std::fmt::Display>(self, _: &T) -> Result<(), Self::Error> {
        self.probe.scalar()
    }
}

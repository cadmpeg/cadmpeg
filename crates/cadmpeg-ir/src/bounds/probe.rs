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

use std::cell::{Cell, RefCell};

use cadmpeg_core::decode::{DecodeContext, DepthGuard, ResourceLimit};
use cadmpeg_core::parallelism::Schedule;
use serde::ser::{self, Error as _, Serialize};

use super::{Bound, Measured, Places, FOLLOWED, KEYED, MAX_DOCUMENT_DEPTH};
use crate::hash::finite_json::admission::CanonicalAdmission;
use crate::hash::finite_json::CanonicalJsonError;

const RAW_VALUE: &str = "$serde_json::private::RawValue";

#[derive(Clone, Copy)]
struct ProbeRun {
    workers: usize,
    floats: Floats,
    initial_headroom: Option<u64>,
    depth_at_arena: usize,
    local_depth_at_arena: u64,
}

thread_local! {
    static PROBING: Cell<bool> = const { Cell::new(false) };
    static PROBE_RUN: Cell<Option<ProbeRun>> = const { Cell::new(None) };
    static PENDING_ARENA: RefCell<(Vec<(usize, Bound)>, usize)> = const { RefCell::new((Vec::new(), 0)) };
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
    let mut local = Probe {
        floats,
        headroom,
        local_depth: 0,
        depth: 3,
        open: Vec::new(),
        mode: LocalMode {
            found_doc: false,
            refused: false,
        },
    };
    for (offset, record) in chunk.iter().enumerate() {
        super::take_expression_past();
        super::clear_balanced();
        local.depth = 3;
        local.local_depth = 0;
        local.open.clear();
        local.mode.found_doc = false;
        local.mode.refused = false;
        if record.serialize(&mut local).is_err() || local.mode.refused {
            super::take_expression_past();
            super::clear_balanced();
            return (findings, Some(offset));
        }
        let expr_past = super::take_expression_past();
        super::clear_balanced();
        if local.mode.found_doc {
            findings.push((base_idx + offset, Bound::Document));
        } else if expr_past {
            findings.push((base_idx + offset, Bound::Expression));
        }
    }
    (findings, None)
}

struct Probing {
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

    fn start_with_run(run: ProbeRun) -> Self {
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
    super::take_expression_past();
    super::clear_balanced();
    let mut probe = Probe {
        floats,
        headroom,
        local_depth: 0,
        depth: 0,
        open: Vec::new(),
        mode: FullMode {
            admission: admission.context(),
            places: Places {
                levels: Vec::with_capacity(FOLLOWED),
                found: Measured::default(),
            },
            guards: Vec::new(),
            refused: None,
            resource: None,
        },
    };
    let outcome = cadmpeg_core::serde_erase::serialize_with(&mut probe, write);
    let FullMode {
        places,
        mut guards,
        refused,
        resource,
        ..
    } = probe.mode;
    drop(guards.drain(..));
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

trait ProbeMode {
    fn push_overflow(&mut self, headroom: Option<u64>) -> Result<(), serde_json::Error>;
    fn pop_to(&mut self, local_depth: u64);
    fn refuse_float(&mut self, value: f64) -> serde_json::Error;
    fn open(&mut self, depth: &mut usize, array: bool);
    fn close(&mut self, depth: &mut usize, array: bool);
    fn comma(&mut self, depth: usize);
    fn key(&mut self, depth: usize, key: &str);
    fn keyed(&self, depth: usize) -> bool;
    fn mark_doc(&mut self);
    fn sync_arena_state(&self, depth: usize, local_depth: u64);
    fn apply_pending_parallel(&mut self, depth: usize, open: &mut [Open]);
}

struct FullMode<'c, 'i> {
    admission: Option<(&'c DecodeContext<'i>, &'static str)>,
    places: Places,
    guards: Vec<DepthGuard<'c>>,
    refused: Option<f64>,
    resource: Option<ResourceLimit>,
}

impl ProbeMode for FullMode<'_, '_> {
    fn push_overflow(&mut self, headroom: Option<u64>) -> Result<(), serde_json::Error> {
        let (Some(headroom), Some((ctx, operation))) = (headroom, self.admission) else {
            return Ok(());
        };
        while cadmpeg_core::decode::u64_from_index(self.guards.len()) < headroom {
            match ctx.enter_nested_limit(operation) {
                Ok(guard) => self.guards.push(guard),
                Err(limit) => {
                    self.resource.get_or_insert(limit);
                    return Err(admission_refused());
                }
            }
        }
        match ctx.enter_nested_limit(operation) {
            Ok(guard) => {
                self.guards.push(guard);
                Ok(())
            }
            Err(limit) => {
                self.resource.get_or_insert(limit);
                Err(admission_refused())
            }
        }
    }

    fn pop_to(&mut self, local_depth: u64) {
        while cadmpeg_core::decode::u64_from_index(self.guards.len()) > local_depth {
            self.guards.pop();
        }
    }

    fn refuse_float(&mut self, value: f64) -> serde_json::Error {
        self.refused = Some(value);
        serde_json::Error::custom(format_args!("non-finite float {value}"))
    }

    fn open(&mut self, depth: &mut usize, array: bool) {
        self.places.open(depth, array);
    }

    fn close(&mut self, depth: &mut usize, array: bool) {
        self.places.close(depth, array);
    }

    fn comma(&mut self, depth: usize) {
        self.places.comma(depth);
    }

    fn key(&mut self, depth: usize, key: &str) {
        self.places.key(depth, key);
    }

    fn keyed(&self, depth: usize) -> bool {
        self.places.levels.len() == depth && depth <= KEYED
    }

    fn mark_doc(&mut self) {
        self.places.mark(Bound::Document);
    }

    fn sync_arena_state(&self, depth: usize, local_depth: u64) {
        if depth <= 4 {
            PROBE_RUN.with(|slot| {
                if let Some(mut run) = slot.get() {
                    run.depth_at_arena = depth;
                    run.local_depth_at_arena = local_depth;
                    slot.set(Some(run));
                }
            });
        }
    }

    fn apply_pending_parallel(&mut self, depth: usize, open: &mut [Open]) {
        PENDING_ARENA.with(|slot| {
            let mut pending = slot.borrow_mut();
            if pending.0.is_empty() && pending.1 == 0 {
                return;
            }
            let findings = std::mem::take(&mut pending.0);
            let advance = std::mem::replace(&mut pending.1, 0);
            if self.places.record_level() == Some(depth) && self.places.levels.len() == depth {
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
                    if let Some(open) = open.last_mut() {
                        open.written = advance;
                    }
                }
            }
        });
    }
}

struct LocalMode {
    found_doc: bool,
    refused: bool,
}

impl ProbeMode for LocalMode {
    #[inline]
    fn push_overflow(&mut self, headroom: Option<u64>) -> Result<(), serde_json::Error> {
        if headroom.is_some() {
            self.refused = true;
            return Err(admission_refused());
        }
        Ok(())
    }

    #[inline]
    fn pop_to(&mut self, _local_depth: u64) {}

    fn refuse_float(&mut self, _value: f64) -> serde_json::Error {
        serde_json::Error::custom("non-finite float")
    }

    #[inline]
    fn open(&mut self, depth: &mut usize, _array: bool) {
        *depth += 1;
        if *depth > MAX_DOCUMENT_DEPTH {
            self.found_doc = true;
        }
    }

    #[inline]
    fn close(&mut self, depth: &mut usize, _array: bool) {
        *depth -= 1;
    }

    #[inline]
    fn comma(&mut self, _depth: usize) {}

    #[inline]
    fn key(&mut self, _depth: usize, _key: &str) {}

    #[inline]
    fn keyed(&self, _depth: usize) -> bool {
        false
    }

    #[inline]
    fn mark_doc(&mut self) {
        self.found_doc = true;
    }

    #[inline]
    fn sync_arena_state(&self, _depth: usize, _local_depth: u64) {}

    #[inline]
    fn apply_pending_parallel(&mut self, _depth: usize, _open: &mut [Open]) {}
}

fn admission_refused() -> serde_json::Error {
    serde_json::Error::custom("canonical JSON resource admission refused")
}

struct Probe<M> {
    floats: Floats,
    headroom: Option<u64>,
    local_depth: u64,
    depth: usize,
    open: Vec<Open>,
    mode: M,
}

impl<M: ProbeMode> Probe<M> {
    #[inline]
    fn push_level(&mut self) -> Result<(), serde_json::Error> {
        if self
            .headroom
            .is_some_and(|headroom| self.local_depth >= headroom)
        {
            self.mode.push_overflow(self.headroom)?;
        }
        self.local_depth += 1;
        Ok(())
    }

    #[inline]
    fn pop_levels(&mut self, levels: usize) {
        self.local_depth -= cadmpeg_core::decode::u64_from_index(levels);
        self.mode.pop_to(self.local_depth);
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
            return Err(self.mode.refuse_float(value));
        }
        Ok(())
    }

    fn scalar(&mut self) -> Result<(), serde_json::Error> {
        self.push_level()?;
        self.pop_levels(1);
        Ok(())
    }

    fn start_compound<'a>(
        self_ref: &'a mut Self,
        variant: Option<&'static str>,
        body: Body,
    ) -> Result<&'a mut Self, serde_json::Error> {
        let guards = if variant.is_some() { 2 } else { 1 };
        self_ref.hold(guards)?;
        self_ref.begin(guards, variant, body);
        Ok(self_ref)
    }

    fn begin(&mut self, guards: usize, variant: Option<&'static str>, body: Body) {
        if let Some(variant) = variant {
            self.mode.open(&mut self.depth, false);
            self.mode.key(self.depth, variant);
        }
        match body {
            Body::Array => self.mode.open(&mut self.depth, true),
            Body::Object => self.mode.open(&mut self.depth, false),
            Body::Raw => {}
        }
        self.open.push(Open {
            guards,
            variant: variant.is_some(),
            body,
            written: 0,
        });
        self.mode.sync_arena_state(self.depth, self.local_depth);
    }

    fn next(&mut self) {
        if let Some(open) = self.open.last_mut() {
            if open.written > 0 && open.body != Body::Raw {
                self.mode.comma(self.depth);
            }
            open.written += 1;
        }
    }

    fn end(&mut self) {
        self.mode.apply_pending_parallel(self.depth, &mut self.open);
        let Some(open) = self.open.pop() else {
            return;
        };
        match open.body {
            Body::Array => self.mode.close(&mut self.depth, true),
            Body::Object => self.mode.close(&mut self.depth, false),
            Body::Raw => {}
        }
        if open.variant {
            self.mode.close(&mut self.depth, false);
        }
        self.pop_levels(open.guards);
        self.mode.sync_arena_state(self.depth, self.local_depth);
    }

    fn keyed(&self) -> bool {
        self.mode.keyed(self.depth)
    }

    fn raw(&mut self, text: &str) {
        let containers = match super::take_balanced(text.len()) {
            Some(super::Balanced::Value { depth }) => depth,
            Some(super::Balanced::Records { .. }) | None => super::text_depth(text),
        };
        if self.depth + containers > MAX_DOCUMENT_DEPTH {
            self.mode.mark_doc();
        }
    }

    fn serialize_named_field<T: ?Sized + Serialize>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), serde_json::Error> {
        self.next();
        if self.keyed()
            && self
                .open
                .last()
                .is_some_and(|open| open.body == Body::Object)
        {
            self.mode.key(self.depth, name);
        }
        value.serialize(&mut *self)
    }
}

impl Places {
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

impl<M: ProbeMode> ser::Serializer for &mut Probe<M> {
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
        self.mode.open(&mut self.depth, true);
        for _ in value.iter().skip(1) {
            self.mode.comma(self.depth);
        }
        self.mode.close(&mut self.depth, true);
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
        self.mode.open(&mut self.depth, false);
        self.mode.key(self.depth, variant);
        let res = value.serialize(&mut *self);
        self.mode.close(&mut self.depth, false);
        self.pop_levels(1);
        res
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self, Self::Error> {
        Probe::start_compound(self, None, Body::Array)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self, Self::Error> {
        Probe::start_compound(self, None, Body::Array)
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self, Self::Error> {
        Probe::start_compound(self, None, Body::Array)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self, Self::Error> {
        Probe::start_compound(self, Some(variant), Body::Array)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self, Self::Error> {
        Probe::start_compound(self, None, Body::Object)
    }
    fn serialize_struct(self, name: &'static str, _: usize) -> Result<Self, Self::Error> {
        let body = if name == RAW_VALUE {
            Body::Raw
        } else {
            Body::Object
        };
        Probe::start_compound(self, None, body)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self, Self::Error> {
        Probe::start_compound(self, Some(variant), Body::Object)
    }
    fn collect_str<T: ?Sized + std::fmt::Display>(self, _: &T) -> Result<(), Self::Error> {
        self.scalar()
    }
}

impl<M: ProbeMode> ser::SerializeSeq for &mut Probe<M> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        self.mode.apply_pending_parallel(self.depth, &mut self.open);
        self.next();
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Self::Error> {
        Probe::end(self);
        Ok(())
    }
}

macro_rules! impl_probe_unnamed {
    ($($trait:ident :: $method:ident),* $(,)?) => {
        $(
            impl<M: ProbeMode> ser::$trait for &mut Probe<M> {
                type Ok = ();
                type Error = serde_json::Error;
                fn $method<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
                    self.next();
                    value.serialize(&mut **self)
                }
                fn end(self) -> Result<(), Self::Error> {
                    Probe::end(self);
                    Ok(())
                }
            }
        )*
    };
}

impl_probe_unnamed!(
    SerializeTuple::serialize_element,
    SerializeTupleStruct::serialize_field,
    SerializeTupleVariant::serialize_field,
);

impl<M: ProbeMode> ser::SerializeMap for &mut Probe<M> {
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

impl<M: ProbeMode> ser::SerializeStruct for &mut Probe<M> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.serialize_named_field(name, value)
    }
    fn end(self) -> Result<(), Self::Error> {
        Probe::end(self);
        Ok(())
    }
}

impl<M: ProbeMode> ser::SerializeStructVariant for &mut Probe<M> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        name: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        self.serialize_named_field(name, value)
    }
    fn end(self) -> Result<(), Self::Error> {
        Probe::end(self);
        Ok(())
    }
}

struct Key<'a, M> {
    probe: &'a mut Probe<M>,
    keyed: bool,
}

impl<M: ProbeMode> Key<'_, M> {
    fn refuse<T>(self) -> Result<T, serde_json::Error> {
        self.probe.scalar()?;
        Err(key_must_be_a_string())
    }

    fn text(self, text: impl FnOnce() -> String) -> Result<(), serde_json::Error> {
        self.probe.push_level()?;
        if self.keyed {
            let key = text();
            self.probe.mode.key(self.probe.depth, &key);
        }
        self.probe.pop_levels(1);
        Ok(())
    }
}

fn key_must_be_a_string() -> serde_json::Error {
    serde_json::Error::custom("key must be a string")
}

impl<M: ProbeMode> ser::Serializer for Key<'_, M> {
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

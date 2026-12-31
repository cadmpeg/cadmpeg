// SPDX-License-Identifier: Apache-2.0
//! The removal of the records that a target does not hold.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use serde::ser::{
    SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};
use serde::Serialize;

use crate::arenas::{Arena, Seed};
use crate::identity_hash::FastBuildHasher;
use crate::CadIr;

type FastSet<K> = HashSet<K, FastBuildHasher>;

/// The records that a release changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleasedRecords {
    /// The ids of the records that the release removed.
    pub dropped: BTreeSet<String>,
    /// The ids of the records that lost a member.
    pub marked: BTreeSet<String>,
    /// The ids that each changed record named and that went.
    needs: BTreeMap<String, BTreeSet<String>>,
}

impl ReleasedRecords {
    /// The part of the release that each group of `gone` caused, one for each
    /// group. A record that needs ids of two groups belongs to the first.
    #[must_use]
    pub fn shares(&self, gone: &[BTreeSet<String>]) -> Vec<Self> {
        let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (record, needed) in &self.needs {
            for id in needed {
                dependents.entry(id).or_default().push(record);
            }
        }
        let mut seen: BTreeSet<&str> = gone.iter().flatten().map(String::as_str).collect();
        gone.iter()
            .map(|group| {
                let mut share = Self::default();
                let mut open: Vec<&str> = group.iter().map(String::as_str).collect();
                while let Some(id) = open.pop() {
                    for record in dependents.get(id).into_iter().flatten() {
                        if !seen.insert(record) {
                            continue;
                        }
                        if self.dropped.contains(*record) {
                            share.dropped.insert((*record).to_owned());
                            open.push(record);
                        } else if self.marked.contains(*record) {
                            share.marked.insert((*record).to_owned());
                        }
                    }
                }
                share
            })
            .collect()
    }

    /// Partitions the absent record ids of `ir` that actually appear as strings
    /// anywhere inside `kept`, avoiding cloning unreferenced ids from `ir`.
    ///
    /// Returns `(has_states, gone_states, gone_missing)`, matching the effect of:
    /// - `has_states = !state_record_ids(ir).is_empty()`
    /// - `gone_states` containing every state id and every delta record id not in
    ///   `kept` or `has_prim`
    /// - `gone_missing` containing every remaining id of `ir` not in `kept`,
    ///   `has_prim`, or `gone_states`
    ///
    /// when passed to [`release_records`] on `kept`.
    #[must_use]
    pub fn partition_absent_ids(
        ir: &CadIr,
        kept: &CadIr,
        has_prim: impl Fn(&str) -> bool + Sync,
    ) -> (bool, BTreeSet<String>, BTreeSet<String>) {
        let has_states = !ir.design.evaluations.is_empty();
        let held: FastSet<&str> = kept
            .arenas()
            .record_ids()
            .into_values()
            .flat_map(|(_, ids)| ids)
            .chain(
                kept.native
                    .iter_any()
                    .flat_map(|(_, namespace)| namespace.arenas().values().flatten())
                    .map(crate::native::NativeRecord::id),
            )
            .collect();
        let referenced = collect_kept_strings(kept);
        if referenced.is_empty() {
            return (has_states, BTreeSet::new(), BTreeSet::new());
        }
        let mut gone_states = BTreeSet::new();
        for state in &ir.design.evaluations {
            let state_id = state.id.as_str();
            if referenced.contains(state_id) {
                gone_states.insert(state_id.to_owned());
            }
            if let Some(content) = &state.content {
                for id in content.delta.records.identities() {
                    if referenced.contains(id)
                        && !held.contains(id)
                        && !has_prim(id)
                        && !gone_states.contains(id)
                    {
                        gone_states.insert(id.to_owned());
                    }
                }
            }
        }
        let mut gone_missing = BTreeSet::new();
        for (_, ids) in ir.arenas().record_ids().into_values() {
            for id in ids {
                if referenced.contains(id)
                    && !held.contains(id)
                    && !has_prim(id)
                    && !gone_states.contains(id)
                    && !gone_missing.contains(id)
                {
                    gone_missing.insert(id.to_owned());
                }
            }
        }
        for (_, namespace) in ir.native.iter_any() {
            for records in namespace.arenas().values() {
                for record in records {
                    let id = record.id();
                    if referenced.contains(id)
                        && !held.contains(id)
                        && !has_prim(id)
                        && !gone_states.contains(id)
                        && !gone_missing.contains(id)
                    {
                        gone_missing.insert(id.to_owned());
                    }
                }
            }
        }
        (has_states, gone_states, gone_missing)
    }
}

/// Removes from `ir` each record whose id `gone` holds, and releases each id
/// of `gone` as §3.3 releases a given-up record: drops each record that needs
/// one, transitively, and marks each record that holds one. An id of `gone`
/// that no record of `ir` has is released in the same way. Returns the ids of
/// the records that it changed.
///
/// # Errors
///
/// A resource refusal for the walk of the records.
pub fn release_records(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    gone: BTreeSet<String>,
) -> Result<ReleasedRecords, CodecError> {
    if gone.is_empty() {
        return Ok(ReleasedRecords::default());
    }
    let seeds: Vec<Seed> = ir
        .arenas()
        .record_ids()
        .into_iter()
        .flat_map(|(arena, (_, ids))| {
            let gone = &gone;
            ids.into_iter()
                .filter(|id| gone.contains(*id))
                .map(move |id| Seed {
                    arena: Arena::Home {
                        home: arena.home().as_str(),
                        field: arena.key(),
                    },
                    id: id.to_owned(),
                })
        })
        .collect();
    let released = crate::give_up::drop_records_needing(ctx, ir, gone, seeds, Vec::new())?;
    Ok(ReleasedRecords {
        dropped: released.dropped,
        marked: released.marked,
        needs: released.needs,
    })
}

/// The ids of the records of each arena of `ir`, the native arenas
/// included.
#[must_use]
pub fn record_ids(ir: &CadIr) -> BTreeSet<String> {
    let native = ir
        .native
        .iter_any()
        .flat_map(|(_, namespace)| namespace.arenas().values().flatten())
        .map(|record| record.id().to_owned());
    ir.arenas()
        .record_ids()
        .into_values()
        .flat_map(|(_, ids)| ids)
        .map(str::to_owned)
        .chain(native)
        .collect()
}

/// The ids of the records that the stored states of `ir` hold, with the ids
/// of the states.
#[must_use]
pub fn state_record_ids(ir: &CadIr) -> BTreeSet<String> {
    ir.design
        .evaluations
        .iter()
        .flat_map(|state| {
            let held = state
                .content
                .iter()
                .flat_map(|content| content.delta.records.identities());
            std::iter::once(state.id.as_str()).chain(held)
        })
        .map(str::to_owned)
        .collect()
}

#[derive(Debug)]
struct VisitError(String);

impl fmt::Display for VisitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VisitError {}

impl serde::ser::Error for VisitError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self(msg.to_string())
    }
}

struct StringCollector {
    strings: FastSet<String>,
}

impl StringCollector {
    fn new() -> Self {
        Self {
            strings: FastSet::default(),
        }
    }

    fn record_str(&mut self, value: &str) {
        if !self.strings.contains(value) {
            self.strings.insert(value.to_owned());
        }
    }

    fn visit<T: Serialize + ?Sized>(&mut self, value: &T) {
        if let Err(VisitError(_)) = value.serialize(self) {}
    }
}

impl Serializer for &mut StringCollector {
    type Ok = ();
    type Error = VisitError;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, _: bool) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_i8(self, _: i8) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_i16(self, _: i16) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_i32(self, _: i32) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_i64(self, _: i64) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_i128(self, _: i128) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_u8(self, _: u8) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_u16(self, _: u16) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_u32(self, _: u32) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_u64(self, _: u64) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_u128(self, _: u128) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_f32(self, _: f32) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_f64(self, _: f64) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_char(self, v: char) -> Result<(), VisitError> {
        let mut buf = [0u8; 4];
        self.record_str(v.encode_utf8(&mut buf));
        Ok(())
    }
    fn serialize_str(self, v: &str) -> Result<(), VisitError> {
        self.record_str(v);
        Ok(())
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_none(self) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), VisitError> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), VisitError> {
        Ok(())
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<(), VisitError> {
        self.record_str(variant);
        Ok(())
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<(), VisitError> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), VisitError> {
        self.record_str(variant);
        value.serialize(self)
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self, VisitError> {
        Ok(self)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self, VisitError> {
        Ok(self)
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self, VisitError> {
        Ok(self)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self, VisitError> {
        self.record_str(variant);
        Ok(self)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self, VisitError> {
        Ok(self)
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self, VisitError> {
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Self, VisitError> {
        self.record_str(variant);
        Ok(self)
    }
}

impl SerializeSeq for &mut StringCollector {
    type Ok = ();
    type Error = VisitError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), VisitError> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), VisitError> {
        Ok(())
    }
}

impl SerializeTuple for &mut StringCollector {
    type Ok = ();
    type Error = VisitError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), VisitError> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), VisitError> {
        Ok(())
    }
}

impl SerializeTupleStruct for &mut StringCollector {
    type Ok = ();
    type Error = VisitError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), VisitError> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), VisitError> {
        Ok(())
    }
}

impl SerializeTupleVariant for &mut StringCollector {
    type Ok = ();
    type Error = VisitError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), VisitError> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), VisitError> {
        Ok(())
    }
}

impl SerializeMap for &mut StringCollector {
    type Ok = ();
    type Error = VisitError;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), VisitError> {
        key.serialize(&mut **self)
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), VisitError> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), VisitError> {
        Ok(())
    }
}

impl SerializeStruct for &mut StringCollector {
    type Ok = ();
    type Error = VisitError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), VisitError> {
        self.record_str(key);
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), VisitError> {
        Ok(())
    }
}

impl SerializeStructVariant for &mut StringCollector {
    type Ok = ();
    type Error = VisitError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), VisitError> {
        self.record_str(key);
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), VisitError> {
        Ok(())
    }
}

enum ArenaSlice<'a> {
    Chunk(Box<dyn Fn(&mut StringCollector) + Sync + 'a>),
}

macro_rules! push_arena_chunks {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        fn collect_kept_strings(kept: &CadIr) -> FastSet<String> {
            let workers = cadmpeg_core::parallelism::parallelism();
            let mut tasks: Vec<ArenaSlice<'_>> = Vec::new();
            $({
                let slice = &kept.$home.$field;
                if !slice.is_empty() {
                    let chunk_len = if workers > 1 && slice.len() >= 256 {
                        (slice.len() / (workers * 2)).clamp(64, 1024)
                    } else {
                        slice.len()
                    };
                    for chunk in slice.chunks(chunk_len) {
                        tasks.push(ArenaSlice::Chunk(Box::new(move |collector| {
                            for entity in chunk {
                                collector.visit(entity);
                            }
                        })));
                    }
                }
            })*
            if !kept.design.names.entries().is_empty() {
                let names = &kept.design.names;
                tasks.push(ArenaSlice::Chunk(Box::new(move |collector| {
                    collector.visit(names);
                })));
            }
            if !kept.native.0.is_empty() {
                let native = &kept.native;
                tasks.push(ArenaSlice::Chunk(Box::new(move |collector| {
                    collector.visit(native);
                })));
            }
            if tasks.is_empty() {
                return FastSet::default();
            }
            if workers <= 1 || tasks.len() < 2 {
                let mut collector = StringCollector::new();
                for ArenaSlice::Chunk(task) in &tasks {
                    task(&mut collector);
                }
                return collector.strings;
            }
            let parts: Vec<FastSet<String>> =
                cadmpeg_core::parallelism::Schedule::at_once(workers).map(tasks.len(), |idx| {
                    let mut collector = StringCollector::new();
                    let ArenaSlice::Chunk(task) = &tasks[idx];
                    task(&mut collector);
                    collector.strings
                });
            let mut merged = FastSet::default();
            for part in parts {
                merged.extend(part);
            }
            merged
        }
    };
}

crate::document::every_arena_registry!(push_arena_chunks);

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn each_released_record_belongs_to_the_first_cause_that_reaches_it() {
        let released = ReleasedRecords {
            dropped: ids(&["a1", "a2", "both"]),
            marked: ids(&["mark"]),
            needs: BTreeMap::from([
                ("a1".to_owned(), ids(&["a"])),
                ("a2".to_owned(), ids(&["a1"])),
                ("both".to_owned(), ids(&["a2", "b"])),
                ("mark".to_owned(), ids(&["b"])),
            ]),
        };
        let shares = released.shares(&[ids(&["a"]), ids(&["b"]), ids(&["c"])]);
        assert_eq!(shares.len(), 3);
        assert_eq!(shares[0].dropped, ids(&["a1", "a2", "both"]));
        assert_eq!(shares[0].marked, ids(&[]));
        assert_eq!(shares[1].dropped, ids(&[]));
        assert_eq!(shares[1].marked, ids(&["mark"]));
        assert_eq!(shares[2], ReleasedRecords::default());
    }

    #[test]
    fn partition_absent_ids_matches_full_set_partition_on_release() {
        let mut ir = crate::examples::unit_cube().expect("unit cube");
        let face_id = ir.geometry.faces[0].id.clone();
        let edge_id = ir.geometry.edges[0].id.clone();
        let vertex_id = ir.geometry.vertices[0].id.clone();
        let mut delta = crate::design::evaluation::StateDelta::default();
        delta.records.vertices.push(ir.geometry.vertices[0].clone());
        let state_id = "test:design:evaluation#1";
        let evaluation: crate::design::evaluation::Evaluation =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": state_id,
                "scope": "test:model:product-definition#1",
                "of": { "kind": "state", "value": { "kind": "start", "value": "test:design:container#1" } },
                "status": "current",
                "content": {
                    "base": { "kind": "empty" },
                    "delta": delta
                }
            }))
            .expect("evaluation");
        ir.design.evaluations.push(evaluation);
        let mut kept = CadIr::empty();
        let prim_ids: FastSet<&str> = [face_id.as_str()].into_iter().collect();
        let pmi: crate::pmi::PmiAnnotation =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": "test:model:pmi#1",
                "targets": [
                    { "entity": { "kind": "face", "face": face_id } },
                    { "entity": { "kind": "edge", "edge": edge_id } },
                    { "entity": { "kind": "vertex", "vertex": vertex_id } }
                ],
                "definition": { "kind": "note", "text": state_id },
                "native_options": {},
                "source_settings": {}
            }))
            .expect("pmi");
        kept.model.pmi.push(pmi);
        let (has_states, fast_states, fast_missing) =
            ReleasedRecords::partition_absent_ids(&ir, &kept, |id| prim_ids.contains(id));
        let all_states = state_record_ids(&ir);
        assert_eq!(has_states, !all_states.is_empty());
        assert!(fast_states.contains(state_id));
        assert!(!fast_states.contains(face_id.as_str()));
        assert!(fast_missing.contains(edge_id.as_str()));
        assert!(!fast_missing.contains(face_id.as_str()));
        let held = record_ids(&kept);
        let full_states: BTreeSet<String> = all_states
            .into_iter()
            .filter(|id| !(held.contains(id) || prim_ids.contains(id.as_str())))
            .chain(ir.design.evaluations.iter().map(|s| s.id.to_string()))
            .collect();
        let full_missing: BTreeSet<String> = record_ids(&ir)
            .into_iter()
            .filter(|id| {
                !(held.contains(id) || prim_ids.contains(id.as_str()) || full_states.contains(id))
            })
            .collect();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("ctx");
        let mut kept_fast = kept.clone();
        let mut kept_full = kept;
        let fast_rel_s = release_records(&ctx, &mut kept_fast, fast_states).expect("fast states");
        let full_rel_s = release_records(&ctx, &mut kept_full, full_states).expect("full states");
        assert_eq!(fast_rel_s.dropped, full_rel_s.dropped);
        assert_eq!(fast_rel_s.marked, full_rel_s.marked);
        let fast_rel_m =
            release_records(&ctx, &mut kept_fast, fast_missing.clone()).expect("fast missing");
        let full_rel_m =
            release_records(&ctx, &mut kept_full, full_missing.clone()).expect("full missing");
        assert_eq!(
            fast_rel_m
                .dropped
                .difference(&fast_missing)
                .collect::<BTreeSet<_>>(),
            full_rel_m
                .dropped
                .difference(&full_missing)
                .collect::<BTreeSet<_>>()
        );
        assert_eq!(fast_rel_m.marked, full_rel_m.marked);
        assert_eq!(kept_fast, kept_full);
    }

    #[test]
    fn string_collector_handles_wide_integers() {
        let mut collector = StringCollector::new();
        collector.visit(&(i128::MIN, u128::MAX, "after_wide_int"));
        assert!(collector.strings.contains("after_wide_int"));
    }
}

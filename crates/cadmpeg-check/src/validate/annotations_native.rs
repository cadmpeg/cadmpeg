// SPDX-License-Identifier: Apache-2.0
//! Validation of borrowed annotations and native product links.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::error::readable;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationKey, AnnotationTarget, ExactnessNote};
use cadmpeg_ir::document::native_view::{NativeEntity, NativeView};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::index::identities::{BorrowedIdentities, IdentitySet};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

enum Candidate<'ir> {
    Native(NativeEntity<'ir>),
    Model(Vec<bool>),
}

struct Requested<'a, 'ir> {
    note: &'a ExactnessNote,
    candidate: Option<Candidate<'ir>>,
}

impl Requested<'_, '_> {
    fn include_matches(&mut self, incoming: Vec<bool>) {
        if let Some(Candidate::Model(matches)) = &mut self.candidate {
            for (found, matched) in matches.iter_mut().zip(incoming) {
                *found = *found || matched;
            }
        } else {
            self.candidate = Some(Candidate::Model(incoming));
        }
    }
}

fn match_or_project(
    ctx: &DecodeContext<'_>,
    entity: &(impl serde::Serialize + ?Sized),
    note: &ExactnessNote,
    operation: &'static str,
) -> Result<Option<Vec<bool>>, CodecError> {
    if let Some(matches) = match_entity_paths(ctx, entity, note, operation) {
        return Ok(Some(matches));
    }
    let Some(value) = readable(cadmpeg_ir::schema::structural::project(
        ctx, entity, operation,
    ))?
    else {
        return Ok(None);
    };
    Ok(Some(
        note.fields()
            .keys()
            .map(|path| field_path_resolves(&value, path.as_str()))
            .collect(),
    ))
}

macro_rules! define_entity_projection {
    ($( $field:ident: $element:ty, $class:ident, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; )*) => {
        fn entity_projection<'ir>(
            ctx: &DecodeContext<'_>,
            ir: &'ir CadIr,
            wanted: &mut BorrowedIdentities<'ir, Requested<'_, 'ir>>,
        ) -> Result<(), CodecError> {
            const CHUNK: usize = 2048;
            let mut jobs: Vec<(usize, usize)> = Vec::new();
            let mut next_arena = 0_usize;
            $(
                next_arena += 1;
                let arena_id = next_arena;
                let len = ir.$home.$field.len();
                let mut offset = 0_usize;
                while offset < len {
                    jobs.push((arena_id, offset));
                    offset = offset.checked_add(CHUNK).unwrap_or(len);
                }
            )*
            if jobs.is_empty() {
                return Ok(());
            }
            let workers = cadmpeg_core::parallelism();
            let projected = ctx.try_map_ordered_with(
                Schedule::at_once(workers).when(jobs.len() >= 2),
                &jobs,
                |fork_ctx, &(arena_id, offset)| {
                    let mut out: Vec<(&'ir str, Vec<bool>)> = Vec::new();
                    let mut cursor = 0_usize;
                    $(
                        cursor += 1;
                        if arena_id == cursor {
                            let arena = &ir.$home.$field;
                            let end = offset
                                .checked_add(CHUNK)
                                .map_or(arena.len(), |end| end.min(arena.len()));
                            for entity in &arena[offset..end] {
                                let id = cadmpeg_ir::schema::ArenaRecord::record_identity(entity);
                                if let Some(request) = wanted.get(id) {
                                    if let Some(matches) = match_or_project(
                                        fork_ctx,
                                        entity,
                                        request.note,
                                        "annotated entity projection",
                                    )? {
                                        out.push((id, matches));
                                    }
                                }
                            }
                            return Ok::<_, CodecError>(out);
                        }
                    )*
                    Ok::<_, CodecError>(out)
                },
            )?;
            for batch in projected {
                for (id, matches) in batch {
                    if let Some(request) = wanted.get_mut(id) {
                        request.include_matches(matches);
                    }
                }
            }
            Ok(())
        }
    };
}
cadmpeg_ir::document::classified_arena_registry!(define_entity_projection);

type DeltaMatch<'ir> = (&'ir str, Option<Vec<bool>>);
type DeltaScan<'ir> = (Vec<&'ir str>, Vec<DeltaMatch<'ir>>);

fn collect_delta_ids_and_matches<'ir>(
    ctx: &DecodeContext<'_>,
    qualifier: &'ir str,
    records: &'ir cadmpeg_ir::brep::Topology,
    requested_ids: &HashSet<(&str, &str), FastBuildHasher>,
    wanted: &HashMap<(&str, &str), &ExactnessNote, FastBuildHasher>,
) -> Result<DeltaScan<'ir>, CodecError> {
    let mut found_ids = Vec::new();
    let mut resolved = Vec::new();
    macro_rules! scan {
        ($($field:ident),* $(,)?) => {
            $(for record in &records.$field {
                let id = cadmpeg_ir::schema::ArenaRecord::record_identity(record);
                if requested_ids.contains(&(qualifier, id)) {
                    found_ids.push(id);
                }
                if let Some(&note) = wanted.get(&(qualifier, id)) {
                    let matches = match_or_project(
                        ctx,
                        record,
                        note,
                        "annotated delta record projection",
                    )?;
                    resolved.push((id, matches));
                }
            })*
        };
    }
    scan!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves,
    );
    Ok((found_ids, resolved))
}

struct Unindexed<'ir> {
    ir: &'ir CadIr,
    records: std::cell::OnceCell<HashSet<&'ir str, FastBuildHasher>>,
    ids: HashMap<&'ir str, HashSet<&'ir str, FastBuildHasher>, FastBuildHasher>,
    resolved: HashMap<(&'ir str, &'ir str), Option<Vec<bool>>, FastBuildHasher>,
}

impl<'ir> Unindexed<'ir> {
    fn of(
        ctx: &DecodeContext<'_>,
        ir: &'ir CadIr,
        annotations: &cadmpeg_ir::Annotations,
    ) -> Result<Self, CodecError> {
        let mut unindexed = Self {
            ir,
            records: std::cell::OnceCell::new(),
            ids: HashMap::default(),
            resolved: HashMap::default(),
        };
        let mut requested_qualifiers: HashSet<&str, FastBuildHasher> = HashSet::default();
        let mut requested_ids: HashSet<(&str, &str), FastBuildHasher> = HashSet::default();
        for key in annotations
            .provenance
            .keys()
            .chain(annotations.exactness().keys())
        {
            if let AnnotationTarget::Delta { qualifier, record } = key.target() {
                requested_qualifiers.insert(qualifier);
                requested_ids.insert((qualifier, record));
            }
        }
        if requested_qualifiers.is_empty() {
            return Ok(unindexed);
        }
        let wanted = annotations
            .exactness()
            .iter()
            .filter_map(|(key, note)| match key.target() {
                AnnotationTarget::Delta { qualifier, record } if !note.fields().is_empty() => {
                    Some(((qualifier, record), note))
                }
                _ => None,
            })
            .collect::<HashMap<_, _, FastBuildHasher>>();
        let delta_list: Vec<(&'ir str, &'ir cadmpeg_ir::brep::Topology)> =
            cadmpeg_ir::annotations::deltas(ir)
                .filter(|&(qualifier, _)| requested_qualifiers.contains(qualifier))
                .collect();
        if delta_list.is_empty() {
            return Ok(unindexed);
        }
        let outputs = ctx.try_map_ordered_with(
            Schedule::at_once(cadmpeg_core::parallelism()).when(delta_list.len() >= 4),
            &delta_list,
            |fork_ctx, &(qualifier, records)| {
                collect_delta_ids_and_matches(fork_ctx, qualifier, records, &requested_ids, &wanted)
            },
        )?;
        for (&(qualifier, _), (found_ids, entries)) in delta_list.iter().zip(outputs) {
            if !found_ids.is_empty() {
                unindexed
                    .ids
                    .entry(qualifier)
                    .or_default()
                    .extend(found_ids);
            }
            for (record, matches) in entries {
                unindexed
                    .resolved
                    .entry((qualifier, record))
                    .or_insert(matches);
            }
        }
        Ok(unindexed)
    }

    fn resolves(&self, key: &AnnotationKey, all_ids: &dyn IdentitySet) -> bool {
        match key.target() {
            AnnotationTarget::Entity(id) => {
                all_ids.contains(id)
                    || self
                        .records
                        .get_or_init(|| {
                            cadmpeg_ir::annotations::design_and_process_records_set(self.ir)
                        })
                        .contains(id)
            }
            AnnotationTarget::Delta { qualifier, record } => self
                .ids
                .get(qualifier)
                .is_some_and(|records| records.contains(record)),
        }
    }
}

pub(super) fn check_annotations(
    ctx: &DecodeContext<'_>,
    view: NativeView<'_>,
    annotations: &cadmpeg_ir::Annotations,
    all_ids: &dyn IdentitySet,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let mut has_wanted = false;
    let mut wanted = BorrowedIdentities::build(|add| {
        for (key, note) in annotations.exactness() {
            if let (AnnotationTarget::Entity(id), false) = (key.target(), note.fields().is_empty())
            {
                has_wanted = true;
                add(
                    id,
                    Requested {
                        note,
                        candidate: None,
                    },
                );
            }
        }
    });
    if has_wanted {
        view.for_each(|_, _, records| {
            for record in records.records() {
                if let Some(request) = wanted.get_mut(record.id()) {
                    request.candidate.get_or_insert(Candidate::Native(record));
                }
            }
        });
        entity_projection(ctx, view.ir, &mut wanted)?;
    }
    let mut unindexed = Unindexed::of(ctx, view.ir, annotations)?;
    for key in annotations.provenance.keys() {
        if !unindexed.resolves(key, all_ids) {
            super::record_finding(
                findings,
                Check::Annotations,
                Severity::Error,
                Some(key.as_str()),
                cadmpeg_ir::rule!(
                    "annotations_native.provenance-key-does-not-resolve-entity",
                    "provenance key does not resolve to an entity"
                ),
            );
        }
    }
    for (key, note) in annotations.exactness() {
        let id = key.as_str();
        if !unindexed.resolves(key, all_ids) {
            super::record_finding(
                findings,
                Check::Annotations,
                Severity::Error,
                Some(id),
                cadmpeg_ir::rule!(
                    "annotations_native.exactness-key-does-not-resolve-entity",
                    "exactness key does not resolve to an entity"
                ),
            );
            continue;
        }
        if note.fields().is_empty() {
            continue;
        }
        let candidate = match key.target() {
            AnnotationTarget::Entity(id) => wanted
                .get_mut(id)
                .and_then(|request| request.candidate.take()),
            AnnotationTarget::Delta { qualifier, record } => unindexed
                .resolved
                .remove(&(qualifier, record))
                .flatten()
                .map(Candidate::Model),
        };
        let Some(candidate) = candidate else {
            super::record_finding(
                findings,
                Check::Annotations,
                Severity::Warning,
                Some(id),
                cadmpeg_ir::rule!(
                    "annotations_native.entity-could-not-serialized-validate-exactness",
                    "entity could not be serialized to validate its exactness field paths"
                ),
            );
            continue;
        };
        let paths = note.fields().keys();
        let matches = match candidate {
            Candidate::Model(matches) => matches,
            Candidate::Native(entity) => match entity {
                NativeEntity::Product(product) if note.fields().len() <= 4 => {
                    let mut top_cache: HashMap<&str, Option<serde_json::Value>, FastBuildHasher> =
                        HashMap::default();
                    let cache_top = note.fields().len() > 1;
                    let mut results = Vec::with_capacity(note.fields().len());
                    let mut full_fields: Option<serde_json::Map<String, serde_json::Value>> = None;
                    for path in paths {
                        let path = path.as_str();
                        let resolved = match path.split_once('.') {
                            None => {
                                if path == "id" {
                                    true
                                } else if let Some(fields) = full_fields.as_ref() {
                                    fields.contains_key(path)
                                } else {
                                    let hit = if cache_top {
                                        top_cache
                                            .entry(path)
                                            .or_insert_with(|| product.field(path))
                                            .as_ref()
                                            .is_some()
                                    } else {
                                        product.field(path).is_some()
                                    };
                                    if hit {
                                        true
                                    } else {
                                        let fields = product.fields()?;
                                        let found = fields.contains_key(path);
                                        full_fields = Some(fields);
                                        found
                                    }
                                }
                            }
                            Some((head, rest)) => {
                                if head == "id" {
                                    false
                                } else if let Some(fields) = full_fields.as_ref() {
                                    fields
                                        .get(head)
                                        .is_some_and(|v| field_path_resolves(v, rest))
                                } else if cache_top {
                                    let val = top_cache
                                        .entry(head)
                                        .or_insert_with(|| product.field(head));
                                    if let Some(v) = val.as_ref() {
                                        field_path_resolves(v, rest)
                                    } else {
                                        let fields = product.fields()?;
                                        let found = fields
                                            .get(head)
                                            .is_some_and(|v| field_path_resolves(v, rest));
                                        full_fields = Some(fields);
                                        found
                                    }
                                } else if let Some(v) = product.field(head) {
                                    field_path_resolves(&v, rest)
                                } else {
                                    let fields = product.fields()?;
                                    let found = fields
                                        .get(head)
                                        .is_some_and(|v| field_path_resolves(v, rest));
                                    full_fields = Some(fields);
                                    found
                                }
                            }
                        };
                        results.push(resolved);
                    }
                    results
                }
                NativeEntity::Product(product) => {
                    let mut fields = product.fields()?;
                    fields.insert("id".to_owned(), id.into());
                    let record = serde_json::Value::Object(fields);
                    paths
                        .map(|path| field_path_resolves(&record, path.as_str()))
                        .collect()
                }
                NativeEntity::Source(source) => {
                    let links = source.links();
                    let links_val = (!links.is_empty()).then(|| {
                        serde_json::Value::Array(
                            links
                                .iter()
                                .cloned()
                                .map(serde_json::Value::String)
                                .collect(),
                        )
                    });
                    paths
                        .map(|path| match path.as_str().split_once('.') {
                            None => {
                                path.as_str() == "id"
                                    || (path.as_str() == "links" && links_val.is_some())
                            }
                            Some((head, rest)) => {
                                head == "links"
                                    && links_val
                                        .as_ref()
                                        .is_some_and(|v| field_path_resolves(v, rest))
                            }
                        })
                        .collect()
                }
            },
        };
        for (path, resolves) in note.fields().keys().zip(matches) {
            if !resolves {
                super::record_finding(
                    findings,
                    Check::Annotations,
                    Severity::Warning,
                    Some(id),
                    cadmpeg_ir::rule!(
                        "annotations_native.exactness-field-path-does-not-resolve",
                        "exactness field path `{path}` does not resolve"
                    ),
                );
            }
        }
    }
    Ok(())
}

fn field_path_resolves(mut value: &serde_json::Value, path: &str) -> bool {
    for component in path.split('.') {
        let next = match value {
            serde_json::Value::Object(object) => object.get(component),
            serde_json::Value::Array(array) => component
                .parse::<usize>()
                .ok()
                .and_then(|index| array.get(index)),
            _ => None,
        };
        let Some(next) = next else {
            return false;
        };
        value = next;
    }
    true
}

#[derive(Debug)]
struct MatchFallback;

impl std::fmt::Display for MatchFallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("fallback")
    }
}

impl std::error::Error for MatchFallback {}

impl serde::ser::Error for MatchFallback {
    fn custom<T: std::fmt::Display>(_msg: T) -> Self {
        Self
    }
}

enum PathSeg {
    Static(&'static str),
    Buf(usize),
    Index(usize),
}

struct PathMatcher<'a> {
    paths: Vec<Vec<&'a str>>,
    found: Vec<bool>,
    stack: Vec<PathSeg>,
    buf_keys: Vec<String>,
    next_map_slot: usize,
    depth: usize,
    depth_limit: usize,
}

impl<'a> PathMatcher<'a> {
    fn new(note: &'a ExactnessNote, depth_limit: usize) -> Self {
        let paths: Vec<Vec<&'a str>> = note
            .fields()
            .keys()
            .map(|p| p.as_str().split('.').collect())
            .collect();
        let found = vec![false; paths.len()];
        Self {
            paths,
            found,
            stack: Vec::new(),
            buf_keys: Vec::new(),
            next_map_slot: 0,
            depth: 0,
            depth_limit,
        }
    }

    #[inline]
    fn mark_current(&mut self) {
        let depth = self.stack.len();
        if depth == 0 {
            return;
        }
        for (matched, segs) in self.found.iter_mut().zip(&self.paths) {
            if *matched || segs.len() != depth {
                continue;
            }
            let ok = segs.iter().zip(&self.stack).all(|(&want, seg)| match seg {
                PathSeg::Static(k) => *k == want,
                PathSeg::Buf(slot) => self.buf_keys[*slot].as_str() == want,
                PathSeg::Index(i) => want.parse::<usize>().ok() == Some(*i),
            });
            if ok {
                *matched = true;
            }
        }
    }

    #[inline]
    fn enter_levels(&mut self, levels: usize) -> Result<(), MatchFallback> {
        let next = self.depth.checked_add(levels).ok_or(MatchFallback)?;
        if next > self.depth_limit {
            return Err(MatchFallback);
        }
        self.depth = next;
        Ok(())
    }

    #[inline]
    fn exit_levels(&mut self, levels: usize) {
        self.depth -= levels;
    }

    #[inline]
    fn enter_compound(&mut self) -> Result<(), MatchFallback> {
        self.enter_levels(1)?;
        self.mark_current();
        Ok(())
    }

    #[inline]
    fn exit_compound(&mut self) {
        self.exit_levels(1);
    }

    #[inline]
    fn mark_leaf(&mut self) -> Result<(), MatchFallback> {
        let next = self.depth.checked_add(1).ok_or(MatchFallback)?;
        if next > self.depth_limit {
            return Err(MatchFallback);
        }
        self.mark_current();
        Ok(())
    }

    fn alloc_map_slot(&mut self) -> usize {
        let slot = self.next_map_slot;
        self.next_map_slot += 1;
        if slot == self.buf_keys.len() {
            self.buf_keys.push(String::new());
        }
        slot
    }

    fn free_map_slot(&mut self) {
        self.next_map_slot -= 1;
    }
}

struct KeyCapture<'b>(&'b mut String);

impl serde::Serializer for KeyCapture<'_> {
    type Ok = ();
    type Error = MatchFallback;
    type SerializeSeq = serde::ser::Impossible<(), MatchFallback>;
    type SerializeTuple = serde::ser::Impossible<(), MatchFallback>;
    type SerializeTupleStruct = serde::ser::Impossible<(), MatchFallback>;
    type SerializeTupleVariant = serde::ser::Impossible<(), MatchFallback>;
    type SerializeMap = serde::ser::Impossible<(), MatchFallback>;
    type SerializeStruct = serde::ser::Impossible<(), MatchFallback>;
    type SerializeStructVariant = serde::ser::Impossible<(), MatchFallback>;

    fn serialize_str(self, v: &str) -> Result<(), MatchFallback> {
        self.0.clear();
        self.0.push_str(v);
        Ok(())
    }
    fn serialize_newtype_struct<T: ?Sized + serde::Serialize>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), MatchFallback> {
        value.serialize(self)
    }
    fn serialize_bool(self, _: bool) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_i8(self, _: i8) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_i16(self, _: i16) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_i32(self, _: i32) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_i64(self, _: i64) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_u8(self, _: u8) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_u16(self, _: u16) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_u32(self, _: u32) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_u64(self, _: u64) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_f32(self, _: f32) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_f64(self, _: f64) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_char(self, _: char) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_none(self) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_some<T: ?Sized + serde::Serialize>(self, _: &T) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_unit(self) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<(), MatchFallback> {
        self.serialize_str(variant)
    }
    fn serialize_newtype_variant<T: ?Sized + serde::Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStruct, MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, MatchFallback> {
        Err(MatchFallback)
    }
}

struct SeqSer<'m, 'a> {
    m: &'m mut PathMatcher<'a>,
    idx: usize,
    pop_variant: bool,
}

impl serde::ser::SerializeSeq for SeqSer<'_, '_> {
    type Ok = ();
    type Error = MatchFallback;
    fn serialize_element<T: ?Sized + serde::Serialize>(
        &mut self,
        value: &T,
    ) -> Result<(), MatchFallback> {
        let i = self.idx;
        self.idx += 1;
        self.m.stack.push(PathSeg::Index(i));
        let res = value.serialize(&mut *self.m);
        self.m.stack.pop();
        res
    }
    fn end(self) -> Result<(), MatchFallback> {
        if self.pop_variant {
            self.m.stack.pop();
            self.m.exit_levels(2);
        } else {
            self.m.exit_compound();
        }
        Ok(())
    }
}

impl serde::ser::SerializeTuple for SeqSer<'_, '_> {
    type Ok = ();
    type Error = MatchFallback;
    fn serialize_element<T: ?Sized + serde::Serialize>(
        &mut self,
        value: &T,
    ) -> Result<(), MatchFallback> {
        serde::ser::SerializeSeq::serialize_element(self, value)
    }
    fn end(self) -> Result<(), MatchFallback> {
        serde::ser::SerializeSeq::end(self)
    }
}

impl serde::ser::SerializeTupleStruct for SeqSer<'_, '_> {
    type Ok = ();
    type Error = MatchFallback;
    fn serialize_field<T: ?Sized + serde::Serialize>(
        &mut self,
        value: &T,
    ) -> Result<(), MatchFallback> {
        serde::ser::SerializeSeq::serialize_element(self, value)
    }
    fn end(self) -> Result<(), MatchFallback> {
        serde::ser::SerializeSeq::end(self)
    }
}

impl serde::ser::SerializeTupleVariant for SeqSer<'_, '_> {
    type Ok = ();
    type Error = MatchFallback;
    fn serialize_field<T: ?Sized + serde::Serialize>(
        &mut self,
        value: &T,
    ) -> Result<(), MatchFallback> {
        serde::ser::SerializeSeq::serialize_element(self, value)
    }
    fn end(self) -> Result<(), MatchFallback> {
        serde::ser::SerializeSeq::end(self)
    }
}

struct StructSer<'m, 'a> {
    m: &'m mut PathMatcher<'a>,
    pop_variant: bool,
}

impl serde::ser::SerializeStruct for StructSer<'_, '_> {
    type Ok = ();
    type Error = MatchFallback;
    fn serialize_field<T: ?Sized + serde::Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), MatchFallback> {
        self.m.stack.push(PathSeg::Static(key));
        let res = value.serialize(&mut *self.m);
        self.m.stack.pop();
        res
    }
    fn end(self) -> Result<(), MatchFallback> {
        if self.pop_variant {
            self.m.stack.pop();
            self.m.exit_levels(2);
        } else {
            self.m.exit_compound();
        }
        Ok(())
    }
}

impl serde::ser::SerializeStructVariant for StructSer<'_, '_> {
    type Ok = ();
    type Error = MatchFallback;
    fn serialize_field<T: ?Sized + serde::Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), MatchFallback> {
        serde::ser::SerializeStruct::serialize_field(self, key, value)
    }
    fn end(self) -> Result<(), MatchFallback> {
        serde::ser::SerializeStruct::end(self)
    }
}

struct MapSer<'m, 'a> {
    m: &'m mut PathMatcher<'a>,
    slot: usize,
}

impl serde::ser::SerializeMap for MapSer<'_, '_> {
    type Ok = ();
    type Error = MatchFallback;
    fn serialize_key<T: ?Sized + serde::Serialize>(
        &mut self,
        key: &T,
    ) -> Result<(), MatchFallback> {
        key.serialize(KeyCapture(&mut self.m.buf_keys[self.slot]))
    }
    fn serialize_value<T: ?Sized + serde::Serialize>(
        &mut self,
        value: &T,
    ) -> Result<(), MatchFallback> {
        self.m.stack.push(PathSeg::Buf(self.slot));
        let res = value.serialize(&mut *self.m);
        self.m.stack.pop();
        res
    }
    fn end(self) -> Result<(), MatchFallback> {
        self.m.free_map_slot();
        self.m.exit_compound();
        Ok(())
    }
}

impl<'m, 'a> serde::Serializer for &'m mut PathMatcher<'a> {
    type Ok = ();
    type Error = MatchFallback;
    type SerializeSeq = SeqSer<'m, 'a>;
    type SerializeTuple = SeqSer<'m, 'a>;
    type SerializeTupleStruct = SeqSer<'m, 'a>;
    type SerializeTupleVariant = SeqSer<'m, 'a>;
    type SerializeMap = MapSer<'m, 'a>;
    type SerializeStruct = StructSer<'m, 'a>;
    type SerializeStructVariant = StructSer<'m, 'a>;

    fn is_human_readable(&self) -> bool {
        true
    }
    fn serialize_bool(self, _: bool) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_i8(self, _: i8) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_i16(self, _: i16) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_i32(self, _: i32) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_i64(self, _: i64) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_i128(self, _: i128) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_u8(self, _: u8) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_u16(self, _: u16) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_u32(self, _: u32) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_u64(self, _: u64) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_u128(self, _: u128) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_f32(self, v: f32) -> Result<(), MatchFallback> {
        if !v.is_finite() {
            return Err(MatchFallback);
        }
        self.mark_leaf()
    }
    fn serialize_f64(self, v: f64) -> Result<(), MatchFallback> {
        if !v.is_finite() {
            return Err(MatchFallback);
        }
        self.mark_leaf()
    }
    fn serialize_char(self, _: char) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_str(self, _: &str) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<(), MatchFallback> {
        Err(MatchFallback)
    }
    fn serialize_none(self) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_some<T: ?Sized + serde::Serialize>(self, value: &T) -> Result<(), MatchFallback> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
    ) -> Result<(), MatchFallback> {
        self.mark_leaf()
    }
    fn serialize_newtype_struct<T: ?Sized + serde::Serialize>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<(), MatchFallback> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + serde::Serialize>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), MatchFallback> {
        self.enter_compound()?;
        self.stack.push(PathSeg::Static(variant));
        let res = value.serialize(&mut *self);
        self.stack.pop();
        self.exit_compound();
        res
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<SeqSer<'m, 'a>, MatchFallback> {
        self.enter_compound()?;
        Ok(SeqSer {
            m: self,
            idx: 0,
            pop_variant: false,
        })
    }
    fn serialize_tuple(self, _: usize) -> Result<SeqSer<'m, 'a>, MatchFallback> {
        self.enter_compound()?;
        Ok(SeqSer {
            m: self,
            idx: 0,
            pop_variant: false,
        })
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<SeqSer<'m, 'a>, MatchFallback> {
        self.enter_compound()?;
        Ok(SeqSer {
            m: self,
            idx: 0,
            pop_variant: false,
        })
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<SeqSer<'m, 'a>, MatchFallback> {
        self.enter_levels(2)?;
        self.mark_current();
        self.stack.push(PathSeg::Static(variant));
        self.mark_current();
        Ok(SeqSer {
            m: self,
            idx: 0,
            pop_variant: true,
        })
    }
    fn serialize_map(self, _: Option<usize>) -> Result<MapSer<'m, 'a>, MatchFallback> {
        self.enter_compound()?;
        let slot = self.alloc_map_slot();
        Ok(MapSer { m: self, slot })
    }
    fn serialize_struct(
        self,
        name: &'static str,
        _: usize,
    ) -> Result<StructSer<'m, 'a>, MatchFallback> {
        if name == "$serde_json::private::RawValue" {
            return Err(MatchFallback);
        }
        self.enter_compound()?;
        Ok(StructSer {
            m: self,
            pop_variant: false,
        })
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<StructSer<'m, 'a>, MatchFallback> {
        self.enter_levels(2)?;
        self.mark_current();
        self.stack.push(PathSeg::Static(variant));
        self.mark_current();
        Ok(StructSer {
            m: self,
            pop_variant: true,
        })
    }
}

fn match_entity_paths(
    ctx: &DecodeContext<'_>,
    entity: &(impl serde::Serialize + ?Sized),
    note: &ExactnessNote,
    operation: &'static str,
) -> Option<Vec<bool>> {
    if ctx.resource_refusal().is_some() {
        return None;
    }
    let inner_headroom = ctx.nesting_headroom().checked_sub(1)?;
    if inner_headroom == 0 {
        return None;
    }
    let depth_limit = if inner_headroom > 32 {
        32
    } else {
        usize::try_from(inner_headroom).ok()?
    };
    let _root_guard = ctx.enter_nested(operation).ok()?;
    let mut matcher = PathMatcher::new(note, depth_limit);
    entity.serialize(&mut matcher).ok()?;
    Some(matcher.found)
}

pub(super) fn check_native_links(
    view: NativeView<'_>,
    all_ids: &cadmpeg_ir::index::ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) {
    view.for_each(|_, arena, records| {
        for entity in records.records() {
            let NativeEntity::Product(record) = entity else {
                for target in entity.links() {
                    if !all_ids.contains(&target, cadmpeg_ir::index::StandardIndex) {
                        super::record_finding(
                            findings,
                            Check::NativeLinks,
                            Severity::Error,
                            Some(entity.id()),
                            cadmpeg_ir::rule!(
                                "annotations_native.native-record-link-does-not-resolve",
                                "native-record link `{target}` does not resolve"
                            ),
                        );
                    }
                }
                continue;
            };

            let Some(value) = record.field("links") else {
                continue;
            };

            if arena != "unknowns"
                && !value
                    .as_array()
                    .is_some_and(|links| links.iter().all(serde_json::Value::is_string))
            {
                continue;
            }
            let serde_json::Value::Array(links) = value else {
                super::record_finding(
                    findings,
                    Check::NativeLinks,
                    Severity::Error,
                    Some(record.id()),
                    cadmpeg_ir::rule!(
                        "annotations_native.native-record-links-must-array-identities",
                        "{}",
                        "native-record links must be an array of identities"
                    ),
                );
                continue;
            };
            for (index, link) in links.iter().enumerate() {
                let Some(target) = link.as_str() else {
                    super::record_finding(
                        findings,
                        Check::NativeLinks,
                        Severity::Error,
                        Some(record.id()),
                        cadmpeg_ir::rule!(
                            "annotations_native.native-record-link-must-identity-string",
                            "native-record link {index} must be an identity string"
                        ),
                    );
                    continue;
                };
                check_native_record_link(all_ids, arena, record.id(), target, findings);
            }
        }
    });
}

/// A native record's link resolves, and to a native record: native records
/// carry no reference into the neutral model (§2.1 Linkage, part 10). A
/// given-up part's `unknowns` stub links its innermost containing record,
/// which may be neutral (§3.3).
fn check_native_record_link(
    all_ids: &cadmpeg_ir::index::ModelIndex<'_>,
    arena: &str,
    record: &str,
    target: &str,
    findings: &mut Vec<Finding>,
) {
    if !all_ids.contains(target, cadmpeg_ir::index::StandardIndex) {
        super::record_finding(
            findings,
            Check::NativeLinks,
            Severity::Error,
            Some(record),
            cadmpeg_ir::rule!(
                "annotations_native.native-record-link-does-not-resolve",
                "native-record link `{target}` does not resolve"
            ),
        );
    } else if arena != "unknowns" && !all_ids.native_record_owns(target) {
        super::record_finding(
            findings,
            Check::NativeLinks,
            Severity::Error,
            Some(record),
            cadmpeg_ir::rule!(
                "annotations_native.native-record-link-names-neutral-record",
                "native-record link `{target}` names a neutral record; a native record references no record of the neutral model"
            ),
        );
    }
}

#[cfg(test)]
mod tests;

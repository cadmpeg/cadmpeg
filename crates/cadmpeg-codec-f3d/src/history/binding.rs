// SPDX-License-Identifier: Apache-2.0
//! Bind historical snapshots by replacing the dependency closure of each delta.

use super::topology_rows::{historical_topology, historical_topology_with_tags};
use super::HistoricalRecordArchive;
use crate::clock::Instant;
use crate::history_records::CachedRecordArchive;
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology, AsmHistoricalTransition};
use cadmpeg_asm::brep::attributes::{attribute_next, attribute_owner};
use cadmpeg_asm::history::DeltaStateView;
#[cfg(test)]
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::decode::{work_units, WorkBudget};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::ControlFlow;
use std::time::Duration;

/// Fast non-cryptographic hasher for internal bounded slot-index tables.
#[derive(Default)]
pub(crate) struct SlotHasher(u64);

impl SlotHasher {
    #[inline]
    fn mix(&mut self, value: u64) {
        let mixed = self.0.rotate_left(5) ^ value;
        // wrapping-exception: 64-bit multiplicative hash mixing operates modulo 2^64
        self.0 = mixed.wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for SlotHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.mix(u64::from(byte));
        }
    }

    #[inline]
    fn write_i64(&mut self, value: i64) {
        self.mix(u64::from_ne_bytes(value.to_ne_bytes()));
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.mix(value);
    }
}

pub(crate) type FastBuildHasher = BuildHasherDefault<SlotHasher>;
pub(crate) type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
pub(super) type FastSet<T> = HashSet<T, FastBuildHasher>;

mod indexed;
pub(crate) mod transition_geometry;
use indexed::IndexedTopology;
use transition_geometry::SlotVersions;

/// Local work cap for historical topology binding, in history records
/// decoded, shared by the history streams of one decode. A delta that the
/// incremental path cannot rebind decodes every live record again, so the
/// work grows with the state count times the live record count. A stream
/// that reaches the cap keeps its bulletin boards and history records
/// without historical topology.
// resource-cap: MAX_HISTORY_BINDING_WORK = 4
pub(crate) const MAX_HISTORY_BINDING_WORK: usize = 1 << 23;

#[derive(Debug, Default)]
pub(crate) struct Statistics {
    pub(crate) steps: usize,
    pub(crate) fallbacks: BTreeMap<&'static str, usize>,
    pub(crate) decoded_records: usize,
    pub(crate) full_records: usize,
    pub(crate) elapsed: Duration,
}

#[cfg(test)]
pub(crate) fn bind(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    states: &mut [AsmDeltaState],
    bytes: &[u8],
    width: RefWidth,
    work: &WorkBudget,
) -> Result<Statistics, cadmpeg_core::CodecError> {
    let Some(archive) = super::decode_record_archive(ctx, states, bytes, width)? else {
        return Ok(Statistics::default());
    };
    let views = super::delta_state_views(states);
    let Some(active_count) = super::archived_active_record_count(states)?
        .or_else(|| super::insert_only_active_record_count(states))
        .and_then(|n| i64::try_from(n).ok())
    else {
        return Ok(Statistics::default());
    };
    let archived_ids = views
        .iter()
        .flat_map(|state| &state.records)
        .filter_map(|r| r.revision_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let subtypes = super::history_bodies::archive_subtypes(
        &archive,
        cadmpeg_asm::asm_header::parse(bytes).and_then(|h| h.metadata.save_format_version),
    );
    let cached = CachedRecordArchive {
        archive,
        active_count,
        archived_ids,
        subtypes,
    };
    let views = views
        .into_iter()
        .map(|v| DeltaStateView {
            records: Vec::new(),
            ..v
        })
        .collect::<Vec<_>>();
    bind_with_views(
        ctx,
        states,
        &views,
        bytes,
        &cached,
        work,
        cadmpeg_core::parallelism(),
    )
}

pub(super) fn bind_with_views(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    states: &mut [AsmDeltaState],
    views: &[DeltaStateView<'_>],
    bytes: &[u8],
    cached: &CachedRecordArchive,
    work: &WorkBudget,
    workers: usize,
) -> Result<Statistics, cadmpeg_core::CodecError> {
    let started = Instant::now();
    let mut stats = Statistics::default();
    let archive = &cached.archive;
    let active_count = cached.active_count;
    let archived_ids = cached.archived_ids.as_slice();
    let source_subtypes = &cached.subtypes;
    let parsed_header = cadmpeg_asm::asm_header::parse(bytes).map(|header| header.metadata);
    let saved_limit = parsed_header
        .as_ref()
        .and_then(|header| header.entity_count)
        .and_then(|count| i64::try_from(count).ok());
    // Each step can decode at most one record table and one container
    // subset. When even that upper bound fits, a serial walk needs no
    // separate planning pass to predict budget exhaustion.
    let parallel = workers > 1 && states.len() >= 16 && bytes.len() >= 4 << 20;
    let upper = states
        .len()
        .checked_mul(work_units(archive.0.len()))
        .and_then(|units| units.checked_mul(2));
    if states.len() > 1 && (parallel || upper.is_none_or(|units| units > work.remaining())) {
        let env = ParallelBindEnv {
            archive,
            active_count,
            archived_ids,
            source_subtypes,
            header: parsed_header.as_ref(),
            saved_limit,
            bytes,
            work,
            workers,
            started,
        };
        let bound = match plan_steps(views, &env) {
            // The serial walk would charge at least the planned work and
            // drop every transition once the charge is refused.
            Planned::OverBudget => {
                work.exhaust();
                Some(std::mem::take(&mut stats))
            }
            planned => try_bind_parallel(ctx, states, &env, planned),
        };
        if let Some(stats) = bound {
            return Ok(stats);
        }
    }
    let mut binder = Binder::new(archive, saved_limit, work);
    binder.source_subtypes = Some(source_subtypes);
    binder.header = parsed_header.as_ref();
    let mut newer_index: Option<usize> = None;
    let mut current = IndexedTopology::default();
    let mut newer_versions = FastMap::default();
    let mut transitions = Vec::new();
    let mut failure = None;
    let walked = cadmpeg_asm::history::try_walk_entity_versions_hashed::<FastBuildHasher>(
        views,
        active_count,
        archived_ids,
        |ordinal, versions| {
            stats.full_records += versions.len();
            let changed: Slots = if let Some(newer_index) = newer_index {
                views[newer_index]
                    .changes
                    .iter()
                    .filter_map(|change| change.new_ref().or_else(|| change.old_ref()))
                    .filter(|slot| {
                        match (
                            binder.live.table.get(slot),
                            versions
                                .get(slot)
                                .and_then(|revision| archive.get(*revision)),
                        ) {
                            (Some(current), Some(next)) => !std::ptr::eq(*current, next),
                            (None, None) => false,
                            _ => true,
                        }
                    })
                    .collect()
            } else {
                versions.keys().copied().collect()
            };
            if let Some(index) = newer_index {
                stats.steps += 1;
                let (older_rows, newer_rows) = match binder.incremental(
                    ctx,
                    &mut current,
                    &changed,
                    versions,
                    bytes,
                    &mut stats,
                ) {
                    Ok(Some(rows)) => rows,
                    Ok(None) => {
                        return ControlFlow::Break(());
                    }
                    Err(error) => {
                        failure = Some(error);
                        return ControlFlow::Break(());
                    }
                };
                let Some(mut transition) = transition_for_changes(
                    states[ordinal].state_id,
                    &older_rows,
                    versions,
                    states[index].state_id,
                    &newer_rows,
                    &newer_versions,
                    &changed,
                ) else {
                    return ControlFlow::Break(());
                };
                transition.geometry_unchanged =
                    transition_geometry::unchanged(&transition, versions, &newer_versions, archive);
                transitions.push((index, transition));
            } else {
                if binder.update(&changed, versions).is_none() {
                    return ControlFlow::Break(());
                }
                binder.rebuild_units();
                match binder.full(ctx, bytes, &mut stats) {
                    Ok(Some(topology)) => current = topology.into(),
                    Ok(None) => {
                        return ControlFlow::Break(());
                    }
                    Err(error) => {
                        failure = Some(error);
                        return ControlFlow::Break(());
                    }
                }
            }
            for slot in &changed {
                if let Some(revision) = versions.get(slot) {
                    newer_versions.insert(*slot, *revision);
                } else {
                    newer_versions.remove(slot);
                }
            }
            newer_index = Some(ordinal);
            ControlFlow::Continue(())
        },
    );
    drop(binder);
    if let Some(error) = failure {
        return Err(error);
    }
    if walked != ControlFlow::Continue(true) {
        return Ok(stats);
    }
    if let Some(ordinal) = newer_index {
        let topology = current.materialize();
        let final_versions: BTreeMap<i64, i64> = newer_versions.into_iter().collect();
        let Some(transition) = AsmHistoricalTransition::between(
            None,
            crate::history_records::AsmStateSnapshot {
                state_id: states[ordinal].state_id,
                topology: &topology,
                versions: &final_versions,
            },
        ) else {
            return Ok(stats);
        };
        transitions.push((ordinal, transition));
    }
    for (ordinal, transition) in transitions {
        states[ordinal].transition = Some(transition);
    }
    stats.elapsed = started.elapsed();
    Ok(stats)
}

fn transition_for_changes<V: SlotVersions>(
    older_state_id: i64,
    old_topology: &AsmHistoricalTopology,
    older_versions: &V,
    newer_state_id: i64,
    new_topology: &AsmHistoricalTopology,
    newer_versions: &V,
    changed: &Slots,
) -> Option<AsmHistoricalTransition> {
    let mut slots = old_topology.slots();
    slots.extend(new_topology.slots());
    slots.extend(changed);
    let project = |versions: &V| -> BTreeMap<_, _> {
        slots
            .iter()
            .filter_map(|slot| {
                versions
                    .revision_of(*slot)
                    .map(|revision| (*slot, revision))
            })
            .collect()
    };
    let old_versions = project(older_versions);
    let new_versions = project(newer_versions);
    AsmHistoricalTransition::between(
        Some(crate::history_records::AsmStateSnapshot {
            state_id: older_state_id,
            topology: old_topology,
            versions: &old_versions,
        }),
        crate::history_records::AsmStateSnapshot {
            state_id: newer_state_id,
            topology: new_topology,
            versions: &new_versions,
        },
    )
}

#[derive(Default)]
struct Subtypes {
    definitions: Vec<usize>,
    references: Vec<Option<usize>>,
}

impl Subtypes {
    fn of(record: &Record) -> Self {
        let mut out = Self::default();
        for (pos, token) in record.tokens.iter().enumerate() {
            if !matches!(token, Token::SubtypeOpen) {
                continue;
            }
            match record.tokens.get(pos + 1) {
                Some(Token::Ident(name) | Token::SubIdent(name)) if name != "ref" => {
                    out.definitions.push(pos);
                }
                Some(Token::Ident(name) | Token::SubIdent(name)) if name == "ref" => {
                    out.references.push(match record.tokens.get(pos + 2) {
                        Some(Token::Long(index)) => usize::try_from(*index).ok(),
                        _ => None,
                    });
                }
                Some(Token::Long(index)) => out.references.push(usize::try_from(*index).ok()),
                _ => {}
            }
        }
        out
    }
}

/// Compare floats by bits so signed zeros and NaN payloads stay distinct.
fn same_tokens(left: &[Token], right: &[Token]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|pair| match pair {
            (Token::Float(left), Token::Float(right)) => left.to_bits() == right.to_bits(),
            (Token::Double(left), Token::Double(right)) => left.to_bits() == right.to_bits(),
            (Token::Position(left), Token::Position(right))
            | (Token::Vector3(left), Token::Vector3(right)) => {
                left.map(f64::to_bits) == right.map(f64::to_bits)
            }
            (Token::Vector2(left), Token::Vector2(right)) => {
                left.map(f64::to_bits) == right.map(f64::to_bits)
            }
            (left, right) => left == right,
        })
}

type Slots = BTreeSet<i64>;
type FastSlots = FastSet<i64>;
type Table<'a> = FastMap<i64, &'a Record>;

fn sorted_slots(slots: &FastSlots) -> Vec<i64> {
    let mut out: Vec<i64> = slots.iter().copied().collect();
    out.sort_unstable();
    out
}

/// A face and the anchor of one of its parts: the face itself for the head
/// or an unsplit unit, a loop for a loop part.
type Part = (i64, i64);
type Parts = FastSet<Part>;

/// The dependencies of one face, split per loop when its chain is clean.
///
/// A loop part reads the face, its surface and the loop chain only to decide
/// whether the walk reaches its loop. Those slots are `context`: they enter
/// the input of a decode that keys the part, but do not make the part a
/// neighbour of the head or of its sibling loops. An unchanged `chain` keeps
/// every loop reachable, so a step can rebuild the parts it touches alone.
#[derive(PartialEq)]
struct FaceUnit {
    parts: BTreeMap<i64, FastSlots>,
    context: Slots,
    chain: Vec<i64>,
    reached_edges: FastSlots,
}

impl FaceUnit {
    fn whole(face: i64, slots: FastSlots, reached_edges: FastSlots) -> Self {
        Self {
            parts: BTreeMap::from([(face, slots)]),
            context: Slots::new(),
            chain: Vec::new(),
            reached_edges,
        }
    }

    /// Every slot of every part of `units`.
    fn slots<'a>(units: impl Iterator<Item = &'a Self>) -> FastSlots {
        units
            .flat_map(|unit| unit.parts.values().flatten().copied())
            .collect()
    }

    fn is_subset(&self, slots: &FastSlots) -> bool {
        self.parts.values().all(|own| own.is_subset(slots))
    }

    /// Both sides must be split over the same chain for untouched parts to
    /// keep their rows.
    fn same_split(&self, other: &Self) -> bool {
        !self.chain.is_empty() && self.chain == other.chain
    }
}

fn meets(left: &FastSlots, right: &FastSlots) -> bool {
    let (small, large) = if left.len() <= right.len() {
        (left, right)
    } else {
        (right, left)
    };
    small.iter().any(|slot| large.contains(slot))
}

#[derive(Default)]
struct Units {
    faces: FastMap<i64, FaceUnit>,
    reverse: FastMap<i64, Parts>,
    edge_users: FastMap<i64, FastSet<i64>>,
}

impl Units {
    fn remove(&mut self, face: i64) {
        let Some(unit) = self.faces.remove(&face) else {
            return;
        };
        for edge in &unit.reached_edges {
            if let Some(faces) = self.edge_users.get_mut(edge) {
                faces.remove(&face);
                if faces.is_empty() {
                    self.edge_users.remove(edge);
                }
            }
        }
        for (&anchor, own) in &unit.parts {
            for slot in own {
                if let Some(parts) = self.reverse.get_mut(slot) {
                    parts.remove(&(face, anchor));
                    if parts.is_empty() {
                        self.reverse.remove(slot);
                    }
                }
            }
        }
    }

    fn insert(&mut self, face: i64, unit: FaceUnit) {
        self.remove(face);
        for &edge in &unit.reached_edges {
            self.edge_users.entry(edge).or_default().insert(face);
        }
        for (&anchor, own) in &unit.parts {
            for &slot in own {
                self.reverse.entry(slot).or_default().insert((face, anchor));
            }
        }
        self.faces.insert(face, unit);
    }

    /// Gives each of the `rebuilt` faces its unit of `next`, or none where
    /// `next` has none. A face whose unit is unchanged keeps its index
    /// entries.
    fn replace(&mut self, rebuilt: &FastSlots, mut next: FastMap<i64, FaceUnit>) {
        for face in rebuilt {
            match next.remove(face) {
                Some(unit) if self.faces.get(face) == Some(&unit) => {}
                Some(unit) => self.insert(*face, unit),
                None => self.remove(*face),
            }
        }
    }

    fn own(&self, (face, anchor): &Part) -> Option<&FastSlots> {
        self.faces.get(face)?.parts.get(anchor)
    }

    fn touching(&self, slots: &FastSlots) -> Parts {
        slots
            .iter()
            .filter_map(|slot| self.reverse.get(slot))
            .flatten()
            .copied()
            .collect()
    }

    fn slots(&self, parts: &Parts) -> FastSlots {
        parts
            .iter()
            .filter_map(|part| self.own(part))
            .flatten()
            .copied()
            .collect()
    }

    fn context(&self, parts: &Parts) -> FastSlots {
        let faces: FastSlots = parts.iter().map(|&(face, _)| face).collect();
        faces
            .iter()
            .filter_map(|face| self.faces.get(face))
            .flat_map(|unit| unit.context.iter().copied())
            .collect()
    }

    fn neighbours(&self, parts: &Parts) -> Parts {
        parts
            .iter()
            .filter_map(|part| self.own(part))
            .flatten()
            .filter_map(|slot| self.reverse.get(slot))
            .flatten()
            .copied()
            .collect()
    }

    /// Another face's walk that reaches a split face's loop competes for it,
    /// and reaching such a loop records its owner face.
    fn tangled(&self, parts: &Parts) -> bool {
        let faces: FastSlots = parts.iter().map(|&(face, _)| face).collect();
        faces.iter().any(|face| {
            self.faces
                .get(face)
                .is_some_and(|unit| !unit.chain.is_empty())
                && self
                    .reverse
                    .get(face)
                    .is_some_and(|users| users.iter().any(|&(user, _)| user != *face))
        })
    }
}

/// Live indexes contain borrowed archive records. Only changed slots update them.
struct Live<'a> {
    table: Table<'a>,
    kinds: FastMap<&'a str, FastSet<i64>>,
    attributes: FastMap<i64, FastSet<i64>>,
    incoming: FastMap<i64, FastSet<i64>>,
    /// The owners in `incoming` that a partial decode of the target can
    /// depend on, per target. See [`Binder::global_dependency`].
    readers: FastMap<i64, Readers>,
    subtype_references: FastMap<i64, Vec<Option<usize>>>,
}

/// The owners of one slot that read it in a way that a partial decode of
/// the slot can miss.
#[derive(Default)]
struct Readers {
    /// Edges whose field 3, 5 or 8 refers to the slot.
    edges: Vec<i64>,
    /// Vertices with a reference to the slot.
    vertices: Vec<i64>,
    /// Records whose field 0 refers to the slot.
    first_field: Vec<i64>,
}

/// Which list of [`Readers`] holds an owner.
#[derive(Clone, Copy)]
enum Reader {
    Edge,
    Vertex,
    FirstField,
}

impl Readers {
    fn list(&mut self, reader: Reader) -> &mut Vec<i64> {
        match reader {
            Reader::Edge => &mut self.edges,
            Reader::Vertex => &mut self.vertices,
            Reader::FirstField => &mut self.first_field,
        }
    }

    fn is_empty(&self) -> bool {
        self.edges.is_empty() && self.vertices.is_empty() && self.first_field.is_empty()
    }
}

/// The slots that `record` reads as an owner of [`Readers`].
fn reader_links(record: &Record) -> impl Iterator<Item = (Reader, i64)> + '_ {
    let edge = matches!(record.head(), "edge" | "tedge");
    let vertex = matches!(record.head(), "vertex" | "tvertex");
    let edges = [3, 5, 8]
        .into_iter()
        .filter(move |_| edge)
        .filter_map(|field| record.ref_at(field))
        .map(|target| (Reader::Edge, target));
    let vertices = record
        .tokens
        .iter()
        .filter(move |_| vertex)
        .filter_map(|token| match token {
            Token::Ref(target) if *target >= 0 => Some((Reader::Vertex, *target)),
            _ => None,
        });
    let first_field = record.ref_at(0).map(|target| (Reader::FirstField, target));
    edges.chain(vertices).chain(first_field)
}

impl<'a> Live<'a> {
    fn new() -> Self {
        Self {
            table: FastMap::default(),
            kinds: FastMap::default(),
            attributes: FastMap::default(),
            incoming: FastMap::default(),
            readers: FastMap::default(),
            subtype_references: FastMap::default(),
        }
    }

    fn remove(&mut self, slot: i64) {
        if let Some(record) = self.table.remove(&slot) {
            if let Some(slots) = self.kinds.get_mut(record.head()) {
                slots.remove(&slot);
            }
            if let Some(owner) =
                attribute_owner(record).filter(|_| record.name.ends_with("-attrib"))
            {
                if let Some(slots) = self.attributes.get_mut(&owner) {
                    slots.remove(&slot);
                }
            }
            for token in record.tokens.iter() {
                if let Token::Ref(reference) = token {
                    if let Some(slots) = self.incoming.get_mut(reference) {
                        slots.remove(&slot);
                    }
                }
            }
            for (reader, target) in reader_links(record) {
                if let Some(readers) = self.readers.get_mut(&target) {
                    readers.list(reader).retain(|&owner| owner != slot);
                    if readers.is_empty() {
                        self.readers.remove(&target);
                    }
                }
            }
            self.subtype_references.remove(&slot);
        }
    }

    fn insert(&mut self, slot: i64, record: &'a Record, references: Vec<Option<usize>>) {
        self.table.insert(slot, record);
        self.kinds.entry(record.head()).or_default().insert(slot);
        if record.name.ends_with("-attrib") {
            if let Some(owner) = attribute_owner(record) {
                self.attributes.entry(owner).or_default().insert(slot);
            }
        }
        for token in record.tokens.iter() {
            if let Token::Ref(reference) = token {
                if *reference >= 0 {
                    self.incoming.entry(*reference).or_default().insert(slot);
                }
            }
        }
        for (reader, target) in reader_links(record) {
            self.readers
                .entry(target)
                .or_default()
                .list(reader)
                .push(slot);
        }
        if !references.is_empty() {
            self.subtype_references.insert(slot, references);
        }
    }

    fn kind(&self, kind: &str) -> impl Iterator<Item = i64> + '_ {
        self.kinds.get(kind).into_iter().flatten().copied()
    }

    fn valid_changes(&self, changed: &Slots) -> bool {
        changed.iter().all(|slot| match self.table.get(slot) {
            Some(record) => record.tokens.iter().all(|token| !matches!(token, Token::Ref(reference) if *reference >= 0 && !self.table.contains_key(reference))),
            None => self.incoming.get(slot).is_none_or(HashSet::is_empty),
        })
    }
}

/// Mirror the History walk and emit rules. Dependencies include dangling slots.
fn face_unit(live: &Live<'_>, face: i64) -> FaceUnit {
    let table = &live.table;
    let mut unit = FastSlots::default();
    unit.insert(face);
    let mut reached_edges = FastSlots::default();
    let Some(record) = table.get(&face) else {
        return FaceUnit::whole(face, unit, reached_edges);
    };
    let mut walking = record.ref_at(5).is_some()
        && record
            .ref_at(7)
            .is_some_and(|surface| table.contains_key(&surface));
    if walking {
        if let Some(chain) = owned_chain(table, face, record).filter(|chain| chain.len() > 1) {
            return split_face_unit(live, face, record, chain);
        }
    }
    // keep_faces_and_carriers reads the surface and tests the shell reference.
    // Keeping a superset also tracks children of currently omitted faces.
    let mut carriers = record.ref_at(7).into_iter().collect::<Vec<_>>();
    let mut loops = record.ref_at(4);
    let mut loop_guard = FastSlots::default();
    while let Some(slot) = loops {
        unit.insert(slot);
        if !loop_guard.insert(slot) {
            break;
        }
        let Some(lp) = table.get(&slot) else { break };
        // loop_chain follows next even after a wrong-kind loop. Track that tail.
        loops = lp.ref_at(3);
        if lp.head() != "loop" {
            walking = false;
            continue;
        }
        // emit_loops reads its owner face's kept status.
        unit.extend(lp.ref_at(5));
        ring_unit(
            table,
            lp,
            walking,
            &mut unit,
            &mut carriers,
            &mut reached_edges,
        );
    }
    close_carriers(table, &mut unit, carriers);
    close_attributes(live, &mut unit);
    FaceUnit::whole(face, unit, reached_edges)
}

/// The units of the `faces` that are live face records, built on worker
/// threads when there are many.
fn face_units(live: &Live<'_>, faces: &FastSlots) -> FastMap<i64, FaceUnit> {
    let faces: Vec<i64> = faces
        .iter()
        .copied()
        .filter(|face| {
            live.table
                .get(face)
                .is_some_and(|record| record.head() == "face")
        })
        .collect();
    let build = |at: usize| (faces[at], face_unit(live, faces[at]));
    let built = cadmpeg_core::parallelism::Schedule::default().ordered(
        faces.len(),
        build,
        || Some(()),
        |(), at| build(at),
    );
    built.serial.into_iter().chain(built.parallel).collect()
}

/// The loop chain of a face when every link is a distinct loop owned by the
/// face and the chain ends with a null reference.
fn owned_chain(table: &Table<'_>, face: i64, record: &Record) -> Option<Vec<i64>> {
    let mut chain = Vec::new();
    let mut seen = FastSlots::default();
    let mut next = record.ref_at(4);
    while let Some(slot) = next {
        let lp = table
            .get(&slot)
            .filter(|lp| lp.head() == "loop" && lp.ref_at(5) == Some(face))?;
        if !seen.insert(slot) {
            return None;
        }
        chain.push(slot);
        next = lp.ref_at(3);
    }
    Some(chain)
}

fn split_face_unit(live: &Live<'_>, face: i64, record: &Record, chain: Vec<i64>) -> FaceUnit {
    let table = &live.table;
    let mut head = FastSlots::default();
    head.insert(face);
    close_carriers(table, &mut head, record.ref_at(7).into_iter().collect());
    let mut context: Slots = head.iter().copied().collect();
    context.extend(&chain);
    close_attributes(live, &mut head);
    let mut parts = BTreeMap::from([(face, head)]);
    let mut reached_edges = FastSlots::default();
    for &slot in &chain {
        let mut own = FastSlots::default();
        own.insert(slot);
        let mut carriers = Vec::new();
        if let Some(lp) = table.get(&slot) {
            ring_unit(table, lp, true, &mut own, &mut carriers, &mut reached_edges);
        }
        close_carriers(table, &mut own, carriers);
        close_attributes(live, &mut own);
        parts.insert(slot, own);
    }
    FaceUnit {
        parts,
        context,
        chain,
        reached_edges,
    }
}

fn ring_unit(
    table: &Table<'_>,
    lp: &Record,
    walking: bool,
    unit: &mut FastSlots,
    carriers: &mut Vec<i64>,
    reached_edges: &mut FastSlots,
) {
    let mut coedges = lp.ref_at(4);
    let mut guard = FastSlots::default();
    while let Some(ci) = coedges {
        unit.insert(ci);
        if !guard.insert(ci) {
            break;
        }
        let Some(ce) = table.get(&ci) else { break };
        if !matches!(ce.head(), "coedge" | "tcoedge") {
            break;
        }
        // emit_coedges tests next, previous, partner, edge and owner loop.
        for field in [3, 4, 5, 6, 8] {
            unit.extend(ce.ref_at(field));
        }
        coedges = ce.ref_at(3);
        // History pcurves are placeholders, but retain their carrier refs too.
        let pcurve_field = if matches!(ce.chunk(9), Some(Token::Long(_))) {
            10
        } else {
            9
        };
        carriers.extend(ce.ref_at(pcurve_field));
        if let Some(edge) = ce.ref_at(6).and_then(|ei| table.get(&ei)) {
            if matches!(edge.head(), "edge" | "tedge") {
                if walking {
                    reached_edges.extend(ce.ref_at(6));
                }
                // emit_edges and emit_vertices read both endpoints and points.
                for field in [3, 5] {
                    if let Some(vi) = edge.ref_at(field) {
                        unit.insert(vi);
                        if let Some(vertex) = table.get(&vi) {
                            if matches!(vertex.head(), "vertex" | "tvertex") {
                                let point_field = if matches!(vertex.chunk(4), Some(Token::Long(_)))
                                {
                                    5
                                } else {
                                    4
                                };
                                unit.extend(vertex.ref_at(point_field));
                            }
                        }
                    }
                }
                carriers.extend(edge.ref_at(8));
            }
        }
    }
}

/// Carrier decoders may read referenced records. Never follow topology owners
/// from here. A carrier that names topology makes that step unsupported.
fn close_carriers(table: &Table<'_>, unit: &mut FastSlots, mut carriers: Vec<i64>) {
    let mut visited = FastSlots::default();
    while let Some(slot) = carriers.pop() {
        unit.insert(slot);
        if !visited.insert(slot) {
            continue;
        }
        if let Some(record) = table.get(&slot) {
            if !is_topology(record) {
                carriers.extend(record.tokens.iter().filter_map(|token| match token {
                    Token::Ref(slot) if *slot >= 0 => Some(*slot),
                    _ => None,
                }));
            }
        }
    }
}

/// `emit_attributes` follows `ref_at(0)` and `attribute_next`, then scans
/// attributes whose owner chain reaches an emitted entity. The owner index
/// reverses it.
fn close_attributes(live: &Live<'_>, unit: &mut FastSlots) {
    // Every seed is already in the unit and is visited once. Only the
    // subsequent attribute walk needs a cycle guard.
    let mut pending = Vec::new();
    for slot in unit.iter() {
        pending.extend(live.table.get(slot).and_then(|record| record.ref_at(0)));
        pending.extend(live.attributes.get(slot).into_iter().flatten().copied());
    }
    let mut attributes = FastSlots::default();
    while let Some(slot) = pending.pop() {
        if attributes.insert(slot) {
            unit.insert(slot);
            pending.extend(
                live.table
                    .get(&slot)
                    .and_then(|record| attribute_next(record)),
            );
            pending.extend(live.attributes.get(&slot).into_iter().flatten().copied());
        }
    }
}

/// The point of a vertex: field 5 after an integer at field 4, else field 4.
fn vertex_point(vertex: &Record) -> Option<i64> {
    let field = if matches!(vertex.chunk(4), Some(Token::Long(_))) {
        5
    } else {
        4
    };
    vertex.ref_at(field)
}

fn is_topology(record: &Record) -> bool {
    matches!(
        record.head(),
        "body"
            | "lump"
            | "region"
            | "shell"
            | "subshell"
            | "face"
            | "loop"
            | "coedge"
            | "tcoedge"
            | "edge"
            | "tedge"
            | "vertex"
            | "tvertex"
            | "wire"
    )
}

// The container walk reads the next face, owner and surface, skipping loops and attributes.
fn face_container_links(face: &Record) -> [Option<i64>; 3] {
    [3, 5, 7].map(|field| face.ref_at(field))
}

/// Container closure follows complete chains, but does not enter face loops.
fn container_unit(live: &Live<'_>, body: i64) -> FastSlots {
    let mut unit = FastSlots::default();
    let mut pending = vec![body];
    while let Some(slot) = pending.pop() {
        if !unit.insert(slot) {
            continue;
        }
        let Some(record) = live.table.get(&slot) else {
            continue;
        };
        if let Some(incoming) = live.incoming.get(&slot) {
            pending.extend(incoming.iter().copied().filter(|child| {
                live.table
                    .get(child)
                    .is_some_and(|child| match (record.head(), child.head()) {
                        ("body", "lump" | "region") => child.ref_at(5) == Some(slot),
                        ("lump" | "region", "shell") => child.ref_at(7) == Some(slot),
                        ("shell" | "subshell", "subshell") => child.ref_at(3) == Some(slot),
                        _ => false,
                    })
            }));
        }
        if record.head() == "face" {
            pending.extend(face_container_links(record).into_iter().flatten());
        } else {
            // Includes region/shell chains, subshell ancestors, wires, their
            // coedge rings, endpoints, carriers, transforms and attribute chains.
            pending.extend(record.tokens.iter().filter_map(|token| match token {
                Token::Ref(slot) if *slot >= 0 => Some(*slot),
                _ => None,
            }));
        }
    }
    unit
}

fn append_containers(target: &mut AsmHistoricalTopology, source: AsmHistoricalTopology) {
    target.bodies = source.bodies;
    target.regions = source.regions;
    target.shells = source.shells;
    target.body_regions = source.body_regions;
    target.region_shells = source.region_shells;
    target.shell_faces = source.shell_faces;
    target.shell_wire_edges = source.shell_wire_edges;
    target.shell_free_vertices = source.shell_free_vertices;
    target.body_design_links = source.body_design_links;
}

fn container_rows(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    live: &Live<'_>,
    slots: &[i64],
    bytes: &[u8],
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    let records: Vec<_> = slots
        .iter()
        .filter_map(|slot| live.table.get(slot))
        .filter(|record| {
            matches!(
                record.head(),
                "body" | "lump" | "region" | "shell" | "subshell" | "face"
            ) || record.name.ends_with("-attrib")
        })
        .copied()
        .collect();
    let kept_faces = records
        .iter()
        .filter(|record| {
            record.head() == "face"
                && record.ref_at(5).is_some()
                && record
                    .ref_at(7)
                    .is_some_and(|surface| live.table.contains_key(&surface))
        })
        .filter_map(|record| i64::try_from(record.index).ok())
        .collect::<Vec<_>>();
    container_rows_precollected(ctx, &records, &kept_faces, bytes)
}

fn container_rows_precollected(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[&Record],
    kept_faces: &[i64],
    bytes: &[u8],
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    use cadmpeg_asm::brep::{
        emit::{emit_attributes, emit_containers, ContainerInputs},
        AsmBrep, Reachable, WireShellTopology,
    };
    let by_index: HashMap<_, _, cadmpeg_ir::index::FastBuildHasher> = records
        .iter()
        .copied()
        .filter_map(|record| {
            i64::try_from(record.index)
                .ok()
                .map(|index| (index, record))
        })
        .collect();
    let mut reach = Reachable::default();
    reach.faces = kept_faces.iter().copied().collect();
    let mut out = AsmBrep::default();
    emit_containers(
        ctx,
        &mut out,
        &ContainerInputs {
            records,
            shell_bytes: Some(bytes),
            by_index: &by_index,
            reach: &reach,
            wire: &WireShellTopology::default(),
            stream: "",
            format: crate::ids::ID_FORMAT,
        },
    )?;
    emit_attributes(&mut out, records, &by_index, &reach, crate::ids::ID_FORMAT)?;
    Ok(historical_topology(&out)?.filter(IndexedTopology::ordered))
}

fn decode_record_refs(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[&Record],
    bytes: &[u8],
    header: Option<&cadmpeg_asm::kernel_header::KernelHeader>,
    subtypes: &cadmpeg_asm::nurbs::toks::SubtypeTable,
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    let result = crate::brep::decode_history_with_subtypes(ctx, records, bytes, header, subtypes);
    let decoded = match result {
        Ok(decoded) => decoded,
        Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    Ok(historical_topology_with_tags(&decoded)?.filter(IndexedTopology::ordered))
}

enum ParallelContainerPlan<'a> {
    None,
    Fast {
        records: Vec<&'a Record>,
        kept_faces: Vec<i64>,
    },
    Complex {
        records: Vec<&'a Record>,
    },
}

enum ParallelStepPlan<'a> {
    Initial {
        ordinal: usize,
        records: Vec<&'a Record>,
    },
    ReplaceFull {
        ordinal: usize,
        newer_ordinal: usize,
        changed: Slots,
        reason: &'static str,
        records: Vec<&'a Record>,
        diff: Vec<(i64, Option<i64>)>,
    },
    Incremental {
        ordinal: usize,
        newer_ordinal: usize,
        changed: Slots,
        restamped: Slots,
        input_records: Vec<&'a Record>,
        container: ParallelContainerPlan<'a>,
        ordered_keys: Vec<i64>,
        ordered_container_keys: Vec<i64>,
        diff: Vec<(i64, Option<i64>)>,
    },
}

impl ParallelStepPlan<'_> {
    fn work_cost(&self) -> usize {
        match self {
            Self::Initial { records, .. } | Self::ReplaceFull { records, .. } => {
                work_units(records.len())
            }
            Self::Incremental {
                input_records,
                container,
                ..
            } => {
                let base = work_units(input_records.len());
                let extra = match container {
                    ParallelContainerPlan::Complex { records } => work_units(records.len()),
                    ParallelContainerPlan::None | ParallelContainerPlan::Fast { .. } => 0,
                };
                base + extra
            }
        }
    }

    fn decoded_record_count(&self) -> usize {
        match self {
            Self::Initial { records, .. } | Self::ReplaceFull { records, .. } => records.len(),
            Self::Incremental {
                input_records,
                container,
                ..
            } => {
                let extra = match container {
                    ParallelContainerPlan::Complex { records } => records.len(),
                    ParallelContainerPlan::None | ParallelContainerPlan::Fast { .. } => 0,
                };
                input_records.len() + extra
            }
        }
    }
}

enum ParallelStepOutput {
    Full(Box<AsmHistoricalTopology>),
    Incremental {
        part: Box<AsmHistoricalTopology>,
        container_part: Option<Box<AsmHistoricalTopology>>,
    },
}

struct TransitionJob {
    newer_ordinal: usize,
    older_state_id: i64,
    topology: AsmHistoricalTopology,
    newer_state_id: i64,
    prior: AsmHistoricalTopology,
    changed: Slots,
}

/// A slot may refer to an unchanged vertex outside the projected topology.
/// Keep its revision at each edit, in walk order, for independent comparisons.
struct StepVersions<'a> {
    initial: &'a FastMap<i64, i64>,
    edits: &'a FastMap<i64, Vec<(usize, Option<i64>)>>,
    step: usize,
}

impl SlotVersions for StepVersions<'_> {
    fn revision_of(&self, slot: i64) -> Option<i64> {
        if let Some(edits) = self.edits.get(&slot) {
            let end = edits.partition_point(|(step, _)| *step < self.step);
            if let Some((_, revision)) = edits[..end].last() {
                return *revision;
            }
        }
        self.initial.get(&slot).copied()
    }
}

struct ParallelBindEnv<'a> {
    archive: &'a HistoricalRecordArchive,
    active_count: i64,
    archived_ids: &'a [i64],
    source_subtypes: &'a cadmpeg_asm::nurbs::toks::SubtypeTable,
    header: Option<&'a cadmpeg_asm::kernel_header::KernelHeader>,
    saved_limit: Option<i64>,
    bytes: &'a [u8],
    work: &'a WorkBudget,
    workers: usize,
    started: Instant,
}

/// The decode plans of a history's steps, measured against the work left.
enum Planned<'a> {
    /// Every step has a plan, and the plans together fit the work left.
    Fits {
        plans: Vec<ParallelStepPlan<'a>>,
        initial_versions: FastMap<i64, i64>,
        stats: Statistics,
        total_work: usize,
    },
    /// The plans cost more than the work left.
    OverBudget,
    /// A step has no plan.
    Unplanned,
}

/// A step's plan costs more than the work left.
struct OverBudget;

/// The plan of one step, or that its plan costs more than the work left.
type PlanStep<'a> = Result<ParallelStepPlan<'a>, OverBudget>;

/// Plans each step, and stops at the first step whose plan takes the total
/// past the work left.
fn plan_steps<'a>(states: &[DeltaStateView<'_>], env: &ParallelBindEnv<'a>) -> Planned<'a> {
    let ParallelBindEnv {
        archive,
        active_count,
        archived_ids,
        source_subtypes,
        header,
        saved_limit,
        work,
        ..
    } = *env;

    let mut stats = Statistics::default();
    let mut binder = Binder::new(archive, saved_limit, work);
    binder.source_subtypes = Some(source_subtypes);
    binder.header = header;

    let mut plans: Vec<ParallelStepPlan<'_>> = Vec::with_capacity(states.len());
    let mut initial_versions: FastMap<i64, i64> = FastMap::default();
    let mut newer_index: Option<usize> = None;
    let work_left = work.remaining();
    let mut total_work = 0_usize;
    let mut over_budget = false;

    let walked = cadmpeg_asm::history::try_walk_entity_versions_hashed::<FastBuildHasher>(
        states,
        active_count,
        archived_ids,
        |ordinal, versions| {
            stats.full_records += versions.len();
            let changed: Slots = if let Some(newer_index) = newer_index {
                states[newer_index]
                    .changes
                    .iter()
                    .filter_map(|change| change.new_ref().or_else(|| change.old_ref()))
                    .filter(|slot| {
                        match (
                            binder.live.table.get(slot),
                            versions
                                .get(slot)
                                .and_then(|revision| archive.get(*revision)),
                        ) {
                            (Some(current), Some(next)) => !std::ptr::eq(*current, next),
                            (None, None) => false,
                            _ => true,
                        }
                    })
                    .collect()
            } else {
                versions.keys().copied().collect()
            };
            // What the plans so far leave of the work.
            let left = work_left - total_work;
            let cost = if let Some(index) = newer_index {
                stats.steps += 1;
                let diff: Vec<(i64, Option<i64>)> = changed
                    .iter()
                    .map(|&slot| (slot, versions.get(&slot).copied()))
                    .collect();
                match binder.plan_incremental(ordinal, index, changed, versions, diff, left) {
                    Some(Ok(plan)) => {
                        let cost = plan.work_cost();
                        plans.push(plan);
                        Some(cost)
                    }
                    Some(Err(OverBudget)) => None,
                    None => return ControlFlow::Break(()),
                }
            } else {
                if binder.update(&changed, versions).is_none() {
                    return ControlFlow::Break(());
                }
                binder.rebuild_units();
                let cost = work_units(binder.live.table.len());
                (cost <= left).then(|| {
                    initial_versions.clone_from(versions);
                    plans.push(ParallelStepPlan::Initial {
                        ordinal,
                        records: binder.ordered_records(),
                    });
                    cost
                })
            };
            match cost.filter(|&cost| cost <= left) {
                Some(cost) => total_work += cost,
                None => {
                    over_budget = true;
                    return ControlFlow::Break(());
                }
            }
            newer_index = Some(ordinal);
            ControlFlow::Continue(())
        },
    );
    drop(binder);

    if over_budget {
        return Planned::OverBudget;
    }
    if walked != ControlFlow::Continue(true) || plans.is_empty() {
        return Planned::Unplanned;
    }
    Planned::Fits {
        plans,
        initial_versions,
        stats,
        total_work,
    }
}

/// The fork of one step's decode.
type StepFork = cadmpeg_core::decode::Forked<Option<ParallelStepOutput>>;

/// Decoded steps folded, in plan order, into the topology of the newest
/// state, and the transitions between states that they make.
struct Fold<'s> {
    states: &'s [AsmDeltaState],
    current: IndexedTopology,
    /// Per slot, the revision each step gives it, by step.
    edits: FastMap<i64, Vec<(usize, Option<i64>)>>,
    jobs: Vec<TransitionJob>,
    transitions: Vec<(usize, AsmHistoricalTransition)>,
    last_ordinal: Option<usize>,
    stats: Statistics,
}

impl Fold<'_> {
    /// Folds the outputs of `steps`, the forks of `plans`, and queues the
    /// transitions they make. Returns the forks, which hold the charges.
    fn steps(
        &mut self,
        plans: Vec<ParallelStepPlan<'_>>,
        mut steps: Vec<StepFork>,
    ) -> Option<Vec<StepFork>> {
        let states = self.states;
        for (plan, step) in plans.into_iter().zip(&mut steps) {
            self.stats.decoded_records += plan.decoded_record_count();
            let output = step.value.take()?;
            if let ParallelStepPlan::ReplaceFull { diff, .. }
            | ParallelStepPlan::Incremental { diff, .. } = &plan
            {
                let step = self.jobs.len();
                for &(slot, revision) in diff {
                    self.edits.entry(slot).or_default().push((step, revision));
                }
            }
            match (plan, output) {
                (ParallelStepPlan::Initial { ordinal, .. }, ParallelStepOutput::Full(topology)) => {
                    self.current = (*topology).into();
                    self.last_ordinal = Some(ordinal);
                }
                (
                    ParallelStepPlan::ReplaceFull {
                        ordinal,
                        newer_ordinal,
                        changed,
                        reason,
                        ..
                    },
                    ParallelStepOutput::Full(topology),
                ) => {
                    let topology = *topology;
                    *self.stats.fallbacks.entry(reason).or_default() += 1;
                    let prior =
                        std::mem::replace(&mut self.current, topology.clone().into()).materialize();
                    self.jobs.push(TransitionJob {
                        newer_ordinal,
                        older_state_id: states[ordinal].state_id,
                        topology,
                        newer_state_id: states[newer_ordinal].state_id,
                        prior,
                        changed,
                    });
                    self.last_ordinal = Some(ordinal);
                }
                (
                    ParallelStepPlan::Incremental {
                        ordinal,
                        newer_ordinal,
                        changed,
                        restamped,
                        container,
                        ordered_keys,
                        ordered_container_keys,
                        ..
                    },
                    ParallelStepOutput::Incremental {
                        part,
                        container_part,
                    },
                ) => {
                    if matches!(container, ParallelContainerPlan::Complex { .. }) {
                        *self
                            .stats
                            .fallbacks
                            .entry("container-complex-decode")
                            .or_default() += 1;
                    }
                    let ordered_shown = if restamped.is_empty() {
                        None
                    } else {
                        let mut shown: FastSlots = ordered_keys.iter().copied().collect();
                        shown.extend(&restamped);
                        Some(sorted_slots(&shown))
                    };
                    let ordered_shown_containers = if restamped.is_empty() {
                        None
                    } else {
                        let mut shown_containers: FastSlots =
                            ordered_container_keys.iter().copied().collect();
                        shown_containers.extend(&restamped);
                        Some(sorted_slots(&shown_containers))
                    };
                    let shown_slice = ordered_shown.as_deref().unwrap_or(&ordered_keys);
                    let shown_containers_slice = ordered_shown_containers
                        .as_deref()
                        .unwrap_or(&ordered_container_keys);
                    let current = &mut self.current;
                    let mut prior = current.project(shown_slice, false);
                    let containers = current.project(shown_containers_slice, true);
                    append_containers(&mut prior, containers);
                    current.replace(*part, &ordered_keys, false);
                    if let Some(cpart) = container_part {
                        current.replace(*cpart, &ordered_container_keys, true);
                    }
                    let mut older = current.project(shown_slice, false);
                    append_containers(&mut older, current.project(shown_containers_slice, true));
                    self.jobs.push(TransitionJob {
                        newer_ordinal,
                        older_state_id: states[ordinal].state_id,
                        topology: older,
                        newer_state_id: states[newer_ordinal].state_id,
                        prior,
                        changed,
                    });
                    self.last_ordinal = Some(ordinal);
                }
                _ => return None,
            }
        }
        Some(steps)
    }

    /// Computes the queued transitions on up to `workers` threads.
    fn transitions(
        &mut self,
        workers: usize,
        initial_versions: &FastMap<i64, i64>,
        archive: &HistoricalRecordArchive,
    ) -> Option<()> {
        let jobs = &self.jobs;
        let edits = &self.edits;
        let compute = |index: usize| {
            let job: &TransitionJob = &jobs[index];
            let versions = |step| StepVersions {
                initial: initial_versions,
                edits,
                step,
            };
            let older = versions(index + 1);
            let newer = versions(index);
            let mut transition = transition_for_changes(
                job.older_state_id,
                &job.topology,
                &older,
                job.newer_state_id,
                &job.prior,
                &newer,
                &job.changed,
            )?;
            transition.geometry_unchanged =
                transition_geometry::unchanged(&transition, &older, &newer, archive);
            Some((job.newer_ordinal, transition))
        };
        let computed = cadmpeg_core::parallelism::Schedule {
            workers,
            ..Default::default()
        }
        .ordered(jobs.len(), compute, || Some(()), |(), index| compute(index));
        for item in computed.serial.into_iter().chain(computed.parallel) {
            self.transitions.push(item?);
        }
        Some(())
    }
}

fn try_bind_parallel(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    states: &mut [AsmDeltaState],
    env: &ParallelBindEnv<'_>,
    planned: Planned<'_>,
) -> Option<Statistics> {
    let ParallelBindEnv {
        archive,
        bytes,
        header,
        source_subtypes,
        work,
        workers,
        started,
        ..
    } = *env;
    let Planned::Fits {
        plans,
        initial_versions,
        stats,
        total_work,
    } = planned
    else {
        return None;
    };

    if plans.len() < 16 || bytes.len() < 4 * 1024 * 1024 {
        return None;
    }
    if workers < 2 {
        return None;
    }
    let workers = workers.min(plans.len());
    let decode_step = |local: &cadmpeg_core::decode::DecodeContext<'_>,
                       plan: &ParallelStepPlan<'_>| {
        let decode = |records: &[&Record]| {
            decode_record_refs(local, records, bytes, header, source_subtypes)
                .ok()
                .flatten()
                .map(Box::new)
        };
        let output = match plan {
            ParallelStepPlan::Initial { records, .. }
            | ParallelStepPlan::ReplaceFull { records, .. } => {
                ParallelStepOutput::Full(decode(records)?)
            }
            ParallelStepPlan::Incremental {
                input_records,
                container,
                ..
            } => {
                let part = decode(input_records)?;
                let container_part = match container {
                    ParallelContainerPlan::None => None,
                    ParallelContainerPlan::Fast {
                        records,
                        kept_faces,
                    } => Some(Box::new(
                        container_rows_precollected(local, records, kept_faces, bytes).ok()??,
                    )),
                    ParallelContainerPlan::Complex { records } => Some(decode(records)?),
                };
                ParallelStepOutput::Incremental {
                    part,
                    container_part,
                }
            }
        };
        Some(Some(output))
    };

    // Nested state decoders draw on the same pool as the history runs.
    // Keep the charges pending until all the transitions can be installed.
    let steps = ctx.fork_each_with(
        cadmpeg_core::decode::ForkOptions {
            workers,
            max_inflight_weight: None,
        },
        &plans,
        |plan| cadmpeg_core::decode::u64_from_index(plan.decoded_record_count()),
        decode_step,
    );
    if steps.len() != plans.len() {
        return None;
    }
    let mut fold = Fold {
        states,
        current: IndexedTopology::default(),
        edits: FastMap::default(),
        jobs: Vec::with_capacity(plans.len()),
        transitions: Vec::with_capacity(plans.len()),
        last_ordinal: None,
        stats,
    };
    let traces = fold.steps(plans, steps)?;
    fold.transitions(workers, &initial_versions, archive)?;
    let Fold {
        current,
        edits,
        mut transitions,
        last_ordinal,
        mut stats,
        ..
    } = fold;

    let mut newer_versions = initial_versions;
    for (slot, changes) in edits {
        match changes.last()?.1 {
            Some(revision) => {
                newer_versions.insert(slot, revision);
            }
            None => {
                newer_versions.remove(&slot);
            }
        }
    }
    if let Some(ordinal) = last_ordinal {
        let topology = current.materialize();
        let final_versions: BTreeMap<i64, i64> = newer_versions.into_iter().collect();
        let transition = AsmHistoricalTransition::between(
            None,
            crate::history_records::AsmStateSnapshot {
                state_id: states[ordinal].state_id,
                topology: &topology,
                versions: &final_versions,
            },
        )?;
        transitions.push((ordinal, transition));
    }
    // Check all steps before committing any. A fallback must start with
    // the same counters and binding allowance as a serial walk.
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let trial = ctx.checkpoint().resume(&arena);
    if !traces.iter().all(|step| trial.commit_fork(step)) || !work.charge_by(total_work) {
        return None;
    }
    for step in &traces {
        if !ctx.commit_fork(step) {
            return None;
        }
    }
    for (ordinal, transition) in transitions {
        states[ordinal].transition = Some(transition);
    }
    stats.elapsed = started.elapsed();
    Some(stats)
}

#[cfg(test)]
fn decode_slots(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    live: &Live<'_>,
    slots: &Slots,
    bytes: &[u8],
    stats: &mut Statistics,
    work: &WorkBudget,
    subtypes: Option<&cadmpeg_asm::nurbs::toks::SubtypeTable>,
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    let ordered: Vec<i64> = slots.iter().copied().collect();
    decode_ordered_slots(
        ctx,
        live,
        &ordered,
        bytes,
        &DecodeSlotsEnv {
            header: None,
            work,
            subtypes,
        },
        stats,
    )
}

struct DecodeSlotsEnv<'a> {
    header: Option<&'a cadmpeg_asm::kernel_header::KernelHeader>,
    work: &'a WorkBudget,
    subtypes: Option<&'a cadmpeg_asm::nurbs::toks::SubtypeTable>,
}

fn decode_ordered_slots(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    live: &Live<'_>,
    slots: &[i64],
    bytes: &[u8],
    env: &DecodeSlotsEnv<'_>,
    stats: &mut Statistics,
) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
    let records = slots
        .iter()
        .filter_map(|slot| live.table.get(slot).copied())
        .collect::<Vec<_>>();
    if !env.work.charge_by(work_units(records.len())) {
        return Ok(None);
    }
    stats.decoded_records += records.len();
    let parsed;
    let local;
    let (header, subtypes) = match env.subtypes {
        Some(table) => (env.header, table),
        None => {
            parsed = cadmpeg_asm::asm_header::parse(bytes).map(|header| header.metadata);
            local = cadmpeg_asm::nurbs::toks::SubtypeTable::from_record_refs(&records)
                .with_save_format_version(
                    parsed
                        .as_ref()
                        .and_then(|header| header.save_format_version),
                );
            (parsed.as_ref(), &local)
        }
    };
    let result = crate::brep::decode_history_with_subtypes(ctx, &records, bytes, header, subtypes);
    let decoded = match result {
        Ok(decoded) => decoded,
        Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    Ok(historical_topology_with_tags(&decoded)?.filter(IndexedTopology::ordered))
}

struct Definition {
    owner: (i64, usize),
    tokens: std::sync::Arc<[Token]>,
    position: usize,
}

struct Binder<'a> {
    live: Live<'a>,
    archive: &'a HistoricalRecordArchive,
    units: Units,
    containers: FastMap<i64, FastSlots>,
    container_reverse: FastMap<i64, FastSet<i64>>,
    orphan_containers: FastSet<i64>,
    saved_edges: FastSlots,
    wires: FastSlots,
    revision_subtypes: FastMap<i64, Subtypes>,
    saved_limit: Option<i64>,
    header: Option<&'a cadmpeg_asm::kernel_header::KernelHeader>,
    subtype_table: Option<cadmpeg_asm::nurbs::toks::SubtypeTable>,
    source_subtypes: Option<&'a cadmpeg_asm::nurbs::toks::SubtypeTable>,
    definitions: Vec<Definition>,
    work: &'a WorkBudget,
}

impl<'a> Binder<'a> {
    fn new(
        archive: &'a HistoricalRecordArchive,
        saved_limit: Option<i64>,
        work: &'a WorkBudget,
    ) -> Self {
        Self {
            saved_limit,
            header: None,
            work,
            subtype_table: None,
            source_subtypes: None,
            definitions: Vec::new(),
            archive,
            live: Live::new(),
            units: Units::default(),
            containers: FastMap::default(),
            container_reverse: FastMap::default(),
            orphan_containers: FastSet::default(),
            saved_edges: FastSlots::default(),
            wires: FastSlots::default(),
            revision_subtypes: archive
                .iter()
                .filter_map(|(revision, record)| {
                    let meta = Subtypes::of(record);
                    (!meta.definitions.is_empty() || !meta.references.is_empty())
                        .then_some((revision, meta))
                })
                .collect(),
        }
    }

    fn definitions_changed(&self, changed: &Slots, versions: &FastMap<i64, i64>) -> bool {
        changed.iter().any(|slot| {
            self.definitions
                .binary_search_by_key(slot, |definition| definition.owner.0)
                .is_ok()
                || versions
                    .get(slot)
                    .and_then(|r| self.revision_subtypes.get(r))
                    .is_some_and(|s| !s.definitions.is_empty())
        })
    }

    // A byte-equivalent restamp only changes the revision. Its incoming
    // links, subtype positions and attribute ownership are unchanged.
    fn restamp(&mut self, restamped: &Slots, versions: &FastMap<i64, i64>) -> Option<()> {
        for slot in restamped {
            let next = self.archive.get(*versions.get(slot)?)?;
            if i64::try_from(next.index).ok() != Some(*slot) {
                return None;
            }
            *self.live.table.get_mut(slot)? = next;
        }
        Some(())
    }

    fn update(&mut self, changed: &Slots, versions: &FastMap<i64, i64>) -> Option<()> {
        let defs_changed = self.definitions_changed(changed, versions);
        if defs_changed {
            self.subtype_table = None;
        }
        for &slot in changed {
            if defs_changed {
                let start = self.definitions.partition_point(|d| d.owner.0 < slot);
                let end = self.definitions.partition_point(|d| d.owner.0 <= slot);
                let definitions = versions
                    .get(&slot)
                    .and_then(|revision| {
                        Some((
                            self.archive.get(*revision)?,
                            self.revision_subtypes.get(revision)?,
                        ))
                    })
                    .into_iter()
                    .flat_map(|(record, meta)| {
                        meta.definitions
                            .iter()
                            .enumerate()
                            .map(move |(ordinal, &position)| Definition {
                                owner: (slot, ordinal),
                                tokens: record.tokens.clone(),
                                position,
                            })
                    });
                self.definitions.splice(start..end, definitions);
            }
            self.live.remove(slot);
            if let Some(revision) = versions.get(&slot) {
                let record = self.archive.get(*revision)?;
                if i64::try_from(record.index).ok() != Some(slot) {
                    return None;
                }
                let references = self
                    .revision_subtypes
                    .get(revision)
                    .map(|meta| meta.references.clone())
                    .unwrap_or_default();
                self.live.insert(slot, record, references);
            }
        }
        for &slot in changed {
            self.refresh_orphan(slot);
            if self
                .saved_limit
                .is_some_and(|limit| (1..limit).contains(&slot))
            {
                if self
                    .live
                    .table
                    .get(&slot)
                    .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                {
                    self.saved_edges.insert(slot);
                } else {
                    self.saved_edges.remove(&slot);
                }
            }
        }
        self.live.valid_changes(changed).then_some(())
    }

    fn resolution_changes(&self, changed: &Slots, versions: &FastMap<i64, i64>) -> Slots {
        if !self.definitions_changed(changed, versions) {
            return changed.clone();
        }
        let mut next: BTreeMap<_, _> = self
            .live
            .subtype_references
            .iter()
            .map(|(&slot, references)| (slot, references.as_slice()))
            .collect();
        for slot in changed {
            next.remove(slot);
            if let Some(meta) = versions
                .get(slot)
                .and_then(|r| self.revision_subtypes.get(r))
            {
                if !meta.references.is_empty() {
                    next.insert(*slot, meta.references.as_slice());
                }
            }
        }
        let old: Vec<_> = self
            .definitions
            .iter()
            .map(|definition| definition.owner)
            .collect();
        let mut new = old.clone();
        for &slot in changed {
            let start = new.partition_point(|&(owner, _)| owner < slot);
            let end = new.partition_point(|&(owner, _)| owner <= slot);
            let count = versions
                .get(&slot)
                .and_then(|revision| self.revision_subtypes.get(revision))
                .map_or(0, |meta| meta.definitions.len());
            new.splice(start..end, (0..count).map(|ordinal| (slot, ordinal)));
        }
        let mut out = changed.clone();
        let mut users: BTreeMap<i64, Slots> = BTreeMap::new();
        let resolution = |references: &[Option<usize>], defs: &[(i64, usize)]| -> Vec<_> {
            references
                .iter()
                .map(|index| index.and_then(|i| defs.get(i).copied()))
                .collect()
        };
        for (&slot, meta) in &next {
            let before = self
                .live
                .subtype_references
                .get(&slot)
                .map(|meta| resolution(meta, &old))
                .unwrap_or_default();
            let after = resolution(meta, &new);
            if before != after || before.iter().chain(&after).any(Option::is_none) {
                out.insert(slot);
            }
            for &(owner, _) in before.iter().chain(&after).flatten() {
                users.entry(owner).or_default().insert(slot);
            }
        }
        // A definition can itself refer to a changed definition. Propagate
        // through its owning record before choosing face and container units.
        let mut pending: Vec<_> = out.iter().copied().collect();
        while let Some(owner) = pending.pop() {
            for &slot in users.get(&owner).into_iter().flatten() {
                if out.insert(slot) {
                    pending.push(slot);
                }
            }
        }
        out
    }

    fn rebuild_units(&mut self) {
        self.units = Units::default();
        for face in self.live.kind("face") {
            self.units.insert(face, face_unit(&self.live, face));
        }
        self.wires = wire_slots(&self.live);
        self.containers.clear();
        self.container_reverse.clear();
        self.orphan_containers = self
            .live
            .kind("shell")
            .chain(self.live.kind("lump"))
            .chain(self.live.kind("region"))
            .collect();
        let bodies: Vec<_> = self.live.kind("body").collect();
        for body in bodies {
            self.replace_container(body, container_unit(&self.live, body));
        }
    }

    fn replace_container(&mut self, body: i64, unit: FastSlots) {
        let is_body = self
            .live
            .table
            .get(&body)
            .is_some_and(|record| record.head() == "body");
        if is_body && self.containers.get(&body) == Some(&unit) {
            return;
        }
        if let Some(old) = self.containers.remove(&body) {
            for slot in old {
                if let Some(bodies) = self.container_reverse.get_mut(&slot) {
                    bodies.remove(&body);
                    if bodies.is_empty() {
                        self.container_reverse.remove(&slot);
                    }
                }
                self.refresh_orphan(slot);
            }
        }
        if is_body {
            for &slot in &unit {
                self.container_reverse.entry(slot).or_default().insert(body);
                self.refresh_orphan(slot);
            }
            self.containers.insert(body, unit);
        }
    }

    fn refresh_orphan(&mut self, slot: i64) {
        if self
            .live
            .table
            .get(&slot)
            .is_some_and(|record| matches!(record.head(), "shell" | "lump" | "region"))
            && !self.container_reverse.contains_key(&slot)
        {
            self.orphan_containers.insert(slot);
        } else {
            self.orphan_containers.remove(&slot);
        }
    }

    fn keeps_container_links(&self, revisions: &Slots, versions: &FastMap<i64, i64>) -> bool {
        revisions.iter().all(|slot| {
            let next = versions.get(slot).and_then(|id| self.archive.get(*id));
            if !self.container_reverse.contains_key(slot) {
                // Only a new root or an incoming owner link can add an outside
                // record without a change to a link inside the closure.
                return next.is_none_or(|record| {
                    !matches!(
                        record.head(),
                        "body" | "lump" | "region" | "shell" | "subshell"
                    )
                });
            }
            self.live
                .table
                .get(slot)
                .zip(next)
                .is_some_and(|(old, new)| {
                    old.head() == "face"
                        && new.head() == "face"
                        && face_container_links(old) == face_container_links(new)
                })
        })
    }

    fn update_containers(
        &mut self,
        affected_bodies: FastSlots,
        reuse: bool,
    ) -> (FastSlots, FastSlots) {
        let mut container_keys = FastSlots::default();
        let mut container_input = FastSlots::default();
        for body in affected_bodies {
            if let Some(unit) = self.containers.get(&body) {
                container_keys.extend(unit);
                if reuse {
                    container_input.extend(unit);
                    continue;
                }
            }
            let unit = if self
                .live
                .table
                .get(&body)
                .is_some_and(|record| record.head() == "body")
            {
                container_unit(&self.live, body)
            } else {
                FastSlots::default()
            };
            container_keys.extend(&unit);
            container_input.extend(&unit);
            self.replace_container(body, unit);
        }
        (container_keys, container_input)
    }

    fn container_targets(&self, changed: &Slots) -> FastSlots {
        let mut bodies = FastSlots::default();
        let mut pending: Vec<_> = changed.iter().copied().collect();
        let mut visited = FastSlots::default();
        while let Some(slot) = pending.pop() {
            if !visited.insert(slot) {
                continue;
            }
            bodies.extend(self.container_reverse.get(&slot).into_iter().flatten());
            if let Some(record) = self.live.table.get(&slot) {
                match record.head() {
                    "body" => {
                        bodies.insert(slot);
                    }
                    "lump" | "region" => pending.extend(record.ref_at(5)),
                    "shell" => pending.extend(record.ref_at(7)),
                    "subshell" => pending.extend(record.ref_at(3)),
                    _ => {}
                }
            }
        }
        bodies
    }

    fn attribute_targets(&self, changed: &Slots) -> FastSlots {
        let mut out: FastSlots = changed.iter().copied().collect();
        for &slot in changed {
            let Some(mut next_owner) = self
                .live
                .table
                .get(&slot)
                .filter(|record| record.name.ends_with("-attrib"))
                .and_then(|record| attribute_owner(record))
            else {
                continue;
            };
            let mut visited = FastSlots::default();
            visited.insert(slot);
            while visited.insert(next_owner) {
                out.insert(next_owner);
                let Some(owner) = self
                    .live
                    .table
                    .get(&next_owner)
                    .filter(|record| record.name.ends_with("-attrib"))
                    .and_then(|record| attribute_owner(record))
                else {
                    break;
                };
                next_owner = owner;
            }
        }
        out
    }

    /// Whether a change to a shell or subshell can add or remove a wire walk
    /// while wires are live. A shell starts its walks from its subshell (4)
    /// and wire (6) links alone. A subshell resolves its ancestor shell
    /// through owner chains, so while any subshell is live, every shell or
    /// subshell change counts.
    fn wire_roots_changed(&self, changed: &Slots, versions: &FastMap<i64, i64>) -> bool {
        if self.wires.is_empty() {
            return false;
        }
        let subshells = self.live.kind("subshell").next().is_some();
        let roots = |record: Option<&Record>| match record {
            Some(record) if record.head() == "shell" => (record.ref_at(4), record.ref_at(6)),
            _ => (None, None),
        };
        changed.iter().any(|slot| {
            let old = self.live.table.get(slot).copied();
            let new = versions
                .get(slot)
                .and_then(|revision| self.archive.get(*revision));
            let walks = |record: Option<&Record>| {
                record.is_some_and(|record| {
                    record.head() == "subshell" || (subshells && record.head() == "shell")
                })
            };
            walks(old) || walks(new) || roots(old) != roots(new)
        })
    }

    /// Rows depend on record content, so a revision with identical content
    /// changes only the slot's version.
    fn same_content(&self, slot: i64, versions: &FastMap<i64, i64>) -> bool {
        match (
            self.live.table.get(&slot),
            versions
                .get(&slot)
                .and_then(|revision| self.archive.get(*revision)),
        ) {
            (Some(current), Some(next)) => {
                current.name == next.name && same_tokens(&current.tokens, &next.tokens)
            }
            _ => false,
        }
    }

    /// Whether the decode reads `record` from no walk while `covered` names
    /// the slots that the face, container, wire and free edge walks reach.
    /// Every record of a container, wire or face kind starts a walk, and
    /// every edge gives its curve a sense. Every vertex is read with its
    /// point. Other records are read only through a reference from a walked
    /// record.
    fn inert(record: &Record, covered: impl Fn(i64) -> bool) -> bool {
        match record.head() {
            "body" | "lump" | "region" | "shell" | "subshell" | "wire" | "face" => false,
            "edge" | "tedge" => record.ref_at(8).is_none_or(|curve| !covered(curve)),
            "vertex" | "tvertex" => vertex_point(record).is_none_or(|point| !covered(point)),
            _ => true,
        }
    }

    /// The slots that the walks from saved-range edges without a face user
    /// read: the edge, its endpoints, their points, its curve carriers and
    /// their attributes. The walks of the other saved-range edges read only
    /// slots of their face units.
    fn free_edge_slots(&self) -> FastSlots {
        let table = &self.live.table;
        let mut unit = FastSlots::default();
        let mut carriers = Vec::new();
        for &edge in &self.saved_edges {
            let Some(record) = table
                .get(&edge)
                .filter(|_| !self.units.edge_users.contains_key(&edge))
            else {
                continue;
            };
            unit.insert(edge);
            for vertex in [3, 5].into_iter().filter_map(|field| record.ref_at(field)) {
                unit.insert(vertex);
                unit.extend(
                    table
                        .get(&vertex)
                        .copied()
                        .filter(|vertex| matches!(vertex.head(), "vertex" | "tvertex"))
                        .and_then(vertex_point),
                );
            }
            carriers.extend(record.ref_at(8));
        }
        close_carriers(table, &mut unit, carriers);
        close_attributes(&self.live, &mut unit);
        unit
    }

    /// The changed slots whose records before the change no walk reads.
    fn old_inert(&self, changed: &Slots) -> FastSlots {
        let free_edges = std::cell::OnceCell::new();
        changed
            .iter()
            .filter(|&&slot| {
                self.live.table.get(&slot).is_none_or(|record| {
                    let covered = |slot: i64| {
                        self.units.reverse.contains_key(&slot)
                            || self.container_reverse.contains_key(&slot)
                            || self.wires.contains(&slot)
                            || free_edges
                                .get_or_init(|| self.free_edge_slots())
                                .contains(&slot)
                    };
                    !covered(slot) && Self::inert(record, covered)
                })
            })
            .copied()
            .collect()
    }

    /// Whether no walk reads the record of `slot` after the change. Every
    /// record's subtype references are admitted, so a record with one is
    /// read.
    fn new_inert(
        &self,
        slot: i64,
        versions: &FastMap<i64, i64>,
        free_edges: &FastSlots,
        covered: impl Fn(i64) -> bool,
    ) -> bool {
        let Some(record) = self.live.table.get(&slot) else {
            return true;
        };
        let covered =
            |slot: i64| covered(slot) || self.wires.contains(&slot) || free_edges.contains(&slot);
        versions
            .get(&slot)
            .and_then(|revision| self.revision_subtypes.get(revision))
            .is_none_or(|meta| meta.references.is_empty())
            && !covered(slot)
            && Self::inert(record, covered)
    }

    /// Compute the B-rep decode plan for one incremental step, updating all
    /// live/unit/container indices without reading `previous`.
    fn plan_incremental(
        &mut self,
        ordinal: usize,
        newer_ordinal: usize,
        all: Slots,
        versions: &FastMap<i64, i64>,
        diff: Vec<(i64, Option<i64>)>,
        left: usize,
    ) -> Option<PlanStep<'a>> {
        let (revisions, restamped): (Slots, Slots) = all
            .iter()
            .partition(|&&slot| !self.same_content(slot, versions));
        let revisions = &revisions;
        let expanded = self.resolution_changes(revisions, versions);
        let changed = &expanded;
        let saved_containers: FastSlots = self
            .saved_edges
            .iter()
            .copied()
            .filter(|slot| !self.units.edge_users.contains_key(slot))
            .collect();
        let saved_container_ref_changed = saved_containers.iter().any(|slot| {
            self.live.table.get(slot).is_some_and(|record| {
                [3, 5, 8]
                    .iter()
                    .filter_map(|&field| record.ref_at(field))
                    .any(|dep| changed.contains(&dep))
            })
        });
        let orphan_containers = !self.orphan_containers.is_empty();
        let mut all_targets = self.attribute_targets(changed);
        let mut touched = self.units.touching(&all_targets);
        let old_changed_edges: FastSlots = revisions
            .iter()
            .filter(|slot| {
                self.live
                    .table
                    .get(slot)
                    .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
            })
            .copied()
            .collect();
        let mut affected_bodies = self.container_targets(changed);
        let reuse_containers = self.keeps_container_links(revisions, versions);
        let old_inert = self.old_inert(changed);
        let old_container_covered: FastSlots = changed
            .iter()
            .filter(|slot| self.container_reverse.contains_key(slot))
            .copied()
            .collect();
        let mut wire_changed = changed.iter().any(|slot| self.wires.contains(slot))
            || self.wire_roots_changed(changed, versions);
        self.restamp(&restamped, versions)?;
        self.update(revisions, versions)?;
        let targets = self.attribute_targets(changed);
        touched.extend(self.units.touching(&targets));
        let mut rebuilt: FastSlots = touched.iter().map(|&(face, _)| face).collect();
        rebuilt.extend(
            targets
                .iter()
                .filter(|slot| {
                    self.live
                        .table
                        .get(slot)
                        .is_some_and(|record| record.head() == "face")
                })
                .copied(),
        );
        all_targets.extend(targets);
        let next_units = face_units(&self.live, &rebuilt);
        let mut dirty = Parts::default();
        for &face in &rebuilt {
            let old = self.units.faces.get(&face);
            let new = next_units.get(&face);
            let whole = !old.zip(new).is_some_and(|(old, new)| old.same_split(new));
            for unit in old.into_iter().chain(new) {
                for (&anchor, own) in &unit.parts {
                    if whole || meets(own, &all_targets) {
                        dirty.insert((face, anchor));
                    }
                }
            }
        }
        affected_bodies.extend(self.container_targets(changed));
        let (container_keys, container_input) =
            self.update_containers(affected_bodies, reuse_containers);
        if wire_changed
            || revisions.iter().any(|slot| {
                self.live
                    .table
                    .get(slot)
                    .is_some_and(|record| record.head() == "wire")
            })
        {
            self.wires = wire_slots(&self.live);
            wire_changed |= changed.iter().any(|slot| self.wires.contains(slot));
        }
        let rebuilt_slots = std::cell::OnceCell::new();
        let covered = |slot: i64| {
            self.units.reverse.contains_key(&slot)
                || old_container_covered.contains(&slot)
                || self.container_reverse.contains_key(&slot)
                || rebuilt_slots
                    .get_or_init(|| FaceUnit::slots(next_units.values()))
                    .contains(&slot)
        };
        let free_edges = std::cell::OnceCell::new();
        let old_covered = changed.iter().all(|&slot| {
            covered(slot)
                || (old_inert.contains(&slot)
                    && self.new_inert(
                        slot,
                        versions,
                        free_edges.get_or_init(|| self.free_edge_slots()),
                        covered,
                    ))
        });
        let old_edge_ownership: FastMap<_, _> = rebuilt
            .iter()
            .filter_map(|face| self.units.faces.get(face))
            .chain(next_units.values())
            .flat_map(|unit| unit.reached_edges.iter().copied())
            .filter(|slot| {
                self.saved_limit
                    .is_some_and(|limit| (1..limit).contains(slot))
            })
            .filter(|slot| {
                if revisions.contains(slot) {
                    old_changed_edges.contains(slot)
                } else {
                    self.live
                        .table
                        .get(slot)
                        .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                }
            })
            .map(|slot| (slot, self.units.edge_users.contains_key(&slot)))
            .collect();
        let orphan_containers = orphan_containers || !self.orphan_containers.is_empty();
        let saved_container_touched = !saved_containers.is_empty()
            && (saved_container_ref_changed
                || !saved_containers.is_disjoint(&container_keys)
                || saved_containers.iter().any(|slot| changed.contains(slot))
                || saved_containers.iter().any(|slot| {
                    self.live.table.get(slot).is_some_and(|record| {
                        [3, 5, 8]
                            .iter()
                            .filter_map(|&field| record.ref_at(field))
                            .any(|dep| changed.contains(&dep) || container_keys.contains(&dep))
                    })
                }));
        let pre_fallback =
            orphan_containers || saved_container_touched || wire_changed || !old_covered;
        if pre_fallback {
            self.units.replace(&rebuilt, next_units);
            let saved_ownership_changed = old_edge_ownership.iter().any(|(slot, was_reached)| {
                self.live
                    .table
                    .get(slot)
                    .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                    && *was_reached != self.units.edge_users.contains_key(slot)
            });
            let reason = if orphan_containers {
                "orphan-container"
            } else if saved_container_touched {
                "saved-free-containers"
            } else if saved_ownership_changed {
                "saved-edge-ownership"
            } else if wire_changed {
                "wire-change"
            } else {
                "uncovered-change"
            };
            return Some(self.replace_full_plan(ordinal, newer_ordinal, all, reason, diff, left));
        }
        let mut first = dirty.clone();
        first.extend(self.units.neighbours(&dirty));
        let old_first = self.units.slots(&first);
        let mut second = self.units.touching(&old_first);
        second.extend(&first);
        let mut tangled = self.units.tangled(&second);
        self.units.replace(&rebuilt, next_units);
        first.extend(self.units.neighbours(&dirty));
        let new_first = self.units.slots(&first);
        let mut keys = old_first;
        keys.extend(&new_first);
        second.extend(self.units.touching(&new_first));
        second.extend(first);
        tangled |= self.units.tangled(&second);
        let mut input = self.units.slots(&second);
        input.extend(self.units.context(&second));
        let saved_ownership_changed = old_edge_ownership.iter().any(|(slot, was_reached)| {
            self.live
                .table
                .get(slot)
                .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                && *was_reached != self.units.edge_users.contains_key(slot)
        });
        let reason = if saved_ownership_changed {
            Some("saved-edge-ownership")
        } else if tangled {
            Some("shared-loop-chain")
        } else if self.global_dependency(&input) {
            Some("global-dependency")
        } else if container_input.iter().any(|slot| {
            self.live.table.get(slot).is_some_and(|record| {
                record.head() == "shell"
                    && (record.ref_at(7).is_none() || !shell_nonempty(&self.live, record))
            })
        }) {
            Some("empty-shell")
        } else if container_input.iter().any(|slot| {
            self.saved_limit
                .is_some_and(|limit| (1..limit).contains(slot))
                && self
                    .live
                    .table
                    .get(slot)
                    .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                && self.units.edge_users.get(slot).is_some_and(|faces| {
                    !faces.iter().any(|face| {
                        self.units
                            .faces
                            .get(face)
                            .is_some_and(|unit| unit.is_subset(&container_input))
                    })
                })
        }) {
            Some("container-saved-edge")
        } else {
            None
        };
        if let Some(reason) = reason {
            return Some(self.replace_full_plan(ordinal, newer_ordinal, all, reason, diff, left));
        }
        let fast_containers = self.wires.is_empty()
            && container_input.iter().all(|slot| {
                self.live.table.get(slot).is_none_or(|record| {
                    !matches!(
                        record.head(),
                        "wire"
                            | "loop"
                            | "coedge"
                            | "tcoedge"
                            | "edge"
                            | "tedge"
                            | "vertex"
                            | "tvertex"
                    ) && (record.head() != "face"
                        || record
                            .ref_at(3)
                            .and_then(|next| self.live.table.get(&next))
                            .is_none_or(|next| next.head() == "face"))
                        && record
                            .ref_at(0)
                            .and_then(|attribute| self.live.table.get(&attribute))
                            .is_none_or(|attribute| attribute.name.ends_with("-attrib"))
                })
            });
        let live = |slots: &FastSlots| {
            slots
                .iter()
                .filter(|slot| self.live.table.contains_key(slot))
                .count()
        };
        let container_cost = if container_keys.is_empty() || fast_containers {
            0
        } else {
            work_units(live(&container_input))
        };
        if work_units(live(&input))
            .checked_add(container_cost)
            .is_none_or(|cost| cost > left)
        {
            return Some(Err(OverBudget));
        }
        let ordered_input = sorted_slots(&input);
        let input_records: Vec<&'a Record> = ordered_input
            .iter()
            .filter_map(|slot| self.live.table.get(slot).copied())
            .collect();
        let container = if container_keys.is_empty() {
            ParallelContainerPlan::None
        } else if fast_containers {
            let ordered_container_input = sorted_slots(&container_input);
            let records: Vec<&'a Record> = ordered_container_input
                .iter()
                .filter_map(|slot| self.live.table.get(slot).copied())
                .filter(|record| {
                    matches!(
                        record.head(),
                        "body" | "lump" | "region" | "shell" | "subshell" | "face"
                    ) || record.name.ends_with("-attrib")
                })
                .collect();
            let kept_faces: Vec<i64> = records
                .iter()
                .filter(|record| {
                    record.head() == "face"
                        && record.ref_at(5).is_some()
                        && record
                            .ref_at(7)
                            .is_some_and(|surface| self.live.table.contains_key(&surface))
                })
                .filter_map(|record| i64::try_from(record.index).ok())
                .collect();
            ParallelContainerPlan::Fast {
                records,
                kept_faces,
            }
        } else {
            let ordered_container_input = sorted_slots(&container_input);
            let records: Vec<&'a Record> = ordered_container_input
                .iter()
                .filter_map(|slot| self.live.table.get(slot).copied())
                .collect();
            ParallelContainerPlan::Complex { records }
        };
        let ordered_keys = sorted_slots(&keys);
        let ordered_container_keys = sorted_slots(&container_keys);
        Some(Ok(ParallelStepPlan::Incremental {
            ordinal,
            newer_ordinal,
            changed: all,
            restamped,
            input_records,
            container,
            ordered_keys,
            ordered_container_keys,
            diff,
        }))
    }

    /// The plan that decodes every live record again, unless it costs more
    /// than `left`.
    fn replace_full_plan(
        &self,
        ordinal: usize,
        newer_ordinal: usize,
        changed: Slots,
        reason: &'static str,
        diff: Vec<(i64, Option<i64>)>,
        left: usize,
    ) -> PlanStep<'a> {
        if work_units(self.live.table.len()) > left {
            return Err(OverBudget);
        }
        Ok(ParallelStepPlan::ReplaceFull {
            ordinal,
            newer_ordinal,
            changed,
            reason,
            records: self.ordered_records(),
            diff,
        })
    }

    /// Every live record, in slot order.
    fn ordered_records(&self) -> Vec<&'a Record> {
        let mut ordered: Vec<(i64, &'a Record)> = self
            .live
            .table
            .iter()
            .map(|(&slot, &record)| (slot, record))
            .collect();
        ordered.sort_unstable_by_key(|&(slot, _)| slot);
        ordered.into_iter().map(|(_, record)| record).collect()
    }

    /// Replace keyed rows and return the two sides of this transition.
    fn incremental(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        previous: &mut IndexedTopology,
        changed: &Slots,
        versions: &FastMap<i64, i64>,
        bytes: &[u8],
        stats: &mut Statistics,
    ) -> Result<Option<(AsmHistoricalTopology, AsmHistoricalTopology)>, cadmpeg_core::CodecError>
    {
        let (revisions, restamped): (Slots, Slots) = changed
            .iter()
            .partition(|&&slot| !self.same_content(slot, versions));
        let revisions = &revisions;
        let expanded = self.resolution_changes(revisions, versions);
        let changed = &expanded;
        let saved_containers: FastSlots = previous
            .bodies()
            .filter(|slot| {
                self.live
                    .table
                    .get(slot)
                    .is_none_or(|record| record.head() != "body")
            })
            .copied()
            .collect();
        let saved_container_ref_changed = saved_containers.iter().any(|slot| {
            self.live.table.get(slot).is_some_and(|record| {
                [3, 5, 8]
                    .iter()
                    .filter_map(|&field| record.ref_at(field))
                    .any(|dep| changed.contains(&dep))
            })
        });
        let orphan_containers = !self.orphan_containers.is_empty();
        let mut all_targets = self.attribute_targets(changed);
        let mut touched = self.units.touching(&all_targets);
        let old_changed_edges: FastSlots = revisions
            .iter()
            .filter(|slot| {
                self.live
                    .table
                    .get(slot)
                    .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
            })
            .copied()
            .collect();
        let mut affected_bodies = self.container_targets(changed);
        let reuse_containers = self.keeps_container_links(revisions, versions);
        let old_inert = self.old_inert(changed);
        let old_container_covered: FastSlots = changed
            .iter()
            .filter(|slot| self.container_reverse.contains_key(slot))
            .copied()
            .collect();
        let mut wire_changed = changed.iter().any(|slot| self.wires.contains(slot))
            || self.wire_roots_changed(changed, versions);
        if self.restamp(&restamped, versions).is_none()
            || self.update(revisions, versions).is_none()
        {
            return Ok(None);
        }
        let targets = self.attribute_targets(changed);
        touched.extend(self.units.touching(&targets));
        let mut rebuilt: FastSlots = touched.iter().map(|&(face, _)| face).collect();
        rebuilt.extend(
            targets
                .iter()
                .filter(|slot| {
                    self.live
                        .table
                        .get(slot)
                        .is_some_and(|record| record.head() == "face")
                })
                .copied(),
        );
        all_targets.extend(targets);
        let next_units = face_units(&self.live, &rebuilt);
        let mut dirty = Parts::default();
        for &face in &rebuilt {
            let old = self.units.faces.get(&face);
            let new = next_units.get(&face);
            let whole = !old.zip(new).is_some_and(|(old, new)| old.same_split(new));
            for unit in old.into_iter().chain(new) {
                for (&anchor, own) in &unit.parts {
                    if whole || meets(own, &all_targets) {
                        dirty.insert((face, anchor));
                    }
                }
            }
        }
        affected_bodies.extend(self.container_targets(changed));
        let (container_keys, container_input) =
            self.update_containers(affected_bodies, reuse_containers);
        if wire_changed
            || revisions.iter().any(|slot| {
                self.live
                    .table
                    .get(slot)
                    .is_some_and(|record| record.head() == "wire")
            })
        {
            self.wires = wire_slots(&self.live);
            wire_changed |= changed.iter().any(|slot| self.wires.contains(slot));
        }
        let rebuilt_slots = std::cell::OnceCell::new();
        let covered = |slot: i64| {
            self.units.reverse.contains_key(&slot)
                || old_container_covered.contains(&slot)
                || self.container_reverse.contains_key(&slot)
                || rebuilt_slots
                    .get_or_init(|| FaceUnit::slots(next_units.values()))
                    .contains(&slot)
        };
        let free_edges = std::cell::OnceCell::new();
        let old_covered = changed.iter().all(|&slot| {
            covered(slot)
                || (old_inert.contains(&slot)
                    && self.new_inert(
                        slot,
                        versions,
                        free_edges.get_or_init(|| self.free_edge_slots()),
                        covered,
                    ))
        });
        // Only a rebuilt face unit can change an edge's face ownership.
        let old_edge_ownership: FastMap<_, _> = rebuilt
            .iter()
            .filter_map(|face| self.units.faces.get(face))
            .chain(next_units.values())
            .flat_map(|unit| unit.reached_edges.iter().copied())
            .filter(|slot| {
                self.saved_limit
                    .is_some_and(|limit| (1..limit).contains(slot))
            })
            .filter(|slot| {
                if revisions.contains(slot) {
                    old_changed_edges.contains(slot)
                } else {
                    self.live
                        .table
                        .get(slot)
                        .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                }
            })
            .map(|slot| (slot, self.units.edge_users.contains_key(&slot)))
            .collect();
        let mut first = dirty.clone();
        first.extend(self.units.neighbours(&dirty));
        let old_first = self.units.slots(&first);
        let mut second = self.units.touching(&old_first);
        second.extend(&first);
        let mut tangled = self.units.tangled(&second);
        self.units.replace(&rebuilt, next_units);
        first.extend(self.units.neighbours(&dirty));
        // A B-side neighbour may have A-side neighbours absent from the first
        // expansion. Its unchanged unit is already present in both indexes.
        let new_first = self.units.slots(&first);
        let mut keys = old_first;
        keys.extend(&new_first);
        second.extend(self.units.touching(&new_first));
        second.extend(first);
        tangled |= self.units.tangled(&second);
        let mut input = self.units.slots(&second);
        input.extend(self.units.context(&second));
        let saved_ownership_changed = old_edge_ownership.iter().any(|(slot, was_reached)| {
            self.live
                .table
                .get(slot)
                .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                && *was_reached != self.units.edge_users.contains_key(slot)
        });
        let orphan_containers = orphan_containers || !self.orphan_containers.is_empty();
        let saved_container_touched = !saved_containers.is_empty()
            && (saved_container_ref_changed
                || !saved_containers.is_disjoint(&container_keys)
                || saved_containers.iter().any(|slot| changed.contains(slot))
                || saved_containers.iter().any(|slot| {
                    self.live.table.get(slot).is_some_and(|record| {
                        [3, 5, 8]
                            .iter()
                            .filter_map(|&field| record.ref_at(field))
                            .any(|dep| changed.contains(&dep) || container_keys.contains(&dep))
                    })
                }));
        let reason = if orphan_containers {
            Some("orphan-container")
        } else if saved_container_touched {
            Some("saved-free-containers")
        } else if saved_ownership_changed {
            Some("saved-edge-ownership")
        } else if wire_changed {
            Some("wire-change")
        } else if !old_covered {
            Some("uncovered-change")
        } else if tangled {
            Some("shared-loop-chain")
        } else if self.global_dependency(&input) {
            Some("global-dependency")
        } else if container_input.iter().any(|slot| {
            self.live.table.get(slot).is_some_and(|record| {
                record.head() == "shell"
                    && (record.ref_at(7).is_none() || !shell_nonempty(&self.live, record))
            })
        }) {
            Some("empty-shell")
        } else if container_input.iter().any(|slot| {
            self.saved_limit
                .is_some_and(|limit| (1..limit).contains(slot))
                && self
                    .live
                    .table
                    .get(slot)
                    .is_some_and(|record| matches!(record.head(), "edge" | "tedge"))
                && self.units.edge_users.get(slot).is_some_and(|faces| {
                    !faces.iter().any(|face| {
                        self.units
                            .faces
                            .get(face)
                            .is_some_and(|unit| unit.is_subset(&container_input))
                    })
                })
        }) {
            Some("container-saved-edge")
        } else {
            None
        };
        if let Some(reason) = reason {
            *stats.fallbacks.entry(reason).or_default() += 1;
            return self.replace_full(ctx, previous, bytes, stats);
        }
        if self.source_subtypes.is_none() && self.subtype_table.is_none() {
            let definitions = self
                .definitions
                .iter()
                .map(|definition| (definition.tokens.clone(), definition.position))
                .collect();
            let version = self.header.and_then(|h| h.save_format_version).or_else(|| {
                cadmpeg_asm::asm_header::parse(bytes).and_then(|h| h.metadata.save_format_version)
            });
            self.subtype_table = Some(
                cadmpeg_asm::nurbs::toks::SubtypeTable::from_definitions(definitions)
                    .with_save_format_version(version),
            );
        }
        let ordered_input = sorted_slots(&input);
        let Some(part) = decode_ordered_slots(
            ctx,
            &self.live,
            &ordered_input,
            bytes,
            &DecodeSlotsEnv {
                header: self.header,
                work: self.work,
                subtypes: self.source_subtypes.or(self.subtype_table.as_ref()),
            },
            stats,
        )?
        else {
            *stats.fallbacks.entry("subset-decode").or_default() += 1;
            return self.replace_full(ctx, previous, bytes, stats);
        };
        let fast_containers = self.wires.is_empty()
            && container_input.iter().all(|slot| {
                self.live.table.get(slot).is_none_or(|record| {
                    !matches!(
                        record.head(),
                        "wire"
                            | "loop"
                            | "coedge"
                            | "tcoedge"
                            | "edge"
                            | "tedge"
                            | "vertex"
                            | "tvertex"
                    ) && (record.head() != "face"
                        || record
                            .ref_at(3)
                            .and_then(|next| self.live.table.get(&next))
                            .is_none_or(|next| next.head() == "face"))
                        && record
                            .ref_at(0)
                            .and_then(|attribute| self.live.table.get(&attribute))
                            .is_none_or(|attribute| attribute.name.ends_with("-attrib"))
                })
            });
        let container_part = if container_keys.is_empty() {
            None
        } else if fast_containers {
            let ordered_container_input = sorted_slots(&container_input);
            match container_rows(ctx, &self.live, &ordered_container_input, bytes) {
                Ok(Some(part)) => Some(part),
                Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Err(error),
                Ok(None) | Err(_) => {
                    *stats.fallbacks.entry("container-decode").or_default() += 1;
                    return self.replace_full(ctx, previous, bytes, stats);
                }
            }
        } else {
            *stats
                .fallbacks
                .entry("container-complex-decode")
                .or_default() += 1;
            let ordered_container_input = sorted_slots(&container_input);
            let Some(part) = decode_ordered_slots(
                ctx,
                &self.live,
                &ordered_container_input,
                bytes,
                &DecodeSlotsEnv {
                    header: self.header,
                    work: self.work,
                    subtypes: self.source_subtypes.or(self.subtype_table.as_ref()),
                },
                stats,
            )?
            else {
                *stats.fallbacks.entry("container-decode").or_default() += 1;
                return self.replace_full(ctx, previous, bytes, stats);
            };
            Some(part)
        };
        // Restamped rows are unchanged, but their versions still enter the transition.
        let ordered_keys = sorted_slots(&keys);
        let ordered_container_keys = sorted_slots(&container_keys);
        let ordered_shown = if restamped.is_empty() {
            None
        } else {
            let mut shown = keys;
            shown.extend(&restamped);
            Some(sorted_slots(&shown))
        };
        let ordered_shown_containers = if restamped.is_empty() {
            None
        } else {
            let mut shown_containers = container_keys;
            shown_containers.extend(&restamped);
            Some(sorted_slots(&shown_containers))
        };
        let shown_slice = ordered_shown.as_deref().unwrap_or(&ordered_keys);
        let shown_containers_slice = ordered_shown_containers
            .as_deref()
            .unwrap_or(&ordered_container_keys);
        let mut prior = previous.project(shown_slice, false);
        let containers = previous.project(shown_containers_slice, true);
        append_containers(&mut prior, containers);
        previous.replace(part, &ordered_keys, false);
        if let Some(part) = container_part {
            previous.replace(part, &ordered_container_keys, true);
        }
        let mut older = previous.project(shown_slice, false);
        append_containers(&mut older, previous.project(shown_containers_slice, true));
        Ok(Some((older, prior)))
    }

    fn replace_full(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        previous: &mut IndexedTopology,
        bytes: &[u8],
        stats: &mut Statistics,
    ) -> Result<Option<(AsmHistoricalTopology, AsmHistoricalTopology)>, cadmpeg_core::CodecError>
    {
        let Some(topology) = self.full(ctx, bytes, stats)? else {
            return Ok(None);
        };
        let prior = std::mem::replace(previous, topology.clone().into()).materialize();
        Ok(Some((topology, prior)))
    }

    /// Whether a record of `input` is a container, or depends on a record
    /// outside `input` that a partial decode of `input` would not see.
    fn global_dependency(&self, input: &FastSlots) -> bool {
        let global = input.iter().any(|&slot| {
            let Some(record) = self.live.table.get(&slot) else {
                return false;
            };
            if matches!(
                record.head(),
                "body" | "lump" | "region" | "shell" | "subshell" | "wire"
            ) {
                return true;
            }
            // Shared attributes must retain the global record-order winner.
            if record.name.ends_with("-attrib") {
                return self
                    .live
                    .incoming
                    .get(&slot)
                    .is_some_and(|owners| owners.iter().any(|owner| !input.contains(owner)));
            }
            let Some(readers) = self.live.readers.get(&slot) else {
                return false;
            };
            // classify_edge_curve_senses also sees saved and wire-only edges.
            readers
                .edges
                .iter()
                .any(|edge| !self.units.edge_users.contains_key(edge))
                || readers
                    .vertices
                    .iter()
                    .any(|vertex| !self.units.reverse.contains_key(vertex))
                || readers
                    .first_field
                    .iter()
                    .any(|owner| !input.contains(owner))
        });
        #[cfg(test)]
        assert_eq!(global, self.scanned_global_dependency(input));
        global
    }

    /// [`Self::global_dependency`] from every owner of every slot.
    #[cfg(test)]
    fn scanned_global_dependency(&self, input: &FastSlots) -> bool {
        input.iter().any(|&slot| {
            let Some(record) = self.live.table.get(&slot) else {
                return false;
            };
            if matches!(
                record.head(),
                "body" | "lump" | "region" | "shell" | "subshell" | "wire"
            ) {
                return true;
            }
            let Some(owners) = self.live.incoming.get(&slot) else {
                return false;
            };
            // Shared attributes must retain the global record-order winner.
            if record.name.ends_with("-attrib") {
                return owners.iter().any(|owner| !input.contains(owner));
            }
            owners.iter().any(|owner| {
                let Some(candidate) = self.live.table.get(owner) else {
                    return false;
                };
                match candidate.head() {
                    // classify_edge_curve_senses also sees saved and wire-only edges.
                    "edge" | "tedge"
                        if !self.units.edge_users.contains_key(owner)
                            && edge_refers_to(candidate, slot) =>
                    {
                        return true;
                    }
                    "vertex" | "tvertex" if !self.units.reverse.contains_key(owner) => {
                        return true;
                    }
                    _ => {}
                }
                !input.contains(owner) && candidate.ref_at(0) == Some(slot)
            })
        })
    }

    fn full(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        bytes: &[u8],
        stats: &mut Statistics,
    ) -> Result<Option<AsmHistoricalTopology>, cadmpeg_core::CodecError> {
        let mut ordered: Vec<i64> = self.live.table.keys().copied().collect();
        ordered.sort_unstable();
        decode_ordered_slots(
            ctx,
            &self.live,
            &ordered,
            bytes,
            &DecodeSlotsEnv {
                header: self.header,
                work: self.work,
                subtypes: self.source_subtypes,
            },
            stats,
        )
    }
}

/// Whether field 3, 5 or 8 of an edge record refers to `slot`.
#[cfg(test)]
fn edge_refers_to(edge: &Record, slot: i64) -> bool {
    edge.chunks().take(9).enumerate().any(|(field, token)| {
        matches!(field, 3 | 5 | 8)
            && matches!(token, Token::Ref(target) if *target >= 0 && *target == slot)
    })
}

/// Avoid scratch retention by proving that each shell emits a container row.
fn shell_nonempty(live: &Live<'_>, shell: &Record) -> bool {
    let mut face_roots = shell.ref_at(5).into_iter().collect::<Vec<_>>();
    let mut wires = shell.ref_at(6).into_iter().collect::<Vec<_>>();
    let mut subshells = shell.ref_at(4).into_iter().collect::<Vec<_>>();
    let mut visited = FastSlots::default();
    while let Some(slot) = subshells.pop() {
        if !visited.insert(slot) {
            return false;
        }
        if let Some(record) = live
            .table
            .get(&slot)
            .filter(|record| record.head() == "subshell")
        {
            face_roots.extend(record.ref_at(6));
            wires.extend(record.ref_at(7));
            subshells.extend(record.ref_at(4));
            subshells.extend(record.ref_at(5));
        } else {
            return false;
        }
    }
    for mut current in face_roots.into_iter().map(Some) {
        let mut visited = FastSlots::default();
        while let Some(slot) = current {
            if !visited.insert(slot) {
                break;
            }
            let Some(record) = live.table.get(&slot) else {
                break;
            };
            if record.head() == "face"
                && record.ref_at(5).is_some()
                && record
                    .ref_at(7)
                    .is_some_and(|surface| live.table.contains_key(&surface))
            {
                return true;
            }
            current = record.ref_at(3);
        }
    }
    for mut current in wires.into_iter().map(Some) {
        let mut visited = FastSlots::default();
        while let Some(slot) = current {
            if !visited.insert(slot) {
                break;
            }
            let Some(wire) = live
                .table
                .get(&slot)
                .filter(|record| record.head() == "wire")
            else {
                break;
            };
            let mut coedge = wire.ref_at(4);
            let mut coedges = FastSlots::default();
            while let Some(slot) = coedge {
                if !coedges.insert(slot) {
                    break;
                }
                let Some(record) = live
                    .table
                    .get(&slot)
                    .filter(|record| matches!(record.head(), "coedge" | "tcoedge"))
                else {
                    break;
                };
                if record.ref_at(6).is_some() {
                    return true;
                }
                coedge = record.ref_at(3);
            }
            if wire.ref_at(4).is_none()
                && wire
                    .ref_at(6)
                    .and_then(|slot| live.table.get(&slot))
                    .is_some_and(|record| matches!(record.head(), "vertex" | "tvertex"))
            {
                return true;
            }
            current = wire.ref_at(3);
        }
    }
    false
}

/// Wire reachability affects non-container rows, which the container splice
/// omits. Shells and subshells start the walks; `Binder::wire_roots_changed`
/// tracks them.
fn wire_slots(live: &Live<'_>) -> FastSlots {
    let mut unit = FastSlots::default();
    let mut pending = live.kind("wire").collect::<Vec<_>>();
    while let Some(slot) = pending.pop() {
        if !unit.insert(slot) {
            continue;
        }
        let Some(record) = live.table.get(&slot) else {
            continue;
        };
        let fields: &[usize] = match record.head() {
            "wire" => &[0, 3, 4, 6],
            "coedge" | "tcoedge" => &[0, 3, 6],
            "edge" | "tedge" => &[0, 3, 5, 8],
            "vertex" | "tvertex" => {
                if matches!(record.chunk(4), Some(Token::Long(_))) {
                    &[0, 5]
                } else {
                    &[0, 4]
                }
            }
            "body" | "lump" | "region" | "shell" | "subshell" | "face" | "loop" => &[],
            _ => {
                pending.extend(record.tokens.iter().filter_map(|token| match token {
                    Token::Ref(slot) if *slot >= 0 => Some(*slot),
                    _ => None,
                }));
                &[]
            }
        };
        for &field in fields {
            pending.extend(record.ref_at(field));
        }
        pending.extend(live.attributes.get(&slot).into_iter().flatten().copied());
    }
    unit
}

#[cfg(test)]
mod tests;

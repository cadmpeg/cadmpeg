// SPDX-License-Identifier: Apache-2.0
//! States as records: the extent of a current state, an evaluation's state
//! resolved through its chain of bases, and a delta composed with its base's
//! (§5.4, §5.5).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{malformed, EditError};
use crate::design::evaluation::{CurrentState, Evaluation, StateBase, StateContent, StateDelta};
use crate::design::ids::EvaluationId;
use crate::design::names::NameEntry;
use crate::design::refs::{EntityRef, Position, RecordRef};
use crate::design::selection::OccurrencePath;
use crate::document::Topology;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::index::identities::FastBuildHasher;
use crate::schema::{ArenaRecord, EntitySchema};
use crate::transform::Transform;
use crate::CadIr;

#[cfg(test)]
mod strings;

/// Calls `$apply!` with every arena of `Topology` and its `RecordRef` arm.
macro_rules! topology_arenas {
    ($apply:ident) => {
        $apply! {
            bodies Body, regions Region, shells Shell, faces Face, loops Loop,
            coedges Coedge, edges Edge, vertices Vertex, points Point,
            surfaces Surface, curves Curve, subds Subd, pcurves Pcurve,
            procedural_surfaces ProceduralSurface, procedural_curves ProceduralCurve
        }
    };
}

pub(super) use topology_arenas;

/// The id a record reference names.
pub(crate) fn record_ref_id(record: &RecordRef) -> &str {
    macro_rules! arms {
        ($($field:ident $arm:ident),*) => {
            match record { $(RecordRef::$arm(id) => id.as_str(),)* }
        };
    }
    topology_arenas!(arms)
}

/// A reference to each record of a topology.
pub(crate) fn record_refs(topology: &Topology) -> Vec<RecordRef> {
    let mut found = Vec::new();
    macro_rules! refer {
        ($($field:ident $arm:ident),*) => {
            $(found.extend(topology.$field.iter().map(|record| RecordRef::$arm(record.id.clone())));)*
        };
    }
    topology_arenas!(refer);
    found
}

/// Every record id of a topology.
pub(crate) fn ids(topology: &Topology) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    macro_rules! collect {
        ($($field:ident $arm:ident),*) => {
            $(found.extend(topology.$field.iter().map(|record| record.record_identity().to_owned()));)*
        };
    }
    topology_arenas!(collect);
    found
}

/// The records of a topology whose ids `keep` holds.
pub(crate) fn select(topology: &Topology, keep: &BTreeSet<String>) -> Topology {
    select_where(topology, |id| keep.contains(id))
}

/// The records of a topology whose ids `keep` accepts.
fn select_where(topology: &Topology, keep: impl Fn(&str) -> bool) -> Topology {
    let mut selected = Topology::default();
    macro_rules! copy {
        ($($field:ident $arm:ident),*) => {
            $(selected.$field = topology.$field.iter()
                .filter(|record| keep(record.record_identity()))
                .cloned()
                .collect();)*
        };
    }
    topology_arenas!(copy);
    selected
}

/// The records of `state` that `base` does not hold with equal content, and a
/// reference to each record of `base` whose id `state` does not hold, each in
/// arena order. A changed procedural construction also needs its carrier
/// (§3.3). A changed carrier that writes a solved cache also needs its
/// construction.
pub(crate) fn difference(state: &Topology, base: &Topology) -> (Topology, Vec<RecordRef>) {
    let mut records = Topology::default();
    let mut removed = Vec::new();
    macro_rules! differ {
        ($($field:ident $arm:ident),*) => {
            $(records.$field = differ_arena(&state.$field, &base.$field, &mut removed, |record| {
                RecordRef::$arm(record.id.clone())
            });)*
        };
    }
    topology_arenas!(differ);

    macro_rules! carry_procedural_pairs {
        ($carriers:ident, $constructions:ident) => {
            if !state.$constructions.is_empty()
                && (!records.$carriers.is_empty() || !records.$constructions.is_empty())
            {
                let carriers: BTreeSet<_> = records.$carriers.iter().map(|row| &row.id).collect();
                let constructions: BTreeSet<_> =
                    records.$constructions.iter().map(|row| &row.id).collect();
                let mut missing_carriers = Vec::new();
                let mut needed_constructions = BTreeSet::new();
                for carrier in &state.$carriers {
                    let Some(construction) = carrier.geometry.procedural_construction() else {
                        continue;
                    };
                    if carriers.contains(&carrier.id) {
                        if carrier.geometry.solved_cache().is_some()
                            && !constructions.contains(construction)
                        {
                            needed_constructions.insert(construction);
                        }
                    } else if constructions.contains(construction) {
                        missing_carriers.push(carrier.clone());
                    }
                }
                if !missing_carriers.is_empty() {
                    records.$carriers.extend(missing_carriers);
                    records.$carriers.sort_unstable_by(|a, b| a.id.cmp(&b.id));
                }
                if !needed_constructions.is_empty() {
                    records.$constructions.extend(
                        state
                            .$constructions
                            .iter()
                            .filter(|row| needed_constructions.contains(&row.id))
                            .cloned(),
                    );
                    records
                        .$constructions
                        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
                }
            }
        };
    }
    carry_procedural_pairs!(curves, procedural_curves);
    carry_procedural_pairs!(surfaces, procedural_surfaces);
    (records, removed)
}

/// The records of `state` that `base` does not hold with equal content, in
/// `state`'s order; appends to `removed` a reference to each record of `base`
/// whose id `state` does not hold, in `base`'s order. Arenas whose ids
/// strictly ascend, as a held state's do, are walked together; others are
/// looked up by id, where the last record of an id in `base` is the one held.
fn differ_arena<T: ArenaRecord + PartialEq + Clone>(
    state: &[T],
    base: &[T],
    removed: &mut Vec<RecordRef>,
    refer: impl Fn(&T) -> RecordRef,
) -> Vec<T> {
    let ascending = |records: &[T]| {
        records
            .windows(2)
            .all(|pair| pair[0].record_identity() < pair[1].record_identity())
    };
    if ascending(state) && ascending(base) {
        let mut records = Vec::new();
        let mut held = base.iter().peekable();
        for record in state {
            let id = record.record_identity();
            while let Some(old) = held.next_if(|old| old.record_identity() < id) {
                removed.push(refer(old));
            }
            match held.next_if(|old| old.record_identity() == id) {
                Some(old) if old == record => {}
                _ => records.push(record.clone()),
            }
        }
        removed.extend(held.map(refer));
        return records;
    }
    let held: BTreeMap<&str, &T> = base
        .iter()
        .map(|record| (record.record_identity(), record))
        .collect();
    let kept: BTreeSet<&str> = state.iter().map(ArenaRecord::record_identity).collect();
    removed.extend(
        base.iter()
            .filter(|record| !kept.contains(record.record_identity()))
            .map(refer),
    );
    state
        .iter()
        .filter(|record| held.get(record.record_identity()) != Some(record))
        .cloned()
        .collect()
}

/// Removes the records whose ids `drop` holds.
pub(super) fn remove(topology: &mut Topology, drop: &BTreeSet<String>) {
    if drop.is_empty() {
        return;
    }
    macro_rules! retain {
        ($($field:ident $arm:ident),*) => {
            $(topology.$field.retain(|record| !drop.contains(record.record_identity()));)*
        };
    }
    topology_arenas!(retain);
}

/// Inserts each record of `records`, or replaces the record of the same id.
pub(crate) fn upsert(topology: &mut Topology, records: Topology) {
    macro_rules! merge {
        ($($field:ident $arm:ident),*) => {
            $(
                if !records.$field.is_empty() {
                    let mut at: BTreeMap<String, usize> = topology.$field.iter().enumerate()
                        .map(|(index, record)| (record.record_identity().to_owned(), index))
                        .collect();
                    for record in records.$field {
                        match at.get(record.record_identity()) {
                            Some(&index) => topology.$field[index] = record,
                            None => {
                                at.insert(record.record_identity().to_owned(), topology.$field.len());
                                topology.$field.push(record);
                            }
                        }
                    }
                }
            )*
        };
    }
    topology_arenas!(merge);
}

/// The ids of the records the bodies reach: each body, the records whose
/// parent pointer names a reached record (a region's body, a shell's region,
/// a face's shell, a loop's face, a coedge's loop), and every record a
/// reached record names in any other field.
pub(crate) fn reached(
    topology: &Topology,
    bodies: &[BodyId],
) -> Result<BTreeSet<String>, EditError> {
    Ok(reach(topology, bodies)?
        .held
        .into_iter()
        .map(str::to_owned)
        .collect())
}

/// A topology record as the reach walk reads it: the ids its typed
/// reference fields name, other than its own, and its parent pointer.
trait Reaching {
    fn names(
        &self,
        ctx: &DecodeContext<'_>,
        visit: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError>;

    fn parent(&self) -> Option<&str> {
        None
    }
}

macro_rules! reaching {
    ($($type:ty $(=> $parent:ident)?),* $(,)?) => {$(
        impl Reaching for $type {
            fn names(
                &self,
                ctx: &DecodeContext<'_>,
                visit: &mut dyn FnMut(&str) -> Result<(), CodecError>,
            ) -> Result<(), CodecError> {
                EntitySchema::visit_references(self, ctx, visit)
            }
            $(fn parent(&self) -> Option<&str> {
                Some(self.$parent.as_str())
            })?
        }
    )*};
}

reaching!(
    crate::topology::Body,
    crate::topology::Region => body,
    crate::topology::Shell => region,
    crate::topology::Face => shell,
    crate::topology::Loop => face,
    crate::topology::Coedge => owner_loop,
    crate::topology::Edge,
    crate::topology::Vertex,
    crate::topology::Point,
    crate::geometry::Surface,
    crate::geometry::Curve,
    crate::subd::SubdSurface,
    crate::geometry::pcurve::Pcurve,
    crate::geometry::ProceduralSurface,
    crate::geometry::ProceduralCurve,
);

/// [`reached`], borrowing the ids from `topology`. A record names each id
/// its typed reference fields hold other than its own; of several records
/// of one id, the last in arena order names for it.
fn reach<'t>(topology: &'t Topology, bodies: &[BodyId]) -> Result<Reach<'t>, EditError> {
    reach_in_blocks(topology, bodies, REACH_BLOCK)
}

/// [`reach`], also returning the number of identity hashes performed.
pub(super) fn reach_counted<'t>(
    topology: &'t Topology,
    bodies: &[BodyId],
) -> Result<(HashSet<&'t str, FastBuildHasher>, usize), EditError> {
    if bodies.is_empty() {
        return Ok((HashSet::default(), 0));
    }
    let reached = reach(topology, bodies)?;
    Ok((reached.held, reached.hashed))
}

/// [`reach`], reading the names of `block` records in each task.
fn reach_in_blocks<'t>(
    topology: &'t Topology,
    bodies: &[BodyId],
    block: usize,
) -> Result<Reach<'t>, EditError> {
    struct Indexed<'t> {
        id: &'t str,
        record: &'t (dyn Reaching + Sync),
        parent: Option<&'t str>,
    }
    let mut count = 0;
    macro_rules! count {
        ($($field:ident $arm:ident),*) => {
            $(count += topology.$field.len();)*
        };
    }
    topology_arenas!(count);
    if bodies.is_empty() {
        return Ok(Reach {
            whole: count == 0,
            held: HashSet::default(),
            hashed: 0,
        });
    }
    let mut hashed = 0_usize;
    let mut slots: HashMap<&str, usize, FastBuildHasher> =
        HashMap::with_capacity_and_hasher(count, FastBuildHasher::default());
    let mut indexed: Vec<Indexed<'t>> = Vec::with_capacity(count);
    // The parent pointers of records that a later record of the same id
    // replaced in `slots`.
    let mut replaced: HashSet<(&str, &str), FastBuildHasher> = HashSet::default();
    let mut index = |id: &'t str, record: &'t (dyn Reaching + Sync)| {
        hashed += 1;
        let entry = Indexed {
            id,
            record,
            parent: record.parent(),
        };
        match slots.entry(id) {
            std::collections::hash_map::Entry::Occupied(slot) => {
                let old = std::mem::replace(&mut indexed[*slot.get()], entry);
                if let Some(old) = old.parent {
                    replaced.insert((id, old));
                }
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(indexed.len());
                indexed.push(entry);
            }
        }
    };
    macro_rules! index {
        ($($field:ident $arm:ident),*) => {
            $(for record in &topology.$field {
                index(record.record_identity(), record);
            })*
        };
    }
    topology_arenas!(index);
    let mut children: HashMap<&str, Vec<&str>, FastBuildHasher> =
        HashMap::with_capacity_and_hasher(count / 2, FastBuildHasher::default());
    macro_rules! adopt {
        ($arena:ident, $parent:ident) => {
            for record in &topology.$arena {
                hashed += 2;
                children
                    .entry(record.$parent.as_str())
                    .or_default()
                    .push(record.id.as_str());
            }
        };
    }
    adopt!(regions, body);
    adopt!(shells, region);
    adopt!(faces, shell);
    adopt!(loops, face);
    adopt!(coedges, owner_loop);
    let blocks = indexed.chunks(block).collect::<Vec<_>>();
    let named = |block: &[Indexed<'t>]| -> Named<'t> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let session = || DecodeContext::from_root_bytes(&[], &arena, &policy).map(|(ctx, _)| ctx);
        let mut ctx = session()?;
        let mut ends = Vec::with_capacity(block.len());
        let mut names = Vec::new();
        let mut failed = Vec::new();
        for (at, Indexed { id, record, parent }) in block.iter().enumerate() {
            let visited = record.names(&ctx, &mut |text| {
                if let Some((&named, _)) = slots.get_key_value(text) {
                    if *parent != Some(named) && !replaced.contains(&(*id, named)) {
                        names.push(named);
                    }
                }
                Ok(())
            });
            if let Err(error) = visited {
                failed.push((at, error));
                // A refusal fuses the session; the next record reads in a new one.
                ctx = session()?;
            }
            ends.push(names.len());
        }
        Ok(NamedBlock {
            ends,
            names,
            failed,
        })
    };
    let ordered = cadmpeg_core::parallelism::Schedule::default().ordered(
        blocks.len(),
        |at| named(blocks[at]),
        || Some(()),
        |(), at| named(blocks[at]),
    );
    let named = ordered
        .serial
        .into_iter()
        .chain(ordered.parallel)
        .collect::<Result<Vec<_>, _>>()
        .map_err(malformed)?;
    let mut held = HashSet::with_capacity_and_hasher(count, FastBuildHasher::default());
    let mut stack: Vec<&str> = bodies
        .iter()
        .filter_map(|body| {
            hashed += 1;
            slots.get_key_value(body.as_str()).map(|(id, _)| *id)
        })
        .collect();
    while let Some(id) = stack.pop() {
        hashed += 1;
        if !held.insert(id) {
            continue;
        }
        hashed += 1;
        if let Some(items) = children.get(id) {
            stack.extend(items);
        }
        hashed += 1;
        let slot = slots[id];
        let (names, at) = (&named[slot / block], slot % block);
        if let Some((_, error)) = names.failed.iter().find(|(failed, _)| *failed == at) {
            return Err(malformed(error));
        }
        let start = at.checked_sub(1).map_or(0, |before| names.ends[before]);
        stack.extend(&names.names[start..names.ends[at]]);
    }
    Ok(Reach {
        whole: held.len() == slots.len(),
        held,
        hashed,
    })
}

/// Records of the reach index whose names one task reads.
const REACH_BLOCK: usize = 512;

/// The ids each record of one block of the reach index names, in record
/// order: the names of record `at` end at `ends[at]`. `failed` holds the
/// records whose names could not be read.
struct NamedBlock<'t> {
    ends: Vec<usize>,
    names: Vec<&'t str>,
    failed: Vec<(usize, CodecError)>,
}

type Named<'t> = Result<NamedBlock<'t>, CodecError>;

/// The ids some bodies reach.
struct Reach<'t> {
    held: HashSet<&'t str, FastBuildHasher>,
    /// Whether every id of the topology is reached.
    whole: bool,
    /// Number of identity hashes performed during the walk.
    hashed: usize,
}

/// A state as records and maps.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct State {
    pub(super) records: Topology,
    pub(super) names: BTreeMap<EntityRef, NameEntry>,
    pub(super) owners: BTreeMap<BodyId, ProductDefinitionId>,
    pub(super) members: BTreeMap<OccurrenceId, ProductDefinitionId>,
    pub(super) instance_bodies: BTreeMap<OccurrencePath, Vec<BodyId>>,
    pub(super) poses: BTreeMap<OccurrencePath, Transform>,
}

pub(super) fn apply_map<K: Ord + Clone, V: Clone>(
    target: &mut BTreeMap<K, V>,
    delta: &BTreeMap<K, Option<V>>,
) {
    for (key, value) in delta {
        match value {
            Some(value) => {
                target.insert(key.clone(), value.clone());
            }
            None => {
                target.remove(key);
            }
        }
    }
}

fn set_all<K: Ord + Clone, V: Clone>(map: &BTreeMap<K, V>) -> BTreeMap<K, Option<V>> {
    map.iter()
        .map(|(key, value)| (key.clone(), Some(value.clone())))
        .collect()
}

impl State {
    /// The state as a delta over `Empty`.
    pub(super) fn delta(&self) -> StateDelta {
        StateDelta {
            records: self.records.clone(),
            removed: Vec::new(),
            names: set_all(&self.names),
            owners: set_all(&self.owners),
            members: set_all(&self.members),
            instance_bodies: set_all(&self.instance_bodies),
            poses: set_all(&self.poses),
        }
    }

    fn apply(&mut self, delta: &StateDelta) {
        let removed: BTreeSet<String> = delta
            .removed
            .iter()
            .map(|record| record_ref_id(record).to_owned())
            .collect();
        remove(&mut self.records, &removed);
        upsert(&mut self.records, delta.records.clone());
        apply_map(&mut self.names, &delta.names);
        apply_map(&mut self.owners, &delta.owners);
        apply_map(&mut self.members, &delta.members);
        apply_map(&mut self.instance_bodies, &delta.instance_bodies);
        apply_map(&mut self.poses, &delta.poses);
    }
}

/// `second` applied after `first`, as one delta over `first`'s base, whose
/// records are `base_ids`.
pub(super) fn compose(
    first: &StateDelta,
    second: &StateDelta,
    base_ids: &BTreeSet<String>,
) -> StateDelta {
    let mut records = first.records.clone();
    let second_removed: BTreeSet<String> = second
        .removed
        .iter()
        .map(|record| record_ref_id(record).to_owned())
        .collect();
    remove(&mut records, &second_removed);
    upsert(&mut records, second.records.clone());
    let inserted = ids(&records);
    let mut removed = Vec::new();
    let mut seen = BTreeSet::new();
    for record in first.removed.iter().chain(&second.removed) {
        let id = record_ref_id(record);
        if base_ids.contains(id) && !inserted.contains(id) && seen.insert(id.to_owned()) {
            removed.push(record.clone());
        }
    }
    let mut composed = StateDelta {
        records,
        removed,
        ..first.clone()
    };
    composed.names.extend(second.names.clone());
    composed.owners.extend(second.owners.clone());
    composed.members.extend(second.members.clone());
    composed
        .instance_bodies
        .extend(second.instance_bodies.clone());
    composed.poses.extend(second.poses.clone());
    composed
}

impl CadIr {
    /// The ids that the records of `state` reference and that keep `state`
    /// from closing as the state of an evaluation of this document (§5.4):
    /// each id that `state` does not hold and that is a `Topology` record of
    /// the document, no record of it, or one of `own`, the records the state
    /// holds outside its topology, which the caller compares with the
    /// document's records of those ids.
    ///
    /// # Errors
    ///
    /// Returns a codec error where `ctx` refuses the work.
    pub fn open_references(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        state: &Topology,
        own: &BTreeSet<&str>,
    ) -> Result<BTreeSet<String>, cadmpeg_core::CodecError> {
        use crate::schema::rewrite::typed::RewriteIdentities;

        let mut held = BTreeSet::new();
        let mut topology = BTreeSet::new();
        let deltas = self
            .design
            .evaluations
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref())
            .map(|content| &content.delta.records);
        macro_rules! ids {
            ($($field:ident $arm:ident),*) => {$(
                held.extend(state.$field.iter().map(ArenaRecord::record_identity));
                topology.extend(self.geometry.$field.iter().map(ArenaRecord::record_identity));
                for records in deltas.clone() {
                    topology.extend(records.$field.iter().map(ArenaRecord::record_identity));
                }
            )*};
        }
        topology_arenas!(ids);
        let index = crate::index::ModelIndex::build(self);
        let mut open = BTreeSet::new();
        macro_rules! scan {
            ($($field:ident $arm:ident),*) => {$(
                for record in &state.$field {
                    record.visit_identity_references(ctx, &mut |target| {
                        let inside = held.contains(target);
                        if (!inside && own.contains(target))
                            || crate::validate::design::resolved::leaves_state(
                                inside, target, &topology, &index,
                            )
                        {
                            open.insert(target.to_owned());
                        }
                        Ok(())
                    })?;
                }
            )*};
        }
        topology_arenas!(scan);
        Ok(open)
    }

    /// The definition that lists a body among its bodies.
    pub(super) fn body_owner(&self, body: &BodyId) -> Option<&ProductDefinitionId> {
        self.model
            .product_definitions
            .iter()
            .find(|definition| definition.bodies.contains(body))
            .map(|definition| &definition.id)
    }

    /// The extent of a current state of `scope`: its bodies and the records
    /// they reach, their names, the owner of each body that another
    /// definition than the scope's owns, and its poses.
    pub(super) fn extent(
        &self,
        scope: &ProductDefinitionId,
        current: &CurrentState,
    ) -> Result<State, EditError> {
        let (records, state) = self.extent_parts(scope, current)?;
        Ok(State {
            records: records.into_owned(),
            ..state
        })
    }

    /// [`Self::extent`] with its records apart, borrowing the current
    /// geometry where the bodies reach all of it.
    pub(super) fn extent_parts(
        &self,
        scope: &ProductDefinitionId,
        current: &CurrentState,
    ) -> Result<(Cow<'_, Topology>, State), EditError> {
        let Reach {
            held: reached,
            whole,
            ..
        } = reach(&self.geometry, &current.bodies)?;
        let records = if whole {
            Cow::Borrowed(&self.geometry)
        } else {
            Cow::Owned(select_where(&self.geometry, |id| reached.contains(id)))
        };
        let names = self
            .design
            .names
            .entries()
            .iter()
            .filter(|(entity, _)| reached.contains(entity.id()))
            .map(|(entity, entry)| (entity.clone(), entry.clone()))
            .collect();
        let owners = current
            .bodies
            .iter()
            .filter_map(|body| Some((body.clone(), self.body_owner(body)?.clone())))
            .filter(|(_, owner)| owner != scope)
            .collect();
        let bodies: std::collections::BTreeSet<&BodyId> = current.bodies.iter().collect();
        let spanned = self.spanned_definitions(scope);
        let instance_bodies = self
            .model
            .product_definitions
            .iter()
            .filter(|definition| spanned.contains(definition.id.as_str()))
            .flat_map(|definition| &definition.instance_bodies)
            .filter_map(|entry| {
                let kept: Vec<BodyId> = entry
                    .bodies
                    .iter()
                    .filter(|body| bodies.contains(body))
                    .cloned()
                    .collect();
                (!kept.is_empty()).then(|| (entry.occurrence.clone(), kept))
            })
            .collect();
        Ok((
            records,
            State {
                names,
                owners,
                instance_bodies,
                poses: current.poses.clone(),
                ..State::default()
            },
        ))
    }

    /// The current state of a scope at a position.
    pub(super) fn current_state(
        &self,
        scope: &ProductDefinitionId,
        at: &Position,
    ) -> Option<&CurrentState> {
        self.design
            .design_scope(scope)?
            .current
            .iter()
            .find(|current| &current.at == at)
    }

    fn evaluation(&self, id: &EvaluationId) -> Option<&Evaluation> {
        self.design
            .evaluations
            .iter()
            .find(|evaluation| &evaluation.id == id)
    }

    /// The state an evaluation's base holds.
    pub(super) fn base_state(
        &self,
        scope: &ProductDefinitionId,
        base: &StateBase,
    ) -> Result<State, EditError> {
        match base {
            StateBase::Empty => Ok(State::default()),
            StateBase::Current(at) => match self.current_state(scope, at) {
                Some(current) => self.extent(scope, current),
                None => Ok(State::default()),
            },
            StateBase::Evaluation(id) => self.resolved(id),
        }
    }

    /// The records of the state the delta of the evaluation `id` applies to,
    /// or `None` where the evaluation stores no state or its base does not
    /// resolve.
    pub(crate) fn evaluation_base_records(&self, id: &str) -> Option<Topology> {
        let evaluation = self
            .design
            .evaluations
            .iter()
            .find(|evaluation| evaluation.id.as_str() == id)?;
        let content = evaluation.content.as_ref()?;
        let base = self.base_state(&evaluation.scope, &content.base).ok()?;
        Some(base.records)
    }

    /// The records of the state the delta of the process state `id` applies
    /// to: its chain of process bases with each delta applied over the
    /// design state the chain starts from. `None` where a state of the chain
    /// stores no content, a base does not resolve, or the chain is a cycle.
    /// A current design state is the one of the scope whose current states
    /// hold its position.
    pub(crate) fn process_base_records(&self, id: &str) -> Option<Topology> {
        use crate::process::state::ProcessBase;
        let content = |id: &str| {
            self.process
                .states
                .iter()
                .find(|state| state.id.as_str() == id)
                .and_then(|state| state.content.as_ref())
        };
        let mut deltas = Vec::new();
        let mut base = &content(id)?.base;
        let mut state = loop {
            match base {
                ProcessBase::State(parent) => {
                    if deltas.len() >= self.process.states.len() {
                        return None;
                    }
                    let parent = content(parent.as_str())?;
                    deltas.push(&parent.delta);
                    base = &parent.base;
                }
                ProcessBase::Design(StateBase::Current(at)) => {
                    let mut holders = self.design.scopes.iter().filter_map(|scope| {
                        let current = scope.current.iter().find(|current| &current.at == at)?;
                        Some((scope, current))
                    });
                    let (scope, current) = holders.next()?;
                    if holders.next().is_some() {
                        return None;
                    }
                    break self.extent(&scope.definition, current).ok()?;
                }
                ProcessBase::Design(StateBase::Empty) => break State::default(),
                ProcessBase::Design(StateBase::Evaluation(evaluation)) => {
                    break self.resolved(evaluation).ok()?;
                }
            }
        };
        for delta in deltas.into_iter().rev() {
            state.apply(delta);
        }
        Some(state.records)
    }

    /// An evaluation's state: its chain of bases with each delta applied.
    pub(super) fn resolved(&self, id: &EvaluationId) -> Result<State, EditError> {
        let mut chain: Vec<&Evaluation> = Vec::new();
        let mut next = self.evaluation(id);
        let mut root = State::default();
        while let Some(evaluation) = next {
            if chain.iter().any(|seen| seen.id == evaluation.id) {
                return Err(malformed(format!(
                    "evaluation {} is its own ancestor",
                    evaluation.id
                )));
            }
            chain.push(evaluation);
            next = match &evaluation.content {
                Some(StateContent {
                    base: StateBase::Evaluation(base),
                    ..
                }) => {
                    let found = self.evaluation(base);
                    if found.is_none() {
                        root = State::default();
                    }
                    found
                }
                Some(StateContent { base, .. }) => {
                    root = self.base_state(&evaluation.scope, base)?;
                    None
                }
                None => None,
            };
        }
        for evaluation in chain.into_iter().rev() {
            if let Some(content) = &evaluation.content {
                root.apply(&content.delta);
            }
        }
        Ok(root)
    }
}

#[cfg(test)]
mod tests;

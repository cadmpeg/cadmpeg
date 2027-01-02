// SPDX-License-Identifier: Apache-2.0
//! The nameable entities and name tables of resolved states (§5.4, §5.5).
//!
//! A stored evaluation's state is its base with its delta applied; a
//! `Current(p)` base is the extent of the scope's current state at `p`: its
//! bodies, the records they reach, and those records' name entries. Lookups
//! walk down an evaluation's chain of bases, so no state is materialized.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::{Arc, OnceLock};

use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::{CurrentState, Evaluation, StateDelta};
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::queries::state_view::StateChains;
#[cfg(test)]
use cadmpeg_ir::queries::states::records;
use cadmpeg_ir::queries::states::{Arena, TOPOLOGY_ARENAS_MASK};
use cadmpeg_ir::queries::{EditError, ExtentIndex};

use cadmpeg_ir::queries::design::PositionKey;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;
type EntityMap<'a> = FastMap<&'a str, (Arena, Option<usize>)>;

enum Built<'a> {
    Layers(usize, Vec<Option<Layer<'a>>>),
    Shard(usize, EntityMap<'a>),
    Extent(Box<Option<Result<ExtentIndex<'a>, EditError>>>),
}

enum MembershipUndo<'a> {
    Member(&'a str, Option<&'a ProductDefinitionId>),
    Pose(&'a OccurrencePath, bool),
    Instance(&'a OccurrencePath, bool),
}

fn undo_membership<'a>(
    undo: &mut Vec<MembershipUndo<'a>>,
    mark: usize,
    members: &mut BTreeMap<&'a str, &'a ProductDefinitionId>,
    poses: &mut BTreeSet<&'a OccurrencePath>,
    instances: &mut BTreeSet<&'a OccurrencePath>,
) {
    while undo.len() > mark {
        match undo.pop() {
            Some(MembershipUndo::Member(k, Some(v))) => {
                members.insert(k, v);
            }
            Some(MembershipUndo::Member(k, None)) => {
                members.remove(k);
            }
            Some(MembershipUndo::Pose(p, true)) => {
                poses.insert(p);
            }
            Some(MembershipUndo::Pose(p, false)) => {
                poses.remove(p);
            }
            Some(MembershipUndo::Instance(p, true)) => {
                instances.insert(p);
            }
            Some(MembershipUndo::Instance(p, false)) => {
                instances.remove(p);
            }
            None => break,
        }
    }
}

const GEOM_SHARDS: usize = 8;
const PARALLEL_GEOM_RECORDS: usize = 8_192;

fn ceil_div(num: usize, den: usize) -> usize {
    if num == 0 || den == 0 {
        return 0;
    }
    num.checked_sub(1_usize)
        .and_then(|n| n.checked_div(den))
        .and_then(|q| q.checked_add(1_usize))
        .map_or(num, |q| q)
}

#[inline]
fn geom_shard(id: &str) -> usize {
    let hash = FastBuildHasher::default().hash_one(id);
    let shifted = hash.checked_shr(56_u32).map_or(0_u64, |v| v);
    usize::try_from(shifted & 7).map_or(0_usize, |v| v)
}

struct GeometryMap<'a> {
    shards: [FastMap<&'a str, (Arena, Option<usize>)>; GEOM_SHARDS],
}

impl<'a> GeometryMap<'a> {
    fn build(topology: &'a Topology, workers: usize) -> Self {
        let total = topology.entity_count();
        let build_shard = |shard: usize| {
            let mut map = FastMap::with_capacity_and_hasher(
                ceil_div(total, GEOM_SHARDS),
                FastBuildHasher::default(),
            );
            insert_topology_shard(topology, Some(shard), &mut map);
            map
        };
        if workers < 2 || total < PARALLEL_GEOM_RECORDS {
            let mut map = FastMap::with_capacity_and_hasher(total, FastBuildHasher::default());
            insert_topology_shard(topology, None, &mut map);
            let mut shards =
                std::array::from_fn(|_| FastMap::with_hasher(FastBuildHasher::default()));
            shards[0] = map;
            return Self { shards };
        }
        let built = Schedule::at_once(workers).map(GEOM_SHARDS, build_shard);
        let mut iter = built.into_iter();
        Self {
            shards: std::array::from_fn(|_| {
                iter.next()
                    .unwrap_or_else(|| FastMap::with_hasher(FastBuildHasher::default()))
            }),
        }
    }

    fn build_shard(
        topology: &'a Topology,
        shard: usize,
        total: usize,
    ) -> FastMap<&'a str, (Arena, Option<usize>)> {
        let mut map = FastMap::with_capacity_and_hasher(
            ceil_div(total, GEOM_SHARDS),
            FastBuildHasher::default(),
        );
        insert_topology_shard(topology, Some(shard), &mut map);
        map
    }

    #[inline]
    fn get(&self, id: &str) -> Option<&(Arena, Option<usize>)> {
        if self.shards[1..].iter().all(HashMap::is_empty) {
            return self.shards[0].get(id);
        }
        self.shards[geom_shard(id)].get(id)
    }
}

fn insert_topology_shard<'a>(
    topology: &'a Topology,
    shard: Option<usize>,
    map: &mut FastMap<&'a str, (Arena, Option<usize>)>,
) {
    macro_rules! put_arena {
        ($field:ident, $arena:ident) => {
            for (offset, record) in topology.$field.iter().enumerate() {
                let id = cadmpeg_ir::schema::EntitySchema::identity(record);
                if shard.is_some_and(|want| geom_shard(id) != want) {
                    continue;
                }
                map.entry(id)
                    .and_modify(|entry| *entry = (Arena::$arena, None))
                    .or_insert((Arena::$arena, Some(offset)));
            }
        };
    }
    put_arena!(bodies, Body);
    put_arena!(regions, Region);
    put_arena!(shells, Shell);
    put_arena!(faces, Face);
    put_arena!(loops, Loop);
    put_arena!(coedges, Coedge);
    put_arena!(edges, Edge);
    put_arena!(vertices, Vertex);
    put_arena!(points, Point);
    put_arena!(surfaces, Surface);
    put_arena!(curves, Curve);
    put_arena!(subds, Subd);
    put_arena!(pcurves, Pcurve);
    put_arena!(procedural_surfaces, ProceduralSurface);
    put_arena!(procedural_curves, ProceduralCurve);
}

fn entities(topology: &Topology) -> FastMap<&str, (Arena, Option<usize>)> {
    let mut map =
        FastMap::with_capacity_and_hasher(topology.entity_count(), FastBuildHasher::default());
    insert_topology_shard(topology, None, &mut map);
    map
}

pub(super) const fn is_topology_arena(arena: Arena) -> bool {
    arena.bit() & TOPOLOGY_ARENAS_MASK != 0
}

pub(super) const fn is_carry_arena(arena: Arena) -> bool {
    matches!(
        arena,
        Arena::Point | Arena::Curve | Arena::Surface | Arena::Subd
    )
}

fn scan_topology_id<'a>(
    topology: &'a Topology,
    id: &str,
    mask: &mut u16,
    out: &mut Vec<(Arena, &'a Topology, usize)>,
) {
    macro_rules! check_arena {
        ($field:ident, $arena:ident) => {
            let bit = Arena::$arena.bit();
            if *mask & bit == 0 {
                if let Some(offset) = topology
                    .$field
                    .iter()
                    .position(|record| cadmpeg_ir::schema::EntitySchema::identity(record) == id)
                {
                    *mask |= bit;
                    out.push((Arena::$arena, topology, offset));
                }
            }
        };
    }
    check_arena!(bodies, Body);
    check_arena!(regions, Region);
    check_arena!(shells, Shell);
    check_arena!(faces, Face);
    check_arena!(loops, Loop);
    check_arena!(coedges, Coedge);
    check_arena!(edges, Edge);
    check_arena!(vertices, Vertex);
    check_arena!(points, Point);
    check_arena!(curves, Curve);
    check_arena!(surfaces, Surface);
    check_arena!(subds, Subd);
}

struct Layer<'a> {
    evaluation: &'a Evaluation,
    entities: FastMap<&'a str, (Arena, Option<usize>)>,
    removed: FastMap<&'a str, u16>,
}

pub(super) struct RecordSet<'a> {
    shards: [FastSet<&'a str>; GEOM_SHARDS],
}

impl<'a> RecordSet<'a> {
    fn from_ids(ids: Vec<&'a str>, workers: usize) -> Self {
        if workers < 2 || ids.len() < PARALLEL_GEOM_RECORDS {
            let mut set = FastSet::with_capacity_and_hasher(ids.len(), FastBuildHasher::default());
            set.extend(ids);
            let mut shards =
                std::array::from_fn(|_| FastSet::with_hasher(FastBuildHasher::default()));
            shards[0] = set;
            return Self { shards };
        }
        let chunk_len = ceil_div(ids.len(), workers);
        let chunks = Schedule::at_once(workers).map(workers, |w| {
            let mut buckets: [Vec<&'a str>; GEOM_SHARDS] = std::array::from_fn(|_| Vec::new());
            let Some(start) = w.checked_mul(chunk_len) else {
                return buckets;
            };
            let end = start
                .checked_add(chunk_len)
                .map_or(ids.len(), |end| end.min(ids.len()));
            if start < end {
                for &id in &ids[start..end] {
                    buckets[geom_shard(id)].push(id);
                }
            }
            buckets
        });
        let mut by_shard: [Vec<Vec<&'a str>>; GEOM_SHARDS] = std::array::from_fn(|_| Vec::new());
        for buckets in chunks {
            for (s, bucket) in buckets.into_iter().enumerate() {
                by_shard[s].push(bucket);
            }
        }
        let built = Schedule::at_once(workers).map_owned(Vec::from(by_shard), |lists| {
            let total: usize = lists.iter().map(Vec::len).sum();
            let mut set = FastSet::with_capacity_and_hasher(total, FastBuildHasher::default());
            for list in lists {
                set.extend(list);
            }
            set
        });
        let mut iter = built.into_iter();
        Self {
            shards: std::array::from_fn(|_| {
                iter.next()
                    .unwrap_or_else(|| FastSet::with_hasher(FastBuildHasher::default()))
            }),
        }
    }

    #[inline]
    pub(super) fn contains(&self, id: &str) -> bool {
        if self.shards[1..].iter().all(HashSet::is_empty) {
            return self.shards[0].contains(id);
        }
        self.shards[geom_shard(id)].contains(id)
    }
}

pub(super) struct Extent<'a> {
    pub(super) scope: &'a str,
    scope_id: &'a ProductDefinitionId,
    pub(super) state: &'a CurrentState,
    pub(super) records: RecordSet<'a>,
}

pub(super) struct Instance<'a> {
    pub(super) path: &'a OccurrencePath,
    pub(super) records: FastSet<&'a str>,
}

enum Reached<'a> {
    Scope(FastSet<&'a str>, Vec<Arc<Extent<'a>>>),
    Definition(Vec<Instance<'a>>),
}

pub(in crate::validate) struct States<'a> {
    ir: &'a CadIr,
    geometry: GeometryMap<'a>,
    chains: StateChains<'a, usize>,
    layers: Vec<Option<Layer<'a>>>,
    extent: Option<ExtentIndex<'a>>,
    pub(super) extents: Vec<Arc<Extent<'a>>>,
    extents_by_scope: FastMap<&'a str, Vec<usize>>,
    extent_by_scope_position: FastMap<(&'a str, PositionKey<'a>), Option<usize>>,
    pub(super) instances: Vec<Instance<'a>>,
    unproduced: FastMap<&'a str, FastSet<&'a str>>,
    /// Why the records that some bodies reach could not be read.
    refused: Option<EditError>,
}

pub(super) struct Chain<'s, 'a> {
    /// Each delta, newest first, with the arenas it removes each id from.
    pub(super) layers: Vec<(&'a StateDelta, &'s FastMap<&'a str, u16>)>,
    pub(super) bottom: Option<&'s Extent<'a>>,
}

impl<'a> States<'a> {
    pub(in crate::validate) fn new(ir: &'a CadIr) -> Self {
        let build_layer = |evaluation: &'a Evaluation| -> Option<Layer<'a>> {
            let content = evaluation.content.as_ref()?;
            let mut removed = FastMap::with_capacity_and_hasher(
                content.delta.removed.len(),
                FastBuildHasher::default(),
            );
            for record in &content.delta.removed {
                let (arena, id) = Arena::of_record(record);
                *removed.entry(id).or_insert(0) |= arena.bit();
            }
            Some(Layer {
                evaluation,
                entities: entities(&content.delta.records),
                removed,
            })
        };
        let evaluations = &ir.design.evaluations;
        let worker_count = cadmpeg_core::parallelism();
        let workers = Schedule::at_once(worker_count);
        let has_extents = ir
            .design
            .scopes
            .iter()
            .any(|scope| !scope.current.is_empty() || !scope.unproduced.is_empty())
            || ir
                .model
                .product_definitions
                .iter()
                .any(|definition| !definition.instance_bodies.is_empty());
        let total_geom = ir.geometry.entity_count();
        let (layers, geometry, index_res) = if worker_count >= 2
            && total_geom >= PARALLEL_GEOM_RECORDS
        {
            let layer_chunks = if evaluations.len() >= 16 {
                worker_count.min(4)
            } else {
                1
            };
            let chunk_len = ceil_div(evaluations.len(), layer_chunks.max(1));
            let extent_task = usize::from(has_extents);
            let task_count = extent_task
                .checked_add(GEOM_SHARDS)
                .and_then(|n| n.checked_add(layer_chunks))
                .map_or(0_usize, |n| n);
            let built = workers.map(task_count, |task| {
                if has_extents && task == 0 {
                    Built::Extent(Box::new(Some(ExtentIndex::new(&ir.geometry))))
                } else if let Some(shard) = task.checked_sub(extent_task) {
                    if shard < GEOM_SHARDS {
                        Built::Shard(
                            shard,
                            GeometryMap::build_shard(&ir.geometry, shard, total_geom),
                        )
                    } else if let Some(chunk) = shard.checked_sub(GEOM_SHARDS) {
                        let Some(start) = chunk.checked_mul(chunk_len) else {
                            return Built::Layers(chunk, Vec::new());
                        };
                        let end = start
                            .checked_add(chunk_len)
                            .map_or(evaluations.len(), |e| e.min(evaluations.len()));
                        let slice = if start < end {
                            &evaluations[start..end]
                        } else {
                            &[]
                        };
                        Built::Layers(chunk, slice.iter().map(build_layer).collect())
                    } else {
                        Built::Layers(0, Vec::new())
                    }
                } else {
                    Built::Extent(Box::new(None))
                }
            });
            let mut layer_parts: Vec<Vec<Option<Layer<'a>>>> =
                (0..layer_chunks).map(|_| Vec::new()).collect();
            let mut shards: [Option<EntityMap<'a>>; GEOM_SHARDS] = std::array::from_fn(|_| None);
            let mut index_res = None;
            for item in built {
                match item {
                    Built::Layers(chunk, part) => layer_parts[chunk] = part,
                    Built::Shard(shard, map) => shards[shard] = Some(map),
                    Built::Extent(res) => index_res = *res,
                }
            }
            let layers: Vec<Option<Layer<'a>>> = layer_parts.into_iter().flatten().collect();
            let geometry = GeometryMap {
                shards: shards.map(|shard| {
                    shard.unwrap_or_else(|| FastMap::with_hasher(FastBuildHasher::default()))
                }),
            };
            (layers, geometry, index_res)
        } else {
            let layers: Vec<Option<Layer<'a>>> = workers
                .when(evaluations.len() >= 16)
                .map(evaluations.len(), |at| build_layer(&evaluations[at]));
            let index_res = has_extents.then(|| ExtentIndex::new(&ir.geometry));
            let geometry = GeometryMap::build(&ir.geometry, worker_count);
            (layers, geometry, index_res)
        };
        let mut extents: Vec<Arc<Extent<'a>>> = Vec::new();
        let mut instances: Vec<Instance<'a>> = Vec::new();
        let mut unproduced: FastMap<&'a str, FastSet<&'a str>> =
            FastMap::with_capacity_and_hasher(ir.design.scopes.len(), FastBuildHasher::default());
        let mut refused = None;
        let index = index_res.transpose().unwrap_or_else(|error| {
            refused = Some(error);
            None
        });
        if let Some(index) = index.as_ref() {
            let refusal = OnceLock::new();
            let reached_from = |bodies: &mut dyn Iterator<Item = &'a BodyId>| {
                index.ids(bodies).unwrap_or_else(|error| {
                    refusal.get_or_init(|| error);
                    Vec::new()
                })
            };
            let scopes = &ir.design.scopes;
            let definitions = &ir.model.product_definitions;
            let reached = if let Some(total_items) = scopes.len().checked_add(definitions.len()) {
                let outer_parallel = total_items >= 4;
                let set_workers = if outer_parallel { 1 } else { worker_count };
                workers.when(outer_parallel).map(total_items, |at| {
                    match at.checked_sub(scopes.len()) {
                        None => {
                            let scope = &scopes[at];
                            Reached::Scope(
                                reached_from(&mut scope.unproduced.iter())
                                    .into_iter()
                                    .collect(),
                                scope
                                    .current
                                    .iter()
                                    .map(|state| {
                                        let ids = reached_from(&mut state.bodies.iter());
                                        Arc::new(Extent {
                                            scope: scope.definition.as_str(),
                                            scope_id: &scope.definition,
                                            state,
                                            records: RecordSet::from_ids(ids, set_workers),
                                        })
                                    })
                                    .collect(),
                            )
                        }
                        Some(at) => Reached::Definition(
                            definitions[at]
                                .instance_bodies
                                .iter()
                                .map(|entry| Instance {
                                    path: &entry.occurrence,
                                    records: reached_from(&mut entry.bodies.iter())
                                        .into_iter()
                                        .collect(),
                                })
                                .collect(),
                        ),
                    }
                })
            } else {
                Vec::new()
            };
            for (at, reached) in reached.into_iter().enumerate() {
                match reached {
                    Reached::Scope(records, current) => {
                        unproduced
                            .entry(scopes[at].definition.as_str())
                            .or_insert_with(|| FastSet::with_hasher(FastBuildHasher::default()))
                            .extend(records);
                        extents.extend(current);
                    }
                    Reached::Definition(found) => instances.extend(found),
                }
            }
            refused = refusal.into_inner();
        }
        let mut extents_by_scope: FastMap<&'a str, Vec<usize>> =
            FastMap::with_capacity_and_hasher(ir.design.scopes.len(), FastBuildHasher::default());
        let mut extent_by_scope_position: FastMap<(&'a str, PositionKey<'a>), Option<usize>> =
            FastMap::with_capacity_and_hasher(extents.len(), FastBuildHasher::default());
        for (i, extent) in extents.iter().enumerate() {
            extents_by_scope.entry(extent.scope).or_default().push(i);
            cadmpeg_core::decode::insert_unique(
                &mut extent_by_scope_position,
                (extent.scope, PositionKey::of(&extent.state.at)),
                i,
            );
        }
        let chains = StateChains::new(
            evaluations,
            extents
                .iter()
                .enumerate()
                .map(|(i, extent)| (extent.scope_id, &extent.state.at, i)),
        );
        Self {
            ir,
            geometry,
            chains,
            layers,
            extent: index,
            extents,
            extents_by_scope,
            extent_by_scope_position,
            instances,
            unproduced,
            refused,
        }
    }

    /// The shared [`ExtentIndex`] built for this document's geometry, if any,
    /// or the refusal if building it failed.
    pub(in crate::validate) fn extent_index(&self) -> Result<Option<&ExtentIndex<'a>>, CodecError> {
        self.check_read()?;
        Ok(self.extent.as_ref())
    }

    /// Checks that the records of each current state could be read.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the reference walk.
    pub(in crate::validate) fn check_read(&self) -> Result<(), CodecError> {
        self.refused
            .as_ref()
            .map_or(Ok(()), |refused| Err(CodecError::malformed(refused)))
    }

    pub(super) fn unproduced_holds(&self, scope: &str, entity: &EntityRef) -> bool {
        self.geometry_holds(entity)
            && self
                .unproduced
                .get(scope)
                .is_some_and(|records| records.contains(entity.id()))
    }

    pub(super) fn extent(&self, scope: &str, at: PositionKey<'_>) -> Option<Arc<Extent<'a>>> {
        self.extent_by_scope_position
            .get(&(scope, at))
            .copied()
            .flatten()
            .map(|i| self.extents[i].clone())
    }

    pub(super) fn extents_for_scope(&self, scope: &str) -> Vec<Arc<Extent<'a>>> {
        self.extents_by_scope
            .get(scope)
            .map_or_else(Vec::new, |indices| {
                indices.iter().map(|&i| self.extents[i].clone()).collect()
            })
    }

    pub(super) fn extent_table(
        &self,
        extents: &[Arc<Extent<'a>>],
    ) -> Vec<(&'a EntityRef, &'a NameEntry)> {
        self.ir
            .design
            .names
            .entries()
            .iter()
            .filter(|(entity, _)| {
                extents
                    .iter()
                    .any(|extent| extent.records.contains(entity.id()))
            })
            .collect()
    }

    pub(super) fn geometry_holds(&self, entity: &EntityRef) -> bool {
        self.geometry.get(entity.id()).map(|entry| entry.0) == Some(Arena::of_entity(entity).0)
    }

    pub(super) fn holds(&self, evaluation: &str, entity: &EntityRef) -> Option<bool> {
        self.holds_id(evaluation, Arena::of_entity(entity).0.label(), entity.id())
    }

    pub(in crate::validate) fn holds_id(
        &self,
        evaluation: &str,
        arena: &str,
        id: &str,
    ) -> Option<bool> {
        let target_arena = Arena::from_label(arena);
        let mut last = self.chains.index(evaluation)?;
        for index in self.chains.down(last) {
            last = index;
            let at = self.layers[index].as_ref()?;
            if let Some((found, _)) = at.entities.get(id) {
                return Some(found.label() == arena);
            }
            if target_arena.is_some_and(|a| at.removed.get(id).is_some_and(|m| m & a.bit() != 0)) {
                return Some(false);
            }
        }
        let start = self.chains.start(last).ok()?;
        Some(start.is_some_and(|extent| {
            self.extents[extent].records.contains(id)
                && self
                    .geometry
                    .get(id)
                    .is_some_and(|(found, _)| found.label() == arena)
        }))
    }

    pub(in crate::validate) fn body_of_face(&self, evaluation: &str, id: &str) -> Option<&'a str> {
        let face = self.record(evaluation, Arena::Face, id, |t| &t.faces, |f| f.id.as_str())?;
        let shell = self.record(
            evaluation,
            Arena::Shell,
            face.shell.as_str(),
            |t| &t.shells,
            |s| s.id.as_str(),
        )?;
        let region = self.record(
            evaluation,
            Arena::Region,
            shell.region.as_str(),
            |t| &t.regions,
            |r| r.id.as_str(),
        )?;
        Some(region.body.as_str())
    }

    fn record<T: 'a>(
        &self,
        evaluation: &str,
        arena: Arena,
        id: &str,
        records: impl Fn(&'a Topology) -> &'a [T],
        key: impl Fn(&T) -> &str,
    ) -> Option<&'a T> {
        let get = |topology: &'a Topology, entry: &(Arena, Option<usize>)| {
            let rows = records(topology);
            match entry.1 {
                Some(offset) => rows.get(offset).filter(|row| key(row) == id),
                None => rows.iter().find(|row| key(row) == id),
            }
        };
        let mut last = self.chains.index(evaluation)?;
        for index in self.chains.down(last) {
            last = index;
            let at = self.layers[index].as_ref()?;
            let topology = &at.evaluation.content.as_ref()?.delta.records;
            if let Some(entry) = at.entities.get(id) {
                if let Some(record) = get(topology, entry) {
                    return Some(record);
                }
            }
            if at.removed.get(id).is_some_and(|m| m & arena.bit() != 0) {
                return None;
            }
        }
        let extent = self.extents[self.chains.start(last).ok()??].as_ref();
        extent
            .records
            .contains(id)
            .then(|| get(&self.ir.geometry, self.geometry.get(id)?))
            .flatten()
    }

    pub(super) fn has_evaluation(&self, evaluation: &str) -> bool {
        let Some(mut last) = self.chains.index(evaluation) else {
            return false;
        };
        for index in self.chains.down(last) {
            last = index;
            if self.layers[index].is_none() {
                return false;
            }
        }
        self.chains.start(last).is_ok()
    }

    pub(super) fn table(&self, evaluation: &str) -> Option<BTreeMap<&'a EntityRef, &'a NameEntry>> {
        let mut seen: BTreeMap<&'a EntityRef, Option<&'a NameEntry>> = BTreeMap::new();
        let mut last = self.chains.index(evaluation)?;
        let start_idx = last;
        for index in self.chains.down(last) {
            last = index;
            let at = self.layers[index].as_ref()?;
            if let Some(content) = &at.evaluation.content {
                for (entity, entry) in &content.delta.names {
                    seen.entry(entity).or_insert(entry.as_ref());
                }
            }
        }
        let bottom = self.chains.start(last).ok()?;
        if let Some(extent) = bottom {
            let extent = self.extents[extent].as_ref();
            for (entity, entry) in self.ir.design.names.entries() {
                if extent.records.contains(entity.id()) {
                    seen.entry(entity).or_insert(Some(entry));
                }
            }
        }
        let mut pending: FastMap<&'a str, Vec<(Arena, &'a EntityRef, &'a NameEntry)>> =
            FastMap::with_capacity_and_hasher(seen.len(), FastBuildHasher::default());
        for (entity, entry) in seen {
            if let Some(entry) = entry {
                let (arena, id) = Arena::of_entity(entity);
                pending.entry(id).or_default().push((arena, entity, entry));
            }
        }
        if pending.is_empty() {
            return Some(BTreeMap::new());
        }
        let mut kept: BTreeMap<&'a EntityRef, &'a NameEntry> = BTreeMap::new();
        for index in self.chains.down(start_idx) {
            if pending.is_empty() {
                break;
            }
            let at = self.layers[index].as_ref()?;
            if at
                .removed
                .len()
                .checked_add(at.entities.len())
                .is_none_or(|sum| pending.len() <= sum)
            {
                let mut resolved = Vec::new();
                for (&id, items) in &mut pending {
                    if let Some(&(found, _)) = at.entities.get(id) {
                        resolved.push((id, Some(found)));
                    } else if let Some(&removed_mask) = at.removed.get(id) {
                        items.retain(|(arena, _, _)| removed_mask & arena.bit() == 0);
                        if items.is_empty() {
                            resolved.push((id, None));
                        }
                    }
                }
                for (id, found) in resolved {
                    if let Some(items) = pending.remove(id) {
                        if let Some(found) = found {
                            for (arena, entity, entry) in items {
                                if found == arena {
                                    kept.insert(entity, entry);
                                }
                            }
                        }
                    }
                }
            } else {
                for (&id, &(found, _)) in &at.entities {
                    if let Some(items) = pending.remove(id) {
                        for (arena, entity, entry) in items {
                            if found == arena {
                                kept.insert(entity, entry);
                            }
                        }
                    }
                }
                for (&id, &removed_mask) in &at.removed {
                    if let Some(items) = pending.get_mut(id) {
                        items.retain(|(arena, _, _)| removed_mask & arena.bit() == 0);
                        if items.is_empty() {
                            pending.remove(id);
                        }
                    }
                }
            }
        }
        if !pending.is_empty() {
            if let Some(extent) = bottom {
                let extent = self.extents[extent].as_ref();
                for (id, items) in pending {
                    if extent.records.contains(id) {
                        if let Some(&(found, _)) = self.geometry.get(id) {
                            for (arena, entity, entry) in items {
                                if found == arena {
                                    kept.insert(entity, entry);
                                }
                            }
                        }
                    }
                }
            }
        }
        Some(kept)
    }

    pub(super) fn evaluations(&self) -> &'a [Evaluation] {
        &self.ir.design.evaluations
    }

    /// Resolves the live topology records for `ids` in `evaluation`, matching
    /// `StateTopology::of_evaluation` precedence (`delta.records` before
    /// `delta.removed` within a layer, and geometry carry arenas unfiltered).
    pub(super) fn resolve_topology_records(
        &self,
        evaluation: &str,
        ids: &[&str],
    ) -> Option<Vec<(Arena, &'a Topology, usize)>> {
        if ids.is_empty() {
            return Some(Vec::new());
        }
        let start_idx = self.chains.index(evaluation)?;
        let mut pending: FastMap<&str, u16> =
            FastMap::with_capacity_and_hasher(ids.len(), FastBuildHasher::default());
        for &id in ids {
            pending.insert(id, 0);
        }
        let mut out = Vec::new();
        out.try_reserve_exact(ids.len()).ok()?;
        let mut last = start_idx;
        for index in self.chains.down(start_idx) {
            last = index;
            if pending.is_empty() {
                break;
            }
            let at = self.layers[index].as_ref()?;
            let content = at.evaluation.content.as_ref()?;
            let records = &content.delta.records;
            if at
                .entities
                .len()
                .checked_add(at.removed.len())
                .is_none_or(|sum| pending.len() <= sum)
            {
                let mut hide = Vec::new();
                for (&id, mask) in &mut pending {
                    if let Some(&(arena, offset)) = at.entities.get(id) {
                        if let Some(offset) = offset {
                            if is_topology_arena(arena) {
                                let bit = arena.bit();
                                if *mask & bit == 0 {
                                    *mask |= bit;
                                    out.push((arena, records, offset));
                                }
                            }
                        } else {
                            scan_topology_id(records, id, mask, &mut out);
                        }
                    }
                    if let Some(&removed_mask) = at.removed.get(id) {
                        *mask |= removed_mask & TOPOLOGY_ARENAS_MASK;
                    }
                    if *mask == TOPOLOGY_ARENAS_MASK {
                        hide.push(id);
                    }
                }
                for id in hide {
                    pending.remove(id);
                }
            } else {
                for (&id, &(arena, offset)) in &at.entities {
                    if let Some(mask) = pending.get_mut(id) {
                        if let Some(offset) = offset {
                            if is_topology_arena(arena) {
                                let bit = arena.bit();
                                if *mask & bit == 0 {
                                    *mask |= bit;
                                    out.push((arena, records, offset));
                                }
                            }
                        } else {
                            scan_topology_id(records, id, mask, &mut out);
                        }
                    }
                }
                for (&id, &removed_mask) in &at.removed {
                    if let Some(mask) = pending.get_mut(id) {
                        *mask |= removed_mask & TOPOLOGY_ARENAS_MASK;
                        if *mask == TOPOLOGY_ARENAS_MASK {
                            pending.remove(id);
                        }
                    }
                }
            }
        }
        if pending.is_empty() {
            if !self.has_evaluation(evaluation) {
                return None;
            }
            return Some(out);
        }
        let bottom = self.chains.start(last).ok()?;
        if let Some(extent) = bottom {
            let extent = self.extents[extent].as_ref();
            let geom = &self.ir.geometry;
            for (id, mut mask) in pending {
                let Some(&(arena, offset)) = self.geometry.get(id) else {
                    continue;
                };
                if let Some(offset) = offset {
                    if is_topology_arena(arena)
                        && (is_carry_arena(arena) || extent.records.contains(id))
                    {
                        let bit = arena.bit();
                        if mask & bit == 0 {
                            out.push((arena, geom, offset));
                        }
                    }
                } else {
                    let before = out.len();
                    scan_topology_id(geom, id, &mut mask, &mut out);
                    if !extent.records.contains(id) {
                        let mut idx = before;
                        while idx < out.len() {
                            if is_carry_arena(out[idx].0) {
                                let Some(next) = idx.checked_add(1_usize) else {
                                    break;
                                };
                                idx = next;
                            } else {
                                out.swap_remove(idx);
                            }
                        }
                    }
                }
            }
        }
        Some(out)
    }

    pub(super) fn resolve_extent_records(
        &self,
        extents: &[Arc<Extent<'a>>],
        ids: &[&str],
    ) -> Vec<(Arena, &'a Topology, usize)> {
        let geom = &self.ir.geometry;
        let mut out = Vec::new();
        drop(out.try_reserve_exact(ids.len()));
        for &id in ids {
            let Some(&(arena, offset)) = self.geometry.get(id) else {
                continue;
            };
            let in_extent = extents.iter().any(|extent| extent.records.contains(id));
            if let Some(offset) = offset {
                if is_topology_arena(arena) && (is_carry_arena(arena) || in_extent) {
                    out.push((arena, geom, offset));
                }
            } else {
                let mut mask = 0;
                let before = out.len();
                scan_topology_id(geom, id, &mut mask, &mut out);
                if !in_extent {
                    let mut idx = before;
                    while idx < out.len() {
                        if is_carry_arena(out[idx].0) {
                            let Some(next) = idx.checked_add(1_usize) else {
                                break;
                            };
                            idx = next;
                        } else {
                            out.swap_remove(idx);
                        }
                    }
                }
            }
        }
        out
    }

    /// Visits every evaluation with `Evaluated::State` and content, supplying
    /// its merged `(members, poses, instance_paths)` in `O(E + sum |delta|)`
    /// via a single DFS with undo over the shared [`Forest`].
    pub(super) fn visit_membership(
        &self,
        mut visit: impl FnMut(
            usize,
            &'a Evaluation,
            &BTreeMap<&'a str, &'a ProductDefinitionId>,
            &BTreeSet<&'a OccurrencePath>,
            &BTreeSet<&'a OccurrencePath>,
        ),
    ) {
        use cadmpeg_ir::queries::states::walk::{Bottom, Forest};
        let evals = &self.ir.design.evaluations;
        if evals.is_empty() {
            return;
        }
        let forest = Forest::of_evaluations(evals);
        let (bottoms, children) = forest.branches();
        let mut visited = Vec::new();
        drop(visited.try_reserve_exact(evals.len()));
        for _ in 0..evals.len() {
            visited.push(false);
        }
        let mut walk = (
            BTreeMap::<&'a str, &'a ProductDefinitionId>::new(),
            BTreeSet::<&'a OccurrencePath>::new(),
            BTreeSet::<&'a OccurrencePath>::new(),
            Vec::<MembershipUndo<'a>>::new(),
        );
        for (below, roots) in bottoms {
            let root_poses = match below {
                Bottom::Empty => None,
                Bottom::Current(scope, position) => self
                    .extent_by_scope_position
                    .get(&(scope, position))
                    .copied()
                    .flatten()
                    .map(|extent| &self.extents[extent].state.poses),
            };
            let base_mark = walk.3.len();
            if let Some(root_poses) = root_poses {
                for path in root_poses.keys() {
                    if walk.1.insert(path) {
                        walk.3.push(MembershipUndo::Pose(path, false));
                    }
                }
            }
            let Ok(()) = forest.walk_dfs(
                &mut walk,
                &roots,
                &children,
                |(members, poses, instances, undo), at, _| {
                    visited[at] = true;
                    let mark = undo.len();
                    if let Some(content) = &evals[at].content {
                        let delta = &content.delta;
                        for (occ, owner) in &delta.members {
                            let key = occ.as_str();
                            let prev = match owner {
                                Some(owner) => members.insert(key, owner),
                                None => members.remove(key),
                            };
                            undo.push(MembershipUndo::Member(key, prev));
                        }
                        for (path, pose) in &delta.poses {
                            let changed = if pose.is_some() {
                                poses.insert(path)
                            } else {
                                poses.remove(path)
                            };
                            if changed {
                                undo.push(MembershipUndo::Pose(path, pose.is_none()));
                            }
                        }
                        for (path, bodies) in &delta.instance_bodies {
                            let changed = if bodies.is_some() {
                                instances.insert(path)
                            } else {
                                instances.remove(path)
                            };
                            if changed {
                                undo.push(MembershipUndo::Instance(path, bodies.is_none()));
                            }
                        }
                    }
                    if matches!(evals[at].of, cadmpeg_ir::design::refs::Evaluated::State(_)) {
                        visit(at, &evals[at], members, poses, instances);
                    }
                    Ok::<_, std::convert::Infallible>(mark)
                },
                |(members, poses, instances, undo), mark, _| {
                    undo_membership(undo, mark, members, poses, instances);
                },
            );
            undo_membership(
                &mut walk.3,
                base_mark,
                &mut walk.0,
                &mut walk.1,
                &mut walk.2,
            );
        }
        // Any evaluation trapped in a base cycle was not reachable from a root.
        for (at, eval) in evals.iter().enumerate() {
            if visited[at] || eval.content.is_none() {
                continue;
            }
            if !matches!(eval.of, cadmpeg_ir::design::refs::Evaluated::State(_)) {
                continue;
            }
            let id = eval.id.as_str();
            let cycle_members = self.members(id);
            let cycle_poses: BTreeSet<&'a OccurrencePath> =
                self.pose_paths(id).into_iter().collect();
            let cycle_instances: BTreeSet<&'a OccurrencePath> =
                self.instance_paths(id).into_iter().collect();
            visit(at, eval, &cycle_members, &cycle_poses, &cycle_instances);
        }
    }

    pub(super) const fn geometry(&self) -> &'a Topology {
        &self.ir.geometry
    }

    pub(super) fn chain(&self, evaluation: &str) -> Option<Chain<'_, 'a>> {
        let mut layers = Vec::new();
        let mut last = self.chains.index(evaluation)?;
        for index in self.chains.down(last) {
            last = index;
            let at = self.layers[index].as_ref()?;
            let content = at.evaluation.content.as_ref()?;
            layers.push((&content.delta, &at.removed));
        }
        Some(Chain {
            layers,
            bottom: (self.chains.start(last).ok()?).map(|extent| self.extents[extent].as_ref()),
        })
    }

    pub(super) fn instance_paths(&self, evaluation: &str) -> Vec<&'a OccurrencePath> {
        let (paths, _) = self.merged(evaluation, |delta| &delta.instance_bodies);
        paths
            .into_iter()
            .filter_map(|(path, bodies)| bodies.map(|_| path))
            .collect()
    }

    pub(super) fn members(&self, evaluation: &str) -> BTreeMap<&'a str, &'a ProductDefinitionId> {
        let (members, _) = self.merged(evaluation, |delta| &delta.members);
        members
            .into_iter()
            .filter_map(|(occurrence, owner)| owner.map(|owner| (occurrence.as_str(), owner)))
            .collect()
    }

    pub(super) fn pose_paths(&self, evaluation: &str) -> Vec<&'a OccurrencePath> {
        let (mut poses, bottom) = self.merged(evaluation, |delta| &delta.poses);
        if let Some(extent) = bottom {
            for (path, pose) in &extent.state.poses {
                poses.entry(path).or_insert(Some(pose));
            }
        }
        poses
            .into_iter()
            .filter_map(|(path, pose)| pose.map(|_| path))
            .collect()
    }

    fn merged<K: Ord, V>(
        &self,
        evaluation: &str,
        map: impl Fn(&'a StateDelta) -> &'a BTreeMap<K, Option<V>>,
    ) -> (BTreeMap<&'a K, Option<&'a V>>, Option<&Extent<'a>>) {
        let mut entries = BTreeMap::new();
        let Some(mut last) = self.chains.index(evaluation) else {
            return (entries, None);
        };
        for index in self.chains.down(last) {
            last = index;
            let Some(at) = self.layers[index].as_ref() else {
                break;
            };
            if let Some(content) = &at.evaluation.content {
                for (key, value) in map(&content.delta) {
                    entries.entry(key).or_insert(value.as_ref());
                }
            }
        }
        let start = self.chains.start(last).ok().flatten();
        (entries, start.map(|extent| self.extents[extent].as_ref()))
    }
}

#[cfg(test)]
mod tests;

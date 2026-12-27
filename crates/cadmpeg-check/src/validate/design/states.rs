// SPDX-License-Identifier: Apache-2.0
//! The nameable entities and name tables of resolved states (§5.4, §5.5).
//!
//! A stored evaluation's state is its base with its delta applied; a
//! `Current(p)` base is the extent of the scope's current state at `p`: its
//! bodies, the records they reach, and those records' name entries. Lookups
//! walk down an evaluation's chain of bases, so no state is materialized.

use std::collections::{BTreeMap, HashMap, HashSet};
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
use cadmpeg_ir::queries::states::{records, Arena};
use cadmpeg_ir::queries::{EditError, ExtentIndex};

use cadmpeg_ir::queries::design::PositionKey;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;

fn entities(topology: &Topology) -> FastMap<&str, (Arena, Option<usize>)> {
    let topology_records = records(topology);
    let mut map =
        FastMap::with_capacity_and_hasher(topology_records.len(), FastBuildHasher::default());
    for (arena, id, offset) in topology_records {
        map.entry(id)
            .and_modify(|entry| *entry = (arena, None))
            .or_insert((arena, Some(offset)));
    }
    map
}

struct Layer<'a> {
    evaluation: &'a Evaluation,
    entities: FastMap<&'a str, (Arena, Option<usize>)>,
    removed: FastSet<&'a str>,
}

pub(super) struct Extent<'a> {
    pub(super) scope: &'a str,
    scope_id: &'a ProductDefinitionId,
    pub(super) state: &'a CurrentState,
    pub(super) records: FastSet<&'a str>,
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
    geometry: FastMap<&'a str, (Arena, Option<usize>)>,
    chains: StateChains<'a, usize>,
    layers: Vec<Option<Layer<'a>>>,
    pub(super) extents: Vec<Arc<Extent<'a>>>,
    extents_by_scope: FastMap<&'a str, Vec<usize>>,
    extent_by_scope_position: FastMap<(&'a str, PositionKey<'a>), usize>,
    pub(super) instances: Vec<Instance<'a>>,
    unproduced: FastMap<&'a str, FastSet<&'a str>>,
    /// Why the records that some bodies reach could not be read.
    refused: Option<EditError>,
}

pub(super) struct Chain<'s, 'a> {
    pub(super) layers: Vec<(&'a Topology, &'s FastSet<&'a str>)>,
    pub(super) bottom: Option<&'s Extent<'a>>,
}

impl<'a> States<'a> {
    pub(in crate::validate) fn new(ir: &'a CadIr) -> Self {
        let build_layer = |evaluation: &'a Evaluation| -> Option<Layer<'a>> {
            let content = evaluation.content.as_ref()?;
            let mut removed = FastSet::with_capacity_and_hasher(
                content.delta.removed.len(),
                FastBuildHasher::default(),
            );
            for record in &content.delta.removed {
                removed.insert(Arena::of_record(record).1);
            }
            Some(Layer {
                evaluation,
                entities: entities(&content.delta.records),
                removed,
            })
        };
        let evaluations = &ir.design.evaluations;
        let workers = Schedule::at_once(cadmpeg_core::parallelism());
        let layers: Vec<Option<Layer<'a>>> = workers
            .when(evaluations.len() >= 16)
            .map(evaluations.len(), |at| build_layer(&evaluations[at]));
        let has_extents = ir
            .design
            .scopes
            .iter()
            .any(|scope| !scope.current.is_empty());
        let mut extents: Vec<Arc<Extent<'a>>> = Vec::new();
        let mut instances: Vec<Instance<'a>> = Vec::new();
        let mut unproduced: FastMap<&'a str, FastSet<&'a str>> =
            FastMap::with_capacity_and_hasher(ir.design.scopes.len(), FastBuildHasher::default());
        let mut refused = None;
        let index = has_extents.then(|| ExtentIndex::new(&ir.geometry));
        let index = index.transpose().unwrap_or_else(|error| {
            refused = Some(error);
            None
        });
        if let Some(index) = index {
            let refusal = OnceLock::new();
            let reached_from = |bodies: &mut dyn Iterator<Item = &'a BodyId>| {
                index.ids(bodies).unwrap_or_else(|error| {
                    refusal.get_or_init(|| error);
                    Vec::new()
                })
            };
            let scopes = &ir.design.scopes;
            let definitions = &ir.model.product_definitions;
            let reached = workers.when(scopes.len() + definitions.len() >= 4).map(
                scopes.len() + definitions.len(),
                |at| match at.checked_sub(scopes.len()) {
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
                                    Arc::new(Extent {
                                        scope: scope.definition.as_str(),
                                        scope_id: &scope.definition,
                                        state,
                                        records: reached_from(&mut state.bodies.iter())
                                            .into_iter()
                                            .collect(),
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
                },
            );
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
        let mut extent_by_scope_position: FastMap<(&'a str, PositionKey<'a>), usize> =
            FastMap::with_capacity_and_hasher(extents.len(), FastBuildHasher::default());
        for (i, extent) in extents.iter().enumerate() {
            extents_by_scope.entry(extent.scope).or_default().push(i);
            extent_by_scope_position
                .entry((extent.scope, PositionKey::of(&extent.state.at)))
                .or_insert(i);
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
            geometry: entities(&ir.geometry),
            chains,
            layers,
            extents,
            extents_by_scope,
            extent_by_scope_position,
            instances,
            unproduced,
            refused,
        }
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
            .map(|&i| self.extents[i].clone())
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
        let mut last = self.chains.index(evaluation)?;
        for index in self.chains.down(last) {
            last = index;
            let at = self.layers[index].as_ref()?;
            if at.removed.contains(id) {
                return Some(false);
            }
            if let Some((found, _)) = at.entities.get(id) {
                return Some(found.label() == arena);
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
        let face = self.record(evaluation, id, |t| &t.faces, |f| f.id.as_str())?;
        let shell = self.record(
            evaluation,
            face.shell.as_str(),
            |t| &t.shells,
            |s| s.id.as_str(),
        )?;
        let region = self.record(
            evaluation,
            shell.region.as_str(),
            |t| &t.regions,
            |r| r.id.as_str(),
        )?;
        Some(region.body.as_str())
    }

    fn record<T: 'a>(
        &self,
        evaluation: &str,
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
            if at.removed.contains(id) {
                return None;
            }
            let topology = &at.evaluation.content.as_ref()?.delta.records;
            if let Some(record) = at.entities.get(id).and_then(|entry| get(topology, entry)) {
                return Some(record);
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
        for index in self.chains.down(last) {
            last = index;
            let at = self.layers[index].as_ref()?;
            if let Some(content) = &at.evaluation.content {
                for (entity, entry) in &content.delta.names {
                    seen.entry(entity).or_insert(entry.as_ref());
                }
            }
        }
        if let Some(extent) = self.chains.start(last).ok()? {
            let extent = self.extents[extent].as_ref();
            for (entity, entry) in self.ir.design.names.entries() {
                if extent.records.contains(entity.id()) {
                    seen.entry(entity).or_insert(Some(entry));
                }
            }
        }
        Some(
            seen.into_iter()
                .filter_map(|(entity, entry)| Some((entity, entry?)))
                .filter(|(entity, _)| self.holds(evaluation, entity) == Some(true))
                .collect(),
        )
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
            layers.push((&content.delta.records, &at.removed));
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

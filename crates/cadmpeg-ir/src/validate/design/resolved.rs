// SPDX-License-Identifier: Apache-2.0
//! Resolved states (§5.4, §5.5): an evaluation with content is its chain of
//! bases with each delta applied, down to `Empty` or to the extent of a
//! current state. Every check of a state's names, owners, members, instance
//! bodies, poses, and closure runs against the resolved state.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::records::{DesignRecords, MemberKey, OfKey, PositionKey};
use super::selections::check_path;
use crate::design::evaluation::{Evaluation, EvaluationStatus};
use crate::design::feature::FeatureOperation;
use crate::design::ids::ConfigurationId;
use crate::design::names::{NameEntry, NameKind};
use crate::design::refs::{EntityRef, RecordRef};
use crate::document::Topology;
use crate::ids::BodyId;
use crate::index::identities::IdentitySet;
use crate::index::{FastBuildHasher, ModelIndex};
use crate::process::state::ProcessState;
use crate::report::check::{Check, Finding};
use crate::schema::EntitySchema;
use crate::topology::ChildLists;
use state::{RefGraph, State};
use state_topology::StateRules;
use walk::{Bottom, Forest, Stored};

macro_rules! topology_arenas {
    ($target:ident) => {
        $target! {
            bodies: Body,
            regions: Region,
            shells: Shell,
            faces: Face,
            loops: Loop,
            coedges: Coedge,
            edges: Edge,
            vertices: Vertex,
            points: Point,
            surfaces: Surface,
            curves: Curve,
            subds: Subd,
            pcurves: Pcurve,
            procedural_surfaces: ProceduralSurface,
            procedural_curves: ProceduralCurve,
        }
    };
}

macro_rules! declare_arenas {
    ($($field:ident: $arena:ident,)*) => {
        /// A `Topology` arena.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(super) enum Arena {
            $($arena,)*
        }

        impl Arena {
            pub(super) const fn label(self) -> &'static str {
                match self {
                    $(Self::$arena => stringify!($field),)*
                }
            }

            pub(super) fn of_record(record: &RecordRef) -> (Self, &str) {
                match record {
                    $(RecordRef::$arena(id) => (Self::$arena, id.as_str()),)*
                }
            }
        }

        /// Each record of `topology`: its arena, identity, and index.
        pub(super) fn records(topology: &Topology) -> Vec<(Arena, &str, usize)> {
            let mut records = Vec::new();
            $(for (at, record) in topology.$field.iter().enumerate() {
                records.push((Arena::$arena, EntitySchema::identity(record), at));
            })*
            records
        }

        impl Located<'_> {
            /// Appends a copy of the record to its arena of `into`.
            fn copy_into(self, into: &mut Topology) {
                match self.arena {
                    $(Arena::$arena => into
                        .$field
                        .extend(self.topology.$field.get(self.index).cloned()),)*
                }
            }

            fn visit_references(
                self,
                ctx: &DecodeContext<'_>,
                visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
            ) -> Result<(), CodecError> {
                match self.arena {
                    $(Arena::$arena => match self.topology.$field.get(self.index) {
                        Some(record) => record.visit_references(ctx, visitor),
                        None => Ok(()),
                    },)*
                }
            }
        }
    };
}
topology_arenas!(declare_arenas);

impl Arena {
    pub(super) fn of_entity(entity: &EntityRef) -> (Self, &str) {
        match entity {
            EntityRef::Body(id) => (Self::Body, id.as_str()),
            EntityRef::Face(id) => (Self::Face, id.as_str()),
            EntityRef::Edge(id) => (Self::Edge, id.as_str()),
            EntityRef::Vertex(id) => (Self::Vertex, id.as_str()),
            EntityRef::Surface(id) => (Self::Surface, id.as_str()),
            EntityRef::Curve(id) => (Self::Curve, id.as_str()),
            EntityRef::Subd(id) => (Self::Subd, id.as_str()),
        }
    }

    /// The name kind of an entity of this arena; a subdivision cage and a
    /// record no `EntityRef` names have none.
    pub(super) const fn name_kind(self) -> Option<NameKind> {
        match self {
            Self::Body => Some(NameKind::Body),
            Self::Face => Some(NameKind::Face),
            Self::Edge => Some(NameKind::Edge),
            Self::Vertex => Some(NameKind::Vertex),
            Self::Surface => Some(NameKind::Surface),
            Self::Curve => Some(NameKind::Curve),
            _ => None,
        }
    }
}

impl fmt::Display for Arena {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A topology record of a state: the `Topology` that holds it, its index
/// there, and its slot in the [`RefGraph`] of the walk.
#[derive(Clone, Copy)]
struct Located<'a> {
    arena: Arena,
    topology: &'a Topology,
    index: usize,
    slot: u32,
}

/// Topology records by identity.
type Records<'a> = HashMap<&'a str, Located<'a>, FastBuildHasher>;

/// The records that a current state's bodies reach, and their name entries.
struct Extent<'a> {
    records: Records<'a>,
    names: BTreeMap<&'a EntityRef, &'a NameEntry>,
}

/// Each record of `topology`, a `Topology` of `graph`, by identity, keeping
/// the first of a repeated one.
fn locate<'a>(graph: &RefGraph<'a>, topology: &'a Topology) -> Records<'a> {
    let topology_records = records(topology);
    let mut located =
        Records::with_capacity_and_hasher(topology_records.len(), FastBuildHasher::default());
    let Some(first) = graph.first_slot(topology) else {
        return located;
    };
    for (slot, (_, id, _)) in (first..).zip(topology_records) {
        located.entry(id).or_insert_with(|| graph.located(slot));
    }
    located
}

/// What the bottom of a chain of bases reads: `'a` borrows the document and
/// `'g` the reference graph of the walk.
struct Resolver<'a, 'g, 'c> {
    index: &'c DesignRecords<'a>,
    graph: &'g RefGraph<'g>,
    geometry: Records<'g>,
    children: ChildLists<'a>,
}

impl<'a: 'g, 'g, 'c> Resolver<'a, 'g, 'c> {
    fn new(index: &'c DesignRecords<'a>, graph: &'g RefGraph<'g>) -> Self {
        let ir = index.ir;
        Self {
            index,
            graph,
            geometry: locate(graph, &ir.geometry),
            children: ir.geometry.child_lists(),
        }
    }
}

impl<'a: 'g, 'g> Resolver<'a, 'g, '_> {
    /// The children of a current-geometry record that only their parent
    /// pointers list (D29): a body's regions and a shell's faces.
    fn derived_children(&self, located: Located<'g>) -> Vec<&'g str> {
        match located.arena {
            Arena::Body => located
                .topology
                .bodies
                .get(located.index)
                .map(|body| self.children.stated_body_regions(&body.id))
                .unwrap_or_default()
                .iter()
                .map(|region| region.id.as_str())
                .collect(),
            Arena::Shell => located
                .topology
                .shells
                .get(located.index)
                .map(|shell| self.children.stated_shell_faces(&shell.id))
                .unwrap_or_default()
                .iter()
                .map(|face| face.id.as_str())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The state a chain of bases ends on: nothing, or the extent of a
    /// scope's current state at a position, its bodies and the records of the
    /// current geometry they reach, through references and through the
    /// derived child lists, their name entries, and its poses. `None` where
    /// the scope has no current state there.
    fn bottom(&self, checks: bool, bottom: Bottom<'_>) -> Option<State<'g>> {
        let Bottom::Current(scope, position) = bottom else {
            return Some(State::empty(self.graph));
        };
        let current = self.index.scopes.get(scope).and_then(|scope| {
            scope
                .current
                .iter()
                .find(|current| PositionKey::of(&current.at) == position)
        })?;
        let extent = self.geometry_extent(&current.bodies, checks);
        Some(State::bottom(
            checks,
            self.graph,
            &extent.records,
            extent.names,
            if checks {
                current.poses.iter().collect()
            } else {
                BTreeMap::new()
            },
        ))
    }

    /// The topology records that `bodies` reach through the derived child
    /// lists and references, with their name entries.
    fn geometry_extent<'b>(
        &self,
        bodies: impl IntoIterator<Item = &'b BodyId>,
        include_names: bool,
    ) -> Extent<'g> {
        let mut records = Records::default();
        let mut pending: Vec<&'g str> = bodies
            .into_iter()
            .filter_map(|body| {
                self.geometry
                    .get_key_value(body.as_str())
                    .map(|(id, _)| *id)
            })
            .collect();
        while let Some(id) = pending.pop() {
            let Some(located) = self.geometry.get(id).copied() else {
                continue;
            };
            if records.insert(id, located).is_some() {
                continue;
            }
            pending.extend(self.derived_children(located));
            for &target in self.graph.targets(located.slot) {
                let Some(target) = self.graph.record_name(target) else {
                    continue;
                };
                if let Some((target, _)) = self.geometry.get_key_value(target) {
                    if !records.contains_key(target) {
                        pending.push(target);
                    }
                }
            }
        }
        let mut names = BTreeMap::new();
        if !include_names {
            return Extent { records, names };
        }
        for (entity, entry) in self.index.ir.design.names.entries() {
            let (arena, id) = Arena::of_entity(entity);
            if records
                .get(id)
                .is_some_and(|located| located.arena == arena)
            {
                names.insert(entity, entry);
            }
        }
        Extent { records, names }
    }
}

impl IdentitySet for BTreeSet<&str> {
    fn contains(&self, id: &str) -> bool {
        self.contains(id)
    }
}

impl IdentitySet for HashSet<&str, FastBuildHasher> {
    fn contains(&self, id: &str) -> bool {
        self.contains(id)
    }
}

/// Whether a reference to `target` from a state leaves it: the state does
/// not hold `target` (`held` false), and `target` is a record of a
/// `Topology` of the document or no record of it.
pub(crate) fn leaves_state(
    held: bool,
    target: &str,
    topology: &impl IdentitySet,
    ids: &ModelIndex<'_>,
) -> bool {
    !held && (topology.contains(target) || !IdentitySet::contains(ids, target))
}

/// The topology arena of each record id of `topology`, keeping the first of
/// a repeated one.
fn arenas(topology: &Topology) -> HashMap<&str, Arena, FastBuildHasher> {
    let mut arenas = HashMap::default();
    for (arena, id, _) in records(topology) {
        arenas.entry(id).or_insert(arena);
    }
    arenas
}

/// The `Topology` of each delta of `deltas`.
fn delta_records<'a>(
    deltas: impl Iterator<Item = &'a crate::design::evaluation::StateDelta>,
) -> impl Iterator<Item = &'a Topology> {
    deltas.map(|delta| &delta.records)
}

pub(super) fn check_resolved_states(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'_>,
    ids: &ModelIndex<'_>,
    workers: usize,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let ir = index.ir;
    let has_names = !ir.design.names.entries().is_empty();
    let has_evaluations = ir
        .design
        .evaluations
        .iter()
        .any(|evaluation| evaluation.content.is_some());
    if !has_names && !has_evaluations {
        return Ok(());
    }
    if has_names {
        check_current_names(ir, &arenas(&ir.geometry), findings);
    }
    let unproduced: BTreeSet<&BodyId> = ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.unproduced)
        .collect();
    if !has_evaluations && unproduced.is_empty() {
        return Ok(());
    }
    let evaluations = &ir.design.evaluations;
    let deltas = || {
        evaluations
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref().map(|content| &content.delta))
    };
    let graph = RefGraph::new(
        ctx,
        std::iter::once(&ir.geometry).chain(delta_records(deltas())),
        Some(ids),
    )?;
    let resolver = Resolver::new(index, &graph);
    if has_names && !unproduced.is_empty() {
        let extent = resolver.geometry_extent(unproduced.iter().copied(), true);
        for (entity, entry) in &extent.names {
            if entry.name.is_some() {
                super::error(
                    findings,
                    entity.id(),
                    crate::rule!(
                        "design.entity-unproduced-body-must-no-structured",
                        "an entity of an unproduced body must have no structured name"
                    ),
                );
            }
        }
    }
    if !has_evaluations {
        return Ok(());
    }
    let forest = Forest::of_evaluations(evaluations);
    let (bottoms, children) = forest.branches();
    let bottoms: Vec<(Bottom<'_>, Vec<usize>)> = bottoms.into_iter().collect();
    let mut by_record = vec![Vec::new(); evaluations.len()];
    let mut ruled = vec![Vec::new(); evaluations.len()];
    let mut committed_bottoms = 0;
    if bottoms.len() >= 2 && workers > 1 {
        let weights: Vec<usize> = bottoms
            .iter()
            .map(|(_, roots)| below_roots(evaluations, &children, roots))
            .collect();
        let total = weights.iter().sum::<usize>().max(1);
        #[cfg(test)]
        let cap = crate::test_support::evaluation_work::EVALUATION_CAP.with(std::cell::Cell::get);
        let wave_size = workers.checked_mul(4).unwrap_or(workers);
        for wave_start in (0..bottoms.len()).step_by(wave_size) {
            let wave_end = (wave_start + wave_size).min(bottoms.len());
            let wave_len = wave_end - wave_start;
            let mut dispatch: Vec<(usize, usize)> = (wave_start..wave_end)
                .map(|idx| (idx - wave_start, idx))
                .collect();
            if dispatch.len() < 2 {
                break;
            }
            dispatch.sort_unstable_by(|&(sa, ia), &(sb, ib)| {
                weights[ib].cmp(&weights[ia]).then_with(|| sa.cmp(&sb))
            });
            let forks = ctx.fork_each(workers, &dispatch, |fork_ctx, &(_, idx)| {
                let weight = weights[idx];
                let run = || {
                    let (below, roots) = &bottoms[idx];
                    let Some(initial_state) = resolver.bottom(true, *below) else {
                        return Some(Vec::new());
                    };
                    let rules = StateRules::new(fork_ctx, ids.native_view());
                    let inner_workers = if bottoms.len() >= workers {
                        1
                    } else {
                        (workers * weight).div_ceil(total).clamp(1, workers)
                    };
                    let mut ruled = vec![Vec::new(); evaluations.len()];
                    let mut state = Some(initial_state);
                    let walked = rules
                        .run(inner_workers, &mut ruled, |checks| {
                            let state = match state.take() {
                                Some(state) => state,
                                None => match resolver.bottom(true, *below) {
                                    Some(state) => state,
                                    None => return Ok(Vec::new()),
                                },
                            };
                            WalkBottom {
                                index,
                                forest: &forest,
                                children: &children,
                                unproduced: &unproduced,
                            }
                            .walk(state, roots, true, checks)
                        })
                        .ok()?;
                    let mut results = Vec::new();
                    for (at, mut found, stored) in walked {
                        found.append(&mut ruled[at]);
                        found.extend(stored);
                        if !found.is_empty() {
                            results.push((at, found));
                        }
                    }
                    Some(results)
                };
                #[cfg(test)]
                if let Some(cap) = cap {
                    return crate::test_support::evaluation_work::with_evaluation_cap(cap, run);
                }
                run()
            });
            let mut ordered: Vec<Option<_>> =
                std::iter::repeat_with(|| None).take(wave_len).collect();
            for (&(slot, _), fork) in dispatch.iter().zip(forks) {
                ordered[slot] = Some(fork);
            }
            let mut wave_refused = false;
            for slot in ordered {
                let Some(fork) = slot else {
                    wave_refused = true;
                    break;
                };
                if !ctx.commit_fork(&fork) {
                    wave_refused = true;
                    break;
                }
                for (at, found) in fork.value {
                    by_record[at] = found;
                }
                committed_bottoms += 1;
            }
            if wave_refused {
                break;
            }
        }
    }
    let rule_workers = if bottoms.len() == 1 { workers } else { 1 };
    for (below, roots) in &bottoms[committed_bottoms..] {
        let Some(state) = resolver.bottom(true, *below) else {
            continue;
        };
        let mut committed = 0;
        if bottoms.len() == 1 && workers > 1 && roots.len() > 1 {
            // Each fork keeps a copy of the bottom. Bound the copies across all
            // current bases by the amount of new topology. The empty bottom has
            // only one group of roots.
            let changed = roots
                .iter()
                .filter_map(|&at| evaluations[at].content.as_ref())
                .map(|content| {
                    content.delta.records.vertices.len() + content.delta.records.edges.len()
                })
                .sum::<usize>();
            let copies = match below {
                Bottom::Empty => workers,
                Bottom::Current(..) => changed / state.len().max(evaluations.len()),
            };
            let width = copies.min(workers).min(roots.len()).max(1);
            let batches: Vec<_> = roots.chunks(roots.len().div_ceil(width)).collect();
            // Each batch checks its states' rules on threads in proportion to
            // the new topology below its roots.
            let weighted = batches
                .iter()
                .map(|&batch| (batch, below_roots(evaluations, &children, batch)))
                .collect::<Vec<_>>();
            let total = weighted
                .iter()
                .map(|&(_, weight)| weight)
                .sum::<usize>()
                .max(1);
            #[cfg(test)]
            let cap =
                crate::test_support::evaluation_work::EVALUATION_CAP.with(std::cell::Cell::get);
            let forks = ctx.fork_each(width, &weighted, |fork_ctx, &(batch, weight)| {
                let run = || {
                    let rules = StateRules::new(fork_ctx, ids.native_view());
                    let per_batch_cap = (workers / width).max(1);
                    let rule_workers = (workers * weight).div_ceil(total).clamp(1, per_batch_cap);
                    let mut ruled = vec![Vec::new(); evaluations.len()];
                    let walked = rules
                        .run(rule_workers, &mut ruled, |checks| {
                            WalkBottom {
                                index,
                                forest: &forest,
                                children: &children,
                                unproduced: &unproduced,
                            }
                            .walk(
                                state.clone(),
                                batch,
                                batch.last() == roots.last(),
                                checks,
                            )
                        })
                        .ok()?;
                    let mut results = Vec::new();
                    for (at, mut found, stored) in walked {
                        found.append(&mut ruled[at]);
                        found.extend(stored);
                        if !found.is_empty() {
                            results.push((at, found));
                        }
                    }
                    Some(results)
                };
                #[cfg(test)]
                if let Some(cap) = cap {
                    return crate::test_support::evaluation_work::with_evaluation_cap(cap, run);
                }
                run()
            });
            for (fork, batch) in forks.into_iter().zip(&batches) {
                if !ctx.commit_fork(&fork) {
                    break;
                }
                for (at, found) in fork.value {
                    by_record[at] = found;
                }
                committed += batch.len();
            }
            if committed == roots.len() {
                continue;
            }
        }
        let rules = StateRules::new(ctx, ids.native_view());
        let mut state = Some(state);
        let results = rules.run(rule_workers, &mut ruled, |checks| {
            let state = match state.take() {
                Some(state) => state,
                None => {
                    let Some(state) = resolver.bottom(true, *below) else {
                        return Ok(Vec::new());
                    };
                    state
                }
            };
            WalkBottom {
                index,
                forest: &forest,
                children: &children,
                unproduced: &unproduced,
            }
            .walk(state, &roots[committed..], true, checks)
        })?;
        for (at, mut found, stored) in results {
            found.append(&mut ruled[at]);
            found.extend(stored);
            by_record[at] = found;
        }
    }
    findings.extend(by_record.into_iter().flatten());
    Ok(())
}

struct WalkBottom<'ir, 'g, 'b> {
    index: &'b DesignRecords<'ir>,
    forest: &'b Forest<'g>,
    children: &'b [Vec<usize>],
    unproduced: &'b BTreeSet<&'ir BodyId>,
}

type BottomWalkItem = (usize, Vec<Finding>, Vec<Finding>);

impl<'g> WalkBottom<'_, 'g, '_> {
    fn walk(
        &self,
        state: State<'g>,
        roots: &[usize],
        last_group: bool,
        checks: &mut state_topology::Checks<'_, '_, '_, 'g>,
    ) -> Result<Vec<BottomWalkItem>, CodecError> {
        let mut results = Vec::new();
        self.forest.walk_roots(
            state,
            roots,
            self.children,
            last_group,
            |at, record, state| {
                let (Stored::Evaluation(evaluation), Some(delta)) = (record, record.delta()) else {
                    return Ok(());
                };
                let mut found = Vec::new();
                let applied = apply_evaluation(
                    self.index,
                    state,
                    evaluation,
                    delta,
                    self.unproduced,
                    &mut found,
                )?;
                checks.check(
                    at,
                    state,
                    &applied,
                    evaluation.id.as_str(),
                    evaluation.status == EvaluationStatus::Current,
                )?;
                let mut stored = Vec::new();
                check_stored_bodies(self.index, evaluation, state, &mut stored);
                results.push((at, found, stored));
                Ok(())
            },
        )?;
        Ok(results)
    }
}

/// The vertices and edges that the deltas of `roots` and of every
/// evaluation above them state, and one for each such evaluation.
fn below_roots(evaluations: &[Evaluation], children: &[Vec<usize>], roots: &[usize]) -> usize {
    let mut stack = roots.to_vec();
    let mut weight = 0;
    while let Some(at) = stack.pop() {
        weight += 1 + evaluations[at].content.as_ref().map_or(0, |content| {
            content.delta.records.vertices.len() + content.delta.records.edges.len()
        });
        stack.extend(&children[at]);
    }
    weight
}

fn apply_evaluation<'a>(
    index: &DesignRecords<'_>,
    state: &mut State<'a>,
    evaluation: &'a Evaluation,
    delta: &'a crate::design::evaluation::StateDelta,
    unproduced: &BTreeSet<&BodyId>,
    findings: &mut Vec<Finding>,
) -> Result<state::Applied, CodecError> {
    let id = evaluation.id.as_str();

    let applied = state.apply(true, delta, Some((id, &mut *findings)))?;
    for body in unproduced {
        if state.holds(Arena::Body, body.as_str()) {
            super::error(
                findings,
                id,
                crate::rule!(
                    "design.evaluation-states-unproduced-body",
                    "evaluation states unproduced body {}",
                    body.as_str()
                ),
            );
        }
    }
    let root = Some(evaluation.scope.as_str());
    check_entries(index, state, root, index.moved_occurrences(), id, findings);
    check_closure(state, id, findings);
    Ok(applied)
}

/// Every name entry of the current geometry names an entity of it.
fn check_current_names(
    ir: &crate::document::CadIr,
    geometry: &HashMap<&str, Arena, FastBuildHasher>,
    findings: &mut Vec<Finding>,
) {
    for entity in ir.design.names.entries().keys() {
        let (arena, id) = Arena::of_entity(entity);
        let held = geometry.get(id) == Some(&arena);
        if !held {
            super::error(
                findings,
                id,
                crate::rule!(
                    "design.name-entry-names-no-record-current",
                    "name entry names {id}, which is no record of the current geometry's {arena}"
                ),
            );
        }
    }
}

/// The resolved state's name, owner, member, instance-body, and pose entries
/// name what the state holds; instance-body and pose paths resolve from
/// `root`, the definition of the state's scope.
fn check_entries(
    index: &DesignRecords<'_>,
    state: &State<'_>,
    root: Option<&str>,
    moved: &BTreeSet<&str>,
    evaluation: &str,
    findings: &mut Vec<Finding>,
) {
    for entity in &state.unheld {
        let (arena, id) = Arena::of_entity(entity);
        super::error(
            findings,
            evaluation,
            crate::rule!(
                "design.name-entry-names-no-record-resolved",
                "name entry names {id}, which is no record of the resolved state's {arena}"
            ),
        );
    }
    for (body, owner) in &state.owners {
        if !state.holds(Arena::Body, body.as_str()) {
            super::error(
                findings,
                evaluation,
                crate::rule!(
                    "design.owner-entry-names-no-body-resolved",
                    "owner entry names {}, which is no body of the resolved state",
                    body.as_str()
                ),
            );
        }
        if !index.definitions.contains_key(owner.as_str()) {
            super::error(
                findings,
                evaluation,
                crate::rule!(
                    "design.owner-entry-names-no-product-definition",
                    "owner entry names {}, which is no product definition",
                    owner.as_str()
                ),
            );
        }
    }
    for (occurrence, owner) in &state.members {
        if !index.occurrences.contains_key(occurrence) {
            super::error(
                findings,
                evaluation,
                crate::rule!(
                    "design.member-entry-names-no-occurrence-model",
                    "member entry names {occurrence}, which is no occurrence of the model"
                ),
            );
        }
        if !index.definitions.contains_key(owner.as_str()) {
            super::error(
                findings,
                evaluation,
                crate::rule!(
                    "design.member-entry-names-no-product-definition",
                    "member entry names {}, which is no product definition",
                    owner.as_str()
                ),
            );
        }
    }
    for (path, bodies) in &state.instance_bodies {
        check_path(index, root, path, moved, evaluation, findings);
        for body in *bodies {
            if !state.holds(Arena::Body, body.as_str()) {
                super::error(
                    findings,
                    evaluation,
                    crate::rule!(
                        "design.instance-body-entry-lists-no-body",
                        "instance-body entry lists {}, which is no body of the resolved state",
                        body.as_str()
                    ),
                );
            }
        }
    }
    for path in state.poses.keys() {
        check_path(index, root, path, moved, evaluation, findings);
    }
}

/// Each record of the resolved state references only topology records of the
/// state: a reference to an id that the state does not hold is reported
/// unless the id is a record of the document outside every `Topology`, which
/// the reference checks resolve.
fn check_closure(state: &State<'_>, evaluation: &str, findings: &mut Vec<Finding>) {
    for (id, target) in &state.open {
        super::error(
            findings,
            evaluation,
            crate::rule!("design.record-resolved-state-references-state-does", "record {id} of the resolved state references {target}, which the state does not hold"),
        );
    }
}

/// Where the state after a stored-geometry feature is stored, it holds each
/// body that the feature's definition in the evaluation's configuration
/// names (§5.10).
fn check_stored_bodies(
    index: &DesignRecords<'_>,
    evaluation: &Evaluation,
    state: &State<'_>,
    findings: &mut Vec<Finding>,
) {
    let OfKey::State(PositionKey::After(MemberKey::Feature(feature))) = OfKey::of(&evaluation.of)
    else {
        return;
    };
    let Some(feature) = index.features.get(feature) else {
        return;
    };
    let configuration = evaluation
        .configuration
        .as_ref()
        .map(ConfigurationId::as_str);
    let Some(FeatureOperation::Stored {
        bodies: Some(bodies),
        ..
    }) = index
        .definition_in(feature, configuration, None)
        .map(|definition| &definition.operation)
    else {
        return;
    };
    for body in bodies {
        if !state.holds(Arena::Body, body.as_str()) {
            super::error(
                findings,
                evaluation.id.as_str(),
                crate::rule!(
                    "design.stored-feature-names-no-body-state",
                    "stored feature {} names {}, which is no body of the state after it",
                    feature.id.as_str(),
                    body.as_str()
                ),
            );
        }
    }
}

/// Each process state with content resolves like an evaluation (§7.9): its
/// chain of process states, down to a design base, with each delta applied.
/// `scope` gives the design scope of a state's setup, which a `Current` base
/// reads. Every resolved state's entries name what it holds, and it is
/// closed. Findings are reported under [`Check::Process`].
pub(in crate::validate) fn check_process_states<'a>(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'a>,
    ids: &ModelIndex<'_>,
    scope: impl Fn(&ProcessState) -> Option<&'a str>,
    workers: usize,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let ir = index.ir;
    let states = &ir.process.states;
    if states.iter().all(|state| state.content.is_none()) {
        return Ok(());
    }
    let deltas = ir
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref().map(|content| &content.delta))
        .chain(
            states
                .iter()
                .filter_map(|state| state.content.as_ref().map(|content| &content.delta)),
        );
    let graph = RefGraph::new(
        ctx,
        std::iter::once(&ir.geometry).chain(delta_records(deltas)),
        Some(ids),
    )?;
    let resolver = Resolver::new(index, &graph);
    let moved = index.moved_occurrences();
    let rules = StateRules::new(ctx, ids.native_view());
    let forest = Forest::of_process_states(&ir.design.evaluations, states, &scope);
    let offset = ir.design.evaluations.len();
    let mut ruled: Vec<Vec<Finding>> = vec![Vec::new(); states.len()];
    let found = rules.run(workers, &mut ruled, |checks| {
        let mut found: Vec<Vec<Finding>> = vec![Vec::new(); states.len()];
        forest.walk(
            |bottom| Ok(resolver.bottom(true, bottom)),
            |at, record, state| {
                let Some(delta) = record.delta() else {
                    return Ok(());
                };
                let Stored::Process(process) = record else {
                    state.apply(true, delta, None)?;
                    return Ok(());
                };
                let id = process.id.as_str();
                let findings = &mut found[at - offset];
                let applied = state.apply(true, delta, Some((id, &mut *findings)))?;
                check_entries(index, state, scope(process), moved, id, findings);
                check_closure(state, id, findings);
                let caches = process.status == EvaluationStatus::Current;
                checks.check(at - offset, state, &applied, id, caches)?;
                Ok(())
            },
        )?;
        Ok(found)
    })?;
    findings.extend(
        found
            .into_iter()
            .zip(ruled)
            .flat_map(|(found, ruled)| found.into_iter().chain(ruled))
            .map(|finding| Finding {
                check: Check::Process,
                ..finding
            }),
    );
    Ok(())
}

mod state;
mod state_topology;
#[cfg(test)]
mod tests;
pub(crate) mod visit;
mod walk;

#[cfg(test)]
mod multi_scope_tests {
    use super::check_resolved_states;
    use crate::design::container::{Container, OrderedKind, Rollback};
    use crate::design::evaluation::{EvaluationStatus, StateBase, StateContent, StateDelta};
    use crate::design::ids::ConfigurationId;
    use crate::design::refs::{Evaluated, Member, Position};
    use crate::design::scope::DesignScope;
    use crate::ids::{BodyId, ProductDefinitionId};
    use crate::index::ModelIndex;
    use crate::products::{ProductDefinition, ProductDefinitionKind, Storage};
    use crate::report::check::Finding;
    use crate::validate::design::fixture::{
        body, configuration, document, evaluation, feature, id, stored, unresolved,
    };
    use crate::validate::design::records::DesignRecords;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn resolved_states_parallel_bottoms_matches_serial_on_multi_scope_refusals() {
        let base = document();
        let body_id: BodyId = body(&base);
        let mut ir = base;
        for scope_idx in 1..9_usize {
            let scope_id: ProductDefinitionId = id("definition", &format!("part-{scope_idx}"));
            let cfg_id: ConfigurationId = id("configuration", &format!("cfg-{scope_idx}"));
            let tl_id: crate::design::ids::ContainerId =
                id("container", &format!("tl-{scope_idx}"));
            let feat_a = feature(&format!("feat-a-{scope_idx}"));
            let feat_b = feature(&format!("feat-b-{scope_idx}"));
            let mut f_a = unresolved(
                &format!("feat-a-{scope_idx}"),
                crate::design::feature::OperationFamily::Extrude,
            );
            f_a.id = feat_a.clone();
            let mut f_b = unresolved(
                &format!("feat-b-{scope_idx}"),
                crate::design::feature::OperationFamily::Fillet,
            );
            f_b.id = feat_b.clone();
            ir.design.features.push(f_a);
            ir.design.features.push(f_b);

            ir.model.product_definitions.push(ProductDefinition {
                kind: Some(ProductDefinitionKind::Part),
                bodies: vec![body_id.clone()],
                ..ProductDefinition::new(scope_id.clone(), Storage::Embedded)
            });

            let mut cfg = configuration(&format!("cfg-{scope_idx}"), None);
            cfg.id = cfg_id.clone();
            cfg.scope = scope_id.clone();
            ir.design.configurations.push(cfg);

            ir.design.containers.push(Container::Ordered {
                name: None,
                id: tl_id.clone(),
                kind: OrderedKind::Timeline,
                members: vec![
                    Member::Feature(feat_a.clone()),
                    Member::Feature(feat_b.clone()),
                ],
                folders: Vec::new(),
                rollback: Some(Rollback::End),
                placement: None,
            });

            let scope = DesignScope {
                definition: scope_id.clone(),
                roots: vec![tl_id],
                active_configuration: Some(cfg_id.clone()),
                active_arrangements: BTreeSet::new(),
                occurrences: BTreeMap::new(),
                current: ir.design.scopes[0].current.clone(),
                unproduced: BTreeSet::default(),
                unstated: None,
            };
            ir.design.scopes.push(scope);

            let mut content_a = stored(StateBase::Current(Position::After(Member::Feature(
                feat_b.clone(),
            ))));
            if scope_idx % 3 == 0 {
                content_a
                    .delta
                    .owners
                    .insert(body_id.clone(), Some(id("definition", "other")));
                content_a.delta.owners.insert(
                    id("body", &format!("missing-{scope_idx}")),
                    Some(id("definition", "part")),
                );
            }
            let mut eval_a = evaluation(
                &format!("eval-a-{scope_idx}"),
                "base",
                Evaluated::State(Position::After(Member::Feature(feat_a))),
                Some(content_a),
            );
            eval_a.scope = scope_id.clone();
            eval_a.configuration = Some(cfg_id.clone());
            ir.design.evaluations.push(eval_a);

            let mut eval_b = evaluation(
                &format!("eval-b-{scope_idx}"),
                "base",
                Evaluated::State(Position::After(Member::Feature(feat_b))),
                Some(StateContent {
                    base: StateBase::Empty,
                    delta: StateDelta::default(),
                }),
            );
            eval_b.scope = scope_id;
            eval_b.configuration = Some(cfg_id);
            eval_b.status = EvaluationStatus::Stale;
            ir.design.evaluations.push(eval_b);
        }
        ir.finalize();

        let run = |workers: usize, max_depth: u64| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = max_depth;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let index = ModelIndex::build(&ir);
            let records = DesignRecords::new(&ir);
            let mut findings: Vec<Finding> = Vec::new();
            let res = check_resolved_states(&ctx, &records, &index, workers, &mut findings);
            (res.is_ok(), findings)
        };

        let (ok_1, findings_1) = run(1, 1024);
        let (ok_n, findings_n) = run(8, 1024);
        assert!(ok_1 && ok_n);
        assert_eq!(findings_1, findings_n);

        // Tighter recursion/refusal depth budget: 1T and 8T must match identically.
        let (ref_ok_1, ref_findings_1) = run(1, 1);
        let (ref_ok_n, ref_findings_n) = run(8, 1);
        assert_eq!(ref_ok_1, ref_ok_n);
        assert_eq!(ref_findings_1, ref_findings_n);
    }
}

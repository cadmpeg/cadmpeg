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
use state::{Checks, Closure, State};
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

/// A topology record of a state: the `Topology` that holds it and its slot.
#[derive(Clone, Copy)]
struct Located<'a> {
    arena: Arena,
    topology: &'a Topology,
    index: usize,
}

/// Topology records by identity.
type Records<'a> = HashMap<&'a str, Located<'a>, FastBuildHasher>;

/// The records that a current state's bodies reach, and their name entries.
struct Extent<'a> {
    records: Records<'a>,
    names: BTreeMap<&'a EntityRef, &'a NameEntry>,
}

/// Each record of `topology`, by identity, keeping the first of a repeated one.
fn locate(topology: &Topology) -> Records<'_> {
    let mut located = Records::default();
    for (arena, id, index) in records(topology) {
        located.entry(id).or_insert(Located {
            arena,
            topology,
            index,
        });
    }
    located
}

struct Resolver<'a, 'c, 'd> {
    ctx: &'c DecodeContext<'d>,
    index: &'c DesignRecords<'a>,
    geometry: Records<'a>,
    children: ChildLists<'a>,
}

impl<'a> Resolver<'a, '_, '_> {
    /// The children of a current-geometry record that only their parent
    /// pointers list (D29): a body's regions and a shell's faces.
    fn derived_children(&self, located: Located<'a>) -> Vec<&'a str> {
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
    fn bottom(
        &self,
        closure: &Closure<'_, 'a, '_, '_>,
        bottom: Bottom<'a>,
    ) -> Result<Option<State<'a>>, CodecError> {
        let Bottom::Current(scope, position) = bottom else {
            return Ok(Some(State::default()));
        };
        let Some(current) = self.index.scopes.get(scope).and_then(|scope| {
            scope
                .current
                .iter()
                .find(|current| PositionKey::of(&current.at) == position)
        }) else {
            return Ok(None);
        };
        let extent = self.geometry_extent(&current.bodies, closure.checks.is_some())?;
        State::bottom(
            closure,
            extent.records,
            extent.names,
            if closure.checks.is_some() {
                current.poses.iter().collect()
            } else {
                BTreeMap::new()
            },
        )
        .map(Some)
    }

    /// The topology records that `bodies` reach through the derived child
    /// lists and references, with their name entries.
    fn geometry_extent(
        &self,
        bodies: impl IntoIterator<Item = &'a BodyId>,
        include_names: bool,
    ) -> Result<Extent<'a>, CodecError> {
        let mut records = Records::default();
        let mut pending: Vec<&'a str> = bodies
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
            located.visit_references(self.ctx, &mut |target| {
                if let Some((target, _)) = self.geometry.get_key_value(target) {
                    if !records.contains_key(target) {
                        pending.push(target);
                    }
                }
                Ok(())
            })?;
        }
        let mut names = BTreeMap::new();
        if !include_names {
            return Ok(Extent { records, names });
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
        Ok(Extent { records, names })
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

/// The ids of every `Topology` of the document: the current geometry's and
/// those of the deltas of `deltas`.
fn topology_ids<'a>(
    geometry: &Records<'a>,
    deltas: impl Iterator<Item = &'a crate::design::evaluation::StateDelta>,
) -> HashSet<&'a str, FastBuildHasher> {
    let mut topology: HashSet<_, FastBuildHasher> = geometry.keys().copied().collect();
    for delta in deltas {
        topology.extend(records(&delta.records).into_iter().map(|(_, id, _)| id));
    }
    topology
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
    let geometry = locate(&ir.geometry);
    if has_names {
        check_current_names(ir, &geometry, findings);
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
    let resolver = Resolver {
        ctx,
        index,
        geometry,
        children: ir.geometry.child_lists(),
    };
    if has_names && !unproduced.is_empty() {
        let extent = resolver.geometry_extent(unproduced.iter().copied(), true)?;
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
    let evaluations = &ir.design.evaluations;
    let topology = topology_ids(
        &resolver.geometry,
        evaluations
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref().map(|content| &content.delta)),
    );
    let closure = Closure {
        ctx,
        checks: Some(Checks {
            topology: &topology,
            ids,
        }),
    };
    let forest = Forest::of_evaluations(evaluations);
    let (bottoms, children) = forest.branches();
    let mut by_record = vec![Vec::new(); evaluations.len()];
    let mut ruled = vec![Vec::new(); evaluations.len()];
    let rule_workers = if bottoms.len() == 1 { workers } else { 1 };
    for (below, roots) in bottoms {
        let Some(state) = resolver.bottom(&closure, below)? else {
            continue;
        };
        // Each fork needs a thread-local design index and a copy of the
        // bottom. Bound the copies across all current bases by the amount
        // of new topology. The empty bottom has only one group of roots.
        let changed = roots
            .iter()
            .filter_map(|&at| evaluations[at].content.as_ref())
            .map(|content| content.delta.records.vertices.len() + content.delta.records.edges.len())
            .sum::<usize>();
        let copies = match below {
            Bottom::Empty => workers,
            Bottom::Current(..) => changed / state.records.len().max(evaluations.len()),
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
        let cap = crate::test_support::evaluation_work::EVALUATION_CAP.with(std::cell::Cell::get);
        let forks = ctx.fork_each(width, &weighted, |ctx, &(batch, weight)| {
            let run = || {
                let index = DesignRecords::new(ir);
                let closure = Closure {
                    ctx,
                    checks: Some(Checks {
                        topology: &topology,
                        ids,
                    }),
                };
                let rules = StateRules::new(ctx, ids.native_view());
                let rule_workers = (workers * weight).div_ceil(total).clamp(1, workers);
                let mut ruled = vec![Vec::new(); evaluations.len()];
                let walked = rules
                    .run(rule_workers, &mut ruled, |checks| {
                        let mut walked = Vec::new();
                        forest.walk_roots(
                            ctx,
                            state.clone(),
                            batch,
                            &children,
                            batch.last() == roots.last(),
                            |at, record, state| {
                                let (Stored::Evaluation(evaluation), Some(delta)) =
                                    (record, record.delta())
                                else {
                                    return Ok(());
                                };
                                let mut found = Vec::new();
                                let applied = apply_evaluation(
                                    &index,
                                    &closure,
                                    state,
                                    evaluation,
                                    delta,
                                    &unproduced,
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
                                check_stored_bodies(&index, evaluation, state, &mut stored);
                                walked.push((at, found, stored));
                                Ok(())
                            },
                        )?;
                        Ok(walked)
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
        let mut committed = 0;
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
        let rules = StateRules::new(ctx, ids.native_view());
        let mut state = Some(state);
        let results = rules.run(rule_workers, &mut ruled, |checks| {
            let state = match state.take() {
                Some(state) => state,
                None => {
                    let Some(state) = resolver.bottom(&closure, below)? else {
                        return Ok(Vec::new());
                    };
                    state
                }
            };
            let mut results = Vec::new();
            forest.walk_roots(
                ctx,
                state,
                &roots[committed..],
                &children,
                true,
                |at, record, state| {
                    let (Stored::Evaluation(evaluation), Some(delta)) = (record, record.delta())
                    else {
                        return Ok(());
                    };
                    let mut found = Vec::new();
                    let applied = apply_evaluation(
                        index,
                        &closure,
                        state,
                        evaluation,
                        delta,
                        &unproduced,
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
                    check_stored_bodies(index, evaluation, state, &mut stored);
                    results.push((at, found, stored));
                    Ok(())
                },
            )?;
            Ok(results)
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
    index: &DesignRecords<'a>,
    closure: &Closure<'_, 'a, '_, '_>,
    state: &mut State<'a>,
    evaluation: &'a Evaluation,
    delta: &'a crate::design::evaluation::StateDelta,
    unproduced: &BTreeSet<&BodyId>,
    findings: &mut Vec<Finding>,
) -> Result<state::Applied<'a>, CodecError> {
    let id = evaluation.id.as_str();

    let applied = state.apply(closure, delta, Some((id, &mut *findings)))?;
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
    geometry: &Records<'_>,
    findings: &mut Vec<Finding>,
) {
    for entity in ir.design.names.entries().keys() {
        let (arena, id) = Arena::of_entity(entity);
        let held = geometry
            .get(id)
            .is_some_and(|located| located.arena == arena);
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
    let resolver = Resolver {
        ctx,
        index,
        geometry: locate(&ir.geometry),
        children: ir.geometry.child_lists(),
    };
    let topology = topology_ids(
        &resolver.geometry,
        ir.design
            .evaluations
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref().map(|content| &content.delta))
            .chain(
                states
                    .iter()
                    .filter_map(|state| state.content.as_ref().map(|content| &content.delta)),
            ),
    );
    let closure = Closure {
        ctx,
        checks: Some(Checks {
            topology: &topology,
            ids,
        }),
    };
    let moved = index.moved_occurrences();
    let rules = StateRules::new(ctx, ids.native_view());
    let forest = Forest::of_process_states(&ir.design.evaluations, states, &scope);
    let offset = ir.design.evaluations.len();
    let mut ruled: Vec<Vec<Finding>> = vec![Vec::new(); states.len()];
    let found = rules.run(workers, &mut ruled, |checks| {
        let mut found: Vec<Vec<Finding>> = vec![Vec::new(); states.len()];
        forest.walk(
            ctx,
            |bottom| resolver.bottom(&closure, bottom),
            |at, record, state| {
                let Some(delta) = record.delta() else {
                    return Ok(());
                };
                let Stored::Process(process) = record else {
                    state.apply(&closure, delta, None)?;
                    return Ok(());
                };
                let id = process.id.as_str();
                let findings = &mut found[at - offset];
                let applied = state.apply(&closure, delta, Some((id, &mut *findings)))?;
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

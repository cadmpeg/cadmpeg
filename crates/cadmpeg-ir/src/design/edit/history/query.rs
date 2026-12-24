// SPDX-License-Identifier: Apache-2.0
//! Read-only design history and dependency queries.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    currents, Anchor, ContainerOrder, Currents, DependencyEdgeKind, DependencyNode, Dependents,
    EditError, Extent, Graph, History, Step,
};
use crate::design::container::Container;
use crate::design::evaluation::StateBase;
use crate::design::ids::{ContainerId, EvaluationId, FeatureId, ParameterId};
use crate::design::ops::assembly::{creating_features, moved_occurrence};
use crate::design::refs::{Evaluated, Member, Position};
use crate::document::Design;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::CadIr;

/// One direct read of the node [`DesignDependencies::direct_edges`] names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DependencyEdge {
    /// The feature or parameter it reads.
    pub to: DependencyNode,
    /// How the reader depends on the target.
    pub kind: DependencyEdgeKind,
}

/// The nodes and stored states reached by a dependency query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DependencyImpact {
    /// Reached features, including feature seeds.
    pub features: BTreeSet<FeatureId>,
    /// Reached parameters, including parameter seeds.
    pub parameters: BTreeSet<ParameterId>,
    /// Reached evaluation records, including records that store only status.
    pub evaluations: BTreeSet<EvaluationId>,
    /// Reached current states, distinct and sorted by scope and position.
    pub current_states: Vec<(ProductDefinitionId, Position)>,
}

/// One feature in the traversal of a design scope.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HistoryEntry {
    /// The immediate container.
    pub container: ContainerId,
    /// Zero-based member index in this container, counting nested containers.
    pub ordinal: usize,
    /// The feature at this index.
    pub feature: FeatureId,
    /// A rollback in this container or an ancestor excludes this feature.
    /// An unstated rollback excludes no member.
    pub rolled_back: bool,
}

#[derive(Debug)]
struct Evaluation {
    scope: ProductDefinitionId,
    of: Evaluated,
    base: StateBase,
}

/// An owned index of a design at the time of [`CadIr::design_dependencies`].
/// Queries include reads in all configurations and arrangements.
#[derive(Debug)]
pub struct DesignDependencies {
    history: History,
    graph: Graph,
    currents: Currents,
    rollback_cutoffs: BTreeMap<ContainerId, usize>,
    evaluations: BTreeMap<EvaluationId, Evaluation>,
    timelines: BTreeMap<ProductDefinitionId, Vec<HistoryEntry>>,
}

impl CadIr {
    /// Indexes this document's design without editing or validating it.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::Malformed`] if a record cannot be read in wire form.
    pub fn design_dependencies(&self) -> Result<DesignDependencies, EditError> {
        let design = &self.design;
        let history = History::new(design);
        let graph = Graph::new(design, &history)?;
        let rollback_cutoffs = rollback_cutoffs(design);
        let timelines = history.timelines(design, &rollback_cutoffs);
        let evaluations = design
            .evaluations
            .iter()
            .map(|record| {
                (
                    record.id.clone(),
                    Evaluation {
                        scope: record.scope.clone(),
                        of: record.of.clone(),
                        base: record
                            .content
                            .as_ref()
                            .map_or(StateBase::Empty, |content| content.base.clone()),
                    },
                )
            })
            .collect();
        Ok(DesignDependencies {
            history,
            graph,
            currents: currents(design),
            rollback_cutoffs,
            evaluations,
            timelines,
        })
    }

    /// The occurrences that do not exist in the document's current state: the
    /// rollback of a container excludes the feature that creates them (§6.7,
    /// Existence). An unstated rollback excludes no feature. An occurrence
    /// that no stated feature creates, or that a member of an unordered
    /// container creates, exists: a cut-and-paste moves an occurrence and
    /// creates none. The occurrences above an existing one that a rolled-back
    /// cut-and-paste moved below them count as existing, where no other
    /// placement shows it.
    #[must_use]
    pub fn rolled_back_occurrences(&self) -> BTreeSet<&OccurrenceId> {
        let cutoffs = rollback_cutoffs(&self.design);
        let excludes = |container: &Container| {
            cutoffs
                .get(container.id())
                .is_some_and(|&cut| cut < container.members().len())
        };
        if !self.design.containers.iter().any(excludes) {
            return BTreeSet::new();
        }
        let history = History::new(&self.design);
        let built = |feature: &FeatureId| {
            history
                .path(&Member::Feature(feature.clone()))
                .is_none_or(|path| {
                    path.last()
                        .is_some_and(|step| step.order == ContainerOrder::Unordered)
                        || !rolled_back(path, &cutoffs)
                })
        };
        let mut absent: BTreeSet<&OccurrenceId> = creating_features(&self.design.features)
            .into_iter()
            .filter(|(_, (_, creating))| !creating.iter().any(|feature| built(feature)))
            .map(|(occurrence, _)| occurrence)
            .collect();
        let moved: Vec<&OccurrenceId> = self
            .design
            .features
            .iter()
            .filter_map(|feature| {
                let occurrence = moved_occurrence(&feature.definition.operation)?;
                (!absent.contains(occurrence) && !built(&feature.id)).then_some(occurrence)
            })
            .collect();
        if !absent.is_empty() && !moved.is_empty() {
            self.keep_above(moved, &mut absent);
        }
        absent
    }

    /// Takes out of `absent` the occurrences above each of `below` that no
    /// path of occurrences outside `absent` reaches.
    fn keep_above<'a>(
        &'a self,
        mut below: Vec<&'a OccurrenceId>,
        absent: &mut BTreeSet<&'a OccurrenceId>,
    ) {
        let mut placements: BTreeMap<&ProductDefinitionId, Vec<&OccurrenceId>> = BTreeMap::new();
        let mut prototypes = BTreeMap::new();
        for occurrence in &self.model.occurrences {
            placements
                .entry(&occurrence.prototype)
                .or_default()
                .push(&occurrence.id);
            prototypes.insert(&occurrence.id, &occurrence.prototype);
        }
        let mut owners: BTreeMap<&OccurrenceId, Vec<&ProductDefinitionId>> = BTreeMap::new();
        let mut listed = BTreeMap::new();
        for definition in &self.model.product_definitions {
            listed.insert(&definition.id, &definition.occurrences);
            for occurrence in &definition.occurrences {
                owners.entry(occurrence).or_default().push(&definition.id);
            }
        }
        let mut pending: Vec<&ProductDefinitionId> = self
            .model
            .product_definitions
            .iter()
            .filter(|definition| definition.is_root() || !placements.contains_key(&definition.id))
            .map(|definition| &definition.id)
            .collect();
        let mut shown = BTreeSet::new();
        while let Some(definition) = pending.pop() {
            if !shown.insert(definition) {
                continue;
            }
            for occurrence in listed.get(definition).into_iter().copied().flatten() {
                if !absent.contains(occurrence) {
                    pending.extend(prototypes.get(occurrence).copied());
                }
            }
        }
        while let Some(occurrence) = below.pop() {
            for &owner in owners.get(occurrence).into_iter().flatten() {
                if !shown.insert(owner) {
                    continue;
                }
                for &above in placements.get(owner).into_iter().flatten() {
                    absent.remove(above);
                    below.push(above);
                }
            }
        }
    }
}

/// The number of members that each ordered container with a stated rollback
/// builds.
fn rollback_cutoffs(design: &Design) -> BTreeMap<ContainerId, usize> {
    design
        .containers
        .iter()
        .filter_map(|container| {
            let Container::Ordered {
                id,
                members,
                rollback: Some(rollback),
                ..
            } = container
            else {
                return None;
            };
            Some((id.clone(), rollback.built(members)?.len()))
        })
        .collect()
}

/// Whether a rollback in the container of the member at `path`, or in one
/// above it, excludes the member.
fn rolled_back(path: &[Step], cutoffs: &BTreeMap<ContainerId, usize>) -> bool {
    path.iter().any(|step| {
        cutoffs
            .get(&step.container)
            .is_some_and(|&cut| step.index >= cut)
    })
}

impl History {
    fn timelines(
        &self,
        design: &Design,
        cutoffs: &BTreeMap<ContainerId, usize>,
    ) -> BTreeMap<ProductDefinitionId, Vec<HistoryEntry>> {
        let mut timelines = BTreeMap::<_, Vec<_>>::new();
        for scope in &design.scopes {
            let timeline = timelines.entry(scope.definition.clone()).or_default();
            for root in &scope.roots {
                for member in self.members_under(&Member::Container(root.clone())) {
                    let Member::Feature(feature) = &member else {
                        continue;
                    };
                    let Some(path) = self.path(&member) else {
                        continue;
                    };
                    let Some(step) = path.last() else { continue };
                    timeline.push(HistoryEntry {
                        container: step.container.clone(),
                        ordinal: step.index,
                        feature: feature.clone(),
                        rolled_back: rolled_back(path, cutoffs),
                    });
                }
            }
        }
        timelines
    }
}

impl DesignDependencies {
    /// Returns the seeds and every transitive reader, including readers of
    /// states that contain a reached feature. Unknown seeds are retained.
    /// State and tool evaluations follow the editor's staleness rules. The
    /// result also includes all deltas based on reached states.
    #[must_use]
    pub fn dependents(&self, seeds: impl IntoIterator<Item = DependencyNode>) -> DependencyImpact {
        let nodes = self.graph.dependents(&self.history, &self.currents, seeds);
        let current_states =
            self.current_states(|at| self.history.state_depends(at, &nodes.features));
        let mut derived = BTreeMap::<_, Vec<_>>::new();
        let mut queue = Vec::new();
        for (id, record) in &self.evaluations {
            if self.history.evaluation_depends(&record.of, &nodes.features) {
                queue.push(id);
            }
            match &record.base {
                StateBase::Current(at) => {
                    if current_states.contains(&(record.scope.clone(), at.clone())) {
                        queue.push(id);
                    }
                }
                StateBase::Evaluation(base) => derived.entry(base).or_default().push(id),
                StateBase::Empty => {}
            }
        }
        let mut evaluations = BTreeSet::new();
        while let Some(id) = queue.pop() {
            if evaluations.insert(id.clone()) {
                queue.extend(derived.remove(id).into_iter().flatten());
            }
        }
        DependencyImpact {
            features: nodes.features,
            parameters: nodes.parameters,
            evaluations,
            current_states: current_states.into_iter().collect(),
        }
    }

    /// Returns the seeds and everything they transitively read. Unknown
    /// seeds are retained. Includes tools and states at reached features,
    /// explicitly read states, and their evaluation and current-state bases.
    #[must_use]
    pub fn upstream(&self, seeds: impl IntoIterator<Item = DependencyNode>) -> DependencyImpact {
        let mut nodes = Dependents::default();
        let mut anchors = BTreeSet::new();
        let mut queue: Vec<_> = seeds
            .into_iter()
            .filter(|node| nodes.insert(node.clone()))
            .collect();
        while let Some(node) = queue.pop() {
            self.visit_reads(&node, &mut anchors, |target, _| {
                if nodes.insert(target.clone()) {
                    queue.push(target);
                }
            });
        }
        let mut positions: BTreeSet<_> = nodes
            .features
            .iter()
            .map(|id| Position::After(Member::Feature(id.clone())))
            .collect();
        positions.extend(anchors.iter().filter_map(|anchor| {
            let Anchor::At(Position::After(Member::Container(id))) = anchor else {
                return None;
            };
            self.history.entering(&Step {
                container: id.clone(),
                order: ContainerOrder::Ordered,
                index: *self.rollback_cutoffs.get(id)?,
            })
        }));
        positions.extend(anchors.into_iter().filter_map(|anchor| match anchor {
            Anchor::At(at) => Some(at.clone()),
            Anchor::Input(member) => self.history.entering(self.history.path(member)?.last()?),
        }));

        let mut current_states = self.current_states(|at| positions.contains(at));
        let mut queue: Vec<_> = self
            .evaluations
            .iter()
            .filter_map(|(id, record)| {
                let reached = match &record.of {
                    Evaluated::State(at) => positions.contains(at),
                    Evaluated::Tool(id) => nodes.features.contains(id),
                };
                reached.then_some(id)
            })
            .collect();
        let mut evaluations = BTreeSet::new();
        while let Some(id) = queue.pop() {
            let Some(record) = self.evaluations.get(id) else {
                continue;
            };
            if !evaluations.insert(id.clone()) {
                continue;
            }
            match &record.base {
                StateBase::Current(at) => {
                    if self
                        .currents
                        .get(&record.scope)
                        .is_some_and(|states| states.contains(at))
                    {
                        current_states.insert((record.scope.clone(), at.clone()));
                    }
                }
                StateBase::Evaluation(base) => queue.push(base),
                StateBase::Empty => {}
            }
        }
        DependencyImpact {
            features: nodes.features,
            parameters: nodes.parameters,
            evaluations,
            current_states: current_states.into_iter().collect(),
        }
    }

    fn current_states(
        &self,
        include: impl Fn(&Position) -> bool,
    ) -> BTreeSet<(ProductDefinitionId, Position)> {
        let mut found = BTreeSet::new();
        for (scope, positions) in &self.currents {
            for at in positions {
                if include(at) {
                    found.insert((scope.clone(), at.clone()));
                }
            }
        }
        found
    }

    /// Returns distinct edges from `node` in target and kind order.
    /// Each state read contributes all other features the state can contain.
    /// A separately named target retains each distinct source of the read.
    #[must_use]
    pub fn direct_edges(&self, node: &DependencyNode) -> Vec<DependencyEdge> {
        let mut edges = BTreeSet::new();
        self.visit_reads(node, &mut BTreeSet::new(), |to, kind| {
            edges.insert(DependencyEdge { to, kind });
        });
        edges.into_iter().collect()
    }

    fn visit_reads<'a>(
        &'a self,
        node: &DependencyNode,
        anchors: &mut BTreeSet<Anchor<'a>>,
        mut visit: impl FnMut(DependencyNode, DependencyEdgeKind),
    ) {
        let Some(&index) = self.graph.index.get(node) else {
            return;
        };
        let entry = &self.graph.entries[index];
        for &(target, kind) in &entry.mentions {
            visit(self.graph.entries[target].node.clone(), kind);
        }
        for anchor in entry.context.anchors(&entry.states, &self.currents) {
            if !anchors.insert(anchor) {
                continue;
            }
            let read = |id| {
                let target = DependencyNode::Feature(id);
                if target != *node {
                    visit(target, DependencyEdgeKind::StateRead);
                }
            };
            match self.history.extent(anchor) {
                Some(Extent::Root(root)) => {
                    self.history.features_of(root).into_iter().for_each(read);
                }
                Some(Extent::Path(steps, inclusive)) => {
                    self.history
                        .features_held(&steps, inclusive)
                        .into_iter()
                        .for_each(read);
                }
                None => {}
            }
        }
    }

    /// Returns the features of `scope` in root order, visiting nested
    /// containers depth first. Sets use their stored member order.
    #[must_use]
    pub fn scope_timeline(&self, scope: &ProductDefinitionId) -> Vec<HistoryEntry> {
        self.timelines.get(scope).cloned().unwrap_or_default()
    }

    /// Returns the scope of a feature.
    #[must_use]
    pub fn scope_of(&self, feature: &FeatureId) -> Option<&ProductDefinitionId> {
        self.history.scope_of(&Member::Feature(feature.clone()))
    }

    /// Whether an edit of any of `features` makes an evaluation of `of`
    /// stale. The editor applies this rule. An evaluation whose delta base
    /// changes keeps its stored state and stays current.
    #[must_use]
    pub fn invalidates(&self, features: &BTreeSet<FeatureId>, of: &Evaluated) -> bool {
        self.history.evaluation_depends(of, features)
    }
}

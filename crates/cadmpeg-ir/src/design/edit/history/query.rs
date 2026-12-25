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
use crate::design::ops::assembly::creating_features;
use crate::design::refs::{Evaluated, Member, Position};
use crate::design::timeline::Timelines;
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
        let rollback_cutoffs = design
            .containers
            .iter()
            .filter_map(|container| Some((container.id().clone(), container.built()?.len())))
            .collect();
        let index = Timelines::new(design);
        let mut timelines = BTreeMap::<_, Vec<_>>::new();
        for scope in &design.scopes {
            let timeline = index.of(scope);
            timelines
                .entry(scope.definition.clone())
                .or_default()
                .extend(timeline.features.iter().map(|entry| HistoryEntry {
                    container: timeline.containers[entry.container].container.id().clone(),
                    ordinal: entry.ordinal,
                    feature: entry.feature.clone(),
                    rolled_back: entry.rolled_back,
                }));
        }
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
    /// creates none.
    #[must_use]
    pub fn rolled_back_occurrences(&self) -> BTreeSet<&OccurrenceId> {
        let design = &self.design;
        let excludes = |container: &Container| {
            container
                .built()
                .is_some_and(|built| built.len() < container.members().len())
        };
        if !design.containers.iter().any(excludes) {
            return BTreeSet::new();
        }
        let index = Timelines::new(design);
        let mut absent = BTreeSet::new();
        for scope in &design.scopes {
            let timeline = index.of(scope);
            absent.extend(
                timeline
                    .features
                    .iter()
                    .filter(|entry| {
                        let holder = timeline.containers[entry.container].container;
                        entry.rolled_back && !matches!(holder, Container::Unordered { .. })
                    })
                    .map(|entry| entry.feature),
            );
        }
        creating_features(&design.features)
            .into_iter()
            .filter(|(_, (_, creating))| creating.iter().all(|feature| absent.contains(feature)))
            .map(|(occurrence, _)| occurrence)
            .collect()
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

    /// Returns what the records of `features` name outside them, and in turn
    /// what those records name, without the features that `kept` holds and
    /// what only they name. A state that a record reads in its own scope is
    /// the work of the scope and names no feature; a state of another scope
    /// names each feature it can contain. The result has no evaluation and no
    /// current state.
    #[must_use]
    pub(crate) fn named_outside(
        &self,
        features: &[FeatureId],
        kept: &BTreeSet<FeatureId>,
    ) -> DependencyImpact {
        let position = |feature: &FeatureId| {
            self.graph
                .index
                .get(&DependencyNode::Feature(feature.clone()))
                .copied()
        };
        let mut queue = features.iter().filter_map(position).collect::<Vec<_>>();
        let inside = queue.iter().copied().collect::<BTreeSet<_>>();
        let mut reached = inside.clone();
        let mut anchors = BTreeSet::new();
        let mut outside = DependencyImpact::default();
        while let Some(at) = queue.pop() {
            let entry = &self.graph.entries[at];
            match &entry.node {
                DependencyNode::Parameter(id) => {
                    outside.parameters.insert(id.clone());
                }
                DependencyNode::Feature(id) if !inside.contains(&at) => {
                    outside.features.insert(id.clone());
                    if kept.contains(id) {
                        continue;
                    }
                }
                DependencyNode::Feature(_) => {}
            }
            let states = entry
                .context
                .anchors(&entry.states, &self.currents)
                .filter(|anchor| {
                    self.history.scope_at(*anchor) != entry.context.scope.as_ref()
                        && anchors.insert(*anchor)
                })
                .flat_map(|anchor| self.history.features_in(anchor))
                .filter_map(|feature| position(&feature));
            queue.extend(
                entry
                    .mentions
                    .iter()
                    .map(|&(target, _)| target)
                    .chain(states)
                    .filter(|target| reached.insert(*target)),
            );
        }
        outside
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
            for id in self.history.features_in(anchor) {
                let target = DependencyNode::Feature(id);
                if target != *node {
                    visit(target, DependencyEdgeKind::StateRead);
                }
            }
        }
    }

    /// Returns the features that the state at `at` holds (§5.3): the features
    /// before it in its container and in each container above, a container
    /// up to its rollback. An unstated rollback excludes no feature. `None`
    /// if `at` names a member without a place, or if one of the containers
    /// states no order.
    #[must_use]
    pub fn features_at(&self, at: &Position) -> Option<BTreeSet<FeatureId>> {
        let mut found = BTreeSet::new();
        match self.history.extent(Anchor::At(at))? {
            Extent::Root(root) => self.add_built(root, &mut found)?,
            Extent::Path(steps, inclusive) => {
                for (level, step) in steps.iter().enumerate() {
                    let (_, members) = self.history.members(step.container.as_str())?;
                    let before = match step.order {
                        ContainerOrder::Ordered => members.get(..step.index)?,
                        ContainerOrder::Unordered => &[],
                        ContainerOrder::Unstated => return None,
                    };
                    let own = members
                        .get(step.index)
                        .filter(|_| inclusive && level + 1 == steps.len());
                    for member in before.iter().chain(own) {
                        self.add_built(member, &mut found)?;
                    }
                }
            }
        }
        Some(found)
    }

    /// Adds the features under `member`, each container up to its rollback.
    fn add_built(&self, member: &Member, found: &mut BTreeSet<FeatureId>) -> Option<()> {
        let mut stack = vec![member];
        let mut seen = BTreeSet::new();
        while let Some(next) = stack.pop() {
            match next {
                Member::Feature(feature) => {
                    found.insert(feature.clone());
                }
                Member::Container(id) if seen.insert(id) => {
                    let Some((order, members)) = self.history.members(id.as_str()) else {
                        continue;
                    };
                    if *order == ContainerOrder::Unstated {
                        return None;
                    }
                    let end = self.rollback_cutoffs.get(id).copied();
                    stack.extend(&members[..end.unwrap_or(members.len())]);
                }
                Member::Container(_) => {}
            }
        }
        Some(())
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

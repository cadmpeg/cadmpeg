// SPDX-License-Identifier: Apache-2.0
//! The order of a document's histories (§5.3) and the dependencies of its
//! features and parameters (D26).
//!
//! A state at position `P` depends on feature `f` when `f` is at or before
//! `P` in `P`'s container chain, or when a feature at or before `P` depends on
//! `f` transitively. A feature depends on what its definition references, and
//! a parameter on what its expression references, including the states its
//! measures read.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use super::wire::{record_reads, Reads, StateRead};
use super::EditError;
use crate::design::container::Container;
use crate::design::feature::FeatureOperation;
use crate::design::ids::{ContainerId, FeatureId, ParameterId};
use crate::design::parameter::{DesignParameter, ParameterDefinition, ParameterOwner};
use crate::design::refs::{Evaluated, Member, Position};
use crate::document::Design;
use crate::ids::ProductDefinitionId;

pub(super) mod query;

/// What a container states of the order of its members (§5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContainerOrder {
    /// Members build one cumulative state in the given order.
    Ordered,
    /// Each member has its own result.
    Unordered,
    /// The container states none: one member may be before another.
    Unstated,
}

/// One level of a member's place: the container, the order it states, and
/// the member's index in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Step {
    pub(super) container: ContainerId,
    pub(super) order: ContainerOrder,
    pub(super) index: usize,
}

/// Every member's place in the histories of a design.
#[derive(Debug, Default)]
pub(crate) struct History {
    /// Each placed member's steps from its scope's root container to itself.
    paths: BTreeMap<Member, Vec<Step>>,
    /// The definition whose scope each root container belongs to.
    roots: BTreeMap<String, ProductDefinitionId>,
    /// The members of each container, in order where it is ordered.
    members: BTreeMap<String, (ContainerOrder, Vec<Member>)>,
    /// The containers that state no rollback.
    unstated: BTreeSet<String>,
}

impl History {
    /// Indexes the containers of `design`. Part 10 makes the containers a
    /// tree in which each member has one place, which the editor's document
    /// keeps; on any other design a member takes its first place, and a walk
    /// up a cycle of containers stops.
    pub(crate) fn new(design: &Design) -> Self {
        let mut history = Self::default();
        let mut places: BTreeMap<Member, Step> = BTreeMap::new();
        let mut nested: BTreeMap<String, Step> = BTreeMap::new();
        for container in &design.containers {
            let id = container.id().as_str().to_owned();
            let order = match container {
                Container::Ordered { .. } => ContainerOrder::Ordered,
                Container::Unordered { .. } => ContainerOrder::Unordered,
                Container::Unstated { .. } => ContainerOrder::Unstated,
            };
            if matches!(
                container,
                Container::Ordered { rollback: None, .. } | Container::Unstated { .. }
            ) {
                history.unstated.insert(id.clone());
            }
            let members: Vec<Member> = container.members().into_iter().cloned().collect();
            for (index, member) in members.iter().enumerate() {
                let step = Step {
                    container: container.id().clone(),
                    order,
                    index,
                };
                if let Member::Container(inner) = member {
                    nested
                        .entry(inner.as_str().to_owned())
                        .or_insert_with(|| step.clone());
                }
                places.entry(member.clone()).or_insert(step);
            }
            history.members.insert(id, (order, members));
        }
        for scope in &design.scopes {
            for root in &scope.roots {
                history
                    .roots
                    .insert(root.as_str().to_owned(), scope.definition.clone());
            }
        }
        for member in places.keys() {
            let mut path = Vec::new();
            let mut next = places.get(member);
            while let Some(step) = next {
                if path.len() > design.containers.len() {
                    break;
                }
                path.push(step.clone());
                next = nested.get(step.container.as_str());
            }
            path.reverse();
            history.paths.insert(member.clone(), path);
        }
        history
    }

    /// The member and every member under it: where it is a container, its
    /// members and theirs.
    pub(crate) fn members_under(&self, member: &Member) -> Vec<Member> {
        let mut found = Vec::new();
        let mut seen = BTreeSet::new();
        let mut stack = vec![member.clone()];
        while let Some(next) = stack.pop() {
            if !seen.insert(next.clone()) {
                continue;
            }
            if let Member::Container(container) = &next {
                if let Some((_, members)) = self.members.get(container.as_str()) {
                    stack.extend(members.iter().rev().cloned());
                }
            }
            found.push(next);
        }
        found
    }

    /// The member's steps from its root container, where it is placed.
    pub(super) fn path(&self, member: &Member) -> Option<&[Step]> {
        self.paths.get(member).map(Vec::as_slice)
    }

    /// The members of a container, and the order it states of them.
    pub(super) fn members(&self, container: &str) -> Option<&(ContainerOrder, Vec<Member>)> {
        self.members.get(container)
    }

    /// The definition whose scope holds a member.
    pub(super) fn scope_of(&self, member: &Member) -> Option<&ProductDefinitionId> {
        let root = &self.path(member)?.first()?.container;
        self.roots.get(root.as_str())
    }

    /// The state entering a member of an ordered container (§5.3).
    pub(super) fn entering(&self, step: &Step) -> Option<Position> {
        let (ContainerOrder::Ordered, members) = self.members(step.container.as_str())? else {
            return None;
        };
        let previous = members
            .get(..step.index)?
            .iter()
            .rev()
            .find(|member| matches!(member, Member::Feature(_)));
        Some(previous.map_or_else(
            || Position::Start(step.container.clone()),
            |member| Position::After(member.clone()),
        ))
    }

    /// `Input` excludes its member. A root result includes all its members,
    /// also at an unstated rollback.
    fn extent<'a>(&'a self, anchor: Anchor<'a>) -> Option<Extent<'a>> {
        let (container, at_end) = match anchor {
            Anchor::Input(member) => return Some(Extent::Path(self.path(member)?.into(), false)),
            Anchor::At(Position::After(root @ Member::Container(id)))
                if self.path(root).is_none() && self.roots.contains_key(id.as_str()) =>
            {
                return Some(Extent::Root(root));
            }
            Anchor::At(Position::After(Member::Container(id)))
                if self.unstated.contains(id.as_str()) =>
            {
                (id, true)
            }
            Anchor::At(Position::After(member)) => {
                return Some(Extent::Path(self.path(member)?.into(), true))
            }
            Anchor::At(Position::Start(id)) => (id, false),
        };
        let (order, members) = self.members(container.as_str())?;
        let mut path = self
            .path(&Member::Container(container.clone()))
            .unwrap_or_default()
            .to_vec();
        path.push(Step {
            container: container.clone(),
            order: *order,
            index: if at_end { members.len() } else { 0 },
        });
        Some(Extent::Path(Cow::Owned(path), false))
    }

    /// Whether a member at `own` is or can be at or before the state.
    fn holds(steps: &[Step], inclusive: bool, own: &[Step]) -> bool {
        let Some(last) = steps.len().checked_sub(1) else {
            return false;
        };
        for (level, step) in steps.iter().enumerate() {
            let Some(mine) = own.get(level) else {
                return false;
            };
            if mine.container != step.container {
                return false;
            }
            if mine.index != step.index && step.order == ContainerOrder::Unstated {
                return true;
            }
            if level == last {
                return (inclusive && mine.index == step.index)
                    || (step.order == ContainerOrder::Ordered && mine.index < step.index);
            }
            if mine.index != step.index {
                return mine.index < step.index
                    && steps[level..last]
                        .iter()
                        .all(|up| up.order != ContainerOrder::Unordered);
            }
        }
        false
    }

    /// The definition whose scope holds the state that `anchor` names.
    fn scope_at(&self, anchor: Anchor<'_>) -> Option<&ProductDefinitionId> {
        let container = match anchor {
            Anchor::Input(member) | Anchor::At(Position::After(member)) => match member {
                Member::Feature(_) => return self.scope_of(member),
                Member::Container(id) => id,
            },
            Anchor::At(Position::Start(id)) => id,
        };
        self.roots
            .get(container.as_str())
            .or_else(|| self.scope_of(&Member::Container(container.clone())))
    }

    /// Every feature that the state `anchor` names can contain.
    fn features_in(&self, anchor: Anchor<'_>) -> Vec<FeatureId> {
        match self.extent(anchor) {
            Some(Extent::Root(root)) => self.features_of(root),
            Some(Extent::Path(steps, inclusive)) => {
                self.features_held(&steps, inclusive).into_iter().collect()
            }
            None => Vec::new(),
        }
    }

    /// The features whose paths the steps hold ([`Self::holds`]). Each lies
    /// under a member that its container lists before one of the steps, under
    /// any member of a container of unstated order, or, where `inclusive`,
    /// under the member of the last step.
    fn features_held(&self, steps: &[Step], inclusive: bool) -> BTreeSet<FeatureId> {
        let mut found = BTreeSet::new();
        for (level, step) in steps.iter().enumerate() {
            let Some((_, members)) = self.members(step.container.as_str()) else {
                continue;
            };
            let end = inclusive && level + 1 == steps.len();
            for (index, member) in members.iter().enumerate() {
                let before = match step.order {
                    ContainerOrder::Ordered => index < step.index,
                    ContainerOrder::Unstated => true,
                    ContainerOrder::Unordered => false,
                };
                if before || (end && index == step.index) {
                    found.extend(self.features_of(member));
                }
            }
        }
        found.retain(|feature| {
            self.path(&Member::Feature(feature.clone()))
                .is_some_and(|own| Self::holds(steps, inclusive, own))
        });
        found
    }

    pub(super) fn evaluation_depends(
        &self,
        of: &Evaluated,
        features: &BTreeSet<FeatureId>,
    ) -> bool {
        match of {
            Evaluated::State(at) => self.state_depends(at, features),
            Evaluated::Tool(feature) => features.contains(feature),
        }
    }

    /// Whether the state at `at` depends on any feature of `features`.
    pub(super) fn state_depends(&self, at: &Position, features: &BTreeSet<FeatureId>) -> bool {
        self.depends(Anchor::At(at), features)
    }

    fn depends(&self, anchor: Anchor<'_>, features: &BTreeSet<FeatureId>) -> bool {
        match self.extent(anchor) {
            Some(Extent::Root(root)) => self
                .features_of(root)
                .iter()
                .any(|id| features.contains(id)),
            Some(Extent::Path(steps, inclusive)) => features.iter().any(|id| {
                self.path(&Member::Feature(id.clone()))
                    .is_some_and(|own| Self::holds(&steps, inclusive, own))
            }),
            None => false,
        }
    }

    /// Every feature of a member: the feature itself, or the features of a
    /// container and its nested containers.
    pub(super) fn features_of(&self, member: &Member) -> Vec<FeatureId> {
        let mut found = Vec::new();
        let mut seen = BTreeSet::new();
        let mut stack = vec![member.clone()];
        while let Some(next) = stack.pop() {
            match next {
                Member::Feature(feature) => found.push(feature),
                Member::Container(container) => {
                    if !seen.insert(container.as_str().to_owned()) {
                        continue;
                    }
                    if let Some((_, members)) = self.members.get(container.as_str()) {
                        stack.extend(members.iter().rev().cloned());
                    }
                }
            }
        }
        found
    }

    /// Every feature at or after a member's position in its container chain:
    /// the member and the later members of its container, and, through each
    /// ordered container above, the members after the container that holds
    /// it. Each member of a container that states no order may be after it.
    pub(super) fn features_from(&self, member: &Member) -> Vec<FeatureId> {
        let mut found = self.features_of(member);
        let Some(path) = self.path(member) else {
            return found;
        };
        for step in path.iter().rev() {
            let Some((order, members)) = self.members.get(step.container.as_str()) else {
                continue;
            };
            let later = match order {
                ContainerOrder::Ordered => step
                    .index
                    .checked_add(1)
                    .and_then(|start| members.get(start..)),
                ContainerOrder::Unordered => break,
                ContainerOrder::Unstated => Some(members.as_slice()),
            };
            for member in later.into_iter().flatten() {
                found.extend(self.features_of(member));
            }
        }
        found
    }
}

/// A feature or a parameter of the dependency graph.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum DependencyNode {
    /// A design feature, including the records it owns.
    Feature(FeatureId),
    /// A design parameter.
    Parameter(ParameterId),
}

/// The source of a direct dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum DependencyEdgeKind {
    /// A parameter's base expression names the target.
    ExpressionRef,
    /// A feature or its sketch, sketch records, or sheet names the target.
    FeatureRef,
    /// The target contributes to a state the source reads.
    StateRead,
    /// A configuration, arrangement, or occurrence override names the target.
    OverrideRef,
    /// The program that assigns the parameter names the target.
    ProgramRef,
}

/// Where a record reads states from: the feature whose `Input` state an
/// `Input` anchor reads, and the scope whose current geometry `Current`
/// reads.
#[derive(Debug, Clone, Default)]
pub(super) struct Context {
    pub(super) feature: Option<Member>,
    pub(super) scope: Option<ProductDefinitionId>,
}

/// The positions of each scope's current states.
pub(super) type Currents = BTreeMap<ProductDefinitionId, Vec<Position>>;

/// The positions of the current states of every scope of `design`.
pub(super) fn currents(design: &Design) -> Currents {
    let mut found = Currents::new();
    for scope in &design.scopes {
        found
            .entry(scope.definition.clone())
            .or_default()
            .extend(scope.current.iter().map(|current| current.at.clone()));
    }
    found
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Anchor<'a> {
    At(&'a Position),
    Input(&'a Member),
}

enum Extent<'a> {
    Root(&'a Member),
    Path(Cow<'a, [Step]>, bool),
}

impl Context {
    pub(super) fn feature(history: &History, id: &FeatureId) -> Self {
        let member = Member::Feature(id.clone());
        Self {
            scope: history.scope_of(&member).cloned(),
            feature: Some(member),
        }
    }

    pub(super) fn parameter(parameter: &DesignParameter) -> Self {
        Self {
            feature: match &parameter.owner {
                Some(ParameterOwner::Feature(id)) => Some(Member::Feature(id.clone())),
                _ => None,
            },
            scope: Some(parameter.scope.clone()),
        }
    }

    fn anchors<'a>(
        &'a self,
        reads: &'a [StateRead],
        currents: &'a Currents,
    ) -> impl Iterator<Item = Anchor<'a>> {
        reads.iter().flat_map(|read| {
            let mut input = None;
            let positions: &[Position] = match read {
                StateRead::At(at) => std::slice::from_ref(at),
                StateRead::Input => {
                    input = self.feature.as_ref().map(Anchor::Input);
                    &[]
                }
                StateRead::Current => self
                    .scope
                    .as_ref()
                    .and_then(|scope| currents.get(scope))
                    .map_or(&[], Vec::as_slice),
            };
            input.into_iter().chain(positions.iter().map(Anchor::At))
        })
    }

    /// Whether any of `states`, read in this context, depends on any of
    /// `features`.
    pub(super) fn reads_depend(
        &self,
        states: &[StateRead],
        history: &History,
        currents: &Currents,
        features: &BTreeSet<FeatureId>,
    ) -> bool {
        self.anchors(states, currents)
            .any(|anchor| history.depends(anchor, features))
    }
}

#[derive(Debug)]
struct Entry {
    node: DependencyNode,
    context: Context,
    mentions: BTreeSet<(usize, DependencyEdgeKind)>,
    states: Vec<StateRead>,
}

/// The features and parameters of a design, with what each references.
#[derive(Debug)]
pub(super) struct Graph {
    entries: Vec<Entry>,
    index: BTreeMap<DependencyNode, usize>,
    reverse: Vec<Vec<usize>>,
}

/// The features and parameters that depend on an edit.
#[derive(Debug, Default)]
pub(super) struct Dependents {
    pub(super) features: BTreeSet<FeatureId>,
    pub(super) parameters: BTreeSet<ParameterId>,
}

#[derive(Default)]
struct Readers {
    earlier: BTreeMap<usize, Vec<usize>>,
    later: BTreeMap<usize, Vec<usize>>,
    equal: BTreeMap<usize, Vec<usize>>,
}

impl Graph {
    /// Reads what every feature and parameter of `design` references. A
    /// feature references what its definition, its definitions in
    /// configurations, and the sketch or sheet records it owns reference; a
    /// parameter what its definition, its overrides, and the program that
    /// assigns it reference. A mention of a sketch, sketch entity, sketch
    /// constraint, or sheet is a mention of the feature that owns it.
    pub(super) fn new(design: &Design, history: &History) -> Result<Self, EditError> {
        let is_container = |id: &str| history.members(id).is_some();
        let mut entries = Vec::new();
        let mut index = BTreeMap::new();
        let mut owners: BTreeMap<String, usize> = BTreeMap::new();
        for feature in &design.features {
            let node = DependencyNode::Feature(feature.id.clone());
            index.insert(node.clone(), entries.len());
            owners.insert(feature.id.as_str().to_owned(), entries.len());
            if let FeatureOperation::Spreadsheet(sheet) = &feature.definition.operation {
                owners.insert(sheet.as_str().to_owned(), entries.len());
            }
            entries.push(Entry {
                node,
                context: Context::feature(history, &feature.id),
                mentions: BTreeSet::new(),
                states: Vec::new(),
            });
        }
        for parameter in &design.parameters {
            let node = DependencyNode::Parameter(parameter.id.clone());
            index.insert(node.clone(), entries.len());
            owners.insert(parameter.id.as_str().to_owned(), entries.len());
            entries.push(Entry {
                node,
                context: Context::parameter(parameter),
                mentions: BTreeSet::new(),
                states: Vec::new(),
            });
        }
        let feature_at = |id: &FeatureId| index.get(&DependencyNode::Feature(id.clone())).copied();
        let parameter_at =
            |id: &ParameterId| index.get(&DependencyNode::Parameter(id.clone())).copied();
        for sketch in &design.sketches {
            if let Some(at) = feature_at(&sketch.owner) {
                owners.insert(sketch.id.as_str().to_owned(), at);
            }
        }
        for sketch in &design.spatial_sketches {
            if let Some(at) = feature_at(&sketch.owner) {
                owners.insert(sketch.id.as_str().to_owned(), at);
            }
        }
        let mut reads = Vec::new();
        let mut owned =
            |owners: &mut BTreeMap<String, usize>, sketch: &str, id: &str, record: Reads| {
                if let Some(&at) = owners.get(sketch) {
                    owners.insert(id.to_owned(), at);
                    reads.push((at, DependencyEdgeKind::FeatureRef, record));
                }
            };
        for entity in &design.sketch_entities {
            let found = record_reads(entity, &is_container)?;
            owned(
                &mut owners,
                entity.sketch.as_str(),
                entity.id.as_str(),
                found,
            );
        }
        for constraint in &design.sketch_constraints {
            let found = record_reads(constraint, &is_container)?;
            owned(
                &mut owners,
                constraint.sketch.as_str(),
                constraint.id.as_str(),
                found,
            );
        }
        for entity in &design.spatial_sketch_entities {
            let found = record_reads(entity, &is_container)?;
            owned(
                &mut owners,
                entity.sketch.as_str(),
                entity.id.as_str(),
                found,
            );
        }
        for constraint in &design.spatial_sketch_constraints {
            let found = record_reads(constraint, &is_container)?;
            owned(
                &mut owners,
                constraint.sketch.as_str(),
                constraint.id.as_str(),
                found,
            );
        }
        for sketch in &design.sketches {
            let found = record_reads(sketch, &is_container)?;
            owned(&mut owners, sketch.id.as_str(), sketch.id.as_str(), found);
        }
        for sketch in &design.spatial_sketches {
            let found = record_reads(sketch, &is_container)?;
            owned(&mut owners, sketch.id.as_str(), sketch.id.as_str(), found);
        }
        for sheet in &design.spreadsheets {
            let found = record_reads(sheet, &is_container)?;
            owned(&mut owners, sheet.id.as_str(), sheet.id.as_str(), found);
        }
        for feature in &design.features {
            if let Some(at) = feature_at(&feature.id) {
                reads.push((
                    at,
                    DependencyEdgeKind::FeatureRef,
                    record_reads(feature, &is_container)?,
                ));
            }
        }
        let overrides = design
            .configurations
            .iter()
            .map(|configuration| &configuration.overrides)
            .chain(
                design
                    .arrangements
                    .iter()
                    .map(|arrangement| &arrangement.overrides),
            );
        for overrides in overrides {
            for (parameter, value) in &overrides.parameters {
                if let Some(at) = parameter_at(parameter) {
                    reads.push((
                        at,
                        DependencyEdgeKind::OverrideRef,
                        record_reads(value, &is_container)?,
                    ));
                }
            }
            for (feature, state) in &overrides.features {
                if let Some(at) = feature_at(feature) {
                    reads.push((
                        at,
                        DependencyEdgeKind::OverrideRef,
                        record_reads(state, &is_container)?,
                    ));
                }
            }
        }
        for scope in &design.scopes {
            for occurrence in scope.occurrences.values() {
                for (parameter, value) in &occurrence.parameters {
                    if let Some(at) = parameter_at(parameter) {
                        reads.push((
                            at,
                            DependencyEdgeKind::OverrideRef,
                            record_reads(value, &is_container)?,
                        ));
                    }
                }
            }
        }
        for parameter in &design.parameters {
            let Some(at) = parameter_at(&parameter.id) else {
                continue;
            };
            reads.push((
                at,
                DependencyEdgeKind::ExpressionRef,
                record_reads(&parameter.definition, &is_container)?,
            ));
            if let ParameterDefinition::Assigned(program) = &parameter.definition {
                if let Some(record) = design.programs.iter().find(|record| &record.id == program) {
                    reads.push((
                        at,
                        DependencyEdgeKind::ProgramRef,
                        record_reads(&record.body, &is_container)?,
                    ));
                }
            }
        }
        for (at, kind, found) in reads {
            let entry = &mut entries[at];
            for (mention, source) in found.mentions.into_iter().map(|id| (id, kind)).chain(
                found
                    .state_mentions
                    .into_iter()
                    .map(|id| (id, DependencyEdgeKind::StateRead)),
            ) {
                if let Some(&target) = owners.get(&mention) {
                    if target != at {
                        entry.mentions.insert((target, source));
                    }
                }
            }
            entry.states.extend(found.states);
        }
        let mut reverse: Vec<Vec<usize>> = vec![Vec::new(); entries.len()];
        for (at, entry) in entries.iter().enumerate() {
            for &(target, _) in &entry.mentions {
                reverse[target].push(at);
            }
        }
        Ok(Self {
            entries,
            index,
            reverse,
        })
    }

    /// The features and parameters that depend, transitively, on the seeds,
    /// the seeds included.
    pub(super) fn dependents(
        &self,
        history: &History,
        currents: &Currents,
        seeds: impl IntoIterator<Item = DependencyNode>,
    ) -> Dependents {
        let mut found = Dependents::default();
        let mut held = vec![false; self.entries.len()];
        let mut queue = Vec::new();
        let hold =
            |at: usize, held: &mut [bool], found: &mut Dependents, queue: &mut Vec<usize>| {
                if std::mem::replace(&mut held[at], true) {
                    return;
                }
                found.insert(self.entries[at].node.clone());
                queue.push(at);
            };
        for seed in seeds {
            match self.index.get(&seed) {
                Some(&at) => hold(at, &mut held, &mut found, &mut queue),
                None => {
                    found.insert(seed);
                }
            }
        }
        // At the first differing step a reader accepts earlier siblings,
        // or either side for unstated order. Each bucket fires only once.
        // Intern each matching prefix by parent, container and member slot.
        // Zero denotes the empty prefix.
        let mut prefixes = BTreeMap::new();
        let mut paths = BTreeMap::new();
        let mut roots = BTreeMap::<_, Vec<usize>>::new();
        for (at, entry) in self.entries.iter().enumerate() {
            for anchor in entry.context.anchors(&entry.states, currents) {
                match history.extent(anchor) {
                    Some(Extent::Root(root)) => roots.entry(root).or_default().push(at),
                    Some(Extent::Path(steps, inclusive)) => {
                        let mut prefix = 0usize;
                        // The terminal container does not block earlier ancestors.
                        let blocked = steps.split_last().and_then(|(_, ancestors)| {
                            ancestors
                                .iter()
                                .rposition(|step| step.order == ContainerOrder::Unordered)
                        });
                        for (level, step) in steps.iter().enumerate() {
                            let last = level + 1 == steps.len();
                            let readers = paths
                                .entry((prefix, step.container.clone()))
                                .or_insert_with(Readers::default);
                            if step.order == ContainerOrder::Unstated {
                                readers.later.entry(step.index).or_default().push(at);
                            }
                            if step.order == ContainerOrder::Unstated
                                || (step.order == ContainerOrder::Ordered
                                    && blocked.is_none_or(|barrier| level > barrier))
                            {
                                readers.earlier.entry(step.index).or_default().push(at);
                            }
                            if last && inclusive {
                                readers.equal.entry(step.index).or_default().push(at);
                            }
                            if !last {
                                let next = prefixes.len() + 1;
                                prefix = *prefixes
                                    .entry((prefix, step.container.clone(), step.index))
                                    .or_insert(next);
                            }
                        }
                    }
                    None => {}
                }
            }
        }
        let mut root_readers = BTreeMap::<_, Vec<_>>::new();
        for &root in roots.keys() {
            for id in history.features_of(root) {
                root_readers.entry(id).or_default().push(root);
            }
        }
        let mut features: Vec<_> = found.features.iter().cloned().collect();
        while !queue.is_empty() || !features.is_empty() {
            while let Some(at) = queue.pop() {
                if let DependencyNode::Feature(id) = &self.entries[at].node {
                    features.push(id.clone());
                }
                for &dependent in &self.reverse[at] {
                    hold(dependent, &mut held, &mut found, &mut queue);
                }
            }
            let mut fire = |ids: &[usize]| {
                for &at in ids {
                    hold(at, &mut held, &mut found, &mut queue);
                }
            };
            for id in features.drain(..) {
                for root in root_readers.remove(&id).into_iter().flatten() {
                    if let Some(readers) = roots.remove(root) {
                        fire(&readers);
                    }
                }
                let mut prefix = 0usize;
                for step in history.path(&Member::Feature(id)).unwrap_or_default() {
                    if let Some(readers) = paths.get_mut(&(prefix, step.container.clone())) {
                        if let Some(ids) = readers.equal.remove(&step.index) {
                            fire(&ids);
                        }
                        while let Some(bucket) = readers.earlier.last_entry() {
                            if *bucket.key() <= step.index {
                                break;
                            }
                            fire(&bucket.remove());
                        }
                        while let Some(bucket) = readers.later.first_entry() {
                            if *bucket.key() >= step.index {
                                break;
                            }
                            fire(&bucket.remove());
                        }
                    }
                    let Some(&next) = prefixes.get(&(prefix, step.container.clone(), step.index))
                    else {
                        break;
                    };
                    prefix = next;
                }
            }
        }
        found
    }
}

impl Dependents {
    fn insert(&mut self, node: DependencyNode) -> bool {
        match node {
            DependencyNode::Feature(feature) => self.features.insert(feature),
            DependencyNode::Parameter(parameter) => self.parameters.insert(parameter),
        }
    }
}

#[test]
fn indexed_dependents_match_fixed_point() {
    use ContainerOrder::{Ordered, Unordered, Unstated};

    let orders = [Ordered, Unordered, Unstated];
    let ids = [0, 1, 2, 3, 4].map(|i| FeatureId::mint(format!("test:s:feature#{i}")).unwrap());
    let currents = Currents::new();
    for outer in orders {
        for middle in orders {
            for inner in orders {
                let mut history = History::default();
                let path = [outer, middle, inner].map(|order| Step {
                    container: ContainerId::mint("test:s:container#root").unwrap(),
                    order,
                    index: 1,
                });
                let mut path = path;
                path[1].container = ContainerId::mint("test:s:container#middle").unwrap();
                path[2].container = ContainerId::mint("test:s:container#inner").unwrap();
                for (i, (level, index)) in [(0, 0), (1, 0), (2, 0), (2, 1), (2, 2)]
                    .into_iter()
                    .enumerate()
                {
                    let mut own = path[..=level].to_vec();
                    own[level].index = index;
                    history.paths.insert(Member::Feature(ids[i].clone()), own);
                }
                let entries: Vec<_> = ids
                    .iter()
                    .enumerate()
                    .map(|(i, id)| Entry {
                        node: DependencyNode::Feature(id.clone()),
                        context: Context::feature(&history, id),
                        mentions: BTreeSet::new(),
                        states: match i {
                            1 => vec![StateRead::At(Position::After(Member::Feature(
                                ids[3].clone(),
                            )))],
                            3 | 4 => vec![StateRead::Input],
                            _ => vec![],
                        },
                    })
                    .collect();
                let graph = Graph {
                    index: entries
                        .iter()
                        .enumerate()
                        .map(|(i, e)| (e.node.clone(), i))
                        .collect(),
                    reverse: vec![vec![], vec![], vec![], vec![], vec![2]],
                    entries,
                };
                for seed in &graph.entries {
                    let mut expected = Dependents::default();
                    expected.insert(seed.node.clone());
                    loop {
                        let before = expected.features.len();
                        for (i, entry) in graph.entries.iter().enumerate() {
                            if entry.context.reads_depend(
                                &entry.states,
                                &history,
                                &currents,
                                &expected.features,
                            ) {
                                expected.insert(entry.node.clone());
                            }
                            if expected.features.contains(&ids[i]) {
                                for &next in &graph.reverse[i] {
                                    expected.insert(graph.entries[next].node.clone());
                                }
                            }
                        }
                        if before == expected.features.len() {
                            break;
                        }
                    }
                    let actual = graph.dependents(&history, &currents, [seed.node.clone()]);
                    assert_eq!(actual.features, expected.features);
                }
            }
        }
    }
}

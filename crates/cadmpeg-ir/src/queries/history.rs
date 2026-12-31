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
use crate::design::container::Container;
use crate::design::feature::FeatureOperation;
use crate::design::ids::{ContainerId, FeatureId, ParameterId};
use crate::design::parameter::{DesignParameter, ParameterDefinition, ParameterOwner};
use crate::design::refs::{Evaluated, Member, Position};
use crate::document::Design;
use crate::ids::ProductDefinitionId;
use crate::queries::EditError;

pub mod query;

/// The feature or container that owns a design record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MemberOwner<'a> {
    Feature(&'a FeatureId),
    Container(&'a ContainerId),
}

/// Visits every design record whose ownership derives from a feature or
/// container: planar and spatial sketches with their entities and constraints,
/// spreadsheets, parameters, and programs.
pub(crate) fn visit_owned_by_features<'a>(
    design: &'a Design,
    mut visit: impl FnMut(&'static str, &'a str, Option<MemberOwner<'a>>),
) {
    let planar = super::design::by_id(&design.sketches, |sketch| sketch.id.as_str());
    let spatial = super::design::by_id(&design.spatial_sketches, |sketch| sketch.id.as_str());
    let sheets: BTreeMap<&str, &'a FeatureId> = design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Spreadsheet(sheet) => Some((sheet.as_str(), &feature.id)),
            _ => None,
        })
        .collect();
    for sketch in &design.sketches {
        visit(
            "sketches",
            sketch.id.as_str(),
            Some(MemberOwner::Feature(&sketch.owner)),
        );
    }
    for entity in &design.sketch_entities {
        let owner = planar
            .get(entity.sketch.as_str())
            .map(|sketch| MemberOwner::Feature(&sketch.owner));
        visit("sketch_entities", entity.id.as_str(), owner);
    }
    for constraint in &design.sketch_constraints {
        let owner = planar
            .get(constraint.sketch.as_str())
            .map(|sketch| MemberOwner::Feature(&sketch.owner));
        visit("sketch_constraints", constraint.id.as_str(), owner);
    }
    for sketch in &design.spatial_sketches {
        visit(
            "spatial_sketches",
            sketch.id.as_str(),
            Some(MemberOwner::Feature(&sketch.owner)),
        );
    }
    for entity in &design.spatial_sketch_entities {
        let owner = spatial
            .get(entity.sketch.as_str())
            .map(|sketch| MemberOwner::Feature(&sketch.owner));
        visit("spatial_sketch_entities", entity.id.as_str(), owner);
    }
    for constraint in &design.spatial_sketch_constraints {
        let owner = spatial
            .get(constraint.sketch.as_str())
            .map(|sketch| MemberOwner::Feature(&sketch.owner));
        visit("spatial_sketch_constraints", constraint.id.as_str(), owner);
    }
    for sheet in &design.spreadsheets {
        let owner = sheets
            .get(sheet.id.as_str())
            .copied()
            .map(MemberOwner::Feature);
        visit("spreadsheets", sheet.id.as_str(), owner);
    }
    for parameter in &design.parameters {
        let owner = match &parameter.owner {
            Some(ParameterOwner::Feature(feature)) => Some(MemberOwner::Feature(feature)),
            Some(ParameterOwner::Container(container)) => Some(MemberOwner::Container(container)),
            Some(ParameterOwner::Attribute(_)) | None => None,
        };
        visit("parameters", parameter.id.as_str(), owner);
    }
    for program in &design.programs {
        visit(
            "programs",
            program.id.as_str(),
            program.owner.as_ref().map(MemberOwner::Feature),
        );
    }
}

/// What a container states of the order of its members (§5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContainerOrder {
    Ordered,
    Unordered,
    Unstated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) container: ContainerId,
    pub(crate) order: ContainerOrder,
    pub(crate) index: usize,
}

#[derive(Debug, Default)]
pub(crate) struct History {
    paths: BTreeMap<Member, Vec<Step>>,
    roots: BTreeMap<String, ProductDefinitionId>,
    members: BTreeMap<String, (ContainerOrder, Vec<Member>)>,
    rollback_cutoffs: BTreeMap<String, usize>,
    unstated: BTreeSet<String>,
}

impl History {
    pub(crate) fn new(design: &Design) -> Self {
        let mut history = Self::default();
        let mut places: BTreeMap<Member, Step> = BTreeMap::new();
        let mut nested: BTreeMap<String, Step> = BTreeMap::new();
        for container in &design.containers {
            let id = container.id().as_str().to_owned();
            if history.members.contains_key(&id) {
                continue;
            }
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
            if let Some(built) = container.built() {
                if built.len() < container.members().len() {
                    history.rollback_cutoffs.insert(id.clone(), built.len());
                }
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

    fn walk_under(&self, member: &Member, respect_rollback: bool, mut visit: impl FnMut(Member)) {
        let mut seen = BTreeSet::new();
        let mut stack = vec![member.clone()];
        while let Some(next) = stack.pop() {
            if !seen.insert(next.clone()) {
                continue;
            }
            if let Member::Container(container) = &next {
                if let Some((_, members)) = self.members.get(container.as_str()) {
                    let shown = if respect_rollback {
                        self.rollback_cutoffs
                            .get(container.as_str())
                            .and_then(|&cutoff| members.get(..cutoff))
                            .unwrap_or(members.as_slice())
                    } else {
                        members.as_slice()
                    };
                    stack.extend(shown.iter().rev().cloned());
                }
            }
            visit(next);
        }
    }

    pub(crate) fn members_under(&self, member: &Member) -> Vec<Member> {
        let mut found = Vec::new();
        self.walk_under(member, false, |next| found.push(next));
        found
    }

    pub(crate) fn path(&self, member: &Member) -> Option<&[Step]> {
        self.paths.get(member).map(Vec::as_slice)
    }

    pub(crate) fn members(&self, container: &str) -> Option<&(ContainerOrder, Vec<Member>)> {
        self.members.get(container)
    }

    pub(crate) fn scope_of(&self, member: &Member) -> Option<&ProductDefinitionId> {
        let root = &self.path(member)?.first()?.container;
        self.roots.get(root.as_str())
    }

    /// The state entering a member of an ordered container (§5.3).
    pub(crate) fn entering(&self, step: &Step) -> Option<Position> {
        let (ContainerOrder::Ordered, members) = self.members(step.container.as_str())? else {
            return None;
        };
        Some(Position::after_members(
            &step.container,
            members.get(..step.index)?,
        ))
    }

    fn extent<'a>(&'a self, anchor: Anchor<'a>) -> Option<Extent<'a>> {
        let (container, index_override) = match anchor {
            Anchor::Input(member) => return Some(Extent::Path(self.path(member)?.into(), false)),
            Anchor::At(Position::After(root @ Member::Container(id)))
                if self.path(root).is_none() && self.roots.contains_key(id.as_str()) =>
            {
                match self.rollback_cutoffs.get(id.as_str()).copied() {
                    Some(cutoff) => (id, Some(cutoff)),
                    None => return Some(Extent::Root(root)),
                }
            }
            Anchor::At(Position::After(Member::Container(id)))
                if self.unstated.contains(id.as_str()) =>
            {
                (id, None)
            }
            Anchor::At(Position::After(Member::Container(id)))
                if self.rollback_cutoffs.contains_key(id.as_str()) =>
            {
                (id, self.rollback_cutoffs.get(id.as_str()).copied())
            }
            Anchor::At(Position::After(member)) => {
                return Some(Extent::Path(self.path(member)?.into(), true))
            }
            Anchor::At(Position::Start(id)) => (id, Some(0)),
        };
        let (order, members) = self.members(container.as_str())?;
        let mut path = self
            .path(&Member::Container(container.clone()))
            .unwrap_or_default()
            .to_vec();
        path.push(Step {
            container: container.clone(),
            order: *order,
            index: index_override.unwrap_or(members.len()),
        });
        Some(Extent::Path(Cow::Owned(path), false))
    }

    fn holds_at(steps: &[Step], inclusive: bool, own: &[Step]) -> Option<usize> {
        let last = steps.len().checked_sub(1)?;
        for (level, step) in steps.iter().enumerate() {
            let mine = own.get(level)?;
            if mine.container != step.container {
                return None;
            }
            if mine.index != step.index && step.order == ContainerOrder::Unstated {
                return Some(level);
            }
            if level == last {
                return ((inclusive && mine.index == step.index)
                    || (step.order == ContainerOrder::Ordered && mine.index < step.index))
                    .then_some(level);
            }
            if mine.index != step.index {
                return (mine.index < step.index
                    && steps[level..last]
                        .iter()
                        .all(|up| up.order != ContainerOrder::Unordered))
                .then_some(level);
            }
        }
        None
    }

    fn is_live_below(&self, own: &[Step], level: usize) -> bool {
        level
            .checked_add(1)
            .and_then(|start| own.get(start..))
            .is_none_or(|below| {
                below.iter().all(|step| {
                    self.rollback_cutoffs
                        .get(step.container.as_str())
                        .is_none_or(|&cutoff| step.index < cutoff)
                })
            })
    }

    fn held_by(&self, steps: &[Step], inclusive: bool, own: &[Step]) -> bool {
        Self::holds_at(steps, inclusive, own).is_some_and(|level| self.is_live_below(own, level))
    }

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

    fn features_in(&self, anchor: Anchor<'_>) -> Vec<FeatureId> {
        match self.extent(anchor) {
            Some(Extent::Root(root)) => self.features_of(root),
            Some(Extent::Path(steps, inclusive)) => {
                self.features_held(&steps, inclusive).into_iter().collect()
            }
            None => Vec::new(),
        }
    }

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
                .is_some_and(|own| self.held_by(steps, inclusive, own))
        });
        found
    }

    pub(crate) fn evaluation_depends(
        &self,
        of: &Evaluated,
        features: &BTreeSet<FeatureId>,
    ) -> bool {
        match of {
            Evaluated::State(at) => self.state_depends(at, features),
            Evaluated::Tool(feature) => features.contains(feature),
        }
    }

    pub(crate) fn state_depends(&self, at: &Position, features: &BTreeSet<FeatureId>) -> bool {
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
                    .is_some_and(|own| self.held_by(&steps, inclusive, own))
            }),
            None => false,
        }
    }

    pub(super) fn features_of(&self, member: &Member) -> Vec<FeatureId> {
        let mut found = Vec::new();
        self.walk_under(member, true, |next| {
            if let Member::Feature(feature) = next {
                found.push(feature);
            }
        });
        found
    }

    pub(crate) fn features_from(&self, member: &Member) -> Vec<FeatureId> {
        let mut found = Vec::new();
        let mut push_all = |target: &Member| {
            self.walk_under(target, false, |next| {
                if let Member::Feature(feature) = next {
                    found.push(feature);
                }
            });
        };
        push_all(member);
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
                push_all(member);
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

#[derive(Debug, Clone, Default)]
pub(crate) struct Context {
    pub(crate) feature: Option<Member>,
    pub(crate) scope: Option<ProductDefinitionId>,
}

pub(crate) type Currents = BTreeMap<ProductDefinitionId, Vec<Position>>;

pub(crate) fn currents(design: &Design) -> Currents {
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
    pub(crate) fn feature(history: &History, id: &FeatureId) -> Self {
        let member = Member::Feature(id.clone());
        Self {
            scope: history.scope_of(&member).cloned(),
            feature: Some(member),
        }
    }

    pub(crate) fn parameter(parameter: &DesignParameter) -> Self {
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

    pub(crate) fn reads_depend(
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

#[derive(Debug)]
pub(crate) struct Graph {
    entries: Vec<Entry>,
    index: BTreeMap<DependencyNode, usize>,
    reverse: Vec<Vec<usize>>,
}

#[derive(Debug, Default)]
pub(crate) struct Dependents {
    pub(crate) features: BTreeSet<FeatureId>,
    pub(crate) parameters: BTreeSet<ParameterId>,
}

#[derive(Default)]
struct Readers {
    earlier: BTreeMap<usize, Vec<usize>>,
    later: BTreeMap<usize, Vec<usize>>,
    equal: BTreeMap<usize, Vec<usize>>,
}

impl Graph {
    pub(crate) fn new(design: &Design, history: &History) -> Result<Self, EditError> {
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

    pub(crate) fn dependents(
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
        let mut prefixes = BTreeMap::new();
        let mut paths = BTreeMap::new();
        let mut roots = BTreeMap::<_, Vec<usize>>::new();
        for (at, entry) in self.entries.iter().enumerate() {
            for anchor in entry.context.anchors(&entry.states, currents) {
                match history.extent(anchor) {
                    Some(Extent::Root(root)) => roots.entry(root).or_default().push(at),
                    Some(Extent::Path(steps, inclusive)) => {
                        let mut prefix = 0usize;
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
                let own = history.path(&Member::Feature(id)).unwrap_or_default();
                for (level, step) in own.iter().enumerate() {
                    if history.is_live_below(own, level) {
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

#[cfg(test)]
mod rollback_tests {
    use super::*;

    #[test]
    fn nested_ordered_container_after_stops_at_its_rollback() {
        let root = ContainerId::mint("test:s:container#root").unwrap();
        let inner = ContainerId::mint("test:s:container#inner").unwrap();
        let f1 = FeatureId::mint("test:s:feature#1").unwrap();
        let f2 = FeatureId::mint("test:s:feature#2").unwrap();
        let design = crate::document::Design {
            containers: vec![
                Container::Ordered {
                    id: root.clone(),
                    name: None,
                    kind: crate::design::container::OrderedKind::Timeline,
                    members: vec![Member::Container(inner.clone())],
                    folders: vec![],
                    rollback: Some(crate::design::container::Rollback::End),
                    placement: None,
                },
                Container::Ordered {
                    id: inner.clone(),
                    name: None,
                    kind: crate::design::container::OrderedKind::Body,
                    members: vec![Member::Feature(f1.clone()), Member::Feature(f2.clone())],
                    folders: vec![],
                    rollback: Some(crate::design::container::Rollback::Before(Member::Feature(
                        f2.clone(),
                    ))),
                    placement: None,
                },
            ],
            ..crate::document::Design::default()
        };
        let history = History::new(&design);
        let after_inner = Position::After(Member::Container(inner));
        assert!(history.state_depends(&after_inner, &BTreeSet::from([f1])));
        assert!(
            !history.state_depends(&after_inner, &BTreeSet::from([f2])),
            "After(Container(inner)) must not depend on a feature behind its rollback bar"
        );
    }

    #[test]
    fn root_and_outer_after_stop_at_rollback_bars() {
        let root = ContainerId::mint("test:s:container#root").unwrap();
        let inner = ContainerId::mint("test:s:container#inner").unwrap();
        let f1 = FeatureId::mint("test:s:feature#1").unwrap();
        let f2 = FeatureId::mint("test:s:feature#2").unwrap();
        let f3 = FeatureId::mint("test:s:feature#3").unwrap();
        let design = crate::document::Design {
            containers: vec![
                Container::Ordered {
                    id: root.clone(),
                    name: None,
                    kind: crate::design::container::OrderedKind::Timeline,
                    members: vec![
                        Member::Container(inner.clone()),
                        Member::Feature(f3.clone()),
                    ],
                    folders: vec![],
                    rollback: Some(crate::design::container::Rollback::Before(Member::Feature(
                        f3.clone(),
                    ))),
                    placement: None,
                },
                Container::Ordered {
                    id: inner.clone(),
                    name: None,
                    kind: crate::design::container::OrderedKind::Body,
                    members: vec![Member::Feature(f1.clone()), Member::Feature(f2.clone())],
                    folders: vec![],
                    rollback: Some(crate::design::container::Rollback::Before(Member::Feature(
                        f2.clone(),
                    ))),
                    placement: None,
                },
            ],
            scopes: vec![crate::design::scope::DesignScope {
                roots: vec![root.clone()],
                ..crate::design::scope::DesignScope::new(
                    ProductDefinitionId::mint("test:s:definition#root").unwrap(),
                )
            }],
            ..crate::document::Design::default()
        };
        let history = History::new(&design);
        let after_root = Position::After(Member::Container(root.clone()));
        assert!(history.state_depends(&after_root, &BTreeSet::from([f1.clone()])));
        assert!(
            !history.state_depends(&after_root, &BTreeSet::from([f2.clone()])),
            "After(root) must stop at an inner container's rollback bar"
        );
        assert!(
            !history.state_depends(&after_root, &BTreeSet::from([f3.clone()])),
            "After(root) must stop at the root's own rollback bar"
        );
        let live = history.features_of(&Member::Container(root.clone()));
        assert_eq!(live, vec![f1.clone()]);
        assert_eq!(
            history.features_from(&Member::Container(inner)),
            vec![f1.clone(), f2.clone(), f3.clone()],
            "features_from must include members behind inner and outer rollback bars"
        );
        // Verify Graph::dependents agrees with state_depends on After(root).
        let currents = Currents::default();
        let reader_id = FeatureId::mint("test:s:feature#reader").unwrap();
        let entries = vec![
            Entry {
                node: DependencyNode::Feature(f1.clone()),
                context: Context::feature(&history, &f1),
                mentions: BTreeSet::new(),
                states: vec![],
            },
            Entry {
                node: DependencyNode::Feature(f2.clone()),
                context: Context::feature(&history, &f2),
                mentions: BTreeSet::new(),
                states: vec![],
            },
            Entry {
                node: DependencyNode::Feature(f3.clone()),
                context: Context::feature(&history, &f3),
                mentions: BTreeSet::new(),
                states: vec![],
            },
            Entry {
                node: DependencyNode::Feature(reader_id.clone()),
                context: Context::feature(&history, &reader_id),
                mentions: BTreeSet::new(),
                states: vec![StateRead::At(after_root)],
            },
        ];
        let graph = Graph {
            index: entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.node.clone(), i))
                .collect(),
            reverse: vec![vec![]; entries.len()],
            entries,
        };
        assert!(graph
            .dependents(&history, &currents, [DependencyNode::Feature(f1)])
            .features
            .contains(&reader_id));
        assert!(!graph
            .dependents(&history, &currents, [DependencyNode::Feature(f2)])
            .features
            .contains(&reader_id));
        assert!(!graph
            .dependents(&history, &currents, [DependencyNode::Feature(f3)])
            .features
            .contains(&reader_id));
    }
}

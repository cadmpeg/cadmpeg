// SPDX-License-Identifier: Apache-2.0
//! Lookups and the dependency order (§5.3) shared by the design rules.
//!
//! A state at a position depends on the features at or before the position
//! in its container chain, and on every feature those depend on through
//! their definitions' references (D26). A feature's references are the
//! features its definition, its sketches, and its parameters pick, and the
//! features the names it picks by mention, and the features of a state outside
//! its own container chain that a selection is pinned to.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::design::container::Container;
use crate::design::feature::FeatureOperation;
use crate::design::ops::sketch::{Planar, SketchEntity, Spatial};
use crate::design::refs::{Member, Position};
use crate::design::selection::{Anchor, NativeOwner, OccurrencePath, PickTarget, StepRef};
use crate::ids::ProductDefinitionId;
use cadmpeg_core::graph::keyed_cycles;

use super::names::mentioned_features;
use super::records::{entering_at, DesignRecords, MemberKey, PositionKey};
use super::{Held, Holder};

/// A state whose dependencies a rule reads.
#[derive(Debug, Clone, Copy)]
pub(super) enum StateAt<'a> {
    /// The state entering a feature of an ordered container.
    Entering(&'a str),
    /// The state at a position.
    Position(&'a Position),
}

/// Cache key for [`DesignIndex::state_features`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum StateKey<'a> {
    Entering(&'a str),
    Position(PositionKey<'a>),
}

impl<'a> StateKey<'a> {
    fn of(at: StateAt<'a>) -> Self {
        match at {
            StateAt::Entering(feature) => Self::Entering(feature),
            StateAt::Position(position) => Self::Position(PositionKey::of(position)),
        }
    }
}

/// The design records by identity, container membership, and dependencies.
pub(in crate::validate) struct DesignIndex<'a> {
    pub(super) records: Arc<DesignRecords<'a>>,
    /// The container holding each member, and the member's index in an
    /// ordered container's list.
    places: BTreeMap<MemberKey<'a>, (&'a Container, usize)>,
    by_scope: OnceCell<HashMap<&'a str, Vec<&'a str>>>,
    pub(super) sketch_entities: BTreeMap<&'a str, &'a SketchEntity<Planar>>,
    pub(super) spatial_sketch_entities: BTreeMap<&'a str, &'a SketchEntity<Spatial>>,
    pub(super) publications: BTreeSet<&'a str>,
    /// The features each feature's references name.
    dependencies: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// Memoized [`Self::state_features`] results, keyed by state.
    state_cache: RefCell<HashMap<StateKey<'a>, Option<Rc<HashSet<&'a str>>>>>,
    /// Memoized [`Self::current_features`] results, keyed by scope id.
    current_cache: RefCell<HashMap<&'a str, Option<Rc<HashSet<&'a str>>>>>,
}

impl<'a> DesignIndex<'a> {
    pub(in crate::validate) fn with_records(records: Arc<DesignRecords<'a>>) -> Self {
        let design = &records.ir.design;
        let mut places = BTreeMap::new();
        for container in &design.containers {
            for (index, member) in container.members().into_iter().enumerate() {
                places
                    .entry(MemberKey::of(member))
                    .or_insert((container, index));
            }
        }
        Self {
            records,
            places,
            by_scope: OnceCell::new(),
            sketch_entities: design
                .sketch_entities
                .iter()
                .map(|entity| (entity.id.as_str(), entity))
                .collect(),
            spatial_sketch_entities: design
                .spatial_sketch_entities
                .iter()
                .map(|entity| (entity.id.as_str(), entity))
                .collect(),
            publications: design
                .publications
                .iter()
                .map(|publication| publication.id.as_str())
                .collect(),
            dependencies: BTreeMap::new(),
            state_cache: RefCell::new(HashMap::new()),
            current_cache: RefCell::new(HashMap::new()),
        }
    }

    /// Records the references of every feature: the features its held
    /// records pick, and the features the names they pick by mention.
    pub(super) fn add_dependencies(&mut self, held: &[Held<'a>]) {
        self.state_cache.borrow_mut().clear();
        self.current_cache.borrow_mut().clear();
        for feature in &self.records.ir.design.features {
            if let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation {
                use crate::design::ops::sheet_metal::SheetMetalKind;
                let target = match &sheet.kind {
                    SheetMetalKind::AttachedBend { plate, .. } => Some(plate),
                    SheetMetalKind::UnchangedCorner { bend } => Some(bend),
                    _ => None,
                };
                if let Some(target) = target {
                    self.dependencies
                        .entry(feature.id.as_str())
                        .or_default()
                        .insert(target.as_str());
                }
            }
        }
        for record in held {
            let Some(feature) = record.holder.feature() else {
                continue;
            };
            let mut found = BTreeSet::new();
            for selection in &record.selections {
                if let Anchor::Pinned(position) = selection.at {
                    found.extend(self.pinned_features(feature, position));
                }
                for pick in selection.picks() {
                    if let Some(target) = self.target_feature(&pick.target) {
                        if !self.names_own_sketch(record.holder, &pick.target) {
                            found.insert(target);
                        }
                    }
                    if let PickTarget::Entity(name) = &pick.target {
                        found.extend(
                            mentioned_features(name)
                                .into_iter()
                                .map(crate::design::ids::FeatureId::as_str),
                        );
                    }
                }
            }
            self.dependencies.entry(feature).or_default().extend(found);
        }
    }

    /// Each set of features that depend on each other in a cycle.
    pub(super) fn dependency_cycles(&self) -> Vec<Vec<&'a str>> {
        let graph = self.dependencies.iter();
        keyed_cycles(graph.map(|(&feature, needed)| (feature, needed.iter().copied()))).sets
    }

    /// The container holding a member and the member's index.
    pub(super) fn place(&self, key: MemberKey<'_>) -> Option<(&'a Container, usize)> {
        self.places.get(&key).copied()
    }

    /// Whether the member's container is ordered, or does not state whether
    /// it is.
    pub(super) fn in_ordered(&self, key: MemberKey<'_>) -> bool {
        match self.place(key) {
            Some((container, _)) => !matches!(container, Container::Unordered { .. }),
            None => self.records.members_unstated(),
        }
    }

    /// The definition of the scope a member belongs to, through its
    /// container chain.
    pub(super) fn scope_of(&self, key: MemberKey<'a>) -> Option<&'a ProductDefinitionId> {
        let scope = self.records.scope_of(key)?;
        self.records
            .scopes
            .get(scope)
            .map(|scope| &scope.definition)
    }

    /// The definition a feature's selections resolve in: its `component`
    /// where stated, else its scope's definition (§5.8).
    pub(super) fn owner_definition(&self, feature: &str) -> Option<&'a ProductDefinitionId> {
        let (&feature, record) = self.records.features.get_key_value(feature)?;
        record
            .component
            .as_ref()
            .or_else(|| self.scope_of(MemberKey::Feature(feature)))
    }

    /// The feature a pick target depends on.
    pub(super) fn target_feature(&self, target: &'a PickTarget) -> Option<&'a str> {
        if let Some(sketch) = self.target_sketch(target) {
            return self.sketch_owner(sketch);
        }
        match target {
            PickTarget::Datum { feature, .. }
            | PickTarget::Feature(feature)
            | PickTarget::FeatureResult(feature)
            | PickTarget::TemplateInput {
                instance: feature, ..
            }
            | PickTarget::Native {
                within: Some(NativeOwner::Feature(feature)),
            } => Some(feature.as_str()),
            PickTarget::Sketch(_)
            | PickTarget::SketchRegion { .. }
            | PickTarget::SketchLoopRegion { .. }
            | PickTarget::SketchFrame { .. }
            | PickTarget::SketchEntity(_)
            | PickTarget::SpatialSketchEntity(_)
            | PickTarget::Native { .. }
            | PickTarget::Entity(_)
            | PickTarget::Principal { .. }
            | PickTarget::ContainerResult(_)
            | PickTarget::Component
            | PickTarget::Publication(_) => None,
        }
    }

    /// The sketch, planar or spatial, that a pick target is or lies in.
    fn target_sketch(&self, target: &'a PickTarget) -> Option<&'a str> {
        match target {
            PickTarget::Sketch(sketch)
            | PickTarget::SketchRegion { sketch, .. }
            | PickTarget::SketchLoopRegion { sketch, .. }
            | PickTarget::SketchFrame { sketch, .. }
            | PickTarget::Native {
                within: Some(NativeOwner::Sketch(sketch)),
            } => Some(sketch.as_str()),
            PickTarget::Native {
                within: Some(NativeOwner::SpatialSketch(sketch)),
            } => Some(sketch.as_str()),
            PickTarget::SketchEntity(entity) => self
                .sketch_entities
                .get(entity.as_str())
                .map(|entity| entity.sketch.as_str()),
            PickTarget::SpatialSketchEntity(entity) => self
                .spatial_sketch_entities
                .get(entity.as_str())
                .map(|entity| entity.sketch.as_str()),
            _ => None,
        }
    }

    /// Whether a feature, or a record it owns, picks a sketch that the feature
    /// owns, or a part of one: a part of that feature's definition (§6.1),
    /// which no state holds. A sketch whose own placement picks it is not.
    pub(super) fn names_own_sketch(&self, holder: Holder<'_>, target: &'a PickTarget) -> bool {
        let Some(sketch) = self.target_sketch(target) else {
            return false;
        };
        sketch != holder.record()
            && holder.feature().is_some()
            && self.sketch_owner(sketch) == holder.feature()
    }

    fn sketch_owner(&self, sketch: &str) -> Option<&'a str> {
        self.records
            .sketches
            .get(sketch)
            .map(|sketch| sketch.owner.as_str())
            .or_else(|| {
                self.records
                    .spatial_sketches
                    .get(sketch)
                    .map(|sketch| sketch.owner.as_str())
            })
    }

    /// The features of a state that a selection of `feature` is pinned to,
    /// where the state's container is none of the containers that hold the
    /// feature. A state of one of those is in the feature's own order.
    fn pinned_features(&self, feature: &str, position: &'a Position) -> HashSet<&'a str> {
        let container = match position {
            Position::Start(container) | Position::After(Member::Container(container)) => {
                Some(container.as_str())
            }
            Position::After(Member::Feature(member)) => self
                .place(MemberKey::Feature(member.as_str()))
                .map(|(container, _)| container.id().as_str()),
        };
        let mut holder = self.place(MemberKey::Feature(feature));
        for _ in 0..=self.records.containers.len() {
            let Some((held_by, _)) = holder else {
                break;
            };
            let held_by = held_by.id().as_str();
            if container == Some(held_by) {
                return HashSet::new();
            }
            holder = self.place(MemberKey::Container(held_by));
        }
        self.listed_features(StateAt::Position(position))
            .unwrap_or_default()
    }

    /// The features a state depends on (§5.3), or `None` where a member the
    /// state names is in no container, or a container it depends on states no
    /// order.
    pub(super) fn state_features(&self, at: StateAt<'a>) -> Option<Rc<HashSet<&'a str>>> {
        let key = StateKey::of(at);
        if let Some(cached) = self.state_cache.borrow().get(&key) {
            return cached.clone();
        }
        let computed = self.compute_state_features(at).map(Rc::new);
        self.state_cache.borrow_mut().insert(key, computed.clone());
        computed
    }

    fn compute_state_features(&self, at: StateAt<'a>) -> Option<HashSet<&'a str>> {
        self.listed_features(at).map(|found| self.closure(found))
    }

    /// The features at or before a state in its container chain.
    fn listed_features(&self, at: StateAt<'a>) -> Option<HashSet<&'a str>> {
        let mut found = HashSet::new();
        let (container, upto) = match at {
            StateAt::Entering(feature) => {
                let (container, index) = self.place(MemberKey::Feature(feature))?;
                (container, Some(index))
            }
            StateAt::Position(Position::Start(container)) => {
                let container = self.records.containers.get(container.as_str()).copied()?;
                (container, Some(0))
            }
            StateAt::Position(Position::After(member)) => {
                let key = MemberKey::of(member);
                if let MemberKey::Container(id) = key {
                    let inner = self.records.containers.get(id).copied()?;
                    self.add_subtree(inner, &mut found)?;
                }
                let Some((container, index)) = self.place(key) else {
                    let root = matches!(key, MemberKey::Container(id) if self.records.roots.contains_key(id));
                    return root.then_some(found);
                };
                if let (Container::Unordered { .. }, MemberKey::Feature(feature)) = (container, key)
                {
                    found.insert(feature);
                }
                (container, index.checked_add(1))
            }
        };
        self.add_chain(container, upto, &mut found)?;
        Some(found)
    }

    /// The one spelling of the state entering a feature of an ordered
    /// container (§5.3): the position after the nearest feature before it,
    /// else `Start` of the container.
    pub(super) fn entering(&self, feature: &str) -> Option<PositionKey<'a>> {
        let (container, index) = self.place(MemberKey::Feature(feature))?;
        let Container::Ordered { id, members, .. } = container else {
            return None;
        };
        Some(entering_at(id.as_str(), members.get(..index)?))
    }

    /// The features the current geometry of a scope depends on: the union
    /// over its current states, or `None` where it lists none.
    pub(super) fn current_features(&self, scope: &'a str) -> Option<Rc<HashSet<&'a str>>> {
        if let Some(cached) = self.current_cache.borrow().get(scope) {
            return cached.clone();
        }
        let computed = self.compute_current_features(scope).map(Rc::new);
        self.current_cache
            .borrow_mut()
            .insert(scope, computed.clone());
        computed
    }

    fn compute_current_features(&self, scope: &str) -> Option<HashSet<&'a str>> {
        let scope = self.records.scopes.get(scope)?;
        if scope.current.is_empty() {
            return None;
        }
        let mut found = HashSet::new();
        for current in &scope.current {
            found.extend(
                self.state_features(StateAt::Position(&current.at))?
                    .iter()
                    .copied(),
            );
        }
        Some(found)
    }

    /// Adds the members before `upto` of an ordered container, and of every
    /// ordered container above it, before the member that holds it. `None`
    /// where one of them states no order.
    fn add_chain(
        &self,
        mut container: &'a Container,
        mut upto: Option<usize>,
        found: &mut HashSet<&'a str>,
    ) -> Option<()> {
        for _ in 0..=self.records.containers.len() {
            match (container, upto) {
                (Container::Unstated { .. }, _) => return None,
                (Container::Ordered { members, .. }, Some(upto)) => {
                    for member in members.iter().take(upto) {
                        self.add_member(member, found)?;
                    }
                }
                (Container::Ordered { .. }, None) | (Container::Unordered { .. }, _) => {}
            }
            let Some((parent, index)) = self.place(MemberKey::Container(container.id().as_str()))
            else {
                return Some(());
            };
            container = parent;
            upto = Some(index);
        }
        Some(())
    }

    fn add_member(&self, member: &'a Member, found: &mut HashSet<&'a str>) -> Option<()> {
        match member {
            Member::Feature(feature) => {
                found.insert(feature.as_str());
                Some(())
            }
            Member::Container(container) => match self.records.containers.get(container.as_str()) {
                Some(container) => self.add_subtree(container, found),
                None => Some(()),
            },
        }
    }

    /// Adds every feature of a container's tree, up to each ordered
    /// container's rollback position: every member where it is unstated,
    /// which reads every member as before it (part 10). `None` where a
    /// container of the tree states no order.
    fn add_subtree(&self, container: &'a Container, found: &mut HashSet<&'a str>) -> Option<()> {
        let mut stack = vec![container];
        let mut seen = HashSet::new();
        while let Some(container) = stack.pop() {
            if !seen.insert(container.id().as_str()) {
                continue;
            }
            match container {
                Container::Unstated { .. } => return None,
                Container::Ordered {
                    members, rollback, ..
                } => {
                    let built = rollback
                        .as_ref()
                        .and_then(|rollback| rollback.built(members))
                        .unwrap_or(members);
                    for member in built {
                        match member {
                            Member::Feature(feature) => {
                                found.insert(feature.as_str());
                            }
                            Member::Container(inner) => {
                                stack.extend(self.records.containers.get(inner.as_str()).copied());
                            }
                        }
                    }
                }
                Container::Unordered { members, .. } => {
                    for member in members {
                        match member {
                            Member::Feature(feature) => {
                                found.insert(feature.as_str());
                            }
                            Member::Container(inner) => {
                                stack.extend(self.records.containers.get(inner.as_str()).copied());
                            }
                        }
                    }
                }
            }
        }
        Some(())
    }

    /// The features `start` holds and every feature they depend on.
    fn closure(&self, start: HashSet<&'a str>) -> HashSet<&'a str> {
        let mut found = start;
        let mut stack: Vec<&'a str> = found.iter().copied().collect();
        while let Some(feature) = stack.pop() {
            for &next in self.dependencies.get(feature).into_iter().flatten() {
                if found.insert(next) {
                    stack.push(next);
                }
            }
        }
        found
    }

    /// The features a `Tool(feature)` state depends on: the feature and what
    /// its definition depends on (§5.3). `None` where the feature does not
    /// exist.
    pub(super) fn tool_features(&self, feature: &str) -> Option<HashSet<&'a str>> {
        let (&feature, _) = self.records.features.get_key_value(feature)?;
        Some(self.closure(HashSet::from([feature])))
    }

    /// The prototype definitions the occurrences of a path place.
    pub(super) fn path_prototypes(&self, path: &OccurrencePath) -> Vec<&'a str> {
        path.0
            .iter()
            .filter_map(|step| match &step.occurrence {
                StepRef::Occurrence(occurrence) => self.records.prototype(occurrence.as_str()),
                StepRef::Native(_) => None,
            })
            .collect()
    }

    /// Every feature of the scope of a definition.
    pub(super) fn scope_features(&self, definition: &str) -> Vec<&'a str> {
        self.by_scope
            .get_or_init(|| {
                let mut groups = HashMap::new();
                for &feature in self.records.features.keys() {
                    if let Some(scope) = self.scope_of(MemberKey::Feature(feature)) {
                        groups
                            .entry(scope.as_str())
                            .or_insert_with(Vec::new)
                            .push(feature);
                    }
                }
                groups
            })
            .get(definition)
            .cloned()
            .unwrap_or_default()
    }

    /// Whether `from` depends on `on` through references, directly or
    /// transitively.
    pub(super) fn depends_on(&self, from: &str, on: &str) -> bool {
        let direct: HashSet<&'a str> = self
            .dependencies
            .get(from)
            .into_iter()
            .flatten()
            .copied()
            .collect();
        self.closure(direct).contains(on)
    }

    /// Whether a feature's operation is the given family's.
    pub(super) fn operation(&self, feature: &str) -> Option<&'a FeatureOperation> {
        self.records
            .features
            .get(feature)
            .map(|feature| &feature.definition.operation)
    }
}

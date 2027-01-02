// SPDX-License-Identifier: Apache-2.0
//! Lookups and the dependency order (§5.3) shared by the design rules.
//!
//! A state at a position depends on the features at or before the position
//! in its container chain, and on every feature those depend on through
//! their definitions' references (D26). A feature's references are the
//! features its definition, its sketches, and its parameters pick, and the
//! features the names it picks by mention, and the features of a state outside
//! its own container chain that a selection is pinned to.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use cadmpeg_core::graph::keyed_cycles;
use cadmpeg_ir::design::anchored::EffectivePositionCache;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::{Planar, SketchEntity, Spatial};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{Anchor, NativeOwner, OccurrencePath, PickTarget};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::ProductDefinitionId;

use super::{Held, Holder};
use cadmpeg_ir::queries::design::{entering_at, DesignRecords, MemberKey, PositionKey};

#[derive(Debug, Clone, Copy)]
pub(super) enum StateAt<'a> {
    Entering(&'a str),
    Position(&'a Position),
}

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

struct DenseFeatures<'a> {
    index: HashMap<&'a str, usize, FastBuildHasher>,
    deps: Vec<Vec<usize>>,
}

struct ContainerTimeline {
    first_at: Vec<u32>,
    invalid_from: usize,
}

impl ContainerTimeline {
    fn contains(&self, cutoff: usize, feature_idx: usize) -> Option<bool> {
        if cutoff >= self.invalid_from {
            return None;
        }
        Some(
            usize::try_from(self.first_at[feature_idx])
                .ok()
                .is_some_and(|at| at <= cutoff),
        )
    }
}

type EffectivePositions<'a> =
    EffectivePositionCache<PositionKey<'a>, Option<&'a str>, FastBuildHasher>;

pub(in crate::validate) struct DesignIndex<'a> {
    pub(super) records: Arc<DesignRecords<'a>>,
    places: BTreeMap<MemberKey<'a>, (&'a Container, usize)>,
    by_scope: OnceCell<HashMap<&'a str, Vec<&'a str>>>,
    pub(super) sketch_entities: BTreeMap<&'a str, &'a SketchEntity<Planar>>,
    pub(super) spatial_sketch_entities: BTreeMap<&'a str, &'a SketchEntity<Spatial>>,
    pub(super) publications: BTreeSet<&'a str>,
    dependencies: BTreeMap<&'a str, BTreeSet<&'a str>>,
    dense: OnceCell<DenseFeatures<'a>>,
    timelines: RefCell<HashMap<&'a str, Option<Rc<ContainerTimeline>>, FastBuildHasher>>,
    effective_positions: RefCell<EffectivePositions<'a>>,
    #[cfg(test)]
    stateless_steps: std::cell::Cell<usize>,
    state_cache: RefCell<HashMap<StateKey<'a>, Option<Rc<HashSet<&'a str>>>>>,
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
            dense: OnceCell::new(),
            timelines: RefCell::new(HashMap::with_hasher(FastBuildHasher::default())),
            effective_positions: RefCell::new(HashMap::with_hasher(FastBuildHasher::default())),
            #[cfg(test)]
            stateless_steps: std::cell::Cell::new(0),
            state_cache: RefCell::new(HashMap::new()),
            current_cache: RefCell::new(HashMap::new()),
        }
    }

    pub(super) fn add_dependencies(&mut self, held: &[Held<'a>]) {
        self.dense = OnceCell::new();
        self.timelines.borrow_mut().clear();
        self.effective_positions.borrow_mut().clear();
        self.state_cache.borrow_mut().clear();
        self.current_cache.borrow_mut().clear();
        for feature in &self.records.ir.design.features {
            if let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation {
                use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
                let target = match &sheet.kind {
                    SheetMetalKind::AttachedBend { plate, .. }
                    | SheetMetalKind::UnchangedBend { plate } => Some(plate),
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
                            name.features()
                                .map(cadmpeg_ir::design::ids::FeatureId::as_str),
                        );
                    }
                }
            }
            self.dependencies.entry(feature).or_default().extend(found);
        }
    }

    pub(super) fn dependency_cycles(&self) -> Vec<Vec<&'a str>> {
        let graph = self.dependencies.iter();
        keyed_cycles(graph.map(|(&feature, needed)| (feature, needed.iter().copied()))).sets
    }

    pub(super) fn place(&self, key: MemberKey<'_>) -> Option<(&'a Container, usize)> {
        self.places.get(&key).copied()
    }

    pub(super) fn in_ordered(&self, key: MemberKey<'_>) -> bool {
        match self.place(key) {
            Some((container, _)) => !matches!(container, Container::Unordered { .. }),
            None => self.records.members_unstated(),
        }
    }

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
        self.records.owner_definition(feature)
    }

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

    /// Queries whether `position` exists (its container chain is stated) and
    /// which of `wanted` belong to the state's dependency closure, using a
    /// monotonic per-container `first_at` timeline in `O(|wanted|)` after one
    /// `O(F + E_deps)` pass per ordered container.
    pub(super) fn state_contains_batch<'b>(
        &self,
        at: StateAt<'a>,
        wanted: impl IntoIterator<Item = &'b str>,
    ) -> Option<Vec<bool>> {
        let wanted: Vec<&str> = wanted.into_iter().collect();
        if let Some((container, cutoff)) = self.ordered_cutoff(at) {
            if let Some(timeline) = self.container_timeline(container) {
                if cutoff >= timeline.invalid_from {
                    return None;
                }
                let dense = self.dense_features();
                let mut out = Vec::new();
                out.try_reserve_exact(wanted.len()).ok()?;
                for id in wanted {
                    let present = match dense.index.get(id) {
                        Some(&idx) => timeline.contains(cutoff, idx)?,
                        None => false,
                    };
                    out.push(present);
                }
                return Some(out);
            }
        }
        let features = self.state_features(at)?;
        Some(wanted.into_iter().map(|id| features.contains(id)).collect())
    }

    fn dense_features(&self) -> &DenseFeatures<'a> {
        self.dense.get_or_init(|| {
            let mut index: HashMap<&'a str, usize, FastBuildHasher> =
                HashMap::with_hasher(FastBuildHasher::default());
            let mut intern = |id: &'a str| -> usize {
                let next = index.len();
                *index.entry(id).or_insert(next)
            };
            for &id in self.records.features.keys() {
                intern(id);
            }
            for (&from, needed) in &self.dependencies {
                intern(from);
                for &to in needed {
                    intern(to);
                }
            }
            for container in &self.records.ir.design.containers {
                for member in container.members() {
                    if let Member::Feature(feature) = member {
                        intern(feature.as_str());
                    }
                }
            }
            let mut deps = Vec::new();
            drop(deps.try_reserve_exact(index.len()));
            deps.extend((0..index.len()).map(|_| Vec::new()));
            for (&from, needed) in &self.dependencies {
                let from_idx = index[from];
                deps[from_idx] = needed.iter().map(|&to| index[to]).collect();
            }
            DenseFeatures { index, deps }
        })
    }

    fn ordered_cutoff(&self, at: StateAt<'a>) -> Option<(&'a Container, usize)> {
        match at {
            StateAt::Entering(feature) => {
                let (container, idx) = self.place(MemberKey::Feature(feature))?;
                matches!(container, Container::Ordered { .. }).then_some((container, idx))
            }
            StateAt::Position(Position::Start(container)) => {
                let container = self.records.containers.get(container.as_str()).copied()?;
                matches!(container, Container::Ordered { .. }).then_some((container, 0))
            }
            StateAt::Position(Position::After(member)) => {
                let key = MemberKey::of(member);
                if matches!(key, MemberKey::Container(_)) {
                    return None;
                }
                let (container, idx) = self.place(key)?;
                matches!(container, Container::Ordered { .. })
                    .then_some((container, idx.checked_add(1)?))
            }
        }
    }

    fn container_timeline(&self, container: &'a Container) -> Option<Rc<ContainerTimeline>> {
        let id = container.id().as_str();
        if let Some(cached) = self.timelines.borrow().get(id) {
            return cached.clone();
        }
        let built = self.build_container_timeline(container).map(Rc::new);
        self.timelines.borrow_mut().insert(id, built.clone());
        built
    }

    fn build_container_timeline(&self, container: &'a Container) -> Option<ContainerTimeline> {
        let Container::Ordered { members, .. } = container else {
            return None;
        };
        let dense = self.dense_features();
        let mut first_at = Vec::new();
        drop(first_at.try_reserve_exact(dense.deps.len()));
        first_at.extend((0..dense.deps.len()).map(|_| u32::MAX));
        let mut stack: Vec<usize> = Vec::new();
        let mark = |id: &str,
                    cutoff: u32,
                    first_at: &mut [u32],
                    stack: &mut Vec<usize>,
                    dense: &DenseFeatures<'a>| {
            let Some(&idx) = dense.index.get(id) else {
                return;
            };
            if first_at[idx] != u32::MAX {
                return;
            }
            first_at[idx] = cutoff;
            stack.push(idx);
            while let Some(cur) = stack.pop() {
                for &next in &dense.deps[cur] {
                    if first_at[next] == u32::MAX {
                        first_at[next] = cutoff;
                        stack.push(next);
                    }
                }
            }
        };
        let mut parent_found = HashSet::new();
        if let Some((parent, index)) = self.place(MemberKey::Container(container.id().as_str())) {
            self.add_chain(parent, Some(index), &mut parent_found)?;
        }
        for feature in parent_found {
            mark(feature, 0, &mut first_at, &mut stack, dense);
        }
        let mut invalid_from = usize::MAX;
        let mut member_found = HashSet::new();
        for (pos, member) in members.iter().enumerate() {
            let Some(cutoff) = pos.checked_add(1_usize) else {
                invalid_from = pos;
                break;
            };
            let Ok(cutoff_u32) = u32::try_from(cutoff) else {
                invalid_from = cutoff;
                break;
            };
            if cutoff_u32 == u32::MAX {
                invalid_from = cutoff;
                break;
            }
            member_found.clear();
            if self.add_member(member, &mut member_found).is_none() {
                invalid_from = cutoff;
                break;
            }
            for feature in member_found.drain() {
                mark(feature, cutoff_u32, &mut first_at, &mut stack, dense);
            }
        }
        Some(ContainerTimeline {
            first_at,
            invalid_from,
        })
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

    pub(super) fn canonical_position(&self, position: PositionKey<'_>) -> Option<PositionKey<'a>> {
        match position {
            PositionKey::Start(id) => self
                .records
                .containers
                .get_key_value(id)
                .map(|(&key, _)| PositionKey::Start(key)),
            PositionKey::After(MemberKey::Feature(id)) => self
                .records
                .features
                .get_key_value(id)
                .map(|(&key, _)| PositionKey::After(MemberKey::Feature(key))),
            PositionKey::After(MemberKey::Container(id)) => self
                .records
                .containers
                .get_key_value(id)
                .map(|(&key, _)| PositionKey::After(MemberKey::Container(key))),
        }
    }

    pub(super) fn rollback_position(&self, position: PositionKey<'a>) -> Option<PositionKey<'a>> {
        match self.records.container_after(position) {
            Some(container @ Container::Ordered { .. }) => {
                DesignRecords::rollback_position(container)
            }
            _ => Some(position),
        }
    }

    pub(super) fn before_stateless(
        &self,
        position: PositionKey<'a>,
        configuration: Option<&'a str>,
    ) -> Option<PositionKey<'a>> {
        #[cfg(test)]
        self.stateless_steps.set(self.stateless_steps.get() + 1);
        let PositionKey::After(MemberKey::Feature(id)) = position else {
            return None;
        };
        let records = &self.records;
        let feature = records.features.get(id)?;
        super::evaluations::is_stateless(records, feature, configuration)?
            .then(|| self.entering(id))?
    }

    pub(super) fn effective_position(
        &self,
        position: PositionKey<'a>,
        configuration: Option<&'a str>,
    ) -> Option<PositionKey<'a>> {
        let mut cache = self.effective_positions.borrow_mut();
        cadmpeg_ir::design::anchored::memoized_effective_position(
            position,
            configuration,
            &mut cache,
            |pos| self.rollback_position(pos),
            |pos, config| self.before_stateless(*pos, config),
        )
    }

    #[cfg(test)]
    pub(super) fn stateless_steps(&self) -> usize {
        self.stateless_steps.get()
    }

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
                    let built = match rollback {
                        None => members.as_slice(),
                        Some(rollback) => rollback.built(members)?,
                    };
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

    pub(super) fn path_prototypes(&self, path: &OccurrencePath) -> Vec<&'a str> {
        path.0
            .iter()
            .filter_map(|step| {
                self.records
                    .prototype(step.occurrence.occurrence_id()?.as_str())
            })
            .collect()
    }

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

    pub(super) fn operation(&self, feature: &str) -> Option<&'a FeatureOperation> {
        self.records
            .features
            .get(feature)
            .map(|feature| &feature.definition.operation)
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Lookups over the design layer that the part 10 rules and resolved states
//! share.
//!
//! Every lookup keeps the first record of an identity; a repeated identity is
//! reported by the scope-and-linkage rules and does not stop the others.

use crate::document::Design;
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, ProductDefinitionId};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<K> = HashSet<K, FastBuildHasher>;

/// Indexes `records` by the first occurrence of each key in sorted order.
pub fn by_id<'a, T>(records: &'a [T], id: impl Fn(&'a T) -> &'a str) -> BTreeMap<&'a str, &'a T> {
    let mut index = BTreeMap::new();
    for record in records {
        index.entry(id(record)).or_insert(record);
    }
    index
}

pub use crate::identity_hash::first_by;

pub(crate) fn first_places<K: Eq + std::hash::Hash + Clone, T>(
    records: &[T],
    id: impl Fn(&T) -> &K,
) -> HashMap<K, usize> {
    first_by(records, |record| id(record).clone(), |at, _| at)
}
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use crate::design::configuration::{
    Arrangement, DesignConfiguration, FeatureStateOverride, Overrides, ParameterLookup,
};
use crate::design::container::Container;
use crate::design::evaluation::Evaluation;
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use crate::design::ids::{FeatureId, ParameterId, ParameterProgramId};
use crate::design::ops::assembly::{named_occurrences, Namer};
use crate::design::ops::sketch::{
    Planar, Sketch, SketchConstraint, SketchEntity, Spatial, SpatialSketch,
};
use crate::design::parameter::DesignParameter;
use crate::design::program::ParameterProgram;
use crate::design::refs::{Evaluated, Member, Position};
use crate::design::scope::DesignScope;
use crate::document::CadIr;
use crate::products::{Occurrence, ProductDefinition, Storage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MemberKey<'a> {
    Feature(&'a str),
    Container(&'a str),
}

impl<'a> MemberKey<'a> {
    pub fn of(member: &'a Member) -> Self {
        match member {
            Member::Feature(id) => Self::Feature(id.as_str()),
            Member::Container(id) => Self::Container(id.as_str()),
        }
    }

    pub const fn id(self) -> &'a str {
        match self {
            Self::Feature(id) | Self::Container(id) => id,
        }
    }
}

impl fmt::Display for MemberKey<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Feature(id) => write!(f, "feature {id}"),
            Self::Container(id) => write!(f, "container {id}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PositionKey<'a> {
    Start(&'a str),
    After(MemberKey<'a>),
}

impl<'a> PositionKey<'a> {
    pub fn of(position: &'a Position) -> Self {
        match position {
            Position::Start(id) => Self::Start(id.as_str()),
            Position::After(member) => Self::After(MemberKey::of(member)),
        }
    }
}

impl<'a> From<&'a Position> for PositionKey<'a> {
    fn from(position: &'a Position) -> Self {
        Self::of(position)
    }
}

impl fmt::Display for PositionKey<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start(id) => write!(f, "the start of container {id}"),
            Self::After(member) => write!(f, "the position after {member}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OfKey<'a> {
    State(PositionKey<'a>),
    Tool(&'a str),
}

impl<'a> OfKey<'a> {
    pub fn of(of: &'a Evaluated) -> Self {
        match of {
            Evaluated::State(position) => Self::State(PositionKey::of(position)),
            Evaluated::Tool(feature) => Self::Tool(feature.as_str()),
        }
    }
}

#[derive(Clone)]
struct SpannedEntry<'a> {
    definitions: Arc<BTreeSet<&'a str>>,
    marked: bool,
}

#[derive(Default)]
struct ScopeEvaluations<'a> {
    start: FastMap<&'a str, Vec<&'a str>>,
    after_feature: FastMap<&'a str, Vec<&'a str>>,
    after_container: FastMap<&'a str, Vec<&'a str>>,
}

pub struct DesignRecords<'a> {
    pub ir: &'a CadIr,
    pub scopes: BTreeMap<&'a str, &'a DesignScope>,
    pub containers: BTreeMap<&'a str, &'a Container>,
    pub features: BTreeMap<&'a str, &'a Feature>,
    pub configurations: BTreeMap<&'a str, &'a DesignConfiguration>,
    pub arrangements: BTreeMap<&'a str, &'a Arrangement>,
    pub evaluations: BTreeMap<&'a str, &'a Evaluation>,
    pub parameters: BTreeMap<&'a str, &'a DesignParameter>,
    pub sketches: BTreeMap<&'a str, &'a Sketch>,
    pub spatial_sketches: BTreeMap<&'a str, &'a SpatialSketch>,
    pub sketch_entities: BTreeMap<&'a str, &'a SketchEntity<Planar>>,
    pub spatial_sketch_entities: BTreeMap<&'a str, &'a SketchEntity<Spatial>>,
    pub definitions: BTreeMap<&'a str, &'a ProductDefinition>,
    pub occurrences: BTreeMap<&'a str, &'a Occurrence>,
    pub parents: BTreeMap<MemberKey<'a>, &'a str>,
    feature_parents: FastMap<&'a str, &'a str>,
    container_parents: FastMap<&'a str, &'a str>,
    pub roots: BTreeMap<&'a str, &'a str>,
    pub scope_configurations: BTreeMap<&'a str, Vec<&'a DesignConfiguration>>,
    occurrence_owners: FastMap<&'a str, &'a str>,
    state_scopes: OnceLock<FastMap<&'a str, &'a str>>,
    container_scopes: OnceLock<FastMap<&'a str, (&'a str, usize)>>,
    several_scopes: OnceLock<FastSet<&'a str>>,
    placed: OnceLock<BTreeSet<&'a str>>,
    all_placed: OnceLock<FastSet<&'a str>>,
    spanned: Mutex<FastMap<&'a str, SpannedEntry<'a>>>,
    empty_spanned: Arc<BTreeSet<&'a str>>,
    #[cfg(test)]
    marked_definition_visits: std::sync::atomic::AtomicUsize,
    moved: OnceLock<BTreeSet<&'a str>>,
    replaced: OnceLock<BTreeSet<&'a str>>,
    transformed_bodies: OnceLock<FastSet<&'a str>>,
    evaluations_by_scope_position: OnceLock<FastMap<&'a str, ScopeEvaluations<'a>>>,
    sketches_by_owner: OnceLock<FastMap<&'a str, Vec<&'a Sketch>>>,
    constraints_by_sketch: OnceLock<FastMap<&'a str, Vec<&'a SketchConstraint<Planar>>>>,
    entities_by_sketch: OnceLock<FastMap<&'a str, Vec<&'a SketchEntity<Planar>>>>,
}

/// The one spelling of the state entering the member of ordered container
/// `container` that `before` precedes (§5.3): `After` the nearest feature of
/// `before`, else `Start(container)`. A container member has no result in
/// its parent.
pub fn entering_at<'a>(container: &'a str, before: &'a [Member]) -> PositionKey<'a> {
    Member::last_feature(before).map_or(PositionKey::Start(container), |member| {
        PositionKey::After(MemberKey::of(member))
    })
}

impl<'a> ParameterLookup<'a> for DesignRecords<'a> {
    fn parameter(&self, id: &ParameterId) -> Option<&'a DesignParameter> {
        self.parameters.get(id.as_str()).copied()
    }

    fn program(&self, id: &ParameterProgramId) -> Option<&'a ParameterProgram> {
        (&self.ir.design).program(id)
    }
}

impl<'a> DesignRecords<'a> {
    pub fn new(ir: &'a CadIr) -> Self {
        let design = &ir.design;
        let mut parents = BTreeMap::new();
        let mut feature_parents = FastMap::default();
        let mut container_parents = FastMap::default();
        for container in &design.containers {
            let parent_id = container.id().as_str();
            for member in container.members() {
                let key = MemberKey::of(member);
                parents.entry(key).or_insert(parent_id);
                match key {
                    MemberKey::Feature(id) => {
                        feature_parents.entry(id).or_insert(parent_id);
                    }
                    MemberKey::Container(id) => {
                        container_parents.entry(id).or_insert(parent_id);
                    }
                }
            }
        }
        let mut roots = BTreeMap::new();
        for scope in &design.scopes {
            for root in &scope.roots {
                roots
                    .entry(root.as_str())
                    .or_insert(scope.definition.as_str());
            }
        }
        let mut scope_configurations: BTreeMap<&str, Vec<&DesignConfiguration>> = BTreeMap::new();
        for configuration in &design.configurations {
            scope_configurations
                .entry(configuration.scope.as_str())
                .or_default()
                .push(configuration);
        }
        let listed: FastMap<_, _> =
            crate::products::first_listing(&ir.model.product_definitions, |definition| {
                &definition.occurrences
            });
        let occurrence_owners = listed
            .into_iter()
            .map(|(occurrence, definition)| (occurrence.as_str(), definition.id.as_str()))
            .collect();
        Self {
            ir,
            scopes: by_id(&design.scopes, |scope| scope.definition.as_str()),
            containers: by_id(&design.containers, |container| container.id().as_str()),
            features: by_id(&design.features, |feature| feature.id.as_str()),
            configurations: by_id(&design.configurations, |configuration| {
                configuration.id.as_str()
            }),
            arrangements: by_id(&design.arrangements, |arrangement| arrangement.id.as_str()),
            evaluations: by_id(&design.evaluations, |evaluation| evaluation.id.as_str()),
            parameters: by_id(&design.parameters, |parameter| parameter.id.as_str()),
            sketches: by_id(&design.sketches, |sketch| sketch.id.as_str()),
            spatial_sketches: by_id(&design.spatial_sketches, |sketch| sketch.id.as_str()),
            sketch_entities: by_id(&design.sketch_entities, |entity| entity.id.as_str()),
            spatial_sketch_entities: by_id(&design.spatial_sketch_entities, |entity| {
                entity.id.as_str()
            }),
            definitions: by_id(&ir.model.product_definitions, |definition| {
                definition.id.as_str()
            }),
            occurrences: by_id(&ir.model.occurrences, |occurrence| occurrence.id.as_str()),
            parents,
            feature_parents,
            container_parents,
            roots,
            scope_configurations,
            occurrence_owners,
            state_scopes: OnceLock::new(),
            container_scopes: OnceLock::new(),
            several_scopes: OnceLock::new(),
            placed: OnceLock::new(),
            all_placed: OnceLock::new(),
            spanned: Mutex::new(FastMap::default()),
            empty_spanned: Arc::new(BTreeSet::new()),
            #[cfg(test)]
            marked_definition_visits: std::sync::atomic::AtomicUsize::new(0),
            moved: OnceLock::new(),
            replaced: OnceLock::new(),
            transformed_bodies: OnceLock::new(),
            evaluations_by_scope_position: OnceLock::new(),
            sketches_by_owner: OnceLock::new(),
            constraints_by_sketch: OnceLock::new(),
            entities_by_sketch: OnceLock::new(),
        }
    }

    pub fn occurrence_owner(&self, occurrence: &str) -> Option<&'a str> {
        self.occurrence_owners.get(occurrence).copied()
    }

    /// The features that name each occurrence, in feature order, each with
    /// how it names it and whether it is a `Place` (§6.7).
    pub fn occurrence_namers(&self) -> BTreeMap<&'a str, Vec<(&'a str, Namer, bool)>> {
        let mut named: BTreeMap<&str, Vec<(&str, Namer, bool)>> = BTreeMap::new();
        for feature in &self.ir.design.features {
            let id = feature.id.as_str();
            let operation = &feature.definition.operation;
            let place = matches!(operation, FeatureOperation::Place(_));
            let Some((namer, occurrences)) = named_occurrences(operation) else {
                continue;
            };
            for occurrence in occurrences {
                named
                    .entry(occurrence.as_str())
                    .or_default()
                    .push((id, namer, place));
            }
        }
        named
    }

    pub fn member_exists(&self, member: MemberKey<'_>) -> bool {
        match member {
            MemberKey::Feature(id) => self.features.contains_key(id),
            MemberKey::Container(id) => self.containers.contains_key(id),
        }
    }

    pub fn members_unstated(&self) -> bool {
        self.scopes.values().any(|scope| scope.unstated.is_some())
            || self
                .containers
                .values()
                .any(|container| matches!(container, Container::Unstated { .. }))
    }

    fn container_scopes(&self) -> &FastMap<&'a str, (&'a str, usize)> {
        self.container_scopes.get_or_init(|| {
            let mut scopes: FastMap<&'a str, (&'a str, usize)> = FastMap::default();
            for (&root, &scope) in &self.roots {
                scopes.insert(root, (scope, 0));
            }
            let candidates: Vec<&'a str> = self
                .parents
                .keys()
                .filter_map(|key| match key {
                    MemberKey::Container(id) => Some(*id),
                    MemberKey::Feature(_) => None,
                })
                .collect();
            let max_steps = self.containers.len();
            for start in candidates {
                if scopes.contains_key(start) {
                    continue;
                }
                let mut container = start;
                for step in 0..=max_steps {
                    if let Some(&scope) = self.roots.get(container) {
                        scopes.insert(start, (scope, step));
                        break;
                    }
                    if let Some(&(scope, rem)) = scopes.get(container) {
                        if step + rem <= max_steps {
                            scopes.insert(start, (scope, step + rem));
                        }
                        break;
                    }
                    let Some(&parent) = self.parents.get(&MemberKey::Container(container)) else {
                        break;
                    };
                    container = parent;
                }
            }
            scopes
        })
    }

    pub fn parent_of(&self, member: MemberKey<'_>) -> Option<&'a str> {
        match member {
            MemberKey::Feature(id) => self.feature_parents.get(id).copied(),
            MemberKey::Container(id) => self.container_parents.get(id).copied(),
        }
    }

    pub fn scope_of(&self, member: MemberKey<'_>) -> Option<&'a str> {
        let container = match member {
            MemberKey::Container(id) => id,
            MemberKey::Feature(id) => self.feature_parents.get(id).copied()?,
        };
        self.container_scopes()
            .get(container)
            .map(|&(scope, _)| scope)
    }

    /// The definition a feature belongs to: its `component` where stated,
    /// else its scope's definition (§5.8).
    pub fn owner_definition(&self, feature: &str) -> Option<&'a crate::ids::ProductDefinitionId> {
        let (&feature, record) = self.features.get_key_value(feature)?;
        record.component.as_ref().or_else(|| {
            let scope = self.scope_of(MemberKey::Feature(feature))?;
            self.scopes.get(scope).map(|scope| &scope.definition)
        })
    }

    pub fn container_of(&self, position: PositionKey<'_>) -> Option<&'a Container> {
        let id = match position {
            PositionKey::Start(id) => id,
            PositionKey::After(MemberKey::Feature(id)) => self.feature_parents.get(id).copied()?,
            PositionKey::After(MemberKey::Container(id)) => {
                self.container_parents.get(id).copied()?
            }
        };
        self.containers.get(id).copied()
    }

    /// The container named by `After(Container(id))`, if present.
    pub fn container_after(&self, position: PositionKey<'_>) -> Option<&'a Container> {
        let PositionKey::After(MemberKey::Container(id)) = position else {
            return None;
        };
        self.containers.get(id).copied()
    }

    /// Whether `position` is `After(Container(c))` for a container `c` that
    /// states no rollback and may be ordered, the one spelling of the state
    /// at it (§5.3).
    pub fn at_unstated_rollback(&self, position: PositionKey<'_>) -> bool {
        matches!(
            self.container_after(position),
            Some(Container::Ordered { rollback: None, .. } | Container::Unstated { .. })
        )
    }

    /// The rollback position of an ordered container in its one spelling
    /// (§5.3): through the nearest feature member before it, else `Start` of
    /// the container; `After(Container(c))` where the rollback is unstated.
    /// `None` for an unordered container, or where `Before` names no member
    /// of it.
    pub fn rollback_position(container: &'a Container) -> Option<PositionKey<'a>> {
        let Container::Ordered { id, rollback, .. } = container else {
            return None;
        };
        match rollback {
            None => Some(PositionKey::After(MemberKey::Container(id.as_str()))),
            Some(_) => Some(entering_at(id.as_str(), container.built()?)),
        }
    }

    /// The configuration and its ancestors through `parent`, nearest first,
    /// up to a cycle or a parent the design does not hold; none for the base of
    /// `scope`. `None` where the chain is not known (§5.1, §5.11): one of the
    /// configurations is marked, or the base is read of a marked scope, whose
    /// active configuration may not be stated.
    pub fn configuration_chain(
        &self,
        scope: Option<&str>,
        configuration: Option<&str>,
    ) -> Option<Vec<&'a DesignConfiguration>> {
        let marked = scope
            .and_then(|scope| self.scopes.get(scope))
            .is_some_and(|scope| scope.unstated.is_some());
        if configuration.is_none() && marked {
            return None;
        }
        let Some(first) = configuration.and_then(|id| self.configurations.get(id)) else {
            return Some(Vec::new());
        };
        let chain = first.chain(|id| self.configurations.get(id.as_str()).copied());
        chain.marked().is_none().then_some(chain.levels)
    }

    pub fn prototype(&self, occurrence: &str) -> Option<&'a str> {
        self.occurrences
            .get(occurrence)
            .map(|occurrence| occurrence.prototype.as_str())
    }

    pub fn has_configurations(&self, scope: &str) -> bool {
        self.scope_configurations.contains_key(scope)
    }

    /// The overrides of `feature` that apply in `configuration` under
    /// `arrangement`, nearest first: the arrangement's, then those of the
    /// configuration and its parents (§5.1, §5.10, §5.11). `None` where they
    /// are not known.
    pub fn feature_overrides<'f>(
        &'f self,
        feature: &'f FeatureId,
        configuration: Option<&str>,
        arrangement: Option<&'f Arrangement>,
    ) -> Option<Vec<&'f FeatureStateOverride>> {
        if arrangement.is_some_and(|arrangement| arrangement.unstated.is_some()) {
            return None;
        }
        let scope = self.scope_of(MemberKey::Feature(feature.as_str()));
        let chain = self.configuration_chain(scope, configuration)?;
        let levels = arrangement
            .map(|arrangement| &arrangement.overrides)
            .into_iter()
            .chain(chain.iter().map(|configuration| &configuration.overrides));
        Some(Overrides::feature_states(levels, feature).collect())
    }

    pub fn definition_in<'f>(
        &'f self,
        feature: &'f Feature,
        configuration: Option<&str>,
        arrangement: Option<&'f Arrangement>,
    ) -> Option<&'f FeatureDefinition> {
        let states = self.feature_overrides(&feature.id, configuration, arrangement)?;
        Some(feature.definition_under(states))
    }

    fn holds_several_definitions(&self, scope: &str) -> bool {
        self.several_scopes
            .get_or_init(|| {
                let mut scopes = FastSet::default();
                for (&id, feature) in &self.features {
                    let Some(component) = feature.component.as_ref() else {
                        continue;
                    };
                    if let Some(scope) = self.scope_of(MemberKey::Feature(id)) {
                        if component.as_str() != scope {
                            scopes.insert(scope);
                        }
                    }
                }
                scopes
            })
            .contains(scope)
    }

    fn placed_prototypes(&self) -> &BTreeSet<&'a str> {
        self.placed.get_or_init(|| {
            self.occurrences
                .values()
                .map(|occurrence| occurrence.prototype.as_str())
                .collect()
        })
    }

    pub fn state_scope(&self, owner: &str) -> Option<&'a str> {
        let scopes = self.state_scopes.get_or_init(|| {
            let mut scopes = FastMap::default();
            for &scope in self.scopes.keys() {
                for &definition in self.spanned_definitions(scope).iter() {
                    scopes.entry(definition).or_insert(scope);
                }
            }
            scopes
        });
        scopes.get(owner).copied()
    }

    /// The scope's definition and the definitions it spans (§5.1).
    pub fn spanned_definitions(&self, scope: &str) -> Arc<BTreeSet<&'a str>> {
        self.spanned_entry(scope).definitions
    }

    fn spanned_entry(&self, scope: &str) -> SpannedEntry<'a> {
        if let Some(cached) = self
            .spanned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(scope)
        {
            return cached.clone();
        }
        let Some((&scope, root)) = self.definitions.get_key_value(scope) else {
            return SpannedEntry {
                definitions: Arc::clone(&self.empty_spanned),
                marked: false,
            };
        };
        let is_marked = |definition: &ProductDefinition| {
            #[cfg(test)]
            self.marked_definition_visits
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            definition.unstated.is_some()
        };
        let mut spanned = BTreeSet::from([scope]);
        let mut marked = is_marked(root);
        let several = self.holds_several_definitions(scope);
        let mut pending = vec![scope];
        if matches!(root.storage, Storage::File { .. }) {
            let key = root.component_key();
            let placed = self.placed_prototypes();
            for (&id, definition) in &self.definitions {
                let same_file = match crate::ids::component::key(id) {
                    Some(file_key) => Some(file_key) == key,
                    None => root.is_root(),
                };
                if same_file
                    && matches!(definition.storage, Storage::Embedded)
                    && !self.scopes.contains_key(id)
                    && !placed.contains(id)
                    && spanned.insert(id)
                {
                    if !marked && is_marked(definition) {
                        marked = true;
                    }
                    pending.push(id);
                }
            }
        }
        while let Some(definition) = pending.pop() {
            let owned = self
                .definitions
                .get(definition)
                .map_or(&[][..], |definition| &definition.occurrences[..]);
            for occurrence in owned {
                let Some((&prototype, placed)) = self
                    .prototype(occurrence.as_str())
                    .and_then(|prototype| self.definitions.get_key_value(prototype))
                else {
                    continue;
                };
                if (matches!(placed.storage, Storage::Embedded)
                    || (several && matches!(placed.storage, Storage::File { .. })))
                    && !self.scopes.contains_key(prototype)
                    && spanned.insert(prototype)
                {
                    if !marked && is_marked(placed) {
                        marked = true;
                    }
                    pending.push(prototype);
                }
            }
        }
        let entry = SpannedEntry {
            definitions: Arc::new(spanned),
            marked,
        };
        let mut guard = self.spanned.lock().unwrap_or_else(PoisonError::into_inner);
        guard.entry(scope).or_insert(entry).clone()
    }

    #[cfg(test)]
    pub(crate) fn marked_definition_visits(&self) -> usize {
        self.marked_definition_visits
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether the document lets the scope span `definition` (§5.1): it spans
    /// it, or spans a marked definition, which may place it.
    pub fn may_span(&self, scope: &str, definition: &str) -> bool {
        let spanned = self.spanned_entry(scope);
        spanned.definitions.contains(definition) || spanned.marked
    }

    /// The bodies of the definitions `scope` spans that neither a current
    /// state nor the unproduced set of `scope` lists. §5.1 stops the span at
    /// a definition stored as a file.
    pub fn unplaced_bodies(&self, scope: &DesignScope) -> BTreeSet<&'a BodyId> {
        let placed = scope
            .current
            .iter()
            .flat_map(|state| &state.bodies)
            .chain(&scope.unproduced)
            .collect::<BTreeSet<_>>();
        self.spanned_bodies(scope, |definition| {
            definition.id == scope.definition || matches!(definition.storage, Storage::Embedded)
        })
        .filter(|body| !placed.contains(body))
        .collect()
    }

    /// The bodies that the definitions `scope` spans list, of those that
    /// `selects` accepts.
    fn spanned_bodies(
        &self,
        scope: &DesignScope,
        selects: impl Fn(&ProductDefinition) -> bool,
    ) -> impl Iterator<Item = &'a BodyId> {
        let spanned = self.spanned_definitions(scope.definition.as_str());
        let definitions = (spanned.iter())
            .filter_map(|definition| self.definitions.get(definition).copied())
            .filter(|definition| selects(definition))
            .collect::<Vec<_>>();
        (definitions.into_iter()).flat_map(ProductDefinition::listed_bodies)
    }

    /// Whether any definition that `scope` spans is marked `unstated` (§5.1).
    pub fn spans_marked(&self, scope: &str) -> bool {
        self.spanned_entry(scope).marked
    }

    pub fn moved_occurrences(&self) -> &BTreeSet<&'a str> {
        self.moved.get_or_init(|| {
            self.ir
                .design
                .evaluations
                .iter()
                .flat_map(|evaluation| evaluation.content.iter())
                .flat_map(|content| content.delta.members.keys())
                .map(crate::ids::OccurrenceId::as_str)
                .collect()
        })
    }

    pub fn prototype_is_replaced(&self, occurrence: &str) -> bool {
        self.replaced
            .get_or_init(|| {
                self.ir
                    .design
                    .configurations
                    .iter()
                    .flat_map(|configuration| &configuration.overrides.occurrences)
                    .filter(|(_, value)| value.prototype.is_some())
                    .map(|(occurrence, _)| occurrence.as_str())
                    .collect()
            })
            .contains(occurrence)
    }

    pub fn is_placed(&self, definition: &str) -> bool {
        self.all_placed
            .get_or_init(|| {
                self.ir
                    .model
                    .occurrences
                    .iter()
                    .map(|occurrence| occurrence.prototype.as_str())
                    .collect()
            })
            .contains(definition)
    }

    pub fn has_transformed_body(&self, body: &str) -> bool {
        self.transformed_bodies
            .get_or_init(|| {
                self.ir
                    .geometry
                    .bodies
                    .iter()
                    .filter(|record| record.transform.is_some())
                    .map(|record| record.id.as_str())
                    .collect()
            })
            .contains(body)
    }

    pub fn state_evaluations(&self, scope: &str, position: PositionKey<'_>) -> &[&'a str] {
        let Some(by_pos) = self
            .evaluations_by_scope_position
            .get_or_init(|| {
                let mut map: FastMap<&'a str, ScopeEvaluations<'a>> = FastMap::default();
                for evaluation in &self.ir.design.evaluations {
                    if evaluation.content.is_some() {
                        if let Evaluated::State(of) = &evaluation.of {
                            let entry = map.entry(evaluation.scope.as_str()).or_default();
                            match PositionKey::of(of) {
                                PositionKey::Start(id) => entry.start.entry(id).or_default(),
                                PositionKey::After(MemberKey::Feature(id)) => {
                                    entry.after_feature.entry(id).or_default()
                                }
                                PositionKey::After(MemberKey::Container(id)) => {
                                    entry.after_container.entry(id).or_default()
                                }
                            }
                            .push(evaluation.id.as_str());
                        }
                    }
                }
                map
            })
            .get(scope)
        else {
            return &[];
        };
        let list = match position {
            PositionKey::Start(id) => by_pos.start.get(id),
            PositionKey::After(MemberKey::Feature(id)) => by_pos.after_feature.get(id),
            PositionKey::After(MemberKey::Container(id)) => by_pos.after_container.get(id),
        };
        list.map_or(&[], Vec::as_slice)
    }

    pub fn owned_sketches(&self, owner: &str) -> &[&'a Sketch] {
        grouped(
            &self.sketches_by_owner,
            &self.ir.design.sketches,
            |sketch| sketch.owner.as_str(),
            owner,
        )
    }

    pub fn sketch_constraints(&self, sketch: &str) -> &[&'a SketchConstraint<Planar>] {
        grouped(
            &self.constraints_by_sketch,
            &self.ir.design.sketch_constraints,
            |constraint| constraint.sketch.as_str(),
            sketch,
        )
    }

    pub fn sketch_entities_of(&self, sketch: &str) -> &[&'a SketchEntity<Planar>] {
        grouped(
            &self.entities_by_sketch,
            &self.ir.design.sketch_entities,
            |entity| entity.sketch.as_str(),
            sketch,
        )
    }
}

fn grouped<'c, 'a, T>(
    cell: &'c OnceLock<FastMap<&'a str, Vec<&'a T>>>,
    records: &'a [T],
    key: fn(&'a T) -> &'a str,
    wanted: &str,
) -> &'c [&'a T] {
    cell.get_or_init(|| {
        let mut map: FastMap<&'a str, Vec<&'a T>> = FastMap::default();
        for record in records {
            map.entry(key(record)).or_default().push(record);
        }
        map
    })
    .get(wanted)
    .map_or(&[][..], Vec::as_slice)
}

impl CadIr {
    /// The definition `scope` and the definitions its design scope spans
    /// (§5.1): embedded definitions reached through occurrences and, for a
    /// file-stored scope, the unplaced embedded definitions of its file. A
    /// definition with a scope of its own is not spanned.
    #[must_use]
    pub fn spanned_definitions(&self, scope: &ProductDefinitionId) -> BTreeSet<&str> {
        let spanned = DesignRecords::new(self).spanned_definitions(scope.as_str());
        Arc::try_unwrap(spanned).unwrap_or_else(|arc| (*arc).clone())
    }

    /// The bodies that the model holds of the definitions `scope` spans and
    /// that no current state of `scope` lists (§5.5).
    #[must_use]
    pub fn unproduced_bodies(&self, scope: &DesignScope) -> BTreeSet<BodyId> {
        let current = scope
            .current
            .iter()
            .flat_map(|state| &state.bodies)
            .collect::<BTreeSet<_>>();
        let held = self
            .geometry
            .bodies
            .iter()
            .map(|body| &body.id)
            .collect::<BTreeSet<_>>();
        DesignRecords::new(self)
            .spanned_bodies(scope, |_| true)
            .filter(|body| held.contains(body) && !current.contains(body))
            .cloned()
            .collect()
    }

    /// The bodies of the definitions that each design scope spans, and that
    /// neither a current state nor the unproduced set of the scope lists, in
    /// the order of the scopes (§5.5).
    #[must_use]
    pub fn unplaced_bodies_of_scopes(&self) -> Vec<BTreeSet<&BodyId>> {
        let records = DesignRecords::new(self);
        let scopes = self.design.scopes.iter();
        scopes.map(|scope| records.unplaced_bodies(scope)).collect()
    }

    /// The span of every design scope, keyed by the scope's definition, from
    /// one index of the document; each value is what `spanned_definitions`
    /// returns for that scope.
    #[must_use]
    pub fn spanned_definitions_of_scopes(&self) -> BTreeMap<String, BTreeSet<String>> {
        let records = DesignRecords::new(self);
        self.design
            .scopes
            .iter()
            .map(|scope| {
                let definition = scope.definition.as_str();
                let span = records
                    .spanned_definitions(definition)
                    .iter()
                    .map(|spanned| (*spanned).to_owned())
                    .collect();
                (definition.to_owned(), span)
            })
            .collect()
    }
}

impl Design {
    /// Each `(holder_id, feature_id, definition)` overridden by a configuration
    /// or an arrangement of this design.
    pub fn overridden_feature_definitions(
        &self,
    ) -> impl Iterator<Item = (&str, &crate::design::ids::FeatureId, &FeatureDefinition)> {
        self.configurations
            .iter()
            .map(|configuration| (configuration.id.as_str(), &configuration.overrides))
            .chain(
                self.arrangements
                    .iter()
                    .map(|arrangement| (arrangement.id.as_str(), &arrangement.overrides)),
            )
            .flat_map(|(holder, overrides)| {
                overrides
                    .features
                    .iter()
                    .filter_map(move |(feature, state)| {
                        Some((holder, feature, state.definition.as_ref()?))
                    })
            })
    }

    #[doc(hidden)]
    pub fn feature_definitions(&self) -> impl Iterator<Item = (&str, &str, &FeatureDefinition)> {
        self.features
            .iter()
            .map(|feature| {
                let id = feature.id.as_str();
                (id, id, &feature.definition)
            })
            .chain(
                self.overridden_feature_definitions()
                    .map(|(holder, feature, definition)| (holder, feature.as_str(), definition)),
            )
    }
}

#[cfg(test)]
mod tests;

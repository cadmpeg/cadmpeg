// SPDX-License-Identifier: Apache-2.0
//! The resolvers of an entity's or an instance's effective display: its
//! colour, its visibility, and its placement in document coordinates (§4,
//! Shapes; D19, D20, D25).
//!
//! Each occurrence of a path resolves, outermost first, through the
//! configuration that applies to it: the one its parent occurrence selects
//! for the prototype that owns it, else its scope's active configuration.
//! Its prototype is the one that configuration puts in place, else its base
//! prototype, and the occurrences below it resolve in that prototype.
//! Its suppression, visibility, and placement are its base values resolved
//! through that configuration, then through the arrangements in force in it,
//! then through the nested overrides of the occurrences above it, applied
//! innermost occurrence first so that the outer occurrence's value holds.
//! Its placement is then its scope's current pose for it, where that
//! configuration is the active one (§5.5, §5.11).

use std::borrow::Cow;
use std::cell::{Cell, OnceCell};
use std::collections::{HashMap, HashSet};

use super::configured::{
    configured_statements, nested_statements, occurrence_overrides, prototype_in_force,
    Levels as ConfiguredLevels,
};
use super::{EditError, Standing, Unsettled};
use crate::appearance::{AppearanceBinding, AppearanceTarget};
use crate::brep::Topology;
use crate::design::configuration::AppearancePrecedence;
use crate::design::configuration::{
    Arrangement, ArrangementRef, DesignConfiguration, OccurrenceOverride, ParameterLookup, Stated,
};
use crate::design::evaluation::Evaluation;
use crate::design::ids::{ConfigurationId, ParameterId};
use crate::design::nested_override::NestedOverride;
use crate::design::parameter::{DesignParameter, ParameterValue};
use crate::design::refs::{ConfigurationRef, Evaluated, StateRef};
use crate::design::scope::{DesignScope, OccurrenceDesign};
use crate::design::selection::{OccurrencePath, StepRef};
use crate::display::{item_record, own_display, target_record, DisplayIndex};
use crate::document::Design;
use crate::identity_hash::FastBuildHasher;
use crate::ids::TessellationId;
use crate::ids::{AppearanceId, BodyId, Identity, OccurrenceId, ProductDefinitionId, VertexId};
use crate::presentation::{hidden_layers, PresentationItem, PresentationLayer};
use crate::products::{InstanceState, Occurrence, ProductDefinition};
use crate::queries::resolve::{marked_arrangement, ParameterOverrides};
use crate::references::InstanceTarget;
use crate::tessellation::Tessellation;
use crate::topology::owners::EntityOwners;
use crate::topology::Color;
use crate::transform::Transform;
use crate::CadIr;

mod current;
#[cfg(test)]
mod tests;

pub use current::{
    CurrentDefinition, CurrentInstance, CurrentOccurrence, CurrentProducts, OccurrenceState,
    Placement, ShownInstance, Shows,
};
pub(crate) use current::{Held, Holders};

#[derive(Clone, Copy)]
struct ColorStatement {
    target: usize,
    distance: usize,
    priority: u8,
    color: Option<Color>,
    outer: bool,
}

impl From<&OccurrenceOverride> for InstanceState {
    fn from(entry: &OccurrenceOverride) -> Self {
        Self {
            transform: entry.transform,
            suppressed: entry.suppressed,
            visible: entry.visible,
        }
    }
}

struct Level<'a> {
    occurrence: &'a OccurrenceId,
    record: &'a Occurrence,
    scope: Option<&'a DesignScope>,
    /// The index in the path of the last occurrence that the definition of
    /// `scope` owns: a path from that definition starts there.
    start: Option<usize>,
    /// Whether the occurrence states overrides of occurrences below it.
    nests: bool,
    configuration: Option<&'a ConfigurationId>,
    prototype: &'a ProductDefinitionId,
    arrangements: Vec<&'a Arrangement>,
    chain: Vec<&'a DesignConfiguration>,
    /// As in [`Below`].
    unsettled: Option<Unsettled<'a>>,
}

/// What applies to the occurrences that an instance shows below it: their
/// scope, the configuration of it, and what that configuration puts in force.
struct Below<'a> {
    scope: Option<&'a DesignScope>,
    configuration: Option<&'a ConfigurationId>,
    arrangements: Vec<&'a Arrangement>,
    chain: Vec<&'a DesignConfiguration>,
    /// The first record that leaves the values of the occurrences open. What
    /// then resolves is stated at [`super::Standing::Open`].
    unsettled: Option<Unsettled<'a>>,
}

impl<'a> Level<'a> {
    /// The occurrence `record` of `owner` below the last of `levels`, where
    /// `below` applies. Its prototype is the one of its override in the
    /// configuration, else in its parent's, else its base prototype (§5.11).
    /// An arrangement's override states no prototype (part 10).
    fn new(
        levels: &[Self],
        owner: Option<&ProductDefinition>,
        record: &'a Occurrence,
        below: &Below<'a>,
    ) -> Self {
        let owns = below
            .scope
            .zip(owner)
            .is_some_and(|(scope, owner)| scope.definition == owner.id);
        let above = levels.last().filter(|above| {
            let definition = |scope: Option<&'a DesignScope>| scope.map(|scope| &scope.definition);
            definition(above.scope) == definition(below.scope)
        });
        let overrides = occurrence_overrides(&below.arrangements, &below.chain);
        Self {
            occurrence: &record.id,
            record,
            scope: below.scope,
            start: if owns {
                Some(levels.len())
            } else {
                above.and_then(|above| above.start)
            },
            nests: nested_statements(overrides, record).next().is_some(),
            configuration: below.configuration,
            prototype: prototype_in_force(&configured_statements(&below.chain, record), record),
            arrangements: below.arrangements.clone(),
            chain: below.chain.clone(),
            unsettled: below.unsettled,
        }
    }

    /// What the occurrence states below itself, in the order of
    /// [`nested_statements`].
    fn nested(&self) -> impl Iterator<Item = &'a NestedOverride> + '_ {
        let overrides = self
            .nests
            .then(|| occurrence_overrides(&self.arrangements, &self.chain));
        overrides
            .into_iter()
            .flat_map(|overrides| nested_statements(overrides, self.record))
    }

    /// The first value that the levels in force state for the occurrence,
    /// else the one of its scope.
    fn design_state(
        &self,
        stated: impl Fn(&OccurrenceOverride) -> Option<bool>,
        own: impl Fn(&OccurrenceDesign) -> Option<bool>,
    ) -> Option<bool> {
        occurrence_overrides(&self.arrangements, &self.chain)
            .filter_map(|level| level.occurrences.get(self.occurrence))
            .find_map(stated)
            .or_else(|| own(self.scope?.occurrences.get(self.occurrence)?))
    }
}

type Levels<'a> = (Vec<Level<'a>>, Vec<&'a OccurrenceId>);

/// The records an occurrence path resolves through: the design, and the
/// occurrences and product definitions of the document (§4, §5.1, §5.11).
pub(crate) struct PathResolver<'a> {
    design: &'a Design,
    occurrences: &'a [Occurrence],
    definitions: &'a [ProductDefinition],
    passed_over: Cell<bool>,
    /// A scope and what applies in it in place of the configuration that
    /// would: another one, or the base.
    requested: Option<(&'a ProductDefinitionId, Option<&'a ConfigurationId>)>,
    outer: Option<&'a DesignScope>,
    /// A path that only marked arrangements leave open resolves, without what
    /// each of them states. One that a marked arrangement replaces is not in
    /// force and states nothing either.
    past_marked: bool,
    index: Option<Index<'a>>,
}

/// The records of a document by identity, for a walk over all of them.
struct Index<'a> {
    occurrences: HashMap<&'a OccurrenceId, &'a Occurrence>,
    owners: HashMap<&'a OccurrenceId, &'a ProductDefinition>,
    scopes: HashMap<&'a ProductDefinitionId, &'a DesignScope>,
    poses: HashMap<&'a ProductDefinitionId, Poses<'a>>,
}

/// The current poses of a scope, by the occurrences of their paths, and the
/// paths that lead to one.
#[derive(Default)]
struct Poses<'a> {
    stated: HashMap<Vec<&'a OccurrenceId>, Transform>,
    leading: HashSet<Vec<&'a OccurrenceId>>,
}

impl<'a> Index<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let occurrences =
            crate::queries::design::first_by(&ir.model.occurrences, |r| &r.id, |_, r| r);
        let owners = crate::products::first_listing(&ir.model.product_definitions, |definition| {
            &definition.occurrences
        });
        let mut scopes = HashMap::with_capacity(ir.design.scopes.len());
        let mut poses = HashMap::<_, Poses<'_>>::new();
        for scope in &ir.design.scopes {
            scopes.entry(&scope.definition).or_insert(scope);
            let held = poses.entry(&scope.definition).or_default();
            for (path, pose) in scope.current.iter().flat_map(|current| &current.poses) {
                let Some(ids) = path.occurrence_ids() else {
                    continue;
                };
                for end in 1..ids.len() {
                    held.leading.insert(ids[..end].to_vec());
                }
                held.stated.entry(ids).or_insert(*pose);
            }
        }
        Self {
            occurrences,
            owners,
            scopes,
            poses,
        }
    }
}

impl<'a> PathResolver<'a> {
    /// A resolver that finds each record without a search of its arena.
    fn indexed(ir: &'a CadIr) -> Self {
        Self {
            index: Some(Index::new(ir)),
            ..Self::of(ir)
        }
    }

    fn record(&self, id: &OccurrenceId) -> Option<&'a Occurrence> {
        match &self.index {
            Some(index) => index.occurrences.get(id).copied(),
            None => self.occurrences.iter().find(|record| &record.id == id),
        }
    }

    fn owner(&self, id: &OccurrenceId) -> Option<&'a ProductDefinition> {
        match &self.index {
            Some(index) => index.owners.get(id).copied(),
            None => crate::products::owner(self.definitions, id),
        }
    }

    fn scope(&self, definition: &ProductDefinitionId) -> Option<&'a DesignScope> {
        match &self.index {
            Some(index) => index.scopes.get(definition).copied(),
            None => self.design.design_scope(definition),
        }
    }

    pub(crate) fn of(ir: &'a CadIr) -> Self {
        Self {
            design: &ir.design,
            occurrences: &ir.model.occurrences,
            definitions: &ir.model.product_definitions,
            passed_over: Cell::new(false),
            requested: None,
            outer: None,
            past_marked: false,
            index: None,
        }
    }

    /// A resolver that reads each path without its marked arrangements.
    pub(crate) fn past_marked(ir: &'a CadIr) -> Self {
        Self {
            past_marked: true,
            ..Self::of(ir)
        }
    }

    /// A resolver that applies `configuration`, or the base, in `scope`.
    pub(super) fn requesting(
        ir: &'a CadIr,
        scope: &'a ProductDefinitionId,
        configuration: Option<&'a ConfigurationId>,
    ) -> Self {
        Self {
            requested: Some((scope, configuration)),
            outer: ir.design.design_scope(scope),
            ..Self::of(ir)
        }
    }

    /// Whether `path` leads to an instance of the product: each step is an
    /// occurrence that the document holds and that a part which takes the
    /// place of another holds too. An error leaves the path as it is stated.
    pub(super) fn leads(&self, path: &OccurrencePath) -> bool {
        !matches!(self.levels(path), Ok(None))
    }
}

/// One occurrence of a path, resolved through the configuration of its
/// scope that applies to it (§4, §5.11).
#[derive(Debug, Clone, PartialEq, cadmpeg_derive::New)]
pub struct ResolvedOccurrence {
    /// The prototype in force.
    pub prototype: ProductDefinitionId,
    /// The occurrence's placement in its parent's coordinates.
    pub transform: Option<Transform>,
    /// The occurrence's own visibility; `None` where nothing states it.
    pub visible: Option<bool>,
    /// The occurrence's own suppression; `None` where nothing states it.
    pub suppressed: Option<bool>,
}

/// What the instance at a path shows (§8, part 9): the prototype in force
/// at its last occurrence, the scope that states that prototype's design,
/// and the configuration of that scope that the instance selects.
#[derive(Debug)]
pub(crate) struct Selected<'a> {
    pub(crate) prototype: &'a ProductDefinitionId,
    pub(crate) scope: &'a DesignScope,
    pub(crate) configuration: Option<ConfigurationId>,
}

fn occurrence_ids(path: &OccurrencePath) -> Option<Vec<&OccurrenceId>> {
    path.occurrence_ids()
}

fn names(path: &OccurrencePath, ids: &[&OccurrenceId]) -> bool {
    path.names(ids.iter().copied())
}

fn in_display_index(target: &InstanceTarget<AppearanceTarget>) -> Option<&Identity> {
    if target.current().is_none()
        || matches!(
            target.entity,
            AppearanceTarget::Edge(_) | AppearanceTarget::Vertex(_)
        )
    {
        return None;
    }
    target_record(&target.entity)
}

impl CadIr {
    /// Resolves each occurrence of `path`, outermost first, as
    /// [`CadIr::effective_transform`] does. `configuration` applies in
    /// place of the configuration its scope would otherwise apply, to each
    /// occurrence whose scope holds it. `None` where a step is `Native`,
    /// names an occurrence the document does not hold, or names one that is
    /// not in the part which a configuration puts in place above it.
    ///
    /// # Errors
    ///
    /// As [`CadIr::effective_transform`].
    pub fn resolved_occurrences(
        &self,
        path: &OccurrencePath,
        configuration: Option<&ConfigurationId>,
    ) -> Result<Option<Vec<ResolvedOccurrence>>, EditError> {
        let requested = configuration.and_then(|id| {
            let mut held = self.design.configurations.iter();
            held.find(|configuration| &configuration.id == id)
        });
        let resolver = PathResolver {
            requested: requested.map(|held| (&held.scope, Some(&held.id))),
            ..PathResolver::of(self)
        };
        let Some((levels, ids)) = resolver.levels(path)? else {
            return Ok(None);
        };
        let mut resolved = Vec::with_capacity(levels.len());
        for at in 0..levels.len() {
            let occurrence = resolver.resolve_level(&levels, &ids, at);
            resolved.push(ResolvedOccurrence {
                transform: occurrence.transform,
                visible: occurrence.visible,
                suppressed: occurrence.suppressed,
                ..ResolvedOccurrence::new(levels[at].prototype.clone())
            });
        }
        Ok(Some(resolved))
    }

    /// The cache a reference `through` an occurrence path reads (§5.13): the
    /// occurrence the path reaches states its own override of the parameter
    /// (`OccurrenceDesign.parameters`, §5.1), else the parameter's cache in
    /// the arrangements in force for that occurrence's prototype and in the
    /// configuration it uses of that prototype, else in the prototype's active
    /// configuration. Each step resolves as [`CadIr::effective_transform`]
    /// resolves it. `None` where no cache is stated: an empty path, a `Native`
    /// step, an occurrence the document does not hold, and an occurrence whose
    /// configuration is `Named` or whose overrides state no value.
    ///
    /// # Errors
    ///
    /// As [`CadIr::parameter_cache`].
    pub fn through_cache(
        &self,
        parameter: &ParameterId,
        path: &OccurrencePath,
    ) -> Result<Option<&ParameterValue>, EditError> {
        let outer = occurrence_ids(path)
            .and_then(|ids| ids.first().copied())
            .and_then(|first| crate::products::owner(&self.model.product_definitions, first))
            .filter(|owner| self.design.design_scope(&owner.id).is_none())
            .and_then(|owner| {
                self.design.scopes.iter().find(|scope| {
                    self.spanned_definitions(&scope.definition)
                        .contains(owner.id.as_str())
                })
            });
        let record = self.design_parameter(parameter)?;
        self.reached_cache(&&self.design, record, path, None, outer)
    }

    /// Whether `definition` is the part in force for the occurrence that
    /// `path` reaches, with `outer` as in [`CadIr::reached_cache`].
    pub(crate) fn places(
        &self,
        path: &OccurrencePath,
        outer: Option<&DesignScope>,
        definition: &ProductDefinitionId,
    ) -> Result<bool, EditError> {
        let resolver = PathResolver {
            outer,
            ..PathResolver::of(self)
        };
        let placed = resolver.levels(path)?.is_some_and(|(levels, _)| {
            levels
                .last()
                .is_some_and(|reached| reached.prototype == definition)
        });
        Ok(placed)
    }

    /// [`CadIr::through_cache`] of `record`, where the occurrence the path
    /// reaches holds the parameter overrides `own`, or with `None` those the
    /// document states for it, and `outer` is the scope that holds a first
    /// occurrence of no scope's own.
    pub(crate) fn reached_cache<'x>(
        &'x self,
        lookup: &impl ParameterLookup<'x>,
        record: &'x DesignParameter,
        path: &OccurrencePath,
        own: Option<&'x ParameterOverrides>,
        outer: Option<&'x DesignScope>,
    ) -> Result<Option<&'x ParameterValue>, EditError> {
        let resolver = PathResolver {
            outer,
            ..PathResolver::of(self)
        };
        let Some((levels, ids)) = resolver.levels(path)? else {
            return Ok(None);
        };
        let (Some(reached), Some(step)) = (levels.last(), path.0.last()) else {
            return Ok(None);
        };
        let scope = reached
            .scope
            .and_then(|scope| self.design.design_scope(&scope.definition));
        if let Some(scope) = scope.filter(|scope| scope.unstated.is_some()) {
            return Err(EditError::Unstated(scope.definition.as_str().to_owned()));
        }
        let own = own.or_else(|| {
            scope
                .and_then(|scope| scope.occurrences.get(reached.occurrence))
                .map(|design| &design.parameters)
        });
        let selected = match resolver.selected_reference(reached, step.configuration.as_ref()) {
            Some(ConfigurationRef::Named(_)) => {
                return Ok(own
                    .and_then(|own| own.get(&record.id))
                    .and_then(|own| own.value.as_ref()))
            }
            Some(ConfigurationRef::Local(selected)) => Some(selected),
            None => None,
        };
        let prototype = self.design.design_scope(reached.prototype);
        let held = selected.filter(|selected| {
            prototype.is_none_or(|prototype| resolver.holds(prototype, selected))
        });
        let configuration = match held {
            Some(held) => Some(held),
            None => self.active_configuration_of(reached.prototype)?,
        };
        let chain = match configuration {
            Some(configuration) => self.design.configuration_chain(configuration)?,
            None => Vec::new(),
        };
        let used = match prototype {
            Some(prototype) => resolver.arranged_below(&levels, &ids, prototype),
            None => Vec::new(),
        };
        if let Some(marked) = marked_arrangement(&used) {
            return Err(marked.into());
        }
        let arrangements =
            (self.design).arrangements_in_force(reached.prototype, configuration, &used)?;
        let below = ConfiguredLevels {
            arrangements,
            chain,
        };
        let stated = below.stated();
        let overrides = own
            .into_iter()
            .chain(below.overrides().map(|level| &level.parameters));
        let stated = Stated {
            anything: stated.anything || own.is_some_and(|own| !own.is_empty()),
            ..stated
        };
        Ok(lookup.cache_over(record, overrides, stated))
    }

    /// Whether the instance is suppressed or a definition it uses is inactive.
    /// An instance of an occurrence that does not exist in the current state
    /// ([`CadIr::rolled_back_occurrences`]) is suppressed where `target`
    /// states no state, and so is one inside a part that another took the
    /// place of.
    ///
    /// # Errors
    ///
    /// As [`CadIr::effective_visibility`].
    pub fn effective_suppression(
        &self,
        target: &InstanceTarget<AppearanceTarget>,
    ) -> Result<bool, EditError> {
        let resolver = PathResolver::of(self);
        if let Some(path) = &target.path {
            if let Some(first) = path.first_occurrence_id() {
                if crate::products::owner(&self.model.product_definitions, first)
                    .is_some_and(|owner| self.definition_inactive(&owner.id))
                {
                    return Ok(true);
                }
            }
            let levels = resolver.levels(path)?;
            if levels.is_none() {
                let ids = path.occurrence_ids().unwrap_or_default();
                if !ids.is_empty() && ids.iter().all(|id| resolver.record(id).is_some()) {
                    return Ok(true);
                }
            }
            if let Some((levels, ids)) = levels {
                if target.state.is_none() {
                    let absent = self.rolled_back_occurrences();
                    if ids.iter().any(|id| absent.contains(id)) {
                        return Ok(true);
                    }
                }
                for (at, level) in levels.iter().enumerate() {
                    if resolver.resolve_level(&levels, &ids, at).suppressed == Some(true)
                        || self.definition_inactive(level.prototype)
                    {
                        return Ok(true);
                    }
                }
            }
        }
        let mut resolved_target = target.clone();
        resolved_target.state = self.display_state(&resolver, target)?;
        Ok(self
            .target_definition(&resolved_target)?
            .as_ref()
            .is_some_and(|owner| self.definition_inactive(owner)))
    }

    fn definition_inactive(&self, id: &ProductDefinitionId) -> bool {
        self.model
            .product_definitions
            .iter()
            .any(|definition| &definition.id == id && definition.active == Some(false))
    }

    fn target_definition(
        &self,
        target: &InstanceTarget<AppearanceTarget>,
    ) -> Result<Option<ProductDefinitionId>, EditError> {
        let owner = match &target.entity {
            AppearanceTarget::Definition(id) => Some(id.clone()),
            AppearanceTarget::Occurrence(id) => {
                crate::products::owner(&self.model.product_definitions, id)
                    .map(|owner| owner.id.clone())
            }
            AppearanceTarget::Tessellation(id) => match self
                .model
                .tessellations
                .iter()
                .find(|mesh| &mesh.id == id)
                .map(|mesh| &mesh.of)
            {
                Some(
                    crate::tessellation::Meshed::Definition { definition, .. }
                    | crate::tessellation::Meshed::Display { definition },
                ) => Some(definition.clone()),
                Some(crate::tessellation::Meshed::Body { body, .. }) => {
                    self.body_owner_in_state(body, target.state.as_ref())?
                }
                _ => None,
            },
            AppearanceTarget::Record { arena, id } if arena.as_str() == "point_clouds" => self
                .model
                .point_clouds
                .iter()
                .find(|cloud| cloud.id.as_ref() == id)
                .map(|cloud| cloud.definition.clone()),
            _ => {
                let evaluation = target
                    .state
                    .as_ref()
                    .and_then(|state| self.content_at(state.configuration.as_ref(), &state.of));
                if let Some(evaluation) = evaluation {
                    let state = self.resolved(&evaluation.id)?;
                    holding_body(&state.records, &target.entity).map(|body| {
                        state
                            .owners
                            .get(&body)
                            .or_else(|| self.body_owner(&body))
                            .unwrap_or(&evaluation.scope)
                            .clone()
                    })
                } else {
                    let topology = self.state_topology(target.state.as_ref())?;
                    holding_body(&topology, &target.entity)
                        .and_then(|body| self.body_owner(&body).cloned())
                }
            }
        };
        Ok(owner)
    }

    /// [`Design::evaluation_of`] where it holds a state.
    fn content_at(
        &self,
        configuration: Option<&ConfigurationId>,
        of: &Evaluated,
    ) -> Option<&Evaluation> {
        let evaluation = self.design.evaluation_of(None, configuration, of)?;
        evaluation.content.is_some().then_some(evaluation)
    }

    fn body_owner_in_state(
        &self,
        body: &BodyId,
        state: Option<&StateRef>,
    ) -> Result<Option<ProductDefinitionId>, EditError> {
        let Some(state) = state else {
            return Ok(self.body_owner(body).cloned());
        };
        let Some(evaluation) = self.content_at(state.configuration.as_ref(), &state.of) else {
            return Ok(None);
        };
        let resolved = self.resolved(&evaluation.id)?;
        Ok(resolved
            .records
            .bodies
            .iter()
            .any(|record| &record.id == body)
            .then(|| {
                resolved
                    .owners
                    .get(body)
                    .or_else(|| self.body_owner(body))
                    .unwrap_or(&evaluation.scope)
                    .clone()
            }))
    }

    /// The placement of the instance at `path` in document coordinates: the
    /// placements of its occurrences, outermost first, each resolved as §4
    /// states, composed. `None` where an occurrence states no placement, or a
    /// step is `Native`.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::UnknownConfiguration`] for a configuration the
    /// document does not hold, and [`EditError::ConfigurationCycle`] where a
    /// configuration's parents form a cycle.
    pub fn effective_transform(
        &self,
        path: &OccurrencePath,
    ) -> Result<Option<Transform>, EditError> {
        let Some(resolved) = PathResolver::of(self).resolve_path(path)? else {
            return Ok(None);
        };
        let mut world = Transform::identity();
        for occurrence in resolved {
            let Some(placement) = occurrence.transform else {
                return Ok(None);
            };
            let Ok(composed) = world.compose(placement) else {
                return Ok(None);
            };
            world = composed;
        }
        Ok(Some(world))
    }

    /// Whether `target` is shown: every explicit visibility gate that applies
    /// to it, combined with AND (D20). The gates are the visibility of each
    /// occurrence of its path, resolved as §4 states; the `visible` of the
    /// body that holds it, or of the body itself; the `visible` of each
    /// appearance binding on it or on that body, at its instance and in its
    /// state; and the `visible` of each presentation layer that lists it,
    /// that body, or an occurrence of its path, and of each layer above such
    /// a layer through `parent`. A gate that states nothing does not hide it.
    ///
    /// # Errors
    ///
    /// As [`CadIr::effective_transform`], and as
    /// [`CadIr::parameter_cache`] where `target.state` names an evaluation
    /// whose chain of bases does not resolve.
    pub fn effective_visibility(
        &self,
        target: &InstanceTarget<AppearanceTarget>,
    ) -> Result<bool, EditError> {
        DisplayQueries::of(self).visibility(target)
    }

    /// The colour of the statement that holds at `target` (§4).
    ///
    /// # Errors
    ///
    /// As [`CadIr::effective_visibility`].
    pub fn effective_display_color(
        &self,
        target: &InstanceTarget<AppearanceTarget>,
    ) -> Result<Option<Color>, EditError> {
        match DisplayQueries::of(self).color(target)? {
            Standing::Settled(color) => Ok(color),
            Standing::Open { reason, .. } => Err(reason.into()),
        }
    }

    fn display_state(
        &self,
        resolver: &PathResolver<'_>,
        target: &InstanceTarget<AppearanceTarget>,
    ) -> Result<Option<StateRef>, EditError> {
        if target.state.is_some() {
            return Ok(target.state.clone());
        }
        let Some(path) = &target.path else {
            return Ok(None);
        };
        resolver.passed_over.set(false);
        let Some((levels, _)) = resolver.levels(path)? else {
            return Ok(None);
        };
        let Some(last) = levels.last() else {
            return Ok(None);
        };
        let Some(scope) = self.design.design_scope(last.prototype).or(last.scope) else {
            return Ok(None);
        };
        let configuration = resolver.applies_below(
            last,
            path.0.last().and_then(|step| step.configuration.as_ref()),
            Some(scope),
        );
        if resolver.passed_over.get() || configuration == scope.active_configuration.as_ref() {
            return Ok(None);
        }
        let entity = match &target.entity {
            AppearanceTarget::Tessellation(id) => self
                .model
                .tessellations
                .iter()
                .find_map(|mesh| {
                    if &mesh.id != id {
                        return None;
                    }
                    match &mesh.of {
                        crate::tessellation::Meshed::Body { body, .. } => {
                            Some(AppearanceTarget::Body(body.clone()))
                        }
                        _ => None,
                    }
                })
                .unwrap_or_else(|| target.entity.clone()),
            _ => target.entity.clone(),
        };
        let current_body = holding_body(&self.geometry, &entity);
        for current in &scope.current {
            let of = Evaluated::State(current.at.clone());
            let Some(evaluation) = self.content_at(configuration, &of) else {
                continue;
            };
            let records = self.resolved(&evaluation.id)?.records;
            let in_current = current_body
                .as_ref()
                .is_some_and(|body| current.bodies.contains(body));
            if in_current
                || holding_body(&records, &entity)
                    .is_some_and(|body| records.bodies.iter().any(|record| record.id == body))
            {
                return Ok(Some(StateRef {
                    configuration: configuration.cloned(),
                    ..StateRef::new(of)
                }));
            }
        }
        Ok(None)
    }

    fn state_topology(&self, state: Option<&StateRef>) -> Result<Cow<'_, Topology>, EditError> {
        let Some(state) = state else {
            return Ok(Cow::Borrowed(&self.geometry));
        };
        let Some(evaluation) = self.content_at(state.configuration.as_ref(), &state.of) else {
            return Ok(Cow::Owned(Topology::default()));
        };
        Ok(Cow::Owned(self.resolved(&evaluation.id)?.records))
    }
}

/// The display of the placed instances of one document, read from one index
/// of its bindings, hidden layers, appearances and meshes.
///
/// It answers as [`CadIr::effective_visibility`] and
/// [`CadIr::effective_display_color`] do. A caller that asks for more than
/// one target builds it once.
#[derive(Debug)]
pub struct DisplayQueries<'a> {
    ir: &'a CadIr,
    bindings: HashMap<&'a AppearanceTarget, Vec<&'a AppearanceBinding>, FastBuildHasher>,
    base_colors: HashMap<&'a AppearanceId, Option<Color>>,
    meshes: HashMap<&'a TessellationId, &'a Tessellation>,
    hidden_layers: Vec<&'a PresentationLayer>,
    current: OnceCell<DisplayIndex<'a>>,
}

impl<'a> DisplayQueries<'a> {
    /// Indexes what `ir` states of the display of its instances.
    #[must_use]
    pub fn of(ir: &'a CadIr) -> Self {
        let mut bindings: HashMap<_, Vec<_>, _> = HashMap::default();
        for binding in &ir.model.appearance_bindings {
            bindings
                .entry(&binding.target.entity)
                .or_default()
                .push(binding);
        }
        let base_colors = crate::queries::design::first_by(
            &ir.model.appearances,
            |appearance| &appearance.id,
            |_, appearance| appearance.base_color,
        );
        let meshes = crate::queries::design::first_by(
            &ir.model.tessellations,
            |mesh| &mesh.id,
            |_, mesh| mesh,
        );
        let hidden = hidden_layers(&ir.model.presentation_layers);
        Self {
            ir,
            bindings,
            base_colors,
            meshes,
            hidden_layers: (ir.model.presentation_layers.iter())
                .filter(|layer| hidden.contains(&layer.id))
                .collect(),
            current: OnceCell::new(),
        }
    }

    fn current(&self) -> &DisplayIndex<'a> {
        self.current.get_or_init(|| DisplayIndex::of(self.ir))
    }

    fn mesh(&self, id: &TessellationId) -> Option<&'a Tessellation> {
        self.meshes.get(id).copied()
    }

    fn bindings_on(
        &self,
        entity: &AppearanceTarget,
    ) -> impl Iterator<Item = &'a AppearanceBinding> + '_ {
        self.bindings.get(entity).into_iter().flatten().copied()
    }

    /// As [`CadIr::effective_visibility`].
    ///
    /// # Errors
    ///
    /// As [`CadIr::effective_visibility`].
    pub fn visibility(&self, target: &InstanceTarget<AppearanceTarget>) -> Result<bool, EditError> {
        if let Some(record) = in_display_index(target) {
            return Ok(self.current().is_shown(record));
        }
        let resolver = PathResolver::of(self.ir);
        if let Some(path) = &target.path {
            if let Some(resolved) = resolver.resolve_path(path)? {
                if resolved
                    .iter()
                    .any(|occurrence| occurrence.visible == Some(false))
                {
                    return Ok(false);
                }
            }
        }
        let state = self.ir.display_state(&resolver, target)?;
        let topology = self.ir.state_topology(state.as_ref())?;
        let body = holding_body(&topology, &target.entity);
        let mut entities = vec![target.entity.clone()];
        let body_target = body.map(AppearanceTarget::Body);
        let own = body_target
            .as_ref()
            .and_then(|whole| own_display(&self.ir.model, &topology, whole, |id| self.mesh(id)).1);
        let carrier = match &target.entity {
            AppearanceTarget::Tessellation(_) | AppearanceTarget::Record { .. } => {
                own_display(&self.ir.model, &topology, &target.entity, |id| {
                    self.mesh(id)
                })
                .1
            }
            _ => None,
        };
        if own == Some(false) || carrier == Some(false) {
            return Ok(false);
        }
        if let Some(whole) = body_target {
            if whole != target.entity {
                entities.push(whole);
            }
        }
        let matches_state = |bound_state: &Option<StateRef>,
                             bound_path: &Option<OccurrencePath>| {
            bound_state == &state
                || (target.state.is_none()
                    && bound_state.is_none()
                    && bound_path.is_some()
                    && bound_path == &target.path)
        };
        let at_instance = |bound: &InstanceTarget<AppearanceTarget>| {
            matches_state(&bound.state, &bound.path)
                && (bound.path.is_none() || bound.path == target.path)
        };
        if entities
            .iter()
            .flat_map(|entity| self.bindings_on(entity))
            .any(|binding| at_instance(&binding.target) && binding.visible == Some(false))
        {
            return Ok(false);
        }
        let listed =
            |item: &InstanceTarget<PresentationItem>| match &item.entity {
                PresentationItem::Occurrence { occurrence } => {
                    item.state.is_none()
                        && target.path.as_ref().is_some_and(|path| {
                            path.0.iter().enumerate().any(|(at, step)| {
                        matches!(&step.occurrence, StepRef::Occurrence(id) if id == occurrence)
                            && item.path.as_ref().is_none_or(|parent| parent.0 == path.0[..at])
                    })
                        })
                }
                entity => {
                    item_record(entity).is_some_and(|id| {
                        entities
                            .iter()
                            .any(|named| target_record(named) == Some(id))
                    }) && matches_state(&item.state, &item.path)
                        && (item.path.is_none() || item.path == target.path)
                }
            };
        Ok(!self
            .hidden_layers
            .iter()
            .any(|layer| layer.items.iter().any(listed)))
    }

    /// The colour of the statement that holds at `target` (§4). Where a marked
    /// arrangement leaves it open, the held colour is the one that the
    /// document states without the marked arrangements in force on the path.
    ///
    /// # Errors
    ///
    /// As [`CadIr::effective_visibility`], except where only marked
    /// arrangements leave the colour open.
    pub fn color<'t>(
        &'t self,
        target: &'t InstanceTarget<AppearanceTarget>,
    ) -> Result<Standing<'t, Option<Color>>, EditError> {
        if let Some(record) = in_display_index(target) {
            return Ok(Standing::Settled(self.current().color(record)));
        }
        let resolver = PathResolver::of(self.ir);
        let refusal = match self.resolved_color(&resolver, target) {
            Ok(color) => return Ok(Standing::Settled(color)),
            Err(refusal) => refusal,
        };
        let path = target.path.as_ref();
        let Some(reason @ Unsettled::Arrangement(_)) =
            path.and_then(|path| resolver.levels(path).err())
        else {
            return Err(refusal);
        };
        match self.resolved_color(&PathResolver::past_marked(self.ir), target) {
            Ok(held) => Ok(Standing::Open { held, reason }),
            Err(_) => Err(refusal),
        }
    }

    fn resolved_color(
        &self,
        resolver: &PathResolver<'_>,
        target: &InstanceTarget<AppearanceTarget>,
    ) -> Result<Option<Color>, EditError> {
        let state = self.ir.display_state(resolver, target)?;
        let topology = self.ir.state_topology(state.as_ref())?;
        let own = |entity: &AppearanceTarget| {
            own_display(&self.ir.model, &topology, entity, |id| self.mesh(id)).0
        };
        let body = holding_body(&topology, &target.entity);
        let inherits = match &target.entity {
            AppearanceTarget::Body(_) | AppearanceTarget::Face(_) => true,
            AppearanceTarget::Tessellation(id) => self.mesh(id).is_some_and(|mesh| {
                matches!(mesh.of, crate::tessellation::Meshed::Definition { .. })
            }),
            AppearanceTarget::Record { arena, .. } => {
                matches!(arena.as_str(), "point_clouds" | "subds")
            }
            AppearanceTarget::Edge(_) | AppearanceTarget::Vertex(_) => body
                .as_ref()
                .is_some_and(|body| topology.faces_of_bodies(|id| id == body).next().is_none()),
            _ => false,
        };
        let body_target = body
            .filter(|_| inherits)
            .map(AppearanceTarget::Body)
            .filter(|body| body != &target.entity);
        let levels = match &target.path {
            Some(path) => resolver.levels(path)?.map(|(levels, _)| levels),
            None => None,
        };
        let steps = target
            .path
            .as_ref()
            .map_or(&[][..], |path| path.0.as_slice());
        let mut resolved_target = target.clone();
        resolved_target.state = state;
        // Below a marked arrangement a target keeps the state that it names,
        // also where `None` reaches the same one (§8).
        let shown = (levels.as_ref())
            .and_then(|levels| levels.last())
            .filter(|_| resolver.past_marked && resolved_target.state.is_none())
            .and_then(|last| (self.ir.design.design_scope(last.prototype)).or(last.scope));
        let names_shown = |state: &StateRef| {
            shown.is_some_and(|scope| {
                let active = &scope.active_configuration;
                (state.configuration.is_none() || &state.configuration == active)
                    && (scope.current.iter())
                        .any(|current| state.of == Evaluated::State(current.at.clone()))
            })
        };
        let matches_state = |bound_state: &Option<StateRef>,
                             bound_path: &Option<OccurrencePath>| {
            bound_state == &resolved_target.state
                || bound_state.as_ref().is_some_and(names_shown)
                || (target.state.is_none() && bound_state.is_none() && bound_path.is_some())
        };
        let outer_state = |bound_state: &Option<StateRef>, bound_path: &Option<OccurrencePath>| {
            if target.state.is_some() {
                matches_state(bound_state, bound_path)
            } else {
                bound_state.is_none()
            }
        };
        let owner = self.ir.target_definition(&resolved_target)?;
        let color_of = |id: &AppearanceId| self.base_colors.get(id).copied().flatten();
        let mut held: Option<ColorStatement> = None;
        for at in (0..=steps.len()).rev() {
            let mut statements: Vec<ColorStatement> = Vec::new();
            let mut consider = |statement: ColorStatement| {
                if let Some(old) = statements
                    .iter_mut()
                    .find(|old| old.target == statement.target)
                {
                    if statement.priority < old.priority {
                        *old = statement;
                    }
                } else {
                    statements.push(statement);
                }
            };
            if at == steps.len() {
                for (entity, distance) in std::iter::once((&target.entity, 0))
                    .chain(body_target.as_ref().map(|body| (body, 1)))
                {
                    if let Some(color) = own(entity) {
                        consider(ColorStatement {
                            target: distance,
                            distance,
                            priority: 1,
                            color: Some(color),
                            outer: false,
                        });
                    }
                }
            }
            let relative = (at < steps.len()).then_some(&steps[at..]);
            for (entity, distance) in std::iter::once((&target.entity, 0))
                .chain(body_target.as_ref().map(|body| (body, 1)))
            {
                for binding in self.bindings_on(entity) {
                    if matches_state(&binding.target.state, &binding.target.path)
                        && binding.target.path.as_ref().map(|path| path.0.as_slice()) == relative
                    {
                        consider(ColorStatement {
                            target: distance,
                            distance,
                            priority: 2,
                            color: color_of(&binding.appearance),
                            outer: binding.precedence == Some(AppearancePrecedence::Outer),
                        });
                    }
                }
            }
            if inherits {
                let definition = if at == steps.len() {
                    levels
                        .as_ref()
                        .and_then(|levels| levels.last())
                        .map(|level| level.prototype)
                        .or(owner.as_ref())
                } else {
                    levels
                        .as_ref()
                        .and_then(|levels| levels.get(at))
                        .and_then(|level| {
                            crate::products::owner(
                                &self.ir.model.product_definitions,
                                level.occurrence,
                            )
                        })
                        .map(|definition| &definition.id)
                };
                if let Some(definition) = definition {
                    for binding in
                        self.bindings_on(&AppearanceTarget::Definition(definition.clone()))
                    {
                        if binding.target.path.is_none()
                            && (if at == steps.len() {
                                matches_state(&binding.target.state, &binding.target.path)
                            } else {
                                outer_state(&binding.target.state, &binding.target.path)
                            })
                        {
                            consider(ColorStatement {
                                target: 3 + 2 * (steps.len() - at),
                                distance: 2 + steps.len() - at,
                                priority: 2,
                                color: color_of(&binding.appearance),
                                outer: binding.precedence == Some(AppearancePrecedence::Outer),
                            });
                        }
                    }
                }
                for end in (at + 1)..=steps.len() {
                    let StepRef::Occurrence(occurrence) = &steps[end - 1].occurrence else {
                        continue;
                    };
                    let distance = 2 + steps.len() - end;
                    let relative = (end > at + 1).then_some(&steps[at..end - 1]);
                    for binding in
                        self.bindings_on(&AppearanceTarget::Occurrence(occurrence.clone()))
                    {
                        if outer_state(&binding.target.state, &binding.target.path)
                            && binding.target.path.as_ref().map(|path| path.0.as_slice())
                                == relative
                        {
                            consider(ColorStatement {
                                target: 2 + 2 * (steps.len() - end),
                                distance,
                                priority: 2,
                                color: color_of(&binding.appearance),
                                outer: binding.precedence == Some(AppearancePrecedence::Outer),
                            });
                        }
                    }
                    if let Some(level) =
                        levels
                            .as_ref()
                            .and_then(|levels| levels.get(at))
                            .filter(|level| {
                                level.scope.is_some_and(|scope| {
                                    crate::products::owner(
                                        &self.ir.model.product_definitions,
                                        level.occurrence,
                                    )
                                    .is_some_and(|owner| owner.id == scope.definition)
                                })
                            })
                    {
                        for arrangement in &level.arrangements {
                            if arrangement.kind
                                != Some(crate::design::configuration::ArrangementKind::Display)
                            {
                                continue;
                            }
                            for entry in &arrangement.appearances {
                                if entry.path.0 == steps[at..end] {
                                    if let Some(appearance) = &entry.appearance {
                                        consider(ColorStatement {
                                            target: 2 + 2 * (steps.len() - end),
                                            distance,
                                            priority: 0,
                                            color: color_of(&appearance.appearance),
                                            outer: appearance.precedence
                                                == AppearancePrecedence::Outer,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(statement) = statements
                .into_iter()
                .filter(|statement| {
                    held.is_none_or(|old| statement.outer || statement.distance <= old.distance)
                })
                .min_by_key(|statement| statement.distance)
            {
                held = Some(statement);
            }
        }
        Ok(held.and_then(|statement| statement.color))
    }
}

impl<'a> PathResolver<'a> {
    /// The scope that states an occurrence's design: the scope of the
    /// definition that owns it, else the scope of the step above it, which
    /// spans that definition (§5.1).
    fn owning_scope(
        &self,
        occurrence: &OccurrenceId,
        above: Option<&'a DesignScope>,
    ) -> Option<&'a DesignScope> {
        self.owner(occurrence)
            .and_then(|definition| self.scope(&definition.id))
            .or(above)
    }

    /// The configuration of its prototype that an occurrence selects,
    /// resolved in the configuration of its scope that applies to it: the
    /// path step's own, else its `OccurrenceDesign.configuration` resolved
    /// through that configuration and then through the arrangements in
    /// force there (§5.1, §5.11).
    fn selected_reference(
        &self,
        level: &Level<'a>,
        stated: Option<&'a ConfigurationRef>,
    ) -> Option<&'a ConfigurationRef> {
        match (stated, level.scope) {
            (Some(stated), _) => Some(stated),
            (None, None) => None,
            (None, Some(scope)) => {
                let statements = configured_statements(&level.chain, level.record);
                let own = scope.occurrences.get(level.occurrence);
                let selected = self.design.selected_of(
                    level.prototype,
                    &level.arrangements,
                    &statements,
                    level.record,
                    own,
                );
                let stated = own.is_some_and(|own| own.configuration.is_some())
                    || (statements.iter()).any(|(entry, _)| entry.configuration.is_some());
                if selected.is_none() && stated {
                    self.passed_over.set(true);
                }
                selected
            }
        }
    }

    fn selected_configuration(
        &self,
        level: &Level<'a>,
        stated: Option<&'a ConfigurationRef>,
    ) -> Option<&'a ConfigurationId> {
        match self.selected_reference(level, stated) {
            Some(ConfigurationRef::Local(configuration)) => Some(configuration),
            Some(ConfigurationRef::Named(_)) => {
                self.passed_over.set(true);
                None
            }
            None => None,
        }
    }

    fn applies_below(
        &self,
        parent: &Level<'a>,
        stated: Option<&'a ConfigurationRef>,
        scope: Option<&'a DesignScope>,
    ) -> Option<&'a ConfigurationId> {
        let Some(scope) = scope.filter(|scope| &scope.definition == parent.prototype) else {
            if stated.is_some() || self.selected_configuration(parent, None).is_some() {
                self.passed_over.set(true);
            }
            return parent.configuration;
        };
        if scope.unstated.is_some() {
            self.passed_over.set(true);
        }
        match self.selected_configuration(parent, stated) {
            Some(selected) if self.holds(scope, selected) => Some(selected),
            other => {
                if other.is_some() {
                    self.passed_over.set(true);
                }
                scope.active_configuration.as_ref()
            }
        }
    }

    fn holds(&self, scope: &DesignScope, configuration: &ConfigurationId) -> bool {
        self.design
            .configurations
            .iter()
            .any(|candidate| &candidate.id == configuration && candidate.scope == scope.definition)
    }

    fn applies_in(
        &self,
        scope: Option<&DesignScope>,
        configuration: Option<&ConfigurationId>,
    ) -> bool {
        configuration.is_none_or(|configuration| {
            scope.is_some_and(|scope| self.holds(scope, configuration))
                && self.design.configuration_chain(configuration).is_ok()
        })
    }

    fn mentioned(&self, occurrence: &OccurrenceId) -> bool {
        self.design
            .scopes
            .iter()
            .any(|scope| scope.occurrences.contains_key(occurrence))
            || self
                .design
                .configurations
                .iter()
                .any(|configuration| configuration.overrides.occurrences.contains_key(occurrence))
            || self
                .design
                .arrangements
                .iter()
                .any(|arrangement| arrangement.overrides.occurrences.contains_key(occurrence))
    }

    pub(crate) fn selected<'x>(&'x self, path: &'x OccurrencePath) -> Option<Selected<'x>> {
        if path.0.is_empty() || path.0.iter().any(|step| step.configuration.is_some()) {
            return None;
        }
        self.passed_over.set(false);
        let (levels, _) = self.levels(path).ok()??;
        let mut above: Option<&ProductDefinitionId> = None;
        for level in &levels {
            let once = self
                .occurrences
                .iter()
                .filter(|record| &record.id == level.occurrence)
                .take(2)
                .count()
                == 1;
            let owned = self.definitions.iter().any(|definition| {
                above.is_none_or(|parent| &definition.id == parent)
                    && definition.occurrences.contains(level.occurrence)
            });
            let scoped = level.scope.is_some() || !self.mentioned(level.occurrence);
            if !once || !owned || !scoped || !self.applies_in(level.scope, level.configuration) {
                return None;
            }
            above = Some(level.prototype);
        }
        let last = levels.last()?;
        let scope = self.design.design_scope(last.prototype).or(last.scope)?;
        let configuration = self.applies_below(last, None, Some(scope));
        (!self.passed_over.get() && self.applies_in(Some(scope), configuration)).then_some(
            Selected {
                prototype: last.prototype,
                scope,
                configuration: configuration.cloned(),
            },
        )
    }

    fn resolve_path(&self, path: &OccurrencePath) -> Result<Option<Vec<InstanceState>>, EditError> {
        let Some((levels, ids)) = self.levels(path)? else {
            return Ok(None);
        };
        let mut resolved = Vec::with_capacity(levels.len());
        for at in 0..levels.len() {
            resolved.push(self.resolve_level(&levels, &ids, at));
        }
        Ok(Some(resolved))
    }

    fn levels<'x>(&self, path: &'x OccurrencePath) -> Result<Option<Levels<'x>>, Unsettled<'x>>
    where
        'a: 'x,
    {
        let resolver: &PathResolver<'x> = self;
        let Some(ids) = occurrence_ids(path) else {
            return Ok(None);
        };
        let mut levels: Vec<Level<'_>> = Vec::with_capacity(ids.len());
        for (at, occurrence) in ids.iter().enumerate() {
            let Some(record) = resolver.record(occurrence) else {
                return Ok(None);
            };
            let parent = levels.last();
            if parent.is_some_and(|parent| resolver.gone(parent, occurrence)) {
                return Ok(None);
            }
            let scope = resolver.owning_scope(
                occurrence,
                parent.map_or(resolver.outer, |level| level.scope),
            );
            let stated = at
                .checked_sub(1)
                .and_then(|above| path.0[above].configuration.as_ref());
            let below = resolver.below(&levels, &ids[..at], scope, stated);
            if let Some(reason) = below.unsettled {
                return Err(reason);
            }
            let level = Level::new(&levels, resolver.owner(occurrence), record, &below);
            levels.push(level);
        }
        Ok(Some((levels, ids)))
    }

    /// Whether `occurrence` is not in the part that a configuration puts in
    /// place at `parent`.
    fn gone(&self, parent: &Level<'_>, occurrence: &OccurrenceId) -> bool {
        parent.prototype != &parent.record.prototype
            && self
                .owner(occurrence)
                .is_none_or(|owner| &owner.id != parent.prototype)
    }

    /// What applies to the occurrences of `scope` below the last of `levels`,
    /// whose path step states the configuration `stated`; for no level, to
    /// those at the top of a path. Below an occurrence that is not settled,
    /// nothing is: its part, the configuration that it selects, and what it
    /// states for the occurrences below it are open.
    fn below(
        &self,
        levels: &[Level<'a>],
        ids: &[&OccurrenceId],
        scope: Option<&'a DesignScope>,
        stated: Option<&'a ConfigurationRef>,
    ) -> Below<'a> {
        let requested = scope.and_then(|scope| {
            let (_, configuration) =
                (self.requested).filter(|(requested, _)| *requested == &scope.definition)?;
            Some(configuration)
        });
        let configuration = match (requested, levels.last()) {
            (Some(requested), _) => requested,
            (None, None) => scope.and_then(|scope| scope.active_configuration.as_ref()),
            (None, Some(parent)) => self.applies_below(parent, stated, scope),
        };
        let chain = match configuration {
            Some(configuration) => self.design.configuration_chain(configuration),
            None => Ok(Vec::new()),
        };
        let (chain, unchained) = match chain {
            Ok(chain) => (chain, None),
            Err(reason) => (Vec::new(), Some(reason)),
        };
        let (arrangements, unarranged) = self.arranged_for(levels, ids, scope, configuration);
        let above = levels.last().and_then(|parent| parent.unsettled);
        Below {
            scope,
            configuration,
            arrangements,
            chain,
            unsettled: above.or(unchained).or(unarranged),
        }
    }

    fn resolve_level(
        &self,
        levels: &[Level<'_>],
        ids: &[&OccurrenceId],
        at: usize,
    ) -> InstanceState {
        let level = &levels[at];
        let mut from_levels = InstanceState::default();
        for overrides in occurrence_overrides(&level.arrangements, &level.chain) {
            if let Some(entry) = overrides.occurrences.get(level.occurrence) {
                from_levels = from_levels.or(entry.into());
            }
        }
        let posed = InstanceState {
            transform: self.current_pose(levels, ids, at),
            ..InstanceState::default()
        };
        posed
            .or(Self::nested_for(levels, ids, at))
            .or(from_levels)
            .or(level.record.into())
    }

    /// The nested overrides that the occurrences above the one at `at` state
    /// for it, per field: for one occurrence above, in the order of
    /// [`nested_statements`]; across them the outermost occurrence's value
    /// holds (§4).
    fn nested_for(levels: &[Level<'_>], ids: &[&OccurrenceId], at: usize) -> InstanceState {
        let mut nested = InstanceState::default();
        for (above, outer) in levels[..at].iter().enumerate() {
            for entry in outer.nested() {
                if names(&entry.path, &ids[above + 1..=at]) {
                    nested = nested.or(entry.into());
                }
            }
        }
        nested
    }

    /// The arrangements in force for the occurrences of `scope` below the last
    /// of `levels`, in `configuration`. Where its scope is its parent's
    /// prototype: per kind, the one a `nested` entry of an arrangement in force
    /// above names for the parent instance, the outermost entry first, else the
    /// one its parent occurrence uses for the prototype, else the one in force
    /// in the configuration that applies to it. Where the scope spans its
    /// parent's prototype, those of the parent, which stands in the same
    /// instance of the scope's definition (§4, §5.1, §5.11).
    ///
    /// With them, what leaves open which values they state. Where that is the
    /// scope, a configuration, or an arrangement that one of the two puts in
    /// force, the arrangements that the two put in force are left out. For a
    /// resolver that reads [past](Self::past_marked) the marked ones, only
    /// those are left out, and they leave nothing open.
    fn arranged_for(
        &self,
        levels: &[Level<'a>],
        ids: &[&OccurrenceId],
        scope: Option<&'a DesignScope>,
        configuration: Option<&'a ConfigurationId>,
    ) -> (Vec<&'a Arrangement>, Option<Unsettled<'a>>) {
        let Some(scope) = scope else {
            return (Vec::new(), None);
        };
        let spanned = levels.last().filter(|parent| {
            parent.prototype != &scope.definition
                && (parent.scope).is_some_and(|held| held.definition == scope.definition)
        });
        if let Some(parent) = spanned {
            return (parent.arrangements.clone(), None);
        }
        let used = self.arranged_below(levels, ids, scope);
        if self.past_marked {
            let named = (self.design).arrangements_named(&scope.definition, configuration, &used);
            return match named {
                Ok(mut named) => {
                    named.retain(|arrangement| arrangement.unstated.is_none());
                    (named, None)
                }
                Err(reason) => (used, Some(reason)),
            };
        }
        let in_force = (self.design).arrangements_in_force(&scope.definition, configuration, &used);
        match in_force {
            Ok(in_force) => (in_force, marked_arrangement(&used)),
            Err(reason) => (used, Some(reason)),
        }
    }

    /// The arrangements of `scope` that the occurrences `above` name for the
    /// last of them, whose prototype `scope` is of: per kind, the one a
    /// `nested` entry of an arrangement in force above names, the outermost
    /// entry first, else the one its occurrence uses for the prototype.
    fn arranged_below(
        &self,
        above: &[Level<'_>],
        ids: &[&OccurrenceId],
        scope: &DesignScope,
    ) -> Vec<&'a Arrangement> {
        let mut in_force: Vec<&Arrangement> = Vec::new();
        let Some(parent) = above
            .last()
            .filter(|parent| &scope.definition == parent.prototype)
        else {
            return in_force;
        };
        for holder in above {
            let Some(from) = holder.start else {
                continue;
            };
            let instance = &ids[from..above.len()];
            let chosen = holder
                .arrangements
                .iter()
                .flat_map(|arrangement| &arrangement.nested)
                .filter(|entry| names(&entry.path, instance))
                .map(|entry| &entry.arrangement);
            for reference in chosen {
                match self.arrangement_of(reference, scope) {
                    Some(arrangement) => {
                        if !crate::design::configuration::replaced(&in_force, arrangement) {
                            in_force.push(arrangement);
                        }
                    }
                    None => self.passed_over.set(true),
                }
            }
        }
        let named = parent
            .scope
            .and_then(|holder| holder.occurrences.get(parent.occurrence))
            .map(|design| design.arrangements.as_slice())
            .unwrap_or_default();
        for reference in named {
            match self.arrangement_of(reference, scope) {
                Some(arrangement) => {
                    if !crate::design::configuration::replaced(&in_force, arrangement) {
                        in_force.push(arrangement);
                    }
                }
                None => self.passed_over.set(true),
            }
        }
        in_force
    }

    fn arrangement_of(
        &self,
        reference: &ArrangementRef,
        scope: &DesignScope,
    ) -> Option<&'a Arrangement> {
        let ArrangementRef::Local(id) = reference else {
            return None;
        };
        self.design
            .arrangements
            .iter()
            .find(|candidate| &candidate.id == id && candidate.scope == scope.definition)
    }

    /// The pose a current state of the occurrence's scope states for it, by
    /// its path from the scope's definition, where the configuration that
    /// applies to it is the scope's active one (§5.5).
    fn current_pose(
        &self,
        levels: &[Level<'_>],
        ids: &[&OccurrenceId],
        at: usize,
    ) -> Option<Transform> {
        let level = &levels[at];
        let scope = level.scope?;
        if level.configuration != scope.active_configuration.as_ref() {
            return None;
        }
        let key = &ids[level.start?..=at];
        if let Some(index) = &self.index {
            return index.poses.get(&scope.definition)?.stated.get(key).copied();
        }
        scope
            .current
            .iter()
            .flat_map(|current| &current.poses)
            .find(|(path, _)| names(path, key))
            .map(|(_, pose)| *pose)
    }

    /// Whether the current state of `scope` states a pose for an instance
    /// below the one that `ids` reaches from its definition.
    fn poses_below(&self, scope: &DesignScope, ids: &[&OccurrenceId]) -> bool {
        let leads = |path: &OccurrencePath| {
            path.past(ids.iter().copied())
                .is_some_and(|rest| !rest.is_empty())
        };
        match &self.index {
            Some(index) => (index.poses.get(&scope.definition))
                .is_some_and(|poses| poses.leading.contains(ids)),
            None => (scope.current.iter())
                .flat_map(|current| current.poses.keys())
                .any(leads),
        }
    }
}

/// The body that holds `entity` in `topology`: of an edge or a vertex that
/// several bodies hold, the first of its [`EntityOwners`].
fn holding_body(topology: &Topology, entity: &AppearanceTarget) -> Option<BodyId> {
    let (edge, vertex) = match entity {
        AppearanceTarget::Body(body) => return Some(body.clone()),
        AppearanceTarget::Face(id) => {
            let face = topology.faces.iter().rfind(|face| &face.id == id)?;
            return topology.body_owners().of_face(face).cloned();
        }
        AppearanceTarget::Edge(edge) => (Some(edge), None),
        AppearanceTarget::Vertex(vertex) => (None, Some(vertex)),
        AppearanceTarget::Record { arena, .. } if arena.as_str() == "subds" => (None, None),
        _ => return None,
    };
    let is_vertex = |id: &VertexId| Some(id) == vertex;
    let edges: Vec<_> = (topology.edges.iter())
        .filter(|record| record.vertices().any(is_vertex))
        .collect();
    let coedges: Vec<_> = (topology.coedges.iter())
        .filter(|record| {
            Some(&record.edge) == edge || edges.iter().any(|edge| edge.id == record.edge)
        })
        .collect();
    let loops: Vec<_> = (topology.loops.iter())
        .filter(|record| {
            record.vertices().any(is_vertex)
                || coedges.iter().any(|coedge| coedge.owner_loop == record.id)
        })
        .collect();
    let faces =
        (topology.faces.iter()).filter(|record| loops.iter().any(|ring| ring.face == record.id));
    let (regions, shells) = (&topology.regions, &topology.shells);
    let owners = EntityOwners::from_refs(
        regions,
        shells,
        faces,
        loops.iter().copied(),
        coedges,
        edges,
    );
    let bodies = match entity {
        AppearanceTarget::Edge(edge) => owners.of_edge(edge.as_str()),
        AppearanceTarget::Vertex(vertex) => owners.of_vertex(vertex.as_str()),
        AppearanceTarget::Record { id, .. } => owners.of_subd(id.as_str()),
        _ => return None,
    };
    BodyId::mint(*bodies.first()?).ok()
}

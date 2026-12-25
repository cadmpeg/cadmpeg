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
use std::cell::Cell;

use super::EditError;
use crate::appearance::{AppearancePrecedence, AppearanceTarget};
use crate::design::configuration::{Arrangement, ArrangementRef, OccurrenceOverride, Overrides};
use crate::design::ids::{ConfigurationId, ParameterId};
use crate::design::parameter::ParameterValue;
use crate::design::refs::{ConfigurationRef, StateRef};
use crate::design::scope::DesignScope;
use crate::design::selection::{OccurrencePath, StepRef};
use crate::display::{item_record, target_record, DisplayIndex};
use crate::document::{Design, Topology};
use crate::ids::{BodyId, Identity, OccurrenceId, ProductDefinitionId};
use crate::presentation::{hidden_layers, PresentationItem};
use crate::products::{InstanceState, Occurrence, ProductDefinition};
use crate::references::InstanceTarget;
use crate::topology::Color;
use crate::transform::Transform;
use crate::CadIr;

#[cfg(test)]
mod tests;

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

/// One step of a path being resolved: its occurrence, the scope that states
/// its design, the configuration of that scope that applies to it, the
/// prototype in force in that configuration, and the arrangements in force
/// for it, at most one of each kind.
struct Level<'a> {
    occurrence: &'a OccurrenceId,
    record: &'a Occurrence,
    scope: Option<&'a DesignScope>,
    configuration: Option<ConfigurationId>,
    prototype: &'a ProductDefinitionId,
    arrangements: Vec<&'a Arrangement>,
}

/// The resolved occurrences of a path and their ids, outermost first.
type Levels<'a> = (Vec<Level<'a>>, Vec<&'a OccurrenceId>);

/// The records an occurrence path resolves through: the design, and the
/// occurrences and product definitions of the document (§4, §5.1, §5.11).
pub(crate) struct PathResolver<'a> {
    design: &'a Design,
    occurrences: &'a [Occurrence],
    definitions: &'a [ProductDefinition],
    /// Whether resolution passed over a selection it cannot apply: a
    /// configuration or an arrangement named by name, or one of another
    /// scope, or a configuration selected for a prototype that has no scope
    /// of its own.
    passed_over: Cell<bool>,
    /// The configuration that applies in place of every other one of its
    /// scope.
    requested: Option<&'a ConfigurationId>,
    /// The scope that spans the definition a path starts in, where that
    /// definition has no scope of its own.
    outer: Option<&'a DesignScope>,
}

impl<'a> PathResolver<'a> {
    pub(crate) fn of(ir: &'a CadIr) -> Self {
        Self {
            design: &ir.design,
            occurrences: &ir.model.occurrences,
            definitions: &ir.model.product_definitions,
            passed_over: Cell::new(false),
            requested: None,
            outer: None,
        }
    }

    /// The requested configuration where it is one of `scope`.
    fn requested_in(&self, scope: &DesignScope) -> Option<ConfigurationId> {
        self.requested
            .filter(|requested| self.holds(scope, requested))
            .cloned()
    }
}

/// One occurrence of a path, resolved through the configuration of its
/// scope that applies to it (§4, §5.11).
#[derive(Debug, Clone, PartialEq)]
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

/// The occurrence ids of a path, outermost first; `None` where a step is
/// `Native`, an occurrence the document does not hold.
fn occurrence_ids(path: &OccurrencePath) -> Option<Vec<&OccurrenceId>> {
    path.0
        .iter()
        .map(|step| match &step.occurrence {
            StepRef::Occurrence(occurrence) => Some(occurrence),
            StepRef::Native(_) => None,
        })
        .collect()
}

/// Whether `path` names the instance that `ids` reaches.
fn names(path: &OccurrencePath, ids: &[&OccurrenceId]) -> bool {
    path.names(ids.iter().copied())
}

/// The record of `target`, where [`DisplayIndex`] answers for it: the target
/// names no instance and no state, and no edge or vertex, whose body colours it
/// only where the body has no faces.
fn in_display_index(target: &InstanceTarget<AppearanceTarget>) -> Option<&Identity> {
    if target.path.is_some()
        || target.state.is_some()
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
    /// occurrence whose scope holds it. `None` where a step is `Native` or
    /// names an occurrence the document does not hold.
    ///
    /// # Errors
    ///
    /// As [`CadIr::effective_transform`].
    pub fn resolved_occurrences(
        &self,
        path: &OccurrencePath,
        configuration: Option<&ConfigurationId>,
    ) -> Result<Option<Vec<ResolvedOccurrence>>, EditError> {
        let resolver = PathResolver {
            requested: configuration,
            ..PathResolver::of(self)
        };
        let Some((levels, ids)) = resolver.levels(path)? else {
            return Ok(None);
        };
        let mut resolved = Vec::with_capacity(levels.len());
        for at in 0..levels.len() {
            let occurrence = resolver.resolve_level(&levels, &ids, at)?;
            resolved.push(ResolvedOccurrence {
                prototype: levels[at].prototype.clone(),
                transform: occurrence.transform,
                visible: occurrence.visible,
                suppressed: occurrence.suppressed,
            });
        }
        Ok(Some(resolved))
    }

    /// The cache a reference `through` an occurrence path reads (§5.13): the
    /// occurrence the path reaches states its own override of the parameter
    /// (`OccurrenceDesign.parameters`, §5.1), else the parameter's cache in
    /// the configuration that occurrence uses of its prototype in force, else
    /// in that prototype's active configuration. Each step resolves as
    /// [`CadIr::effective_transform`] resolves it. `None` where no cache is
    /// stated: an empty path, a `Native` step, an occurrence the document
    /// does not hold, and an occurrence whose configuration is `Named` or
    /// whose override states no value.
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
        let resolver = PathResolver {
            outer,
            ..PathResolver::of(self)
        };
        let Some((levels, _)) = resolver.levels(path)? else {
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
        if let Some(own) = scope
            .and_then(|scope| scope.occurrences.get(reached.occurrence))
            .and_then(|design| design.parameters.get(parameter))
        {
            return Ok(own.value.as_ref());
        }
        let selected = match resolver.selected_reference(reached, step.configuration.as_ref())? {
            Some(ConfigurationRef::Named(_)) => return Ok(None),
            Some(ConfigurationRef::Local(selected)) => Some(selected),
            None => None,
        };
        let prototype = self.design.design_scope(reached.prototype);
        let held = selected.filter(|selected| {
            prototype.is_none_or(|prototype| resolver.holds(prototype, selected))
        });
        match held {
            Some(selected) => self.parameter_cache(parameter, Some(&selected)),
            None => {
                self.parameter_cache(parameter, self.active_configuration_of(reached.prototype)?)
            }
        }
    }

    /// Whether the instance is suppressed or a definition it uses is inactive.
    /// An instance of an occurrence that does not exist in the current state
    /// ([`CadIr::rolled_back_occurrences`]) is suppressed where `target`
    /// states no state.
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
            if let Some(StepRef::Occurrence(first)) = path.0.first().map(|step| &step.occurrence) {
                if crate::products::owner(&self.model.product_definitions, first)
                    .is_some_and(|owner| self.definition_inactive(&owner.id))
                {
                    return Ok(true);
                }
            }
            if let Some((levels, ids)) = resolver.levels(path)? {
                if target.state.is_none() {
                    let absent = self.rolled_back_occurrences();
                    if ids.iter().any(|id| absent.contains(id)) {
                        return Ok(true);
                    }
                }
                for (at, level) in levels.iter().enumerate() {
                    if resolver.resolve_level(&levels, &ids, at)?.suppressed == Some(true)
                        || self.definition_inactive(level.prototype)
                    {
                        return Ok(true);
                    }
                }
            }
        }
        let mut resolved_target = target.clone();
        resolved_target.state = self.display_state(target)?;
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
                let evaluation = target.state.as_ref().and_then(|state| {
                    self.design.evaluations.iter().find(|evaluation| {
                        evaluation.configuration == state.configuration
                            && evaluation.of == state.of
                            && evaluation.content.is_some()
                    })
                });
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

    fn body_owner_in_state(
        &self,
        body: &BodyId,
        state: Option<&StateRef>,
    ) -> Result<Option<ProductDefinitionId>, EditError> {
        let Some(state) = state else {
            return Ok(self.body_owner(body).cloned());
        };
        let Some(evaluation) = self.design.evaluations.iter().find(|evaluation| {
            evaluation.configuration == state.configuration
                && evaluation.of == state.of
                && evaluation.content.is_some()
        }) else {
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
        if let Some(record) = in_display_index(target) {
            return Ok(DisplayIndex::of(self).is_shown(record));
        }
        if let Some(path) = &target.path {
            if let Some(resolved) = PathResolver::of(self).resolve_path(path)? {
                if resolved
                    .iter()
                    .any(|occurrence| occurrence.visible == Some(false))
                {
                    return Ok(false);
                }
            }
        }
        let state = self.display_state(target)?;
        let topology = self.state_topology(state.as_ref())?;
        let body = holding_body(&topology, &target.entity);
        let own = body.as_ref().and_then(|body| {
            topology
                .bodies
                .iter()
                .find(|record| &record.id == body)
                .and_then(|record| record.visible)
        });
        let carrier = match &target.entity {
            AppearanceTarget::Tessellation(id) => self
                .model
                .tessellations
                .iter()
                .find(|mesh| &mesh.id == id)
                .and_then(|mesh| match &mesh.of {
                    crate::tessellation::Meshed::Definition { visible, .. } => *visible,
                    _ => None,
                }),
            AppearanceTarget::Record { arena, id } if arena.as_str() == "point_clouds" => self
                .model
                .point_clouds
                .iter()
                .find(|cloud| cloud.id.as_ref() == id)
                .and_then(|cloud| cloud.visible),
            _ => None,
        };
        if own == Some(false) || carrier == Some(false) {
            return Ok(false);
        }
        let mut entities = vec![target.entity.clone()];
        if let Some(body) = body {
            let whole = AppearanceTarget::Body(body);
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
            entities.contains(&bound.entity)
                && matches_state(&bound.state, &bound.path)
                && (bound.path.is_none() || bound.path == target.path)
        };
        if self
            .model
            .appearance_bindings
            .iter()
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
        let hidden = hidden_layers(&self.model.presentation_layers);
        Ok(!self
            .model
            .presentation_layers
            .iter()
            .any(|layer| hidden.contains(&layer.id) && layer.items.iter().any(listed)))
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
        if let Some(record) = in_display_index(target) {
            return Ok(DisplayIndex::of(self).color(record));
        }
        let state = self.display_state(target)?;
        let topology = self.state_topology(state.as_ref())?;
        let own = |entity: &AppearanceTarget| match entity {
            AppearanceTarget::Body(id) => topology
                .bodies
                .iter()
                .find(|record| &record.id == id)
                .and_then(|record| record.color),
            AppearanceTarget::Face(id) => topology
                .faces
                .iter()
                .find(|record| &record.id == id)
                .and_then(|record| record.color),
            AppearanceTarget::Tessellation(id) => self
                .model
                .tessellations
                .iter()
                .find(|mesh| &mesh.id == id)
                .and_then(|mesh| match &mesh.of {
                    crate::tessellation::Meshed::Definition { color, .. } => *color,
                    _ => None,
                }),
            AppearanceTarget::Record { arena, id } if arena.as_str() == "point_clouds" => self
                .model
                .point_clouds
                .iter()
                .find(|cloud| cloud.id.as_ref() == id)
                .and_then(|cloud| cloud.color),
            _ => None,
        };
        let body = holding_body(&topology, &target.entity);
        let inherits = match &target.entity {
            AppearanceTarget::Body(_) | AppearanceTarget::Face(_) => true,
            AppearanceTarget::Tessellation(id) => self.model.tessellations.iter().any(|mesh| {
                &mesh.id == id && matches!(mesh.of, crate::tessellation::Meshed::Definition { .. })
            }),
            AppearanceTarget::Record { arena, .. } => {
                matches!(arena.as_str(), "point_clouds" | "subds")
            }
            AppearanceTarget::Edge(_) | AppearanceTarget::Vertex(_) => {
                body.as_ref().is_some_and(|body| {
                    !face_bodies(&topology)
                        .values()
                        .any(|owner| *owner == Some(body))
                })
            }
            _ => false,
        };
        let body_target = body
            .filter(|_| inherits)
            .map(AppearanceTarget::Body)
            .filter(|body| body != &target.entity);
        let resolver = PathResolver::of(self);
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
        let matches_state = |bound_state: &Option<StateRef>,
                             bound_path: &Option<OccurrencePath>| {
            bound_state == &resolved_target.state
                || (target.state.is_none() && bound_state.is_none() && bound_path.is_some())
        };
        let outer_state = |bound_state: &Option<StateRef>, bound_path: &Option<OccurrencePath>| {
            if target.state.is_some() {
                matches_state(bound_state, bound_path)
            } else {
                bound_state.is_none()
            }
        };
        let owner = self.target_definition(&resolved_target)?;
        let color_of = |id: &crate::ids::AppearanceId| {
            self.model
                .appearances
                .iter()
                .find(|appearance| &appearance.id == id)
                .and_then(|appearance| appearance.base_color)
        };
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
                for binding in &self.model.appearance_bindings {
                    if &binding.target.entity == entity
                        && matches_state(&binding.target.state, &binding.target.path)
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
                                &self.model.product_definitions,
                                level.occurrence,
                            )
                        })
                        .map(|definition| &definition.id)
                };
                if let Some(definition) = definition {
                    for binding in &self.model.appearance_bindings {
                        if binding.target.entity == AppearanceTarget::Definition(definition.clone())
                            && binding.target.path.is_none()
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
                    for binding in &self.model.appearance_bindings {
                        if binding.target.entity == AppearanceTarget::Occurrence(occurrence.clone())
                            && outer_state(&binding.target.state, &binding.target.path)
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
                                        &self.model.product_definitions,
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

    /// The held state that supplies an instance target's geometry.
    fn display_state(
        &self,
        target: &InstanceTarget<AppearanceTarget>,
    ) -> Result<Option<StateRef>, EditError> {
        if target.state.is_some() {
            return Ok(target.state.clone());
        }
        let Some(path) = &target.path else {
            return Ok(None);
        };
        let resolver = PathResolver::of(self);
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
        )?;
        if resolver.passed_over.get() || configuration == scope.active_configuration {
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
            let of = crate::design::refs::Evaluated::State(current.at.clone());
            let Some(evaluation) = self.design.evaluations.iter().find(|evaluation| {
                evaluation.scope == scope.definition
                    && evaluation.configuration == configuration
                    && evaluation.of == of
                    && evaluation.content.is_some()
            }) else {
                continue;
            };
            let records = self.resolved(&evaluation.id)?.records;
            let held = holding_body(&records, &entity)
                .is_some_and(|body| records.bodies.iter().any(|record| record.id == body));
            if held
                || current_body
                    .as_ref()
                    .is_some_and(|body| current.bodies.contains(body))
            {
                return Ok(Some(StateRef {
                    configuration: configuration.clone(),
                    of,
                }));
            }
        }
        Ok(None)
    }

    /// The topology of a state: the current geometry for `None`, else the
    /// resolved records of the evaluation `state` names, empty where it
    /// names none with content.
    fn state_topology(&self, state: Option<&StateRef>) -> Result<Cow<'_, Topology>, EditError> {
        let Some(state) = state else {
            return Ok(Cow::Borrowed(&self.geometry));
        };
        let Some(evaluation) = self.design.evaluations.iter().find(|evaluation| {
            evaluation.configuration == state.configuration
                && evaluation.of == state.of
                && evaluation.content.is_some()
        }) else {
            return Ok(Cow::Owned(Topology::default()));
        };
        Ok(Cow::Owned(self.resolved(&evaluation.id)?.records))
    }
}

impl PathResolver<'_> {
    /// The scope that states an occurrence's design: the scope of the
    /// definition that owns it, else the scope of the step above it, which
    /// spans that definition (§5.1).
    fn owning_scope<'a>(
        &'a self,
        occurrence: &OccurrenceId,
        above: Option<&'a DesignScope>,
    ) -> Option<&'a DesignScope> {
        crate::products::owner(self.definitions, occurrence)
            .and_then(|definition| self.design.design_scope(&definition.id))
            .or(above)
    }

    /// The configuration of its prototype that an occurrence selects,
    /// resolved in the configuration of its scope that applies to it: the
    /// path step's own, else its `OccurrenceDesign.configuration` resolved
    /// through that configuration and then through the arrangements in
    /// force there (§5.1, §5.11).
    fn selected_reference(
        &self,
        level: &Level<'_>,
        stated: Option<&ConfigurationRef>,
    ) -> Result<Option<ConfigurationRef>, EditError> {
        Ok(match (stated, level.scope) {
            (Some(stated), _) => Some(stated.clone()),
            (None, None) => None,
            (None, Some(scope)) => {
                let from = |overrides: &Overrides| {
                    overrides
                        .occurrences
                        .get(level.occurrence)
                        .and_then(|state| state.configuration.clone())
                };
                let arranged = level
                    .arrangements
                    .iter()
                    .find_map(|arrangement| from(&arrangement.overrides));
                let configured = match &level.configuration {
                    Some(configuration) => self
                        .design
                        .configuration_chain(configuration)?
                        .into_iter()
                        .find_map(|state| from(&state.overrides)),
                    None => None,
                };
                arranged.or(configured).or_else(|| {
                    scope
                        .occurrences
                        .get(level.occurrence)
                        .and_then(|design| design.configuration.clone())
                })
            }
        })
    }

    /// The configuration that [`PathResolver::selected_reference`] gives;
    /// `None` where the occurrence selects none, or a configuration by name,
    /// which the document does not hold.
    fn selected_configuration(
        &self,
        level: &Level<'_>,
        stated: Option<&ConfigurationRef>,
    ) -> Result<Option<ConfigurationId>, EditError> {
        Ok(match self.selected_reference(level, stated)? {
            Some(ConfigurationRef::Local(configuration)) => Some(configuration),
            Some(ConfigurationRef::Named(_)) => {
                self.passed_over.set(true);
                None
            }
            None => None,
        })
    }

    /// The configuration of `scope`, the scope that states the design of an
    /// occurrence below `parent`, that applies to that occurrence: where
    /// `scope` is the scope of `parent`'s prototype, the configuration
    /// `parent` selects of it, else that scope's active one; otherwise the
    /// configuration that applies to `parent`.
    fn applies_below(
        &self,
        parent: &Level<'_>,
        stated: Option<&ConfigurationRef>,
        scope: Option<&DesignScope>,
    ) -> Result<Option<ConfigurationId>, EditError> {
        let Some(scope) = scope.filter(|scope| &scope.definition == parent.prototype) else {
            if stated.is_some() || !matches!(self.selected_configuration(parent, None), Ok(None)) {
                self.passed_over.set(true);
            }
            return Ok(parent.configuration.clone());
        };
        if scope.unstated.is_some() {
            self.passed_over.set(true);
        }
        match self.selected_configuration(parent, stated)? {
            Some(selected) if self.holds(scope, &selected) => Ok(Some(selected)),
            other => {
                if other.is_some() {
                    self.passed_over.set(true);
                }
                Ok(scope.active_configuration.clone())
            }
        }
    }

    /// Whether `configuration` is a configuration of `scope`.
    fn holds(&self, scope: &DesignScope, configuration: &ConfigurationId) -> bool {
        self.design
            .configurations
            .iter()
            .any(|candidate| &candidate.id == configuration && candidate.scope == scope.definition)
    }

    /// Whether `configuration` resolves through its parents and is a
    /// configuration of `scope`; no configuration applies in every scope.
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

    /// Whether a scope entry, or an override of a configuration or an
    /// arrangement, states a value for `occurrence`.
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

    /// What the instance at `path` shows, where the path establishes it: the
    /// prototype in force at its last occurrence, the scope of that
    /// prototype (its own, else the scope of its occurrence, which spans
    /// it), and the configuration of that scope that the instance selects,
    /// each occurrence resolved as [`PathResolver::levels`] resolves it.
    /// `None` where the path does not establish it: an empty path; a step
    /// that is `Native` or states a configuration; an occurrence that the
    /// document holds other than once, that no definition owns, or that the
    /// prototype in force above it does not own; an occurrence whose scope
    /// is not established and that a record states a value for; a
    /// configuration that does not resolve or is not one of the scope it
    /// applies in; and a selection that resolution passes over.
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
            if !once
                || !owned
                || !scoped
                || !self.applies_in(level.scope, level.configuration.as_ref())
            {
                return None;
            }
            above = Some(level.prototype);
        }
        let last = levels.last()?;
        let scope = self.design.design_scope(last.prototype).or(last.scope)?;
        let configuration = self.applies_below(last, None, Some(scope)).ok()?;
        (!self.passed_over.get() && self.applies_in(Some(scope), configuration.as_ref())).then_some(
            Selected {
                prototype: last.prototype,
                scope,
                configuration,
            },
        )
    }

    /// The arrangements in force in the configuration of an occurrence's
    /// scope that applies to it.
    fn in_force_at(&self, level: &Level<'_>) -> Result<Vec<&Arrangement>, EditError> {
        let Some(scope) = level.scope else {
            return Ok(Vec::new());
        };
        self.design
            .arrangements_in_force(&scope.definition, level.configuration.as_ref())
    }

    /// Resolves every occurrence of a path, outermost first; `None` where a
    /// step is `Native` or names an occurrence the document does not hold.
    fn resolve_path(&self, path: &OccurrencePath) -> Result<Option<Vec<InstanceState>>, EditError> {
        let Some((levels, ids)) = self.levels(path)? else {
            return Ok(None);
        };
        let mut resolved = Vec::with_capacity(levels.len());
        for at in 0..levels.len() {
            resolved.push(self.resolve_level(&levels, &ids, at)?);
        }
        Ok(Some(resolved))
    }

    /// Each occurrence of a path, outermost first, with the scope that
    /// states its design, the configuration of that scope that applies to
    /// it, its prototype in force there, and the arrangements in force for
    /// it; `None` where a step is `Native` or names an occurrence the
    /// document does not hold.
    fn levels<'x>(&'x self, path: &'x OccurrencePath) -> Result<Option<Levels<'x>>, EditError> {
        let Some(ids) = occurrence_ids(path) else {
            return Ok(None);
        };
        let mut levels: Vec<Level<'_>> = Vec::with_capacity(ids.len());
        for (at, occurrence) in ids.iter().enumerate() {
            let Some(record) = self
                .occurrences
                .iter()
                .find(|record| &record.id == *occurrence)
            else {
                return Ok(None);
            };
            let parent = levels.last();
            let scope =
                self.owning_scope(occurrence, parent.map_or(self.outer, |level| level.scope));
            let requested = scope.and_then(|scope| self.requested_in(scope));
            let configuration = match parent {
                _ if requested.is_some() => requested,
                None => scope.and_then(|scope| scope.active_configuration.clone()),
                Some(parent) => {
                    self.applies_below(parent, path.0[at - 1].configuration.as_ref(), scope)?
                }
            };
            let prototype = self.prototype_in_force(occurrence, record, configuration.as_ref())?;
            levels.push(Level {
                occurrence,
                record,
                scope,
                configuration,
                prototype,
                arrangements: Vec::new(),
            });
            levels[at].arrangements = self.arranged_for(&levels, &ids, at)?;
        }
        Ok(Some((levels, ids)))
    }

    /// The prototype of an occurrence in `configuration`, the configuration
    /// of its scope that applies to it: the `prototype` of its override in
    /// that configuration, else in its parent's, else its base prototype
    /// (§5.11). An arrangement's override states no prototype (part 10).
    fn prototype_in_force<'a>(
        &'a self,
        occurrence: &OccurrenceId,
        record: &'a Occurrence,
        configuration: Option<&ConfigurationId>,
    ) -> Result<&'a ProductDefinitionId, EditError> {
        let Some(configuration) = configuration else {
            return Ok(&record.prototype);
        };
        Ok(self
            .design
            .configuration_chain(configuration)?
            .into_iter()
            .find_map(|state| {
                state
                    .overrides
                    .occurrences
                    .get(occurrence)
                    .and_then(|entry| entry.prototype.as_ref())
            })
            .unwrap_or(&record.prototype))
    }

    /// Resolves the occurrence at `at` of a path whose levels are `levels`.
    fn resolve_level(
        &self,
        levels: &[Level<'_>],
        ids: &[&OccurrenceId],
        at: usize,
    ) -> Result<InstanceState, EditError> {
        let level = &levels[at];
        let mut configured = InstanceState::default();
        if let Some(configuration) = &level.configuration {
            for state in self.design.configuration_chain(configuration)? {
                if let Some(entry) = state.overrides.occurrences.get(level.occurrence) {
                    configured = configured.or(entry.into());
                }
            }
        }
        let mut arranged = InstanceState::default();
        for arrangement in &level.arrangements {
            if let Some(entry) = arrangement.overrides.occurrences.get(level.occurrence) {
                arranged = arranged.or(entry.into());
            }
        }
        let posed = InstanceState {
            transform: self.current_pose(levels, ids, at),
            ..InstanceState::default()
        };
        Ok(posed
            .or(self.nested_for(levels, ids, at)?)
            .or(arranged)
            .or(configured)
            .or(level.record.into()))
    }

    /// The nested overrides that the occurrences above the one at `at` state
    /// for it, per field: for one occurrence above, its configuration's entry
    /// before its parent's resolved entry before its base list's; across
    /// them the outermost occurrence's value holds (§4, §5.11).
    fn nested_for(
        &self,
        levels: &[Level<'_>],
        ids: &[&OccurrenceId],
        at: usize,
    ) -> Result<InstanceState, EditError> {
        let mut nested = InstanceState::default();
        for above in 0..at {
            let below = &ids[above + 1..=at];
            let outer = &levels[above];
            for arrangement in &outer.arrangements {
                if let Some(entry) = arrangement.overrides.occurrences.get(outer.occurrence) {
                    for entry in entry
                        .nested
                        .iter()
                        .filter(|entry| names(&entry.path, below))
                    {
                        nested = nested.or(entry.into());
                    }
                }
            }
            if let Some(configuration) = &outer.configuration {
                for state in self.design.configuration_chain(configuration)? {
                    let entries = state
                        .overrides
                        .occurrences
                        .get(outer.occurrence)
                        .map(|entry| entry.nested.as_slice())
                        .unwrap_or_default();
                    for entry in entries.iter().filter(|entry| names(&entry.path, below)) {
                        nested = nested.or(entry.into());
                    }
                }
            }
            for entry in outer
                .record
                .overrides
                .iter()
                .filter(|entry| names(&entry.path, below))
            {
                nested = nested.or(entry.into());
            }
        }
        Ok(nested)
    }

    /// The arrangements in force for the occurrence at `at`, whose outer
    /// levels hold theirs: per kind, where its scope is its parent's
    /// prototype, the one a `nested` entry of an arrangement in force above
    /// names for the parent instance, the outermost entry first, else the one
    /// its parent occurrence uses for the prototype; else the one in force
    /// in the configuration that applies to it (§4, §5.1, §5.11).
    fn arranged_for<'a>(
        &'a self,
        levels: &[Level<'a>],
        ids: &[&OccurrenceId],
        at: usize,
    ) -> Result<Vec<&'a Arrangement>, EditError> {
        let level = &levels[at];
        let mut in_force: Vec<&Arrangement> = Vec::new();
        if let (Some(parent), Some(scope)) = (at.checked_sub(1).map(|up| &levels[up]), level.scope)
        {
            if &scope.definition == parent.prototype {
                for (outer, holder) in levels[..at].iter().enumerate() {
                    let Some(from) = holder.scope.and_then(|holder| {
                        (0..=outer)
                            .rev()
                            .find(|&start| self.owned_by(ids[start], &holder.definition))
                    }) else {
                        continue;
                    };
                    let instance = &ids[from..at];
                    let chosen = holder
                        .arrangements
                        .iter()
                        .flat_map(|arrangement| &arrangement.nested)
                        .filter(|entry| names(&entry.path, instance))
                        .map(|entry| &entry.arrangement);
                    for reference in chosen {
                        match self.arrangement_of(reference, scope) {
                            Some(arrangement) => {
                                if !in_force.iter().any(|held| held.replaces(arrangement)) {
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
                            if !in_force.iter().any(|held| held.replaces(arrangement)) {
                                in_force.push(arrangement);
                            }
                        }
                        None => self.passed_over.set(true),
                    }
                }
            }
        }
        for arrangement in self.in_force_at(level)? {
            if !in_force.iter().any(|held| held.replaces(arrangement)) {
                in_force.push(arrangement);
            }
        }
        Ok(in_force)
    }

    /// The arrangement of `scope` that `reference` names; `None` for one
    /// named by name or one the scope does not hold.
    fn arrangement_of(
        &self,
        reference: &ArrangementRef,
        scope: &DesignScope,
    ) -> Option<&Arrangement> {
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
        if level.configuration != scope.active_configuration {
            return None;
        }
        let from = (0..=at)
            .rev()
            .find(|&start| self.owned_by(ids[start], &scope.definition))?;
        let key = &ids[from..=at];
        scope
            .current
            .iter()
            .flat_map(|current| &current.poses)
            .find(|(path, _)| names(path, key))
            .map(|(_, pose)| *pose)
    }

    /// Whether `definition` lists `occurrence` among the occurrences it owns.
    fn owned_by(&self, occurrence: &OccurrenceId, definition: &ProductDefinitionId) -> bool {
        crate::products::owner(self.definitions, occurrence)
            .is_some_and(|owner| &owner.id == definition)
    }
}

/// The body that holds an entity in `topology`.
fn face_bodies(
    topology: &Topology,
) -> std::collections::BTreeMap<&crate::ids::FaceId, Option<&BodyId>> {
    let mut regions = std::collections::BTreeMap::new();
    for region in &topology.regions {
        regions.entry(&region.id).or_insert(&region.body);
    }
    let mut shells = std::collections::BTreeMap::new();
    for shell in &topology.shells {
        shells
            .entry(&shell.id)
            .or_insert(regions.get(&shell.region).copied());
    }
    let mut faces = std::collections::BTreeMap::new();
    for face in &topology.faces {
        faces
            .entry(&face.id)
            .or_insert(shells.get(&face.shell).copied().flatten());
    }
    faces
}

fn holding_body(topology: &Topology, entity: &AppearanceTarget) -> Option<BodyId> {
    let of_shell = |shell: &crate::topology::Shell| {
        topology
            .regions
            .iter()
            .find(|region| region.id == shell.region)
            .map(|region| region.body.clone())
    };
    let of_face = |face: &crate::ids::FaceId| {
        let shell = &topology
            .faces
            .iter()
            .find(|record| &record.id == face)?
            .shell;
        let shell = topology.shells.iter().find(|record| &record.id == shell)?;
        of_shell(shell)
    };
    let of_edge = |edge: &crate::ids::EdgeId| {
        if let Some(shell) = topology
            .shells
            .iter()
            .find(|shell| shell.wire_edges().any(|id| id == edge))
        {
            return of_shell(shell);
        }
        let coedge = topology
            .coedges
            .iter()
            .find(|record| &record.edge == edge)?;
        let face = &topology
            .loops
            .iter()
            .find(|record| record.id == coedge.owner_loop)?
            .face;
        of_face(face)
    };
    match entity {
        AppearanceTarget::Body(body) => Some(body.clone()),
        AppearanceTarget::Face(face) => of_face(face),
        AppearanceTarget::Edge(edge) => of_edge(edge),
        AppearanceTarget::Vertex(vertex) => topology
            .shells
            .iter()
            .find(|shell| shell.free_vertices().any(|id| id == vertex))
            .and_then(of_shell)
            .or_else(|| {
                let faces = face_bodies(topology);
                let mut loops = std::collections::BTreeMap::new();
                for record in &topology.loops {
                    loops.entry(&record.id).or_insert(&record.face);
                }
                let mut owners = std::collections::BTreeMap::new();
                let mut regions = std::collections::BTreeMap::new();
                for region in &topology.regions {
                    regions.entry(&region.id).or_insert(&region.body);
                }
                for shell in &topology.shells {
                    let body = regions.get(&shell.region).copied();
                    for edge in shell.wire_edges() {
                        owners.entry(edge).or_insert(body);
                    }
                }
                for record in &topology.coedges {
                    owners.entry(&record.edge).or_insert_with(|| {
                        let face = loops.get(&record.owner_loop)?;
                        faces.get(*face).copied().flatten()
                    });
                }
                topology
                    .edges
                    .iter()
                    .filter(|record| record.vertices().any(|end| end == vertex))
                    .find_map(|record| owners.get(&record.id).copied().flatten().cloned())
            }),
        AppearanceTarget::Record { arena, id } if arena.as_str() == "subds" => topology
            .shells
            .iter()
            .find(|shell| shell.subds().any(|subd| subd.as_ref() == id))
            .and_then(of_shell),
        _ => None,
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The positions of §5.3 and the instance-target `state` of §8.
//!
//! `After(Container(c))` of an ordered container `c` is the state at `c`'s
//! rollback position, so an evaluation's `of`, a state base (of an
//! evaluation or of a process state), a current state, and a `StateRef` name
//! that state through its member: `After` the nearest feature of `c` before
//! the rollback, else `Start(c)`. A target into a state that `state: None`
//! reaches has `state: None` (§8): with no path, a current state of its
//! scope in the active configuration; with a path, a current state's
//! position in the configuration of that scope that the path's instance
//! selects, which is the current geometry where that configuration is the
//! active one and that configuration's evaluation there otherwise. Where the
//! document does not establish what `None` reaches, the target keeps its
//! `state`, and validation reports neither spelling.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;

use crate::declared_measures::DeclaredTarget;
use crate::design::container::Container;
use crate::design::edit::effective::PathResolver;
use crate::design::evaluation::StateBase;
use crate::design::ids::ConfigurationId;
use crate::design::ids::ContainerId;
use crate::design::refs::{Evaluated, InState, Member, Position, StateRef};
use crate::design::selection::OccurrencePath;
use crate::document::{CadIr, Design, Model, Process};
use crate::ids::ProductDefinitionId;
use crate::physics::solver::SolverValue;
use crate::pmi::{PmiDefinition, PmiDimensionKind, PmiTarget};
use crate::presentation::{PresentationItem, PresentationLayer};
use crate::process::state::ProcessBase;
use crate::references::InstanceTarget;
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use crate::tessellation::Tessellation;

/// What the position and target rules read of the design, gathered before
/// any record changes.
#[derive(Debug, Default)]
pub(crate) struct States {
    /// The position each ordered container's `After(Container(c))` names,
    /// by the container's id.
    rollbacks: BTreeMap<String, Position>,
    /// The scope that holds each member, by its definition's id.
    scopes: BTreeMap<Member, String>,
    /// The active configuration of each scope and the positions of its
    /// current states, in their one spelling.
    current: BTreeMap<String, (Option<ConfigurationId>, Vec<Position>)>,
    /// Whether every arrangement that a scope or a configuration puts in
    /// force is an arrangement of that scope.
    arrangements_resolve: bool,
}

/// Visits every instance target of the model-class records (§8): the
/// targets of appearance bindings, attributes, PMI, presentation layers,
/// physics and solver records, and what a view or a projection group shows.
/// `$visit` takes the id of the record that holds the target and the target,
/// borrowed with `$mutability`; `$definition_targets` lists the targets of a
/// PMI definition, and `$layer_items` visits the items of a layer, with the
/// same borrow.
macro_rules! instance_targets {
    ($model:expr, $visit:ident, $definition_targets:ident, $layer_items:ident $(, $mutability:tt)?) => {{
        let model = $model;
        for record in & $($mutability)? model.appearance_bindings {
            $visit.visit(record.id.as_str(), & $($mutability)? record.target);
        }
        for record in & $($mutability)? model.attributes {
            $visit.visit(record.id.as_str(), & $($mutability)? record.target);
        }
        for annotation in & $($mutability)? model.pmi {
            let owner = annotation.id.as_str();
            for target in & $($mutability)? annotation.targets {
                $visit.visit(owner, target);
            }
            for target in $definition_targets(& $($mutability)? annotation.definition) {
                $visit.visit(owner, target);
            }
        }
        for layer in & $($mutability)? model.presentation_layers {
            $layer_items(layer, |owner, item| $visit.visit(owner, item));
        }
        for record in & $($mutability)? model.mass_properties {
            $visit.visit(record.id.as_str(), & $($mutability)? record.target);
        }
        for record in & $($mutability)? model.rigid_bodies {
            $visit.visit(record.id.as_str(), & $($mutability)? record.target);
        }
        for record in & $($mutability)? model.colliders {
            $visit.visit(record.id.as_str(), & $($mutability)? record.target);
        }
        for record in & $($mutability)? model.articulations {
            $visit.visit(record.id.as_str(), & $($mutability)? record.root);
        }
        for settings in & $($mutability)? model.solver_settings {
            let owner = settings.id.as_str();
            $visit.visit(owner, & $($mutability)? settings.target);
            for (_, value) in & $($mutability)? settings.values {
                if let SolverValue::Targets { targets } = value {
                    for target in targets {
                        $visit.visit(owner, target);
                    }
                }
            }
        }
        for drawing in & $($mutability)? model.drawings {
            let owner = drawing.id.as_str();
            match & $($mutability)? drawing.definition {
                crate::drawings::DrawingDefinition::View(view) => {
                    for target in & $($mutability)? view.shows {
                        $visit.visit(owner, target);
                    }
                }
                crate::drawings::DrawingDefinition::ProjectionGroup(group) => {
                    for target in & $($mutability)? group.shows {
                        $visit.visit(owner, target);
                    }
                }
                _ => {}
            }
        }
    }};
}

/// Visits every instance target of `model` (see [`instance_targets`]).
pub(crate) fn each_target(
    model: &Model,
    visit: impl FnMut(&str, Option<&OccurrencePath>, &Option<StateRef>),
) {
    let mut visit = TargetReader(visit);
    instance_targets!(model, visit, definition_targets, layer_items);
}

/// Visits every instance target of `model`, its `state` mutably.
pub(crate) fn each_target_state_mut(
    model: &mut Model,
    visit: impl FnMut(&str, Option<&OccurrencePath>, &mut Option<StateRef>),
) {
    let mut visit = TargetWriter(visit);
    instance_targets!(model, visit, definition_targets_mut, layer_items_mut, mut);
}

struct TargetReader<F>(F);
impl<F: FnMut(&str, Option<&OccurrencePath>, &Option<StateRef>)> TargetReader<F> {
    fn visit<E>(&mut self, owner: &str, target: &InstanceTarget<E>) {
        (self.0)(owner, target.path.as_ref(), &target.state);
    }
}

struct TargetWriter<F>(F);
impl<F: FnMut(&str, Option<&OccurrencePath>, &mut Option<StateRef>)> TargetWriter<F> {
    fn visit<E>(&mut self, owner: &str, target: &mut InstanceTarget<E>) {
        (self.0)(owner, target.path.as_ref(), &mut target.state);
    }
}

struct TargetEntityReader<F> {
    visit: F,
    error: Option<serde_json::Error>,
}
impl<F: FnMut(&str, &serde_json::Value, Option<&OccurrencePath>, &Option<StateRef>)>
    TargetEntityReader<F>
{
    fn visit<E: serde::Serialize>(&mut self, owner: &str, target: &InstanceTarget<E>) {
        if self.error.is_some() || target.state.is_none() {
            return;
        }
        match crate::hash::finite_json::to_json_value(&target.entity) {
            Ok(entity) => (self.visit)(owner, &entity, target.path.as_ref(), &target.state),
            Err(error) => self.error = Some(error),
        }
    }
}

pub(crate) fn each_target_entity(
    model: &Model,
    visit: impl FnMut(&str, &serde_json::Value, Option<&OccurrencePath>, &Option<StateRef>),
) -> Result<(), serde_json::Error> {
    let mut visit = TargetEntityReader { visit, error: None };
    instance_targets!(model, visit, definition_targets, layer_items);
    match visit.error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

struct TargetPlacer<'c, F> {
    ctx: &'c DecodeContext<'c>,
    held: F,
    result: Result<(), CodecError>,
}

impl<'s, F: Fn(Option<&OccurrencePath>, &str) -> Option<InState<'s>>> TargetPlacer<'_, F> {
    fn visit<E: RewriteIdentities + Clone>(&mut self, _: &str, target: &mut InstanceTarget<E>) {
        if self.result.is_ok() && target.state.is_none() {
            self.result = self.place(target);
        }
    }

    fn place<E: RewriteIdentities + Clone>(
        &self,
        target: &mut InstanceTarget<E>,
    ) -> Result<(), CodecError> {
        let path = target.path.as_ref();
        let mut state = None;
        let mut alike = true;
        let mut renamed = false;
        target
            .entity
            .visit_identity_references(self.ctx, &mut |id| {
                let held = (self.held)(path, id);
                renamed |= held.is_some_and(|held| held.id.is_some());
                let held = held.map(|held| held.state);
                alike &= held.is_some() && (state.is_none() || state == held);
                state = held;
                Ok(())
            })?;
        let Some(state) = state.filter(|_| alike) else {
            return Ok(());
        };
        if renamed {
            target.entity = rename(self.ctx, target.entity.clone(), |id| (self.held)(path, id))?;
        }
        target.state = Some(state.clone());
        Ok(())
    }
}

/// `record` with the id in its state on each record that it names.
fn rename<'s, E: RewriteIdentities>(
    ctx: &DecodeContext<'_>,
    record: E,
    held: impl Fn(&str) -> Option<InState<'s>>,
) -> Result<E, CodecError> {
    let mut map = IdentityMap::new(|id| {
        let renamed = held(id).and_then(|held| held.id);
        Ok(renamed.unwrap_or(id).to_owned())
    });
    let record = record.rewrite_identities(ctx, &mut map)?;
    map.finish()?;
    Ok(record)
}

/// Names the state that holds it on each instance target and each
/// tessellation of `model` that names no state (§8), and the id there of
/// each record that the target or the tessellation names. `held` gives them
/// for the path of a target and the id of a record it names; a target
/// stays as it is where its records have no state or several. A tessellation
/// goes with its own id, else with the body it displays, and a target on it
/// goes with the tessellation.
pub(crate) fn place_in_states<'s>(
    model: &mut Model,
    held: impl Fn(Option<&OccurrencePath>, &str) -> Option<InState<'s>>,
) -> Result<(), CodecError> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)?;
    let mut meshes = HashMap::new();
    let place = |mut mesh: Tessellation| {
        let of = || held(None, mesh.of.body()?.as_str());
        let placed = held(None, mesh.id.as_str()).or_else(of);
        let Some(InState { state, .. }) = placed.filter(|_| mesh.state.is_none()) else {
            return Ok(mesh);
        };
        mesh = rename(&ctx, mesh, |id| held(None, id))?;
        mesh.state = Some(state.clone());
        meshes.insert(mesh.id.as_str().to_owned(), InState { state, id: None });
        Ok(mesh)
    };
    model.tessellations = std::mem::take(&mut model.tessellations)
        .into_iter()
        .map(place)
        .collect::<Result<_, CodecError>>()?;
    let mut visit = TargetPlacer {
        ctx: &ctx,
        held: |path: Option<&OccurrencePath>, id: &str| {
            held(path, id).or_else(|| match path {
                None => meshes.get(id).copied(),
                Some(_) => None,
            })
        },
        result: Ok(()),
    };
    instance_targets!(model, visit, definition_targets_mut, layer_items_mut, mut);
    visit.result
}

impl CadIr {
    /// Names, on each instance target and each tessellation of the model
    /// that names no state, the state and the ids that `held` gives for the
    /// ids of the records it names (§8): for a decoder that moves those
    /// records out of the current geometry. A target with a path stays as it
    /// is, since the instance there selects its configuration.
    ///
    /// # Errors
    ///
    /// Returns a codec error where a target cannot be read.
    pub fn place_targets_in_states<'s>(
        &mut self,
        held: impl Fn(&str) -> Option<InState<'s>>,
    ) -> Result<(), CodecError> {
        place_in_states(&mut self.model, |path, id| match path {
            None => held(id),
            Some(_) => None,
        })
    }
}

/// The instance targets a PMI definition holds: a datum target's basis, the
/// steps of a curve-length path, and the boundaries and end of each
/// tolerance-zone projection.
fn definition_targets(definition: &PmiDefinition) -> Vec<&InstanceTarget<PmiTarget>> {
    match definition {
        PmiDefinition::DatumTarget { basis, .. } => basis.iter().collect(),
        PmiDefinition::GeometricTolerance { zones, .. } => zones
            .iter()
            .flat_map(|zone| &zone.projections)
            .flat_map(crate::pmi::zones::ToleranceProjection::targets)
            .collect(),
        PmiDefinition::Dimension(dimension) => match &dimension.dimension {
            PmiDimensionKind::CurveLength { path } => path.iter().collect(),
            _ => Vec::new(),
        },
        PmiDefinition::Datum { .. }
        | PmiDefinition::DatumSystem { .. }
        | PmiDefinition::Presentation(_) => Vec::new(),
    }
}

/// [`definition_targets`], borrowed mutably.
fn definition_targets_mut(definition: &mut PmiDefinition) -> Vec<&mut InstanceTarget<PmiTarget>> {
    match definition {
        PmiDefinition::DatumTarget { basis, .. } => basis.iter_mut().collect(),
        PmiDefinition::GeometricTolerance { zones, .. } => zones
            .iter_mut()
            .flat_map(|zone| &mut zone.projections)
            .flat_map(|projection| projection.boundaries.iter_mut().chain(&mut projection.end))
            .collect(),
        PmiDefinition::Dimension(dimension) => match &mut dimension.dimension {
            PmiDimensionKind::CurveLength { path } => path.iter_mut().collect(),
            _ => Vec::new(),
        },
        PmiDefinition::Datum { .. }
        | PmiDefinition::DatumSystem { .. }
        | PmiDefinition::Presentation(_) => Vec::new(),
    }
}

/// Visits each item of `layer` with the layer's id.
fn layer_items(
    layer: &PresentationLayer,
    mut visit: impl FnMut(&str, &InstanceTarget<PresentationItem>),
) {
    for item in &layer.items {
        visit(layer.id.as_str(), item);
    }
}

/// [`layer_items`], borrowed mutably.
fn layer_items_mut(
    layer: &mut PresentationLayer,
    mut visit: impl FnMut(&str, &mut InstanceTarget<PresentationItem>),
) {
    let owner = layer.id.clone();
    layer.each_item_mut(|item| visit(owner.as_str(), item));
}

/// What `state: None` reaches for an instance target of one document.
pub(crate) struct Reach<'a> {
    states: &'a States,
    ir: &'a CadIr,
    resolver: PathResolver<'a>,
    /// The definitions each scope spans (§5.1), by the scope's definition,
    /// as far as they were read.
    spans: RefCell<HashMap<String, BTreeSet<String>>>,
}

impl<'a> Reach<'a> {
    pub(crate) fn new(states: &'a States, ir: &'a CadIr) -> Self {
        Self {
            states,
            ir,
            resolver: PathResolver::of(ir),
            spans: RefCell::new(HashMap::new()),
        }
    }

    /// Whether a target at `path` reaches the state `state` names, spelled
    /// through its member, with `state: None` (§8): `state` names a current
    /// state's position in the scope that holds it, and its configuration
    /// (where it states none, the scope's active one) is the configuration
    /// that applies there: the scope's active one with no path, else the one
    /// that the path's instance selects (see [`Reach::shown`]).
    pub(crate) fn reached(&self, path: Option<&OccurrencePath>, state: &StateRef) -> bool {
        let Evaluated::State(position) = &state.of else {
            return false;
        };
        let member = match position {
            Position::Start(container) => Member::Container(container.clone()),
            Position::After(member) => member.clone(),
        };
        let Some((holder, (active, positions))) = self
            .states
            .scopes
            .get(&member)
            .and_then(|scope| Some((scope, self.states.current.get(scope)?)))
        else {
            return false;
        };
        if !positions.contains(position) {
            return false;
        }
        let named = state.configuration.as_ref().or(active.as_ref());
        match path {
            None => named == active.as_ref(),
            Some(path) => self.shows(path, holder, named),
        }
    }

    /// Whether the instance at `path` shows `configuration` of scope
    /// `holder`, where the document establishes what it shows: every
    /// arrangement put in force resolves, the path resolves as
    /// [`PathResolver::selected`] states, and the prototype in force at its
    /// last occurrence is `holder`'s definition, or a definition that
    /// `holder`'s scope spans and that has no scope of its own.
    fn shows(
        &self,
        path: &OccurrencePath,
        holder: &str,
        configuration: Option<&ConfigurationId>,
    ) -> bool {
        if !self.states.arrangements_resolve {
            return false;
        }
        let Some(selected) = self.resolver.selected(path) else {
            return false;
        };
        selected.scope.definition.as_str() == holder
            && (selected.prototype == &selected.scope.definition
                || self.spans(&selected.scope.definition, selected.prototype))
            && selected.configuration.as_ref() == configuration
    }

    /// Whether the scope of `scope` spans `definition`.
    fn spans(&self, scope: &ProductDefinitionId, definition: &ProductDefinitionId) -> bool {
        self.spans
            .borrow_mut()
            .entry(scope.as_str().to_owned())
            .or_insert_with(|| {
                self.ir
                    .spanned_definitions(scope)
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            })
            .contains(definition.as_str())
    }
}

impl States {
    pub(crate) fn new(design: &Design) -> Self {
        let containers: BTreeMap<&str, &Container> = design
            .containers
            .iter()
            .map(|container| (container.id().as_str(), container))
            .collect();
        let rollbacks = design
            .containers
            .iter()
            .filter_map(|container| {
                container
                    .rollback_position()
                    .map(|position| (container.id().as_str().to_owned(), position))
            })
            .collect();
        let arrangements: std::collections::HashSet<_> = design
            .arrangements
            .iter()
            .map(|record| (&record.id, &record.scope))
            .collect();
        let arrangements_resolve = design
            .scopes
            .iter()
            .flat_map(|scope| {
                scope
                    .active_arrangements
                    .iter()
                    .map(move |id| (id, &scope.definition))
            })
            .chain(design.configurations.iter().flat_map(|configuration| {
                configuration
                    .active_arrangements
                    .iter()
                    .map(move |id| (id, &configuration.scope))
            }))
            .all(|pair| arrangements.contains(&pair));
        let mut states = Self {
            rollbacks,
            scopes: BTreeMap::new(),
            current: BTreeMap::new(),
            arrangements_resolve,
        };
        for scope in &design.scopes {
            let definition = scope.definition.as_str();
            let mut stack: Vec<&str> = scope.roots.iter().map(ContainerId::as_str).collect();
            let mut seen = BTreeSet::new();
            while let Some(id) = stack.pop() {
                if !seen.insert(id) {
                    continue;
                }
                let Some(container) = containers.get(id) else {
                    continue;
                };
                states
                    .scopes
                    .entry(Member::Container(container.id().clone()))
                    .or_insert_with(|| definition.to_owned());
                let members: Vec<&Member> = match container {
                    Container::Ordered { members, .. } => members.iter().collect(),
                    Container::Unordered { members, .. } | Container::Unstated { members, .. } => {
                        members.iter().collect()
                    }
                };
                for member in members {
                    states
                        .scopes
                        .entry(member.clone())
                        .or_insert_with(|| definition.to_owned());
                    if let Member::Container(inner) = member {
                        stack.push(inner.as_str());
                    }
                }
            }
            let positions = scope
                .current
                .iter()
                .map(|current| {
                    let mut at = current.at.clone();
                    states.position(&mut at);
                    at
                })
                .collect();
            states.current.insert(
                definition.to_owned(),
                (scope.active_configuration.clone(), positions),
            );
        }
        states
    }

    /// Spells a position through its member.
    fn position(&self, position: &mut Position) {
        if let Position::After(Member::Container(container)) = position {
            if let Some(rollback) = self.rollbacks.get(container.as_str()) {
                *position = rollback.clone();
            }
        }
    }

    pub(crate) fn state_ref(&self, state: &mut StateRef) {
        if let Evaluated::State(position) = &mut state.of {
            self.position(position);
        }
    }

    /// Spells every evaluation's `of`, every state base, and every current
    /// state's position through its member.
    pub(super) fn normalize_design(&self, design: &mut Design) {
        for evaluation in &mut design.evaluations {
            if let Evaluated::State(position) = &mut evaluation.of {
                self.position(position);
            }
            if let Some(content) = &mut evaluation.content {
                if let StateBase::Current(position) = &mut content.base {
                    self.position(position);
                }
            }
        }
        for scope in &mut design.scopes {
            for current in &mut scope.current {
                self.position(&mut current.at);
            }
        }
    }

    /// Spells the design state base of every process state through its
    /// member.
    pub(super) fn normalize_process(&self, process: &mut Process) {
        for state in &mut process.states {
            if let Some(content) = &mut state.content {
                if let ProcessBase::Design(StateBase::Current(position)) = &mut content.base {
                    self.position(position);
                }
            }
        }
    }

    /// Spells every `StateRef` of the model records through its member, and
    /// clears each instance target's `state` that `state: None` reaches
    /// (see [`Reach::reached`]).
    pub(super) fn normalize_model(&self, ir: &mut CadIr) {
        if self.rollbacks.is_empty() && self.current.is_empty() {
            return;
        }
        each_target_state_mut(&mut ir.model, |_, _, state| {
            if let Some(state) = state {
                self.state_ref(state);
            }
        });
        for tessellation in &mut ir.model.tessellations {
            if let Some(state) = &mut tessellation.state {
                self.state_ref(state);
            }
        }
        for measure in &mut ir.model.declared_measures {
            if let DeclaredTarget::State(state) = &mut measure.target {
                self.state_ref(state);
            }
        }
        let reached = {
            let reach = Reach::new(self, ir);
            let mut reached = Vec::new();
            each_target(&ir.model, |_, path, state| {
                reached.push(
                    state
                        .as_ref()
                        .is_some_and(|state| reach.reached(path, state)),
                );
            });
            reached
        };
        let mut reached = reached.into_iter();
        each_target_state_mut(&mut ir.model, |_, _, state| {
            if reached.next() == Some(true) {
                *state = None;
            }
        });
    }
}

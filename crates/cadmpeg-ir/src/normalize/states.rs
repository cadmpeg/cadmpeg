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

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;

use crate::declared_measures::DeclaredTarget;
use crate::design::container::Container;
use crate::design::evaluation::StateBase;
use crate::design::ids::ConfigurationId;
use crate::design::ids::ContainerId;
use crate::design::refs::{Evaluated, InState, Member, Position, StateRef};
use crate::design::selection::OccurrencePath;
use crate::document::{CadIr, Design, Model, Process};
use crate::ids::{Identity, IdentityError, ProductDefinitionId};
use crate::nodes::{Entity, Look, Nodes, RecordLook, Visit};
use crate::process::state::ProcessBase;
use crate::queries::effective::PathResolver;
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use crate::tessellation::Tessellation;

#[derive(Debug, Default)]
pub struct States {
    rollbacks: BTreeMap<String, Position>,
    scopes: BTreeMap<Member, String>,
    current: BTreeMap<String, (Option<ConfigurationId>, Vec<Position>)>,
    arrangements_resolve: bool,
}

/// The path of an instance target and, in `state`, its state, as the walk
/// hands them over.
fn path_and_state<'t>(
    path: &'t dyn Any,
    state: &'t dyn Any,
) -> Option<(Option<&'t OccurrencePath>, &'t Option<StateRef>)> {
    Some((
        path.downcast_ref::<Option<OccurrencePath>>()?.as_ref(),
        state.downcast_ref::<Option<StateRef>>()?,
    ))
}

/// The instance targets of the records of a model (§8), found by their type.
struct ReadTargets<'o, F> {
    owner: &'o str,
    visit: F,
}

impl<F> Look for ReadTargets<'_, F>
where
    F: FnMut(&str, Option<(&str, &str)>, Option<&OccurrencePath>, &Option<StateRef>),
{
    fn target<E: Entity, P: Nodes, S: Nodes>(
        &mut self,
        entity: &E,
        path: &Option<P>,
        state: &Option<S>,
    ) -> bool {
        if let Some((path, state)) = path_and_state(path, state) {
            (self.visit)(self.owner, entity.topology(), path, state);
        }
        false
    }
}

struct OwnedTargets<F>(F);

impl<F> RecordLook for OwnedTargets<F>
where
    F: FnMut(&str, Option<(&str, &str)>, Option<&OccurrencePath>, &Option<StateRef>),
{
    fn record<T: Nodes>(&mut self, id: &str, record: &T) {
        record.look(&mut ReadTargets {
            owner: id,
            visit: &mut self.0,
        });
    }
}

/// Visits every instance target of the model-class records (§8) with the id
/// of the record that holds it, its path, and its state.
pub fn each_target(
    model: &Model,
    mut visit: impl FnMut(&str, Option<&OccurrencePath>, &Option<StateRef>),
) {
    model.each_record(&mut OwnedTargets(
        |owner: &str,
         _: Option<(&str, &str)>,
         path: Option<&OccurrencePath>,
         state: &Option<StateRef>| visit(owner, path, state),
    ));
}

/// [`each_target`] with the arena and the id of the topology or geometry
/// record that the target names, where it names one.
pub fn each_target_entity(
    model: &Model,
    visit: impl FnMut(&str, Option<(&str, &str)>, Option<&OccurrencePath>, &Option<StateRef>),
) {
    model.each_record(&mut OwnedTargets(visit));
}

struct WriteTargets<F>(F);

impl<F: FnMut(Option<&OccurrencePath>, &mut Option<StateRef>)> Visit for WriteTargets<F> {
    const KEYS: bool = true;

    fn target<E: Entity, P: Nodes, S: Nodes>(
        &mut self,
        _: &mut E,
        path: &mut Option<P>,
        state: &mut Option<S>,
    ) -> bool {
        let path = (path as &dyn Any).downcast_ref::<Option<OccurrencePath>>();
        let state = (state as &mut dyn Any).downcast_mut::<Option<StateRef>>();
        if let (Some(path), Some(state)) = (path, state) {
            (self.0)(path.as_ref(), state);
        }
        false
    }
}

/// [`each_target`], in the same order, to change the states.
pub(crate) fn each_target_state_mut(
    model: &mut Model,
    visit: impl FnMut(Option<&OccurrencePath>, &mut Option<StateRef>),
) {
    model.nodes(&mut WriteTargets(visit));
}

/// The state that holds every record an entity names, where there is one.
struct Holding<'h, 's, F> {
    held: &'h F,
    path: Option<&'h OccurrencePath>,
    state: Option<&'s StateRef>,
    alike: bool,
    renamed: bool,
}

impl<'s, F: Fn(Option<&OccurrencePath>, &str) -> Option<InState<'s>>> Look for Holding<'_, 's, F> {
    fn identity(&mut self, identity: &Identity) {
        let held = (self.held)(self.path, identity.as_str());
        self.renamed |= held.is_some_and(|held| held.id.is_some());
        let held = held.map(|held| held.state);
        self.alike &= held.is_some() && (self.state.is_none() || self.state == held);
        self.state = held;
    }
}

/// Gives each identity of an entity the id it has in its state.
struct Rename<'h, F> {
    held: &'h F,
    path: Option<&'h OccurrencePath>,
    result: Result<(), IdentityError>,
}

impl<'s, F: Fn(Option<&OccurrencePath>, &str) -> Option<InState<'s>>> Visit for Rename<'_, F> {
    const KEYS: bool = true;

    fn identity(&mut self, identity: &mut Identity) {
        let renamed = (self.held)(self.path, identity.as_str()).and_then(|held| held.id);
        let Some(renamed) = renamed else {
            return;
        };
        match Identity::new(renamed) {
            Ok(renamed) => *identity = renamed,
            Err(error) => self.result = Err(error),
        }
    }
}

struct TargetPlacer<F> {
    held: F,
    result: Result<(), IdentityError>,
}

impl<'s, F: Fn(Option<&OccurrencePath>, &str) -> Option<InState<'s>>> Visit for TargetPlacer<F> {
    const KEYS: bool = true;

    fn target<E: Entity, P: Nodes, S: Nodes>(
        &mut self,
        entity: &mut E,
        path: &mut Option<P>,
        state: &mut Option<S>,
    ) -> bool {
        let path = (path as &dyn Any).downcast_ref::<Option<OccurrencePath>>();
        let state = (state as &mut dyn Any).downcast_mut::<Option<StateRef>>();
        let (Some(path), Some(state)) = (path, state) else {
            return false;
        };
        if state.is_some() || self.result.is_err() {
            return false;
        }
        let path = path.as_ref();
        let mut holding = Holding {
            held: &self.held,
            path,
            state: None,
            alike: true,
            renamed: false,
        };
        entity.look(&mut holding);
        let Some(held) = holding.state.filter(|_| holding.alike) else {
            return false;
        };
        if holding.renamed {
            let mut rename = Rename {
                held: &self.held,
                path,
                result: Ok(()),
            };
            entity.nodes(&mut rename);
            self.result = rename.result;
        }
        *state = Some(held.clone());
        false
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
        meshes.insert(mesh.id.as_str().to_owned(), InState::new(state));
        Ok(mesh)
    };
    model.tessellations = std::mem::take(&mut model.tessellations)
        .into_iter()
        .map(place)
        .collect::<Result<_, CodecError>>()?;
    let mut visit = TargetPlacer {
        held: |path: Option<&OccurrencePath>, id: &str| {
            held(path, id).or_else(|| match path {
                None => meshes.get(id).copied(),
                Some(_) => None,
            })
        },
        result: Ok(()),
    };
    model.nodes(&mut visit);
    visit.result.map_err(CodecError::malformed)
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

pub struct Reach<'a> {
    states: &'a States,
    ir: &'a CadIr,
    resolver: PathResolver<'a>,
    /// The definitions each scope spans (§5.1), by the scope's definition,
    /// as far as they were read.
    spans: RefCell<HashMap<String, BTreeSet<String>>>,
}

impl<'a> Reach<'a> {
    pub fn new(states: &'a States, ir: &'a CadIr) -> Self {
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
    pub fn reached(&self, path: Option<&OccurrencePath>, state: &StateRef) -> bool {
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
    pub fn new(design: &Design) -> Self {
        let mut containers: BTreeMap<&str, &Container> = BTreeMap::new();
        let mut rollbacks: BTreeMap<String, Position> = BTreeMap::new();
        for container in &design.containers {
            let id = container.id().as_str();
            if containers.contains_key(id) {
                continue;
            }
            containers.insert(id, container);
            if let Some(position) = container.rollback_position() {
                rollbacks.insert(id.to_owned(), position);
            }
        }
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

    fn position(&self, position: &mut Position) {
        if let Position::After(Member::Container(container)) = position {
            if let Some(rollback) = self.rollbacks.get(container.as_str()) {
                *position = rollback.clone();
            }
        }
    }

    pub fn state_ref(&self, state: &mut StateRef) {
        if let Evaluated::State(position) = &mut state.of {
            self.position(position);
        }
    }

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

    pub(super) fn normalize_process(&self, process: &mut Process) {
        for state in &mut process.states {
            if let Some(content) = &mut state.content {
                if let ProcessBase::Design(StateBase::Current(position)) = &mut content.base {
                    self.position(position);
                }
            }
        }
    }

    pub(super) fn normalize_model(&self, ir: &mut CadIr) {
        if self.rollbacks.is_empty() && self.current.is_empty() {
            return;
        }
        each_target_state_mut(&mut ir.model, |_, state| {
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
        each_target_state_mut(&mut ir.model, |_, state| {
            if reached.next() == Some(true) {
                *state = None;
            }
        });
    }
}

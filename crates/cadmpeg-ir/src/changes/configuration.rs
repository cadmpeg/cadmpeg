// SPDX-License-Identifier: Apache-2.0
//! Changing a scope's active configuration (§4, §5.5).
//!
//! The current geometry holds each scope's active configuration. Changing it
//! exchanges, per current state of the scope, that state's extent with the
//! incoming configuration's evaluation at the same position, and keeps every
//! state the document holds.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::design::container::Container;
use crate::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use crate::design::ids::EvaluationId;
use crate::design::ids::{ConfigurationId, ContainerId};
use crate::design::refs::{Evaluated, InState, Member, Position, StateRef};
use crate::design::selection::OccurrencePath;
use crate::document::Process;
use crate::ids::{BodyId, ProductDefinitionId};
use crate::normalize::states::{
    each_target, each_target_state_mut, place_in_states, Reach, States,
};
use crate::process::state::{ProcessBase, ProcessContent};
use crate::queries::entities::{State, ADMITTED_CHAINS};
use crate::queries::state_view::ResolvedState;
use crate::queries::wire::{exchange_constructions, rewrite};
use crate::queries::{malformed, EditError};
use crate::CadIr;

struct Exchange {
    index: usize,
    outgoing: State,
    incoming: Option<(EvaluationId, ResolvedState)>,
    incoming_status: Option<EvaluationStatus>,
}

struct StateMove {
    outgoing: StateRef,
    incoming: StateRef,
    ids: BTreeSet<String>,
}

fn key(id: &str) -> &str {
    id.split_once('#').map_or(id, |(_, key)| key)
}

fn namespace(id: &str) -> Option<String> {
    let (space, _) = id.split_once('#')?;
    let mut parts = space.splitn(3, ':');
    Some(format!("{}:{}:", parts.next()?, parts.next()?))
}

fn rebase_process(process: &mut Process, from: &StateBase, to: &StateBase) {
    for state in &mut process.states {
        if let Some(ProcessContent {
            base: ProcessBase::Design(base),
            ..
        }) = &mut state.content
        {
            if base == from {
                base.clone_from(to);
            }
        }
    }
}

fn position_key(at: &Position) -> String {
    match at {
        Position::After(Member::Feature(feature)) => key(feature.as_str()).to_owned(),
        Position::After(Member::Container(container)) => key(container.as_str()).to_owned(),
        Position::Start(container) => format!("start.{}", key(container.as_str())),
    }
}

impl CadIr {
    /// Where `at` is `After(Container(c))` for an ordered container `c`
    /// whose rollback is unstated (§5.3): the position of the state after
    /// `c`'s last member, as which the editor reads it (built through its
    /// end), spelled through its nearest feature member, else `Start(c)`.
    fn unstated_end(
        containers: &HashMap<&ContainerId, &Container>,
        at: &Position,
    ) -> Option<Position> {
        let Position::After(Member::Container(id)) = at else {
            return None;
        };
        let Container::Ordered {
            members,
            rollback: None,
            ..
        } = containers.get(id)?
        else {
            return None;
        };
        Some(Position::after_members(id, members))
    }

    fn mint_evaluation(
        &self,
        configuration: &ConfigurationId,
        at: &Position,
    ) -> Result<EvaluationId, EditError> {
        let prefix = namespace(configuration.as_str()).ok_or_else(|| {
            malformed(format!("configuration id {configuration} has no namespace"))
        })?;
        let stem = format!(
            "{prefix}evaluation#{}/{}",
            key(configuration.as_str()),
            position_key(at)
        );
        let taken = |candidate: &str| {
            self.design
                .evaluations
                .iter()
                .any(|evaluation| evaluation.id.as_str() == candidate)
        };
        let mut candidate = stem.clone();
        let mut suffix = 0_u32;
        while taken(&candidate) {
            suffix = suffix
                .checked_add(1)
                .ok_or_else(|| malformed("no evaluation id is free"))?;
            candidate = format!("{stem}.{suffix}");
        }
        EvaluationId::mint(candidate).map_err(malformed)
    }

    #[doc(hidden)]
    pub fn set_active_configuration(
        &mut self,
        scope: &ProductDefinitionId,
        configuration: &ConfigurationId,
    ) -> Result<(), EditError> {
        let record = self
            .design
            .design_scope(scope)
            .ok_or_else(|| EditError::UnknownScope(scope.clone()))?;
        if !self
            .design
            .configurations
            .iter()
            .any(|candidate| &candidate.id == configuration && &candidate.scope == scope)
        {
            return Err(EditError::UnknownConfiguration(configuration.clone()));
        }
        if record.unstated.is_some() {
            return Err(EditError::Unstated(scope.as_str().to_owned()));
        }
        let outgoing = record.active_configuration.clone();
        if outgoing.as_ref() == Some(configuration) {
            return Ok(());
        }
        let mut containers = HashMap::with_capacity(self.design.containers.len());
        for container in &self.design.containers {
            containers.entry(container.id()).or_insert(container);
        }
        let mut stored: HashMap<&Evaluated, &EvaluationId> = HashMap::new();
        let mut status_only: HashMap<&Evaluated, EvaluationStatus> = HashMap::new();
        for evaluation in &self.design.evaluations {
            if &evaluation.scope != scope
                || evaluation.configuration.as_ref() != Some(configuration)
            {
                continue;
            }
            if evaluation.content.is_some() {
                stored.entry(&evaluation.of).or_insert(&evaluation.id);
            } else if matches!(
                evaluation.status,
                EvaluationStatus::Stale | EvaluationStatus::Failed
            ) {
                status_only.insert(&evaluation.of, evaluation.status);
            }
        }
        let mut states = self.evaluation_resolver();
        let mut exchanges = Vec::new();
        let mut consumed_status: Vec<Evaluated> = Vec::new();
        for (index, current) in record.current.iter().enumerate() {
            let exact = Evaluated::State(current.at.clone());
            let fallback = Self::unstated_end(&containers, &current.at).map(Evaluated::State);
            let (incoming, incoming_status) = match stored.get(&exact).copied() {
                Some(id) => (Some(id.clone()), None),
                None => match status_only.get(&exact).copied() {
                    Some(status) => {
                        consumed_status.push(exact.clone());
                        (None, Some(status))
                    }
                    None => match fallback
                        .as_ref()
                        .and_then(|end| stored.get(end).copied().map(|id| (id, end)))
                    {
                        Some((id, _)) => (Some(id.clone()), None),
                        None => match fallback
                            .as_ref()
                            .and_then(|end| status_only.get(end).copied().map(|s| (end, s)))
                        {
                            Some((end, status)) => {
                                consumed_status.push(end.clone());
                                (None, Some(status))
                            }
                            None => (None, None),
                        },
                    },
                },
            };
            let incoming = match incoming {
                Some(id) => {
                    let state = states.resolve(&id, &ADMITTED_CHAINS)?;
                    Some((id, state))
                }
                None => None,
            };
            exchanges.push(Exchange {
                index,
                outgoing: self.extent(scope, current)?,
                incoming,
                incoming_status,
            });
        }
        let leaving: BTreeSet<BodyId> = exchanges
            .iter()
            .filter(|exchange| exchange.incoming.is_some())
            .flat_map(|exchange| {
                exchange
                    .outgoing
                    .records
                    .bodies
                    .iter()
                    .map(|body| body.id.clone())
            })
            .collect();
        let leaving = self.reached_only_by(&leaving)?;
        let listings = self.listings_of(exchanges.iter().flat_map(|exchange| {
            let incoming = exchange.incoming.iter();
            incoming
                .flat_map(|(_, state)| &state.records().bodies)
                .chain(&exchange.outgoing.records.bodies)
                .map(|body| &body.id)
        }));
        let moves = outgoing.as_ref().map_or_else(Vec::new, |outgoing| {
            self.prepare_model_moves(scope, outgoing, &exchanges)
        });
        self.retarget_outgoing_model(&moves)?;
        let scope_at = self
            .design
            .scopes
            .iter()
            .position(|candidate| &candidate.definition == scope)
            .ok_or_else(|| EditError::UnknownScope(scope.clone()))?;
        for exchange in &exchanges {
            let current = self.design.scopes[scope_at].current[exchange.index].clone();
            if let Some(outgoing) = &outgoing {
                self.write_outgoing(scope, outgoing, exchange, &current)?;
            }
            if exchange.incoming.is_none() {
                self.design.scopes[scope_at].current[exchange.index].status =
                    exchange.incoming_status.unwrap_or(EvaluationStatus::Stale);
            }
        }
        if !consumed_status.is_empty() {
            self.design.evaluations.retain(|evaluation| {
                !(&evaluation.scope == scope
                    && evaluation.configuration.as_ref() == Some(configuration)
                    && evaluation.content.is_none()
                    && matches!(
                        evaluation.status,
                        EvaluationStatus::Stale | EvaluationStatus::Failed
                    )
                    && consumed_status.contains(&evaluation.of))
            });
        }
        self.drop_current_records(&leaving);
        for exchange in exchanges {
            self.install(scope, scope_at, exchange);
        }
        self.keep_stored_owners(scope, &listings);
        if let Some(outgoing) = &outgoing {
            self.exchange_scope_constructions(scope, outgoing, configuration)?;
        }
        self.design.scopes[scope_at].active_configuration = Some(configuration.clone());
        self.retarget_incoming_model(&moves);
        self.geometry.finalize();
        self.design.finalize();
        Ok(())
    }

    fn prepare_model_moves(
        &self,
        scope: &ProductDefinitionId,
        outgoing: &ConfigurationId,
        exchanges: &[Exchange],
    ) -> Vec<StateMove> {
        let spanned = self.spanned_definitions(scope);
        let mut body_meshes: HashMap<&BodyId, Vec<&str>> = HashMap::new();
        let mut definition_meshes = Vec::new();
        for mesh in &self.model.tessellations {
            if mesh.state.is_some() {
                continue;
            }
            match &mesh.of {
                crate::tessellation::Meshed::Body { body, .. } => {
                    body_meshes.entry(body).or_default().push(mesh.id.as_str());
                }
                crate::tessellation::Meshed::Definition { definition, .. }
                    if spanned.contains(definition.as_str()) =>
                {
                    definition_meshes.push(mesh.id.as_str());
                }
                _ => {}
            }
        }
        let mut moves = Vec::new();
        for exchange in exchanges {
            let Some((incoming_id, _)) = &exchange.incoming else {
                continue;
            };
            let Some(incoming) = self
                .design
                .evaluations
                .iter()
                .find(|evaluation| &evaluation.id == incoming_id)
            else {
                continue;
            };
            let Some(current) = self
                .design
                .design_scope(scope)
                .and_then(|scope| scope.current.get(exchange.index))
            else {
                continue;
            };
            let mut ids = crate::queries::entities::ids(&exchange.outgoing.records);
            let held = exchange.outgoing.records.bodies.iter();
            ids.extend(
                held.filter_map(|body| body_meshes.get(&body.id))
                    .flatten()
                    .chain(&definition_meshes)
                    .map(|mesh| (*mesh).to_owned()),
            );
            moves.push(StateMove {
                outgoing: StateRef {
                    configuration: Some(outgoing.clone()),
                    ..StateRef::new(Evaluated::State(current.at.clone()))
                },
                incoming: StateRef {
                    configuration: incoming.configuration.clone(),
                    of: incoming.of.clone(),
                },
                ids,
            });
        }
        moves
    }

    fn retarget_outgoing_model(&mut self, moves: &[StateMove]) -> Result<(), EditError> {
        let states = States::new(&self.design);
        let reach = Reach::new(&states, self);
        let reached = |path: Option<&OccurrencePath>| -> Vec<bool> {
            moves
                .iter()
                .map(|movement| reach.reached(path, &movement.outgoing))
                .collect()
        };
        let current = reached(None);
        let mut placed: BTreeMap<OccurrencePath, Vec<bool>> = BTreeMap::new();
        each_target(&self.model, |_, path, state| {
            if let (Some(path), None) = (path, state) {
                if !placed.contains_key(path) {
                    placed.insert(path.clone(), reached(Some(path)));
                }
            }
        });
        place_in_states(&mut self.model, |path, id| {
            let reached = match path {
                None => &current,
                Some(path) => placed.get(path)?,
            };
            moves
                .iter()
                .zip(reached)
                .find(|(movement, reached)| **reached && movement.ids.contains(id))
                .map(|(movement, _)| InState::new(&movement.outgoing))
        })
        .map_err(malformed)
    }

    fn retarget_incoming_model(&mut self, moves: &[StateMove]) {
        let states = States::new(&self.design);
        let reach = Reach::new(&states, self);
        let mut reached = Vec::new();
        each_target(&self.model, |_, path, state| {
            reached.push(state.as_ref().is_some_and(|state| {
                moves
                    .iter()
                    .any(|movement| &movement.incoming == state && reach.reached(path, state))
            }));
        });
        let mut reached = reached.into_iter();
        each_target_state_mut(&mut self.model, |_, _, state| {
            if reached.next() == Some(true) {
                *state = None;
            }
        });
        for mesh in &mut self.model.tessellations {
            if mesh
                .state
                .as_ref()
                .is_some_and(|state| moves.iter().any(|movement| &movement.incoming == state))
            {
                mesh.state = None;
            }
        }
    }

    fn write_outgoing(
        &mut self,
        scope: &ProductDefinitionId,
        outgoing: &ConfigurationId,
        exchange: &Exchange,
        current: &crate::design::evaluation::CurrentState,
    ) -> Result<(), EditError> {
        let id = self.mint_evaluation(outgoing, &current.at)?;
        let owners = exchange
            .outgoing
            .owners
            .iter()
            .map(|(body, owner)| (body.clone(), Some(owner.clone())))
            .collect();
        let members = {
            let spanned = self.spanned_definitions(scope);
            self.model
                .product_definitions
                .iter()
                .filter(|definition| spanned.contains(definition.id.as_str()))
                .flat_map(|definition| {
                    definition
                        .occurrences
                        .iter()
                        .map(|occurrence| (occurrence.clone(), Some(definition.id.clone())))
                })
                .collect()
        };
        let written = Evaluation {
            configuration: Some(outgoing.clone()),
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    names: exchange
                        .outgoing
                        .names
                        .iter()
                        .map(|(entity, entry)| (entity.clone(), Some(entry.clone())))
                        .collect(),
                    owners,
                    members,
                    instance_bodies: exchange
                        .outgoing
                        .instance_bodies
                        .iter()
                        .map(|(path, bodies)| (path.clone(), Some(bodies.clone())))
                        .collect(),
                    poses: current
                        .poses
                        .iter()
                        .map(|(path, pose)| (path.clone(), Some(*pose)))
                        .collect(),
                    ..StateDelta::new(exchange.outgoing.records.clone())
                },
            }),
            native_ref: current.native_ref.clone(),
            ..Evaluation::new(
                id.clone(),
                scope.clone(),
                Evaluated::State(current.at.clone()),
                current.status,
            )
        };
        let mut replaced = vec![StateBase::Current(current.at.clone())];
        self.design.evaluations.retain(|evaluation| {
            let alias = &evaluation.scope == scope
                && evaluation.configuration.as_ref() == Some(outgoing)
                && evaluation.of == written.of;
            if alias {
                replaced.push(StateBase::Evaluation(evaluation.id.clone()));
            }
            !alias
        });
        let to_written = StateBase::Evaluation(id);
        for evaluation in &mut self.design.evaluations {
            if &evaluation.scope != scope {
                continue;
            }
            if let Some(content) = &mut evaluation.content {
                if replaced.contains(&content.base) {
                    content.base = to_written.clone();
                }
            }
        }
        for base in &replaced {
            rebase_process(&mut self.process, base, &to_written);
        }
        self.design.evaluations.push(written);
        Ok(())
    }

    fn install(&mut self, scope: &ProductDefinitionId, scope_at: usize, exchange: Exchange) {
        let Some((incoming, state)) = exchange.incoming else {
            return;
        };
        let from_current = StateBase::Current(
            self.design.scopes[scope_at].current[exchange.index]
                .at
                .clone(),
        );
        let bodies: Vec<BodyId> = state
            .records()
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect();
        let poses = state.poses().clone();
        self.install_state(scope, state);
        let (status, native_ref) = self
            .design
            .evaluations
            .iter()
            .find(|evaluation| evaluation.id == incoming)
            .map_or((EvaluationStatus::Stale, None), |evaluation| {
                (evaluation.status, evaluation.native_ref.clone())
            });
        self.design
            .evaluations
            .retain(|evaluation| evaluation.id != incoming);
        let to_current = StateBase::Evaluation(incoming);
        for evaluation in &mut self.design.evaluations {
            if let Some(content) = &mut evaluation.content {
                if content.base == to_current {
                    content.base = from_current.clone();
                }
            }
        }
        rebase_process(&mut self.process, &to_current, &from_current);
        let target = &mut self.design.scopes[scope_at].current[exchange.index];
        target.bodies = bodies;
        target.poses = poses;
        target.status = status;
        target.native_ref = native_ref;
    }

    fn exchange_scope_constructions(
        &mut self,
        scope: &ProductDefinitionId,
        outgoing: &ConfigurationId,
        incoming: &ConfigurationId,
    ) -> Result<(), EditError> {
        fn all<'a, T: Serialize + DeserializeOwned + 'a>(
            records: impl IntoIterator<Item = &'a mut T>,
            outgoing: &str,
            incoming: &str,
        ) -> Result<(), EditError> {
            for record in records {
                rewrite(record, |json| {
                    Ok(exchange_constructions(json, outgoing, incoming))
                })?;
            }
            Ok(())
        }
        let history = crate::queries::history::History::new(&self.design);
        let in_scope = |member: Member| history.scope_of(&member) == Some(scope);
        let features: BTreeSet<_> = self
            .design
            .features
            .iter()
            .filter(|feature| in_scope(Member::Feature(feature.id.clone())))
            .map(|feature| feature.id.clone())
            .collect();
        let containers: BTreeSet<_> = self
            .design
            .containers
            .iter()
            .filter(|container| in_scope(Member::Container(container.id().clone())))
            .map(|container| container.id().clone())
            .collect();
        let sketches: BTreeSet<String> = self
            .design
            .sketches
            .iter()
            .filter(|sketch| features.contains(&sketch.owner))
            .map(|sketch| sketch.id.as_str().to_owned())
            .chain(
                self.design
                    .spatial_sketches
                    .iter()
                    .filter(|sketch| features.contains(&sketch.owner))
                    .map(|sketch| sketch.id.as_str().to_owned()),
            )
            .collect();
        let (outgoing, incoming) = (outgoing.as_str(), incoming.as_str());
        let design = &mut self.design;
        all(
            design
                .features
                .iter_mut()
                .filter(|feature| features.contains(&feature.id)),
            outgoing,
            incoming,
        )?;
        all(
            design
                .containers
                .iter_mut()
                .filter(|container| containers.contains(container.id())),
            outgoing,
            incoming,
        )?;
        all(
            design
                .sketches
                .iter_mut()
                .filter(|sketch| sketches.contains(sketch.id.as_str())),
            outgoing,
            incoming,
        )?;
        all(
            design
                .sketch_entities
                .iter_mut()
                .filter(|entity| sketches.contains(entity.sketch.as_str())),
            outgoing,
            incoming,
        )?;
        all(
            design
                .sketch_constraints
                .iter_mut()
                .filter(|constraint| sketches.contains(constraint.sketch.as_str())),
            outgoing,
            incoming,
        )?;
        all(
            design
                .spatial_sketches
                .iter_mut()
                .filter(|sketch| sketches.contains(sketch.id.as_str())),
            outgoing,
            incoming,
        )?;
        all(
            design
                .spatial_sketch_entities
                .iter_mut()
                .filter(|entity| sketches.contains(entity.sketch.as_str())),
            outgoing,
            incoming,
        )?;
        all(
            design
                .spatial_sketch_constraints
                .iter_mut()
                .filter(|constraint| sketches.contains(constraint.sketch.as_str())),
            outgoing,
            incoming,
        )?;
        all(
            design
                .sheet_metal_rules
                .iter_mut()
                .filter(|rule| &rule.scope == scope),
            outgoing,
            incoming,
        )?;
        all(
            design
                .welds
                .iter_mut()
                .filter(|record| &record.scope == scope),
            outgoing,
            incoming,
        )?;
        all(
            design
                .cable_routes
                .iter_mut()
                .filter(|record| &record.scope == scope),
            outgoing,
            incoming,
        )?;
        all(
            design
                .motion_studies
                .iter_mut()
                .filter(|record| &record.scope == scope),
            outgoing,
            incoming,
        )?;
        all(
            design
                .motion_traces
                .iter_mut()
                .filter(|record| &record.scope == scope),
            outgoing,
            incoming,
        )?;
        all(
            design
                .contact_sets
                .iter_mut()
                .filter(|record| &record.scope == scope),
            outgoing,
            incoming,
        )?;
        all(
            design
                .configuration_rules
                .iter_mut()
                .filter(|record| &record.scope == scope),
            outgoing,
            incoming,
        )?;
        all(
            design
                .configurations
                .iter_mut()
                .filter(|configuration| &configuration.scope == scope)
                .map(|configuration| &mut configuration.overrides),
            outgoing,
            incoming,
        )?;
        all(
            design
                .arrangements
                .iter_mut()
                .filter(|arrangement| &arrangement.scope == scope),
            outgoing,
            incoming,
        )
    }
}

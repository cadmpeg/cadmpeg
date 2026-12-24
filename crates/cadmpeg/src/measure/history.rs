// SPDX-License-Identifier: Apache-2.0
//! Stored evaluation and configuration state for `measure`.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::anyhow;
use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::edit::state_view::{ResolvedState, StateResolutionError};
use cadmpeg_ir::design::edit::EditError;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{ConfigurationId, EvaluationId};
use cadmpeg_ir::design::names::NameTable;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::design::timeline::Timelines;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::products::{relist, NestedOverride};
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use serde::Serialize;

use super::HistoryArgs;
use crate::application::document::LoadedDocument;
use crate::application::refusal::{ApplicationError, ConversionRefusal, RefusalStage};
use crate::design_projection::{select_configuration, select_evaluation, select_scope};

/// The state `measure` reports under `measure.state`.
#[derive(Debug, Serialize)]
pub(super) struct MeasuredState {
    kind: StateKind,
    id: String,
    scope: String,
    /// The timeline position of an evaluated state, as `query history`
    /// prints it; `None` for a configuration and for a tool evaluation.
    position: Option<String>,
    status: StateStatus,
    /// The body counts of the document as loaded and of the installed
    /// state, where the state holds fewer bodies.
    #[serde(skip)]
    dropped: Option<(usize, usize)>,
}

impl MeasuredState {
    /// The text line for this state.
    pub(super) fn line(&self) -> String {
        let at = self
            .position
            .as_ref()
            .map_or_else(String::new, |position| format!(" at {position}"));
        format!(
            "state: {} {}{at} ({})",
            self.kind.as_str(),
            self.id,
            self.status.as_str()
        )
    }

    /// The note that the selected state holds fewer bodies than the
    /// document as loaded.
    pub(super) fn note(&self) -> Option<String> {
        let (document, state) = self.dropped?;
        Some(format!(
            "note: {} {} holds {state} of the {document} bodies of the document; the \
             measurement covers only that state",
            self.kind.as_str(),
            self.id
        ))
    }

    /// The warning for a state that is not current.
    pub(super) fn warning(&self) -> Option<String> {
        if self.status == StateStatus::Current {
            return None;
        }
        Some(format!(
            "warning: measured state {} has status {}; geometry may not reflect the selected state",
            self.id,
            self.status.as_str()
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StateKind {
    Evaluation,
    Configuration,
}

impl StateKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Evaluation => "evaluation",
            Self::Configuration => "configuration",
        }
    }
}

impl Serialize for StateKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StateStatus {
    Current,
    Stale,
    Failed,
    None,
}

impl StateStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Stale => "stale",
            Self::Failed => "failed",
            Self::None => "none",
        }
    }

    const fn from_evaluation(status: EvaluationStatus) -> Self {
        match status {
            EvaluationStatus::Current => Self::Current,
            EvaluationStatus::Stale => Self::Stale,
            EvaluationStatus::Failed => Self::Failed,
        }
    }
}

impl Serialize for StateStatus {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// Select the measured state and install its geometry.
///
/// `None` measures the document as loaded. `--reject-stale` with no selector
/// refuses a current state that is not current.
pub(super) fn select(
    loaded: &mut LoadedDocument,
    history: &HistoryArgs,
    limits: &ResourceLimits,
) -> Result<Option<MeasuredState>, ApplicationError> {
    let state = if let Some(request) = &history.evaluation {
        Some(evaluation_state(loaded, request, limits)?)
    } else if let Some(request) = &history.config {
        Some(configuration_state(
            loaded,
            request,
            history.scope.as_deref(),
            limits,
        )?)
    } else if history.reject_stale {
        reject_current(loaded)?;
        None
    } else {
        None
    };
    if let Some(state) = &state {
        if history.reject_stale && state.status != StateStatus::Current {
            return Err(reject_selected(loaded, state));
        }
    }
    Ok(state)
}

/// The warning for a document measured as loaded whose current state is
/// not current: an edit left the stored geometry behind its design.
pub(super) fn stale_current_warning(ir: &CadIr) -> Option<String> {
    ir.design.scopes.iter().find_map(|scope| {
        let current = scope
            .current
            .iter()
            .find(|current| current.status != EvaluationStatus::Current)?;
        Some(format!(
            "warning: the current state of {} has status {}; the measured geometry may not \
             reflect the design; pass --reject-stale to refuse it",
            scope.definition,
            StateStatus::from_evaluation(current.status).as_str()
        ))
    })
}

fn evaluation_state(
    loaded: &mut LoadedDocument,
    request: &str,
    limits: &ResourceLimits,
) -> Result<MeasuredState, ApplicationError> {
    let (id, scope, configuration, status, position) = {
        let chosen =
            select_evaluation(&loaded.ir, "--evaluation", request).map_err(anyhow::Error::msg)?;
        let position = match &chosen.of {
            Evaluated::State(at) => Some(position_text(at)),
            Evaluated::Tool(_) => None,
        };
        (
            chosen.id.clone(),
            chosen.scope.clone(),
            chosen.configuration.clone(),
            StateStatus::from_evaluation(chosen.status),
            position,
        )
    };
    let resolved = loaded
        .ir
        .resolved_evaluation_state(&id, limits)
        .map_err(resolution_error)?;
    let document_bodies = loaded.ir.geometry.bodies.len();
    let poses = resolved.poses().clone();
    install_only(&mut loaded.ir, &scope, resolved);
    // The rollback states which occurrences exist in the current state, not in
    // the installed one.
    for container in &mut loaded.ir.design.containers {
        if let Container::Ordered { rollback, .. } = container {
            *rollback = None;
        }
    }
    let state_bodies = loaded.ir.geometry.bodies.len();
    if let Some(config) = &configuration {
        materialize_occurrences(&mut loaded.ir, &scope, config)?;
        apply_poses(&mut loaded.ir, &poses);
        loaded.ir.finalize();
    }
    Ok(MeasuredState {
        kind: StateKind::Evaluation,
        id: id.as_str().to_owned(),
        scope: scope.as_str().to_owned(),
        position,
        status,
        dropped: (state_bodies < document_bodies).then_some((document_bodies, state_bodies)),
    })
}

fn position_text(position: &Position) -> String {
    match position {
        Position::Start(id) => format!("start:{}", id.as_str()),
        Position::After(Member::Feature(id)) => format!("after:{}", id.as_str()),
        Position::After(Member::Container(id)) => format!("after:{}", id.as_str()),
    }
}

struct ScopeView {
    already_active: bool,
    current_empty: bool,
    positions: BTreeSet<Position>,
}

struct InstalledFallback {
    status: StateStatus,
    poses: BTreeMap<OccurrencePath, Transform>,
}

fn configuration_state(
    loaded: &mut LoadedDocument,
    request: &str,
    scope_request: Option<&str>,
    limits: &ResourceLimits,
) -> Result<MeasuredState, ApplicationError> {
    let (scope, config) =
        resolve_configuration(&loaded.ir, request, scope_request).map_err(anyhow::Error::msg)?;
    let view = scope_view(&loaded.ir, &scope, &config)?;
    let mut no_match_at_current = false;
    if !view.already_active {
        let exchanged = content_positions(&loaded.ir, &scope, &config, &view.positions);
        let status_only = take_status_only(&mut loaded.ir, &scope, &config, &view.positions);
        no_match_at_current = exchanged.is_empty() && status_only.is_empty();
        loaded
            .ir
            .edit(&Strictness::default())
            .map_err(edit_error)?
            .set_active_configuration(&scope, &config)
            .map_err(edit_error)?;
        write_status_only(&mut loaded.ir, &scope, &status_only, &exchanged)?;
    }
    let fallback = if view.current_empty {
        install_stored_fallback(loaded, &scope, &config, limits)?
    } else if no_match_at_current {
        install_terminal_fallback(loaded, &scope, &config, &view.positions, limits)?
    } else {
        None
    };
    materialize_occurrences(&mut loaded.ir, &scope, &config)?;
    if let Some(fallback) = &fallback {
        apply_poses(&mut loaded.ir, &fallback.poses);
    } else {
        apply_current_poses(&mut loaded.ir, &scope)?;
    }
    loaded.ir.finalize();
    let status = match &fallback {
        Some(fallback) => fallback.status,
        None if view.current_empty => StateStatus::None,
        None => aggregate(&current_statuses(&loaded.ir, &scope)?),
    };
    Ok(measured_configuration(&config, &scope, status))
}

/// The configuration `--config` names, of the scope `--scope` names where
/// it names one, and the scope that holds it.
fn resolve_configuration(
    ir: &CadIr,
    request: &str,
    scope: Option<&str>,
) -> Result<(ProductDefinitionId, ConfigurationId), String> {
    let scope = scope
        .map(|request| select_scope(ir, "--scope", request))
        .transpose()?;
    let config = select_configuration(ir, "--config", request, scope.as_ref())?;
    Ok((config.scope.clone(), config.id.clone()))
}

fn scope_view(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
) -> Result<ScopeView, ApplicationError> {
    let record = scope_record(ir, scope)?;
    Ok(ScopeView {
        already_active: record.active_configuration.as_ref() == Some(config),
        current_empty: record.current.is_empty(),
        positions: record
            .current
            .iter()
            .map(|current| current.at.clone())
            .collect(),
    })
}

fn scope_record<'a>(
    ir: &'a CadIr,
    scope: &ProductDefinitionId,
) -> Result<&'a DesignScope, ApplicationError> {
    ir.design
        .scopes
        .iter()
        .find(|candidate| &candidate.definition == scope)
        .ok_or_else(|| anyhow!("scope {scope} is absent").into())
}

fn content_positions(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
    positions: &BTreeSet<Position>,
) -> BTreeSet<Position> {
    ir.design
        .evaluations
        .iter()
        .filter_map(|evaluation| {
            let Evaluated::State(at) = &evaluation.of else {
                return None;
            };
            let stored = &evaluation.scope == scope
                && evaluation.configuration.as_ref() == Some(config)
                && evaluation.content.is_some()
                && positions.contains(at);
            stored.then(|| at.clone())
        })
        .collect()
}

fn take_status_only(
    ir: &mut CadIr,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
    positions: &BTreeSet<Position>,
) -> Vec<(Position, EvaluationStatus)> {
    let mut found = Vec::new();
    ir.design.evaluations.retain(|evaluation| {
        let Evaluated::State(at) = &evaluation.of else {
            return true;
        };
        let status_only = &evaluation.scope == scope
            && evaluation.configuration.as_ref() == Some(config)
            && evaluation.content.is_none()
            && matches!(
                evaluation.status,
                EvaluationStatus::Stale | EvaluationStatus::Failed
            )
            && positions.contains(at);
        if status_only {
            found.push((at.clone(), evaluation.status));
        }
        !status_only
    });
    found
}

fn write_status_only(
    ir: &mut CadIr,
    scope: &ProductDefinitionId,
    recorded: &[(Position, EvaluationStatus)],
    exchanged: &BTreeSet<Position>,
) -> Result<(), ApplicationError> {
    let record = ir
        .design
        .scopes
        .iter_mut()
        .find(|candidate| &candidate.definition == scope)
        .ok_or_else(|| anyhow!("scope {scope} is absent"))?;
    for current in &mut record.current {
        if exchanged.contains(&current.at) {
            continue;
        }
        let Some(status) = recorded
            .iter()
            .rev()
            .find_map(|(at, status)| (at == &current.at).then_some(*status))
        else {
            continue;
        };
        current.status = status;
    }
    Ok(())
}

fn install_terminal_fallback(
    loaded: &mut LoadedDocument,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
    current_positions: &BTreeSet<Position>,
    limits: &ResourceLimits,
) -> Result<Option<InstalledFallback>, ApplicationError> {
    let Some(terminal) = configured_terminal_position(&loaded.ir, scope, config)? else {
        return Ok(None);
    };
    if current_positions.contains(&terminal) {
        return Ok(None);
    }
    let matching = loaded
        .ir
        .design
        .evaluations
        .iter()
        .find(|evaluation| {
            evaluation.scope == *scope
                && evaluation.configuration.as_ref() == Some(config)
                && evaluation.of == Evaluated::State(terminal.clone())
                && evaluation.content.is_some()
        })
        .map(|evaluation| {
            (
                evaluation.id.clone(),
                StateStatus::from_evaluation(evaluation.status),
            )
        });
    let Some((id, status)) = matching else {
        return Ok(None);
    };
    let resolved = loaded
        .ir
        .resolved_evaluation_state(&id, limits)
        .map_err(resolution_error)?;
    let poses = resolved.poses().clone();
    let leaving = bodies_of_only(&loaded.ir, scope);
    loaded.ir.retire_bodies(&leaving).map_err(edit_error)?;
    install_state(&mut loaded.ir, scope, resolved);
    Ok(Some(InstalledFallback { status, poses }))
}

fn configured_terminal_position(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
) -> Result<Option<Position>, ApplicationError> {
    let timeline = Timelines::new(&ir.design).of(scope_record(ir, scope)?);
    let built = timeline
        .features
        .iter()
        .filter(|entry| !entry.rolled_back)
        .map(|entry| entry.feature);
    let last = ir
        .last_state_change(built, Some(config))
        .map_err(edit_error)?;
    Ok(last.map(|feature| Position::After(Member::Feature(feature.clone()))))
}

/// The bodies that the current states of `scope` list and no current state of
/// another scope lists.
fn bodies_of_only(ir: &CadIr, scope: &ProductDefinitionId) -> BTreeSet<BodyId> {
    let (own, others): (Vec<_>, Vec<_>) = ir
        .design
        .scopes
        .iter()
        .partition(|candidate| &candidate.definition == scope);
    let bodies = |scopes: Vec<&DesignScope>| -> BTreeSet<BodyId> {
        scopes
            .into_iter()
            .flat_map(|scope| &scope.current)
            .flat_map(|current| current.bodies.iter().cloned())
            .collect()
    };
    let others = bodies(others);
    bodies(own)
        .into_iter()
        .filter(|body| !others.contains(body))
        .collect()
}

fn install_stored_fallback(
    loaded: &mut LoadedDocument,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
    limits: &ResourceLimits,
) -> Result<Option<InstalledFallback>, ApplicationError> {
    let stored = stored_states(&loaded.ir, scope, config);
    let (id, status) = match stored.as_slice() {
        [] => return Ok(None),
        [(id, status)] => (id, StateStatus::from_evaluation(*status)),
        stored => {
            let listed = stored
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(anyhow!(
                "ambiguous evaluation for configuration {config}; candidates: {listed}"
            )
            .into());
        }
    };
    let resolved = loaded
        .ir
        .resolved_evaluation_state(id, limits)
        .map_err(resolution_error)?;
    let poses = resolved.poses().clone();
    install_state(&mut loaded.ir, scope, resolved);
    Ok(Some(InstalledFallback { status, poses }))
}

fn measured_configuration(
    config: &ConfigurationId,
    scope: &ProductDefinitionId,
    status: StateStatus,
) -> MeasuredState {
    MeasuredState {
        kind: StateKind::Configuration,
        id: config.as_str().to_owned(),
        scope: scope.as_str().to_owned(),
        position: None,
        status,
        dropped: None,
    }
}

fn current_statuses(
    ir: &CadIr,
    scope: &ProductDefinitionId,
) -> Result<Vec<EvaluationStatus>, ApplicationError> {
    Ok(scope_record(ir, scope)?
        .current
        .iter()
        .map(|current| current.status)
        .collect())
}

fn stored_states(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
) -> Vec<(EvaluationId, EvaluationStatus)> {
    ir.design
        .evaluations
        .iter()
        .filter(|evaluation| {
            &evaluation.scope == scope
                && evaluation.configuration.as_ref() == Some(config)
                && evaluation.content.is_some()
                && matches!(&evaluation.of, Evaluated::State(_))
        })
        .map(|evaluation| (evaluation.id.clone(), evaluation.status))
        .collect()
}

fn aggregate(statuses: &[EvaluationStatus]) -> StateStatus {
    if statuses.contains(&EvaluationStatus::Failed) {
        StateStatus::Failed
    } else if statuses.contains(&EvaluationStatus::Stale) {
        StateStatus::Stale
    } else {
        StateStatus::Current
    }
}

fn reject_current(loaded: &LoadedDocument) -> Result<(), ApplicationError> {
    for scope in &loaded.ir.design.scopes {
        for current in &scope.current {
            if current.status != EvaluationStatus::Current {
                let status = StateStatus::from_evaluation(current.status);
                let message = format!(
                    "current state of {} has status {}",
                    scope.definition,
                    status.as_str()
                );
                return Err(stale_refusal(loaded, message));
            }
        }
    }
    Ok(())
}

fn reject_selected(loaded: &LoadedDocument, state: &MeasuredState) -> ApplicationError {
    let message = format!(
        "the measured state {} has status {}",
        state.id,
        state.status.as_str()
    );
    stale_refusal(loaded, message)
}

fn stale_refusal(loaded: &LoadedDocument, message: String) -> ApplicationError {
    ApplicationError::from(ConversionRefusal::StaleStateRejected {
        message,
        decode_report: loaded.reported_decode().cloned(),
    })
    .with_load(loaded)
}

fn resolution_error(error: StateResolutionError) -> ApplicationError {
    if let Some(limit) = error.resource_limit() {
        return resource(limit);
    }
    if let StateResolutionError::Composition(EditError::ResourceLimit(limit)) = error {
        return resource(limit);
    }
    anyhow!(error).into()
}

fn edit_error(error: EditError) -> ApplicationError {
    match error {
        EditError::ResourceLimit(limit) => resource(limit),
        other => anyhow!(other).into(),
    }
}

fn resource(limit: cadmpeg_core::decode::ResourceLimit) -> ApplicationError {
    ConversionRefusal::ResourceLimit {
        limit,
        stage: RefusalStage::Measure,
    }
    .into()
}

/// Installs `state` as the whole geometry of the document.
fn install_only(ir: &mut CadIr, scope: &ProductDefinitionId, state: ResolvedState) {
    let present: BTreeSet<&BodyId> = state.owners().keys().collect();
    for definition in &mut ir.model.product_definitions {
        definition.bodies.retain(|body| present.contains(body));
        definition.instance_bodies.clear();
    }
    ir.geometry = Topology::default();
    ir.design.names = NameTable::default();
    let poses = state.poses().clone();
    install_state(ir, scope, state);
    apply_poses(ir, &poses);
    ir.finalize();
}

/// Installs `state` with the occurrence membership it holds.
fn install_state(ir: &mut CadIr, scope: &ProductDefinitionId, state: ResolvedState) {
    let members = state.members().clone();
    ir.install_state(scope, state);
    let members: Vec<_> = members.iter().collect();
    relist(
        &mut ir.model.product_definitions,
        |definition| &mut definition.occurrences,
        &members,
    );
}

fn materialize_occurrences(
    ir: &mut CadIr,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
) -> Result<(), ApplicationError> {
    let states = ir
        .configured_occurrence_states(scope, config)
        .map_err(edit_error)?;
    let mut occurrences: BTreeMap<_, _> = ir
        .model
        .occurrences
        .iter_mut()
        .rev()
        .map(|o| (o.id.clone(), o))
        .collect();
    for (id, state) in states {
        let Some(occurrence) = occurrences.get_mut(&id) else {
            continue;
        };
        occurrence.transform = state.transform;
        occurrence.suppressed = state.suppressed;
        occurrence.visible = state.visible;
        occurrence.prototype = state.prototype;
        occurrence.overrides = state.nested;
    }
    Ok(())
}

fn apply_current_poses(
    ir: &mut CadIr,
    scope: &ProductDefinitionId,
) -> Result<(), ApplicationError> {
    let poses = {
        let record = scope_record(ir, scope)?;
        let mut poses = BTreeMap::new();
        for current in &record.current {
            for (path, transform) in &current.poses {
                poses.insert(path.clone(), *transform);
            }
        }
        poses
    };
    apply_poses(ir, &poses);
    Ok(())
}

fn apply_poses(ir: &mut CadIr, poses: &BTreeMap<OccurrencePath, Transform>) {
    let mut occurrences: BTreeMap<_, _> = ir
        .model
        .occurrences
        .iter_mut()
        .rev()
        .map(|o| (o.id.clone(), o))
        .collect();
    let mut overrides = BTreeMap::new();
    for (path, transform) in poses {
        let Some((first, rest)) = path.0.split_first() else {
            continue;
        };
        let StepRef::Occurrence(id) = &first.occurrence else {
            continue;
        };
        let Some(occurrence) = occurrences.get_mut(id) else {
            continue;
        };
        if rest.is_empty() {
            occurrence.transform = Some(*transform);
            continue;
        }
        let nested = OccurrencePath(rest.to_vec());
        let positions = overrides.entry(id).or_insert_with(|| {
            occurrence
                .overrides
                .iter()
                .enumerate()
                .rev()
                .map(|(at, e)| (e.path.clone(), at))
                .collect::<BTreeMap<_, _>>()
        });
        if let Some(&at) = positions.get(&nested) {
            occurrence.overrides[at].transform = Some(*transform);
        } else {
            positions.insert(nested.clone(), occurrence.overrides.len());
            occurrence.overrides.push(NestedOverride {
                path: nested,
                transform: Some(*transform),
                suppressed: None,
                visible: None,
                representation: None,
            });
        }
    }
}

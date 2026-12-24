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
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{NestedOverride, ProductDefinition};
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::schema::ArenaRecord;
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
    install_state(&mut loaded.ir, &resolved);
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
        apply_poses(&mut loaded.ir, resolved.poses());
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
) -> Result<&'a cadmpeg_ir::design::scope::DesignScope, ApplicationError> {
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
    retire_scope_current_bodies(&mut loaded.ir, scope, &resolved)?;
    install_scope(&mut loaded.ir, scope, &resolved);
    Ok(Some(InstalledFallback {
        status,
        poses: resolved.poses().clone(),
    }))
}

fn configured_terminal_position(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
) -> Result<Option<Position>, ApplicationError> {
    let timeline = ir
        .design_dependencies()
        .map_err(edit_error)?
        .scope_timeline(scope);
    let states = ir
        .configured_feature_states(scope, config)
        .map_err(edit_error)?;
    let features: BTreeMap<_, _> = ir
        .design
        .features
        .iter()
        .rev()
        .map(|f| (&f.id, f))
        .collect();
    for entry in timeline.iter().rev() {
        if entry.rolled_back {
            continue;
        }
        let Some(feature) = features.get(&entry.feature) else {
            continue;
        };
        let state = states.get(&entry.feature);
        let suppressed = state.is_some_and(|state| state.suppressed == Some(true));
        let operation = state
            .and_then(|state| state.definition.as_ref())
            .map_or(&feature.definition.operation, |def| &def.operation);
        if suppressed || operation.cannot_change_state() {
            continue;
        }
        return Ok(Some(Position::After(Member::Feature(
            entry.feature.clone(),
        ))));
    }
    Ok(None)
}

fn retire_scope_current_bodies(
    ir: &mut CadIr,
    scope: &ProductDefinitionId,
    incoming: &ResolvedState,
) -> Result<(), ApplicationError> {
    let outgoing_positions: Vec<Position> = scope_record(ir, scope)?
        .current
        .iter()
        .map(|current| current.at.clone())
        .collect();
    let mut outgoing_ids = BTreeSet::new();
    let mut outgoing_bodies = BTreeSet::new();
    for at in &outgoing_positions {
        let state = ir
            .resolved_current_state(scope, at)
            .map_err(resolution_error)?;
        collect_topology_ids(state.records(), &mut outgoing_ids);
        for body in &state.records().bodies {
            outgoing_bodies.insert(body.id.clone());
        }
    }
    if outgoing_ids.is_empty() && outgoing_bodies.is_empty() {
        return Ok(());
    }
    let mut kept_ids = BTreeSet::new();
    collect_topology_ids(incoming.records(), &mut kept_ids);
    let kept_bodies: BTreeSet<BodyId> = incoming
        .records()
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let other_states: Vec<(ProductDefinitionId, Position)> = ir
        .design
        .scopes
        .iter()
        .filter(|candidate| &candidate.definition != scope)
        .flat_map(|candidate| {
            candidate
                .current
                .iter()
                .map(|current| (candidate.definition.clone(), current.at.clone()))
        })
        .collect();
    for (other_scope, at) in other_states {
        if let Ok(state) = ir.resolved_current_state(&other_scope, &at) {
            collect_topology_ids(state.records(), &mut kept_ids);
        }
    }
    let retired_ids: BTreeSet<String> = outgoing_ids.difference(&kept_ids).cloned().collect();
    let retired_bodies: BTreeSet<BodyId> =
        outgoing_bodies.difference(&kept_bodies).cloned().collect();
    if !retired_ids.is_empty() {
        remove_topology_ids(&mut ir.geometry, &retired_ids);
    }
    if !retired_bodies.is_empty() {
        let spanned: BTreeSet<String> = ir
            .spanned_definitions(scope)
            .iter()
            .map(|definition| (*definition).to_owned())
            .collect();
        for definition in &mut ir.model.product_definitions {
            if spanned.contains(definition.id.as_str()) {
                definition
                    .bodies
                    .retain(|body| !retired_bodies.contains(body));
                for entry in &mut definition.instance_bodies {
                    entry.bodies.retain(|body| !retired_bodies.contains(body));
                }
                definition
                    .instance_bodies
                    .retain(|entry| !entry.bodies.is_empty());
            }
        }
    }
    Ok(())
}

fn collect_topology_ids(topology: &Topology, into: &mut BTreeSet<String>) {
    macro_rules! collect {
        ($($field:ident),*) => {
            $(for record in &topology.$field {
                into.insert(record.record_identity().to_owned());
            })*
        };
    }
    collect!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves
    );
}

fn remove_topology_ids(topology: &mut Topology, retired: &BTreeSet<String>) {
    macro_rules! prune {
        ($($field:ident),*) => {
            $(topology.$field.retain(|record| !retired.contains(record.record_identity()));)*
        };
    }
    prune!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves
    );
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
    install_scope(&mut loaded.ir, scope, &resolved);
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

fn install_state(ir: &mut CadIr, state: &ResolvedState) {
    let assignments = instance_assignments(ir, state);
    let present: BTreeSet<BodyId> = state
        .records()
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let instances = instance_bodies(state);
    ir.geometry = state.records().clone();
    ir.design.names = state.names().clone().into();
    for definition in &mut ir.model.product_definitions {
        definition.bodies.retain(|body| {
            !instances.contains(body)
                && present.contains(body)
                && state.owners().get(body) == Some(&definition.id)
        });
        definition.instance_bodies.clear();
    }
    install_bodies(
        ir,
        state
            .owners()
            .iter()
            .filter(|(body, _)| !instances.contains(*body) && present.contains(*body)),
    );
    install_instance_bodies(ir, assignments, |_| true);
    install_members(ir, state.members());
    apply_poses(ir, state.poses());
    ir.finalize();
}

fn install_scope(ir: &mut CadIr, scope: &ProductDefinitionId, state: &ResolvedState) {
    let assignments = instance_assignments(ir, state);
    let spanned: BTreeSet<String> = ir
        .spanned_definitions(scope)
        .iter()
        .map(|definition| (*definition).to_owned())
        .collect();
    let instances = instance_bodies(state);
    merge_topology(&mut ir.geometry, state.records());
    let mut names = std::mem::take(&mut ir.design.names).into_entries();
    names.extend(state.names().clone());
    ir.design.names = names.into();
    install_bodies(
        ir,
        state
            .records()
            .bodies
            .iter()
            .filter(|body| !instances.contains(&body.id))
            .filter_map(|body| Some((&body.id, state.owners().get(&body.id)?))),
    );
    for definition in &mut ir.model.product_definitions {
        if spanned.contains(definition.id.as_str()) {
            definition.instance_bodies.clear();
        }
    }
    install_instance_bodies(ir, assignments, |owner| spanned.contains(owner.as_str()));
    install_members(ir, state.members());
}

fn instance_bodies(state: &ResolvedState) -> BTreeSet<BodyId> {
    state
        .instance_bodies()
        .values()
        .flatten()
        .cloned()
        .collect()
}

fn merge_topology(geometry: &mut Topology, incoming: &Topology) {
    macro_rules! merge {
        ($($field:ident),*) => {
            $(merge_arena(&mut geometry.$field, &incoming.$field);)*
        };
    }
    merge!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves
    );
}

fn merge_arena<T: Clone + ArenaRecord>(arena: &mut Vec<T>, incoming: &[T]) {
    if incoming.is_empty() {
        return;
    }
    let mut positions = std::collections::HashMap::with_capacity(arena.len());
    for (index, record) in arena.iter().enumerate() {
        positions
            .entry(record.record_identity().to_owned())
            .or_insert(index);
    }
    for record in incoming {
        let index = *positions
            .entry(record.record_identity().to_owned())
            .or_insert(arena.len());
        if index == arena.len() {
            arena.push(record.clone());
        } else {
            arena[index] = record.clone();
        }
    }
}

fn install_bodies<'a>(
    ir: &mut CadIr,
    assignments: impl Iterator<Item = (&'a BodyId, &'a ProductDefinitionId)>,
) {
    let assignments: Vec<_> = assignments.collect();
    let owners: BTreeMap<_, _> = assignments.iter().copied().collect();
    install_listed(
        ir,
        |definition| &mut definition.bodies,
        |body| owners.get(body).copied(),
        assignments,
    );
}

/// Lists each assigned id in the `list` of its owner and in no other list. An
/// id whose owner is not a definition of `ir` keeps its places.
fn install_listed<'a, I: Ord + Clone + 'a>(
    ir: &mut CadIr,
    list: fn(&mut ProductDefinition) -> &mut Vec<I>,
    owner_of: impl Fn(&I) -> Option<&'a ProductDefinitionId>,
    assignments: impl IntoIterator<Item = (&'a I, &'a ProductDefinitionId)>,
) {
    let definitions = &mut ir.model.product_definitions;
    let positions: BTreeMap<_, _> = definitions
        .iter()
        .enumerate()
        .rev()
        .map(|(at, d)| (d.id.clone(), at))
        .collect();
    let mut listed = BTreeSet::new();
    for (at, definition) in definitions.iter_mut().enumerate() {
        list(definition).retain(|id| {
            let Some(&owner) = owner_of(id).and_then(|owner| positions.get(owner)) else {
                return true;
            };
            if owner != at {
                return false;
            }
            listed.insert(id.clone());
            true
        });
    }
    for (id, owner) in assignments {
        if let Some(&at) = positions.get(owner) {
            if listed.insert(id.clone()) {
                list(&mut definitions[at]).push(id.clone());
            }
        }
    }
}

fn install_instance_bodies(
    ir: &mut CadIr,
    assignments: Vec<InstanceAssignment>,
    keep: impl Fn(&ProductDefinitionId) -> bool,
) {
    let mut definitions: BTreeMap<_, _> = ir
        .model
        .product_definitions
        .iter_mut()
        .rev()
        .map(|d| (d.id.clone(), d))
        .collect();
    for assignment in assignments {
        if !keep(&assignment.owner) {
            continue;
        }
        let Some(definition) = definitions.get_mut(&assignment.owner) else {
            continue;
        };
        definition
            .instance_bodies
            .push(cadmpeg_ir::products::InstanceBodies {
                occurrence: assignment.path,
                bodies: assignment.bodies,
            });
    }
}

fn install_members(ir: &mut CadIr, members: &BTreeMap<OccurrenceId, ProductDefinitionId>) {
    if members.is_empty() {
        return;
    }
    install_listed(
        ir,
        |definition| &mut definition.occurrences,
        |id| members.get(id),
        members,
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

struct InstanceAssignment {
    owner: ProductDefinitionId,
    path: OccurrencePath,
    bodies: Vec<BodyId>,
}

fn instance_assignments(ir: &CadIr, state: &ResolvedState) -> Vec<InstanceAssignment> {
    let mut owners = BTreeMap::new();
    for definition in &ir.model.product_definitions {
        for id in &definition.occurrences {
            owners.entry(id).or_insert(&definition.id);
        }
    }
    let mut assignments = Vec::new();
    for (path, bodies) in state.instance_bodies() {
        let Some(owner) = instance_owner(&owners, state, path) else {
            continue;
        };
        assignments.push(InstanceAssignment {
            owner,
            path: path.clone(),
            bodies: bodies.clone(),
        });
    }
    assignments
}

fn instance_owner(
    owners: &BTreeMap<&OccurrenceId, &ProductDefinitionId>,
    state: &ResolvedState,
    path: &OccurrencePath,
) -> Option<ProductDefinitionId> {
    let step = path.0.first()?;
    match &step.occurrence {
        StepRef::Occurrence(id) => state
            .members()
            .get(id)
            .cloned()
            .or_else(|| owners.get(id).copied().cloned()),
        StepRef::Native(_) => None,
    }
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

// SPDX-License-Identifier: Apache-2.0
//! Stored evaluation and configuration state for `measure`.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::anyhow;
use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{ConfigurationId, EvaluationId};
use cadmpeg_ir::design::names::NameTable;
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::products::relist;
use cadmpeg_ir::queries::state_view::{ResolvedState, StateResolutionError};
use cadmpeg_ir::queries::timeline::Timelines;
use cadmpeg_ir::queries::EditError;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use serde::Serialize;

use super::HistoryArgs;
use crate::application::document::LoadedDocument;
use crate::application::refusal::{ApplicationError, ConversionRefusal, RefusalStage};
use crate::design_projection::{
    position_text, select_configuration, select_evaluation, select_scope,
};
use cadmpeg_check::edit::Editor;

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

    pub(super) fn note(&self) -> Option<String> {
        let (document, state) = self.dropped?;
        Some(format!(
            "note: {} {} holds {state} of the {document} bodies of the document; the \
             measurement covers only that state",
            self.kind.as_str(),
            self.id
        ))
    }

    pub(super) fn warning(&self) -> Option<String> {
        if self.status == StateStatus::CURRENT {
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

/// The status of the measured state, `none` where the scope holds no state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StateStatus(Option<EvaluationStatus>);

impl StateStatus {
    const CURRENT: Self = Self(Some(EvaluationStatus::Current));

    fn as_str(self) -> &'static str {
        self.0.map_or("none", EvaluationStatus::as_str)
    }
}

impl Serialize for StateStatus {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

pub(super) fn select(
    loaded: &mut LoadedDocument,
    history: &HistoryArgs,
    limits: &ResourceLimits,
) -> Result<Option<MeasuredState>, ApplicationError> {
    let state = if let Some(request) = &history.evaluation {
        Some(evaluation_state(loaded.ir_mut(), request, limits)?)
    } else if let Some(request) = &history.config {
        Some(configuration_state(
            loaded.ir_mut(),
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
        if history.reject_stale && state.status != StateStatus::CURRENT {
            return Err(reject_selected(loaded, state));
        }
    }
    Ok(state)
}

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
            current.status.as_str()
        ))
    })
}

fn evaluation_state(
    ir: &mut CadIr,
    request: &str,
    limits: &ResourceLimits,
) -> Result<MeasuredState, ApplicationError> {
    let (id, scope, configuration, status, position) = {
        let chosen = select_evaluation(ir, "--evaluation", request).map_err(anyhow::Error::msg)?;
        let position = chosen.of.state().map(position_text);
        (
            chosen.id.clone(),
            chosen.scope.clone(),
            chosen.configuration.clone(),
            StateStatus(Some(chosen.status)),
            position,
        )
    };
    let resolved = ir
        .resolved_evaluation_state(&id, limits)
        .map_err(resolution_error)?;
    let document_bodies = ir.geometry.bodies.len();
    let poses = resolved.poses().clone();
    install_only(ir, &scope, resolved);
    for container in &mut ir.design.containers {
        if let Container::Ordered { rollback, .. } = container {
            *rollback = None;
        }
    }
    let state_bodies = ir.geometry.bodies.len();
    if let Some(config) = &configuration {
        materialize_occurrences(ir, &scope, config)?;
        apply_poses(ir, &poses);
        ir.finalize();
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

struct ScopeView {
    already_active: bool,
    current_empty: bool,
    positions: BTreeSet<Position>,
}

struct InstalledFallback {
    status: EvaluationStatus,
    poses: BTreeMap<OccurrencePath, Transform>,
}

fn configuration_state(
    ir: &mut CadIr,
    request: &str,
    scope_request: Option<&str>,
    limits: &ResourceLimits,
) -> Result<MeasuredState, ApplicationError> {
    let (scope, config) =
        resolve_configuration(ir, request, scope_request).map_err(anyhow::Error::msg)?;
    let view = scope_view(ir, &scope, &config)?;
    let mut no_match_at_current = false;
    if !view.already_active {
        no_match_at_current = !has_evaluation_at_current(ir, &scope, &config, &view.positions);
        Editor::new(ir, &Strictness::default())
            .map_err(edit_error)?
            .set_active_configuration(&scope, &config)
            .map_err(edit_error)?;
    }
    let fallback = if view.current_empty {
        install_stored_fallback(ir, &scope, &config, limits)?
    } else if no_match_at_current {
        install_terminal_fallback(ir, &scope, &config, &view.positions, limits)?
    } else {
        None
    };
    materialize_occurrences(ir, &scope, &config)?;
    if let Some(fallback) = &fallback {
        apply_poses(ir, &fallback.poses);
    } else {
        apply_current_poses(ir, &scope)?;
    }
    ir.finalize();
    let status = match &fallback {
        Some(fallback) => Some(fallback.status),
        None if view.current_empty => None,
        None => scope_record(ir, &scope)?
            .current
            .iter()
            .map(|current| current.status)
            .max()
            .or(Some(EvaluationStatus::Current)),
    };
    Ok(measured_configuration(&config, &scope, status))
}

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

fn has_evaluation_at_current(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
    positions: &BTreeSet<Position>,
) -> bool {
    ir.design.evaluations.iter().any(|evaluation| {
        let Evaluated::State(at) = &evaluation.of else {
            return false;
        };
        let recorded = evaluation.content.is_some()
            || matches!(
                evaluation.status,
                EvaluationStatus::Stale | EvaluationStatus::Failed
            );
        &evaluation.scope == scope
            && evaluation.configuration.as_ref() == Some(config)
            && recorded
            && positions.contains(at)
    })
}

fn install_terminal_fallback(
    ir: &mut CadIr,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
    current_positions: &BTreeSet<Position>,
    limits: &ResourceLimits,
) -> Result<Option<InstalledFallback>, ApplicationError> {
    let Some(terminal) = configured_terminal_position(ir, scope, config)? else {
        return Ok(None);
    };
    if current_positions.contains(&terminal) {
        return Ok(None);
    }
    let matching = ir
        .design
        .evaluations
        .iter()
        .find(|evaluation| {
            evaluation.scope == *scope
                && evaluation.configuration.as_ref() == Some(config)
                && evaluation.of == Evaluated::State(terminal.clone())
                && evaluation.content.is_some()
        })
        .map(|evaluation| (evaluation.id.clone(), evaluation.status));
    let Some((id, status)) = matching else {
        return Ok(None);
    };
    let resolved = ir
        .resolved_evaluation_state(&id, limits)
        .map_err(resolution_error)?;
    let poses = resolved.poses().clone();
    let leaving = bodies_of_only(ir, scope);
    ir.retire_bodies(&leaving).map_err(edit_error)?;
    install_state(ir, scope, resolved);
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
    ir: &mut CadIr,
    scope: &ProductDefinitionId,
    config: &ConfigurationId,
    limits: &ResourceLimits,
) -> Result<Option<InstalledFallback>, ApplicationError> {
    let stored = stored_states(ir, scope, config);
    let (id, status) = match stored.as_slice() {
        [] => return Ok(None),
        [(id, status)] => (id, *status),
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
    let resolved = ir
        .resolved_evaluation_state(id, limits)
        .map_err(resolution_error)?;
    let poses = resolved.poses().clone();
    install_state(ir, scope, resolved);
    Ok(Some(InstalledFallback { status, poses }))
}

fn measured_configuration(
    config: &ConfigurationId,
    scope: &ProductDefinitionId,
    status: Option<EvaluationStatus>,
) -> MeasuredState {
    MeasuredState {
        kind: StateKind::Configuration,
        id: config.as_str().to_owned(),
        scope: scope.as_str().to_owned(),
        position: None,
        status: StateStatus(status),
        dropped: None,
    }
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

fn reject_current(loaded: &LoadedDocument) -> Result<(), ApplicationError> {
    for scope in &loaded.ir().design.scopes {
        for current in &scope.current {
            if current.status != EvaluationStatus::Current {
                let message = format!(
                    "current state of {} has status {}",
                    scope.definition,
                    current.status.as_str()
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
                transform: Some(*transform),
                ..NestedOverride::new(nested)
            });
        }
    }
}

#[cfg(all(test, feature = "fcstd"))]
mod tests {
    use super::*;

    /// The document of a measured state is not the one its decode returned.
    #[test]
    fn a_measured_state_ends_what_the_decode_found_of_the_document() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/freecad_fcstd/fixtures/design_history.FCStd");
        let mut loaded = crate::loader::load_artifact(
            &cadmpeg_registry::InputCatalog::with_builtins(),
            &path,
            &cadmpeg_ir::codec::DecodeOptions::default(),
            None,
        )
        .expect("load the FreeCAD design-history fixture");
        assert!(loaded.encode_input().is_unedited());
        let evaluation = loaded
            .ir()
            .design
            .evaluations
            .iter()
            .find(|evaluation| evaluation.content.is_some())
            .map(|evaluation| evaluation.id.as_str().to_owned());
        assert!(evaluation.is_some());
        let history = HistoryArgs {
            evaluation,
            config: None,
            scope: None,
            reject_stale: false,
        };
        select(&mut loaded, &history, &ResourceLimits::desktop())
            .expect("select the state")
            .expect("a state");
        assert!(!loaded.encode_input().is_unedited());
    }
}

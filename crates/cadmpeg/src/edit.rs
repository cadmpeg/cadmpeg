// SPDX-License-Identifier: Apache-2.0
//! The edit of the `edit` command: one transactional parameter or
//! configuration edit of a loaded document, and the report of its impact.
//! `commands::convert` loads, checks, and writes the edited document.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use anyhow::anyhow;
use cadmpeg_core::text::number_length;
use cadmpeg_ir::changes::Literal;
use cadmpeg_ir::design::configuration::{DesignConfiguration, ParameterOverride};
use cadmpeg_ir::design::dimension::RefTarget;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::format_unit;
use cadmpeg_ir::design::ids::{ConfigurationId, EvaluationId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::refs::Position;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::queries::history::DependencyNode;
use cadmpeg_ir::queries::EditError;
use cadmpeg_ir::queries::ParameterDrivers;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;
use serde::Serialize;

use crate::application::document::{DocumentEdit, LoadedDocument};
use crate::application::refusal::{ApplicationError, ConversionRefusal};
use crate::design_projection::{self, DesignIndex};
use cadmpeg_check::edit::Editor;

pub(crate) enum EditRequest<'a> {
    Parameters(&'a [String]),
    Configuration {
        config: &'a str,
        scope: Option<&'a str>,
    },
}

impl EditRequest<'_> {
    pub(crate) fn document_edit(&self) -> DocumentEdit {
        match self {
            Self::Parameters(sets) => DocumentEdit::Parameters(
                sets.iter()
                    .map(|token| {
                        token
                            .split_once('=')
                            .map_or(token.as_str(), |(parameter, _)| parameter)
                            .to_owned()
                    })
                    .collect(),
            ),
            Self::Configuration { config, .. } => DocumentEdit::Configuration((*config).to_owned()),
        }
    }
}

pub(crate) struct EditOutcome {
    pub(crate) report: serde_json::Value,
    pub(crate) summary: Vec<String>,
    pub(crate) affected: Vec<String>,
}

struct ParameterEdit {
    id: ParameterId,
    name: String,
    value: String,
    literal: Literal,
}

#[derive(Serialize)]
struct EditReport {
    applied_edits: Vec<AppliedEdit>,
    recomputed_parameters: Vec<ParameterChange>,
    cleared_parameters: Vec<ParameterChange>,
    removed_overrides: Vec<RemovedOverride>,
    affected_features: Vec<NamedRecord>,
    invalidated_states: Vec<serde_json::Value>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum AppliedEdit {
    Parameter {
        parameter: String,
        name: String,
        requested: String,
        old_value: Option<ReportValue>,
        new_value: Option<ReportValue>,
        changed: bool,
    },
    Configuration {
        scope: String,
        scope_name: Option<String>,
        old_configuration: Option<String>,
        old_configuration_name: Option<String>,
        new_configuration: String,
        new_configuration_name: Option<String>,
        changed: bool,
    },
}

#[derive(Serialize)]
struct ParameterChange {
    parameter: String,
    name: String,
    old_value: Option<ReportValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_value: Option<ReportValue>,
}

#[derive(Serialize)]
struct RemovedOverride {
    holder: &'static str,
    id: String,
    holder_name: Option<String>,
    parameter: String,
    name: String,
    old_value: Option<ReportValue>,
}

#[derive(Serialize)]
struct NamedRecord {
    id: String,
    name: Option<String>,
}

/// A parameter value in the canonical unit of its kind.
#[derive(Serialize, Clone, PartialEq)]
struct ReportValue {
    value: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
}

impl ReportValue {
    fn text(&self) -> String {
        let value = match &self.value {
            serde_json::Value::Number(number) => number
                .as_f64()
                .map_or_else(|| number.to_string(), crate::digits::number),
            serde_json::Value::String(text) => text.clone(),
            value => value.to_string(),
        };
        match &self.unit {
            Some(unit) => format!("{value} {unit}"),
            None => value,
        }
    }
}

fn parameter_value_text(
    index: &DesignIndex<'_>,
    id: &ParameterId,
    value: Option<&Option<ParameterValue>>,
) -> String {
    let Some(value) = value.and_then(Option::as_ref) else {
        return "unset".to_owned();
    };
    if let Some(unit) = index
        .parameter(id)
        .and_then(|parameter| parameter.unit.as_ref())
        .filter(|unit| unit.canonical().is_some())
    {
        let text = design_projection::value_text(value, Some(unit));
        let unit = format_unit(unit);
        return format!("{text} {unit}");
    }
    report_value(index, id, Some(&Some(value.clone())))
        .map_or_else(|| "unset".to_owned(), |value| value.text())
}

pub(crate) fn apply(
    loaded: &mut LoadedDocument,
    request: &EditRequest<'_>,
) -> Result<EditOutcome, ApplicationError> {
    let original = loaded.ir();
    let (edited, outcome) = match request {
        EditRequest::Parameters(sets) => {
            let edits = resolve_parameters(original, sets)?;
            edit_parameters(original, &edits)?
        }
        EditRequest::Configuration { config, scope } => {
            let scope = select_scope(original, *scope, config)?;
            let configuration = select_configuration(original, &scope, config)?;
            edit_configuration(original, &scope, &configuration)?
        }
    };
    if let Some(edited) = edited {
        loaded.replace_edited(edited, request.document_edit());
    }
    Ok(outcome)
}

fn edit_parameters(
    original: &CadIr,
    edits: &[ParameterEdit],
) -> Result<(Option<CadIr>, EditOutcome), ApplicationError> {
    for edit in edits {
        if let Some(configuration) = active_override(original, &edit.id) {
            return Err(ConversionRefusal::EditRejected {
                message: format!(
                    "{name} is overridden by the active configuration {configuration}, so --set \
                     {name}={value} does not change the value the design evaluates; pass \
                     --config with a configuration that does not override {name}",
                    name = edit.name,
                    value = edit.value,
                ),
            }
            .into());
        }
    }
    let before = parameter_caches(original, false, true).map_err(|error| rejected(&error))?;
    let index = DesignIndex::new(original);
    let document = set_parameters(original, edits.iter())?;
    let trial = parameter_caches(&document, false, false).map_err(|error| rejected(&error))?;
    let changed: BTreeSet<&ParameterId> = edits
        .iter()
        .filter(|edit| !same_value(before.get(&edit.id), trial.get(&edit.id)))
        .map(|edit| &edit.id)
        .collect();
    let (document, after) = if changed.is_empty() {
        (None, None)
    } else if changed.len() < edits.len() {
        let document = set_parameters(
            original,
            edits.iter().filter(|edit| changed.contains(&edit.id)),
        )?;
        let after = parameter_caches(&document, false, false).map_err(|error| rejected(&error))?;
        (Some(document), Some(after))
    } else {
        (Some(document), Some(trial))
    };
    let after_ref = after.as_ref().unwrap_or(&before);
    let mut applied = Vec::with_capacity(edits.len());
    let mut summary = Vec::with_capacity(edits.len());
    {
        let edited = document.as_ref().map(DesignIndex::new);
        for edit in edits {
            let did_change = changed.contains(&edit.id);
            applied.push(applied_parameter(
                &index, edit, &before, after_ref, did_change,
            ));
            let old = parameter_value_text(&index, &edit.id, before.get(&edit.id));
            if did_change {
                let new = match edited.as_ref() {
                    Some(edited) => parameter_value_text(edited, &edit.id, after_ref.get(&edit.id)),
                    None => old.clone(),
                };
                summary.push(format!("edit: {} {old} -> {new}", edit.name));
            } else {
                summary.push(format!(
                    "edit: {} is already {old}; nothing changed",
                    edit.name
                ));
            }
        }
    }
    let Some(document) = document else {
        return Ok((None, outcome(&empty_report(applied), summary, Vec::new())?));
    };
    let seeds = changed
        .iter()
        .map(|id| DependencyNode::Parameter((*id).clone()))
        .collect::<Vec<_>>();
    let edited_ids: BTreeSet<&ParameterId> = edits.iter().map(|edit| &edit.id).collect();
    let (report, summary, affected) = {
        let edited = DesignIndex::new(&document);
        Impact::of(
            &index,
            &edited,
            &before,
            after_ref,
            &edited_ids,
            seeds,
            None,
        )?
        .report(applied, summary)
    };
    Ok((Some(document), outcome(&report, summary, affected)?))
}

fn set_parameters<'a>(
    original: &CadIr,
    edits: impl Iterator<Item = &'a ParameterEdit>,
) -> Result<CadIr, ApplicationError> {
    let mut document = original.clone();
    let edits = edits.collect::<Vec<_>>();
    let mut editor =
        Editor::new(&mut document, &Strictness::default()).map_err(|error| rejected(&error))?;
    for edit in &edits {
        editor
            .set_dimension(&edit.id, edit.literal.clone())
            .map_err(|error| parameter_refusal(&DesignIndex::new(original), edit, &error))?;
    }
    Ok(document)
}

fn edit_configuration(
    original: &CadIr,
    scope: &ProductDefinitionId,
    configuration: &ConfigurationId,
) -> Result<(Option<CadIr>, EditOutcome), ApplicationError> {
    let old = original
        .design
        .scopes
        .iter()
        .find(|candidate| candidate.definition == *scope)
        .and_then(|candidate| candidate.active_configuration.clone());
    let changed = old.as_ref() != Some(configuration);
    let applied = vec![AppliedEdit::Configuration {
        scope: scope.as_str().to_owned(),
        scope_name: design_projection::definition_name(original, scope),
        old_configuration: old.as_ref().map(|id| id.as_str().to_owned()),
        old_configuration_name: old.as_ref().and_then(|id| configuration_name(original, id)),
        new_configuration: configuration.as_str().to_owned(),
        new_configuration_name: configuration_name(original, configuration),
        changed,
    }];
    let scope_text = design_projection::definition_name(original, scope)
        .unwrap_or_else(|| scope.as_str().to_owned());
    let name = |id: &ConfigurationId| {
        configuration_name(original, id).unwrap_or_else(|| id.as_str().to_owned())
    };
    if !changed {
        return Ok((
            None,
            outcome(
                &empty_report(applied),
                vec![format!(
                    "edit: {} is already the active configuration of {scope_text}; nothing changed",
                    name(configuration)
                )],
                Vec::new(),
            )?,
        ));
    }
    let before = parameter_caches(original, true, true).map_err(|error| rejected(&error))?;
    let mut document = original.clone();
    Editor::new(&mut document, &Strictness::default())
        .and_then(|mut editor| editor.set_active_configuration(scope, configuration))
        .map_err(|error| rejected(&error))?;
    let after = parameter_caches(&document, true, false).map_err(|error| rejected(&error))?;
    let summary = vec![format!(
        "edit: active configuration of {scope_text} {} -> {}",
        old.as_ref().map_or_else(|| "none".to_owned(), name),
        name(configuration)
    )];
    let seeds = after
        .iter()
        .filter(|(id, value)| !same_value(before.get(*id), Some(*value)))
        .map(|(id, _)| DependencyNode::Parameter(id.clone()))
        .collect();
    let switched = SwitchedConfiguration {
        scope,
        old: old.as_ref(),
        new: configuration,
    };
    let impact = Impact::of(
        &DesignIndex::new(original),
        &DesignIndex::new(&document),
        &before,
        &after,
        &BTreeSet::new(),
        seeds,
        Some(&switched),
    )?;
    let (report, summary, affected) = impact.report(applied, summary);
    Ok((Some(document), outcome(&report, summary, affected)?))
}

fn outcome(
    report: &EditReport,
    summary: Vec<String>,
    affected: Vec<String>,
) -> Result<EditOutcome, ApplicationError> {
    Ok(EditOutcome {
        report: cadmpeg_core::serde_erase::json::to_value(report)
            .map_err(|error| ApplicationError::from(anyhow!(error)))?,
        summary,
        affected,
    })
}

fn empty_report(applied: Vec<AppliedEdit>) -> EditReport {
    EditReport {
        applied_edits: applied,
        recomputed_parameters: Vec::new(),
        cleared_parameters: Vec::new(),
        removed_overrides: Vec::new(),
        affected_features: Vec::new(),
        invalidated_states: Vec::new(),
    }
}

fn applied_parameter(
    index: &DesignIndex<'_>,
    edit: &ParameterEdit,
    before: &Caches,
    after: &Caches,
    changed: bool,
) -> AppliedEdit {
    AppliedEdit::Parameter {
        parameter: edit.id.as_str().to_owned(),
        name: edit.name.clone(),
        requested: edit.value.clone(),
        old_value: report_value(index, &edit.id, before.get(&edit.id)),
        new_value: report_value(index, &edit.id, after.get(&edit.id)),
        changed,
    }
}

struct SwitchedConfiguration<'a> {
    scope: &'a ProductDefinitionId,
    old: Option<&'a ConfigurationId>,
    new: &'a ConfigurationId,
}

struct Impact {
    recomputed: Vec<ParameterChange>,
    cleared: Vec<ParameterChange>,
    removed: Vec<RemovedOverride>,
    features: Vec<NamedRecord>,
    states: Vec<serde_json::Value>,
}

impl Impact {
    fn of(
        before: &DesignIndex<'_>,
        after: &DesignIndex<'_>,
        before_caches: &Caches,
        after_caches: &Caches,
        edited: &BTreeSet<&ParameterId>,
        seeds: Vec<DependencyNode>,
        switched: Option<&SwitchedConfiguration<'_>>,
    ) -> Result<Self, ApplicationError> {
        let mut recomputed = Vec::new();
        let mut cleared = Vec::new();
        for (id, new_value) in after_caches {
            let old_value = before_caches.get(id).cloned().flatten();
            if edited.contains(id) || same_value(Some(&old_value), Some(new_value)) {
                continue;
            }
            let change = ParameterChange {
                parameter: id.as_str().to_owned(),
                name: parameter_name(after, id),
                old_value: report_value(before, id, Some(&old_value)),
                new_value: report_value(after, id, Some(new_value)),
            };
            if new_value.is_some() {
                recomputed.push(change);
            } else {
                cleared.push(change);
            }
        }
        let mut feature_ids: BTreeSet<FeatureId> = after
            .ir
            .design_dependencies()
            .map_err(|error| rejected(&error))?
            .dependents(seeds)
            .features
            .into_iter()
            .collect();
        if let Some(switched) = switched {
            feature_ids.extend(switched_features(before.ir, after.ir, switched)?);
        }
        let features = feature_ids
            .iter()
            .map(|id| NamedRecord {
                id: id.as_str().to_owned(),
                name: after.feature_name(id).map(str::to_owned),
            })
            .collect();
        Ok(Self {
            recomputed,
            cleared,
            removed: removed_overrides(before, after.ir),
            features,
            states: invalidated_states(before.ir, after.ir)?,
        })
    }

    fn report(
        self,
        applied: Vec<AppliedEdit>,
        mut summary: Vec<String>,
    ) -> (EditReport, Vec<String>, Vec<String>) {
        let affected: Vec<String> = self
            .features
            .iter()
            .map(|feature| feature.name.clone().unwrap_or_else(|| feature.id.clone()))
            .collect();
        let mut counts = Vec::new();
        if !self.recomputed.is_empty() {
            counts.push(format!("{} parameter(s) recomputed", self.recomputed.len()));
        }
        if !self.cleared.is_empty() {
            counts.push(format!(
                "{} parameter cache(s) cleared: {}",
                self.cleared.len(),
                self.cleared
                    .iter()
                    .map(|change| change.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !affected.is_empty() {
            counts.push(format!(
                "{} feature(s) affected: {}",
                affected.len(),
                affected.join(", ")
            ));
        }
        if !self.states.is_empty() {
            counts.push(format!(
                "{} state(s) now stale or failed",
                self.states.len()
            ));
        }
        if counts.is_empty() {
            summary.push("edit: no feature depends on the edited value".to_owned());
        } else {
            summary.push(format!("edit: {}", counts.join("; ")));
        }
        for removed in &self.removed {
            let holder = removed.holder_name.as_deref().unwrap_or(&removed.id);
            summary.push(format!(
                "warning: edit: removed the override of {} in {} {holder} ({}), which no \
                 expression recomputes; {holder} now takes the edited value",
                removed.name,
                removed.holder,
                removed
                    .old_value
                    .as_ref()
                    .map_or_else(|| "no value".to_owned(), ReportValue::text),
            ));
        }
        (
            EditReport {
                applied_edits: applied,
                recomputed_parameters: self.recomputed,
                cleared_parameters: self.cleared,
                removed_overrides: self.removed,
                affected_features: self.features,
                invalidated_states: self.states,
            },
            summary,
            affected,
        )
    }
}

fn switched_features(
    before: &CadIr,
    after: &CadIr,
    switched: &SwitchedConfiguration<'_>,
) -> Result<BTreeSet<FeatureId>, ApplicationError> {
    let after_states = after
        .configured_feature_states(switched.scope, switched.new)
        .map_err(|error| rejected(&error))?;
    let before_base = || match before.configured_feature_states(switched.scope, None) {
        Ok(states) => Ok(Some(states)),
        Err(EditError::Unstated { .. }) => Ok(None),
        Err(error) => Err(rejected(&error)),
    };
    let before_states = match switched.old {
        Some(old) => match before.configured_feature_states(switched.scope, old) {
            Ok(states) => Some(states),
            Err(EditError::Unstated { .. }) => None,
            Err(error) => return Err(rejected(&error)),
        },
        None => before_base()?,
    };
    let mut features = BTreeSet::new();
    if let Some(before_states) = before_states {
        for id in before_states.keys().chain(after_states.keys()) {
            if before_states.get(id) != after_states.get(id) {
                features.insert(id.clone());
            }
        }
    } else {
        for (id, after_state) in &after_states {
            if after_state.suppressed.is_some() || after_state.definition.is_some() {
                features.insert(id.clone());
            }
        }
    }
    Ok(features)
}

fn active_override(document: &CadIr, parameter: &ParameterId) -> Option<String> {
    let scope = &document
        .design
        .parameters
        .iter()
        .find(|candidate| &candidate.id == parameter)?
        .scope;
    let active = document
        .design
        .scopes
        .iter()
        .find(|candidate| &candidate.definition == scope)?
        .active_configuration
        .as_ref()?;
    let configuration = find_configuration(document, active)?;
    configuration
        .overrides
        .parameters
        .get(parameter)?
        .expression
        .as_ref()?;
    Some(configuration.name.as_ref().map_or_else(
        || configuration.id.as_str().to_owned(),
        |name| name.as_str().to_owned(),
    ))
}

fn removed_overrides(before: &DesignIndex<'_>, after: &CadIr) -> Vec<RemovedOverride> {
    let mut removed = Vec::new();
    let mut compare =
        |holder: &'static str,
         id: &str,
         holder_name: Option<String>,
         old: &BTreeMap<ParameterId, ParameterOverride>,
         new: Option<&BTreeMap<ParameterId, ParameterOverride>>| {
            for (parameter, entry) in old {
                if new.is_some_and(|new| new.contains_key(parameter)) {
                    continue;
                }
                removed.push(RemovedOverride {
                    holder,
                    id: id.to_owned(),
                    holder_name: holder_name.clone(),
                    parameter: parameter.as_str().to_owned(),
                    name: parameter_name(before, parameter),
                    old_value: report_value(before, parameter, Some(&entry.value)),
                });
            }
        };
    for configuration in &before.ir.design.configurations {
        let new = after
            .design
            .configurations
            .iter()
            .find(|candidate| candidate.id == configuration.id)
            .map(|candidate| &candidate.overrides.parameters);
        compare(
            "configuration",
            configuration.id.as_str(),
            configuration
                .name
                .as_ref()
                .map(|name| name.as_str().to_owned()),
            &configuration.overrides.parameters,
            new,
        );
    }
    for arrangement in &before.ir.design.arrangements {
        let new = after
            .design
            .arrangements
            .iter()
            .find(|candidate| candidate.id == arrangement.id)
            .map(|candidate| &candidate.overrides.parameters);
        compare(
            "arrangement",
            arrangement.id.as_str(),
            arrangement
                .name
                .as_ref()
                .map(|name| name.as_str().to_owned()),
            &arrangement.overrides.parameters,
            new,
        );
    }
    removed
}

fn invalidated_states(
    before: &CadIr,
    after: &CadIr,
) -> Result<Vec<serde_json::Value>, ApplicationError> {
    let before_currents = current_statuses(before);
    let after_currents = current_statuses(after);
    let mut states = Vec::new();
    for ((scope, position), old_status) in &before_currents {
        let Some(new_status) = after_currents.get(&(scope.clone(), position.clone())) else {
            continue;
        };
        if new_status == old_status || *new_status == EvaluationStatus::Current {
            continue;
        }
        states.push(cadmpeg_core::json!({
            "kind": "current",
            "scope": scope.as_str(),
            "position": json_of(position)?,
            "old_status": json_of(old_status)?,
            "new_status": json_of(new_status)?,
        }));
    }
    let after_evaluations = evaluation_statuses(after);
    for (id, old_status) in &evaluation_statuses(before) {
        let Some(new_status) = after_evaluations.get(id) else {
            continue;
        };
        if new_status == old_status || *new_status == EvaluationStatus::Current {
            continue;
        }
        states.push(cadmpeg_core::json!({
            "kind": "evaluation",
            "evaluation": id.as_str(),
            "old_status": json_of(old_status)?,
            "new_status": json_of(new_status)?,
        }));
    }
    Ok(states)
}

type Caches = BTreeMap<ParameterId, Option<ParameterValue>>;

fn parameter_caches(
    document: &CadIr,
    use_active_configuration: bool,
    allow_unstated_active: bool,
) -> Result<Caches, EditError> {
    let mut caches = BTreeMap::new();
    for parameter in &document.design.parameters {
        let active = if use_active_configuration {
            document
                .design
                .scopes
                .iter()
                .find(|scope| scope.definition == parameter.scope)
                .and_then(|scope| scope.active_configuration.as_ref())
        } else {
            None
        };
        let value = match document.parameter_cache(&parameter.id, active) {
            Ok(value) => value.cloned(),
            Err(EditError::Unstated { .. }) if allow_unstated_active => None,
            Err(error) => return Err(error),
        };
        caches.insert(parameter.id.clone(), value);
    }
    Ok(caches)
}

/// The relative difference that one unit conversion's rounding leaves.
const UNIT_CONVERSION_ROUNDING: f64 = 1e-12;

/// Two caches hold one value. Numbers compare to the rounding of one unit
/// conversion.
fn same_value(
    before: Option<&Option<ParameterValue>>,
    after: Option<&Option<ParameterValue>>,
) -> bool {
    match (before.cloned().flatten(), after.cloned().flatten()) {
        (Some(ParameterValue::Number(before)), Some(ParameterValue::Number(after))) => {
            let (before, after) = (before.get(), after.get());
            (before - after).abs()
                <= UNIT_CONVERSION_ROUNDING * before.abs().max(after.abs()).max(1.0)
        }
        (before, after) => before == after,
    }
}

fn current_statuses(
    document: &CadIr,
) -> BTreeMap<(ProductDefinitionId, Position), EvaluationStatus> {
    document
        .design
        .scopes
        .iter()
        .flat_map(|scope| {
            scope
                .current
                .iter()
                .map(|state| ((scope.definition.clone(), state.at.clone()), state.status))
        })
        .collect()
}

fn evaluation_statuses(document: &CadIr) -> BTreeMap<EvaluationId, EvaluationStatus> {
    document
        .design
        .evaluations
        .iter()
        .map(|evaluation| (evaluation.id.clone(), evaluation.status))
        .collect()
}

fn parameter_kind<'a>(index: &DesignIndex<'a>, id: &ParameterId) -> Option<&'a ValueKind> {
    index.parameter(id)?.kind.as_ref()
}

fn parameter_name(index: &DesignIndex<'_>, id: &ParameterId) -> String {
    index
        .parameter(id)
        .and_then(|parameter| parameter.name.as_ref())
        .map_or_else(|| id.as_str().to_owned(), |name| name.as_str().to_owned())
}

fn find_configuration<'a>(
    document: &'a CadIr,
    id: &ConfigurationId,
) -> Option<&'a DesignConfiguration> {
    document
        .design
        .configurations
        .iter()
        .find(|configuration| &configuration.id == id)
}

fn configuration_name(document: &CadIr, id: &ConfigurationId) -> Option<String> {
    find_configuration(document, id)?
        .name
        .as_ref()
        .map(|name| name.as_str().to_owned())
}

fn report_value(
    index: &DesignIndex<'_>,
    id: &ParameterId,
    value: Option<&Option<ParameterValue>>,
) -> Option<ReportValue> {
    let value = value?.as_ref()?;
    Some(match value {
        ParameterValue::Number(number) => ReportValue {
            value: cadmpeg_core::json!(number.get()),
            unit: match parameter_kind(index, id) {
                Some(ValueKind::Quantity(quantity)) => canonical_unit(*quantity),
                _ => None,
            },
        },
        ParameterValue::Integer(value) => ReportValue {
            value: cadmpeg_core::json!(value),
            unit: None,
        },
        ParameterValue::Boolean(value) => ReportValue {
            value: cadmpeg_core::json!(value),
            unit: None,
        },
        ParameterValue::Text(value) => ReportValue {
            value: cadmpeg_core::json!(value),
            unit: None,
        },
    })
}

fn canonical_unit(quantity: Quantity) -> Option<String> {
    let factors = [
        ("mm", quantity.length),
        ("kg", quantity.mass),
        ("rad", quantity.angle),
        ("s", quantity.time),
    ];
    let term = |symbol: &str, power: i8| {
        if power.unsigned_abs() == 1 {
            symbol.to_owned()
        } else {
            format!("{symbol}^{}", power.unsigned_abs())
        }
    };
    let numerator = factors
        .iter()
        .filter(|(_, power)| *power > 0)
        .map(|(symbol, power)| term(symbol, *power))
        .collect::<Vec<_>>();
    let denominator = factors
        .iter()
        .filter(|(_, power)| *power < 0)
        .map(|(symbol, power)| term(symbol, *power))
        .collect::<Vec<_>>();
    match (numerator.is_empty(), denominator.is_empty()) {
        (true, true) => None,
        (false, true) => Some(numerator.join("*")),
        (true, false) => Some(format!("1/{}", denominator.join("/"))),
        (false, false) => Some(format!("{}/{}", numerator.join("*"), denominator.join("/"))),
    }
}

fn set_unit(quantity: Quantity) -> Option<&'static str> {
    match (
        quantity.length,
        quantity.mass,
        quantity.angle,
        quantity.time,
    ) {
        (1, 0, 0, 0) => Some("mm"),
        (0, 0, 1, 0) => Some("deg"),
        (0, 1, 0, 0) => Some("kg"),
        (0, 0, 0, 1) => Some("s"),
        _ => None,
    }
}

fn parameter_refusal(
    index: &DesignIndex<'_>,
    edit: &ParameterEdit,
    error: &EditError,
) -> ApplicationError {
    let set = format!("--set {}={}", edit.name, edit.value);
    let message = match error {
        EditError::KindMismatch { .. } => format!(
            "{set}: {} {}",
            edit.name,
            kind_advice(parameter_kind(index, &edit.id), &edit.literal)
        ),
        EditError::DrivenParameter { drivers, .. } => {
            format!("{set}: {} {}", edit.name, driver_advice(index, drivers))
        }
        error => format!("{set}: {error}"),
    };
    ConversionRefusal::EditRejected { message }.into()
}

fn kind_advice(kind: Option<&ValueKind>, literal: &Literal) -> String {
    let number = match literal {
        Literal::Number { value, .. } => value.get().to_string(),
        _ => "10".to_owned(),
    };
    let Some(kind) = kind else {
        return "states no kind, so --set cannot type a value for it".to_owned();
    };
    let name = design_projection::kind_text(kind);
    let advice = match kind {
        ValueKind::Quantity(quantity) => match (set_unit(*quantity), canonical_unit(*quantity)) {
            (Some(unit), _) => {
                format!("pass a number with a unit of that quantity, such as {number}{unit}")
            }
            (None, None) => format!("pass a number with no unit, such as {number}"),
            (None, Some(unit)) => {
                return format!(
                    "has the kind {name} in {unit}; --set reads no unit of that quantity"
                )
            }
        },
        ValueKind::Integer => "pass a whole number with no unit, such as 3".to_owned(),
        ValueKind::Boolean => "pass true or false".to_owned(),
        ValueKind::Text => "pass a JSON string, such as \"\\\"text\\\"\"".to_owned(),
        ValueKind::Native(_) => return format!("has the kind {name}, which --set cannot write"),
    };
    format!("has the kind {name}; {advice}")
}

fn driver_advice(index: &DesignIndex<'_>, drivers: &ParameterDrivers) -> String {
    match drivers {
        ParameterDrivers::Geometry => {
            "is a reference dimension that geometry drives; it takes no value".to_owned()
        }
        ParameterDrivers::Program(program) => {
            format!("is assigned by the parameter program {program}; it takes no value")
        }
        ParameterDrivers::References(references) => {
            let names = references
                .iter()
                .map(|reference| match &reference.target {
                    RefTarget::Parameter(id) => parameter_name(index, id),
                    RefTarget::External { name, .. } => format!("{name} (external)"),
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join(", ");
            format!("is an expression of {names}; set {names} instead")
        }
        _ => "is driven by another record; it takes no value".to_owned(),
    }
}

fn select_scope(
    document: &CadIr,
    requested: Option<&str>,
    config: &str,
) -> Result<ProductDefinitionId, ApplicationError> {
    if document.design.scopes.is_empty() {
        return Err(operational("the document has no design scope for --config"));
    }
    if let Some(token) = requested {
        return design_projection::select_scope(document, "--scope", token).map_err(operational);
    }
    if let [scope] = document.design.scopes.as_slice() {
        return Ok(scope.definition.clone());
    }
    design_projection::select_configuration(document, "--config", config, None)
        .map(|record| record.scope.clone())
        .map_err(operational)
}

fn select_configuration(
    document: &CadIr,
    scope: &ProductDefinitionId,
    token: &str,
) -> Result<ConfigurationId, ApplicationError> {
    design_projection::select_configuration(document, "--config", token, Some(scope))
        .map(|record| record.id.clone())
        .map_err(operational)
}

fn resolve_parameters(
    document: &CadIr,
    sets: &[String],
) -> Result<Vec<ParameterEdit>, ApplicationError> {
    let index = DesignIndex::new(document);
    let mut edits = Vec::with_capacity(sets.len());
    let mut seen = BTreeSet::new();
    for token in sets {
        let (parameter, value) = split_set(token)?;
        let id = resolve_parameter(document, parameter)?;
        let name = parameter_name(&index, &id);
        if !seen.insert(id.clone()) {
            return Err(operational(format!("duplicate --set target {name}")));
        }
        let literal = parse_literal(&name, value)?;
        edits.push(ParameterEdit {
            id,
            name,
            value: value.to_owned(),
            literal,
        });
    }
    Ok(edits)
}

fn resolve_parameter(document: &CadIr, token: &str) -> Result<ParameterId, ApplicationError> {
    design_projection::select_parameter(document, "--set", token, None).map_err(operational)
}

fn split_set(token: &str) -> Result<(&str, &str), ApplicationError> {
    let Some((parameter, value)) = token.split_once('=') else {
        return Err(operational(format!(
            "--set {token:?} has no '='; pass PARAM=VALUE"
        )));
    };
    if parameter.is_empty() || value.is_empty() {
        return Err(operational(format!(
            "--set {token:?} has an empty parameter or value"
        )));
    }
    Ok((parameter, value))
}

fn parse_literal(name: &str, value: &str) -> Result<Literal, ApplicationError> {
    let text = value.trim();
    if text.is_empty() {
        return Err(operational(format!(
            "--set {name}={value}: the value is empty"
        )));
    }
    match text {
        "true" => return Ok(Literal::Boolean(true)),
        "false" => return Ok(Literal::Boolean(false)),
        _ => {}
    }
    if text.starts_with('"') {
        let text_value: String = serde_json::from_str(text).map_err(|error| {
            operational(format!(
                "--set {name}={value}: the value is not a JSON string: {error}"
            ))
        })?;
        return Ok(Literal::Text(text_value));
    }
    parse_number(name, text)
}

fn parse_number(name: &str, text: &str) -> Result<Literal, ApplicationError> {
    let syntax = || value_syntax(name, text, None);
    let bytes = text.as_bytes();
    let sign = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let index = sign
        .checked_add(number_length(&bytes[sign..]).ok_or_else(syntax)?)
        .ok_or_else(syntax)?;
    let number = &text[..index];
    let rest = text[index..].trim();
    let parsed: f64 = number.parse().map_err(|_| syntax())?;
    let Some(value) = FiniteReal::new(parsed) else {
        return Err(operational(format!(
            "--set {name}={text}: {number} is not a finite number"
        )));
    };
    let unit = if rest.is_empty() {
        Unit::default()
    } else {
        let Some(symbol) = UnitSymbol::ALL
            .iter()
            .copied()
            .find(|symbol| symbol.name() == rest)
        else {
            return Err(value_syntax(name, text, Some(rest)));
        };
        Unit::from(symbol)
    };
    Ok(Literal::Number { value, unit })
}

fn value_syntax(name: &str, text: &str, unit: Option<&str>) -> ApplicationError {
    let units = UnitSymbol::ALL
        .iter()
        .map(|symbol| symbol.name())
        .collect::<Vec<_>>()
        .join(", ");
    let what = match unit {
        Some(unit) => format!("{unit:?} is not a unit"),
        None => "the value is not a number with an optional unit".to_owned(),
    };
    operational(format!(
        "--set {name}={text}: {what}. VALUE is true, false, a JSON string, or a number with an \
         optional unit, such as 30mm or -3.5 deg; --set takes no expression. Units: {units}"
    ))
}

fn json_of(value: &impl Serialize) -> Result<serde_json::Value, ApplicationError> {
    cadmpeg_core::serde_erase::json::to_value(value).map_err(|error| anyhow!(error).into())
}

fn rejected(error: &EditError) -> ApplicationError {
    ConversionRefusal::EditRejected {
        message: error.to_string(),
    }
    .into()
}

fn operational(message: impl Into<String>) -> ApplicationError {
    anyhow::Error::msg(message.into()).into()
}

#[cfg(test)]
mod tests {
    use super::{switched_features, SwitchedConfiguration};
    use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides, ParameterOverride};
    use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
    use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
    use cadmpeg_ir::design::expr::{parse, Expression, Neutral};
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId, ParameterId};
    use cadmpeg_ir::design::options::NativeOptions;
    use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::design::units::ValueKind;
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::{CadIr, ProductDefinition, Storage};
    use std::collections::{BTreeMap, BTreeSet};

    fn id<T: TryFrom<String>>(kind: &str, name: &str) -> T
    where
        T::Error: std::fmt::Debug,
    {
        T::try_from(format!("test:edit:{kind}#{name}")).unwrap()
    }

    #[test]
    fn switched_features_distinguishes_active_from_unknown_suppression() {
        let mut ir = CadIr::empty();
        let scope: ProductDefinitionId = id("product-definition", "part");
        let container: ContainerId = id("container", "timeline");
        let feature: FeatureId = id("feature", "f1");
        let flag: ParameterId = id("parameter", "flag");
        let unset: ParameterId = id("parameter", "unset");
        let cfg: ConfigurationId = id("configuration", "cfg_unknown");
        ir.model
            .product_definitions
            .push(ProductDefinition::new(scope.clone(), Storage::Embedded));
        ir.design.containers.push(Container::Ordered {
            id: container.clone(),
            name: None,
            kind: OrderedKind::Timeline,
            members: vec![Member::Feature(feature.clone())],
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
        });
        let mut f = Feature::new(
            feature.clone(),
            FeatureDefinition::new(FeatureOperation::Native {
                kind: cadmpeg_ir::codec_name!("test:op"),
                marker: None,
                geometry: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }),
        );
        f.suppressed = Some(Dimension::Parameter(flag.clone()));
        ir.design.features.push(f);
        ir.design.parameters.push(DesignParameter {
            kind: Some(ValueKind::Boolean),
            value: Some(ParameterValue::Boolean(false)),
            ..DesignParameter::new(
                flag.clone(),
                scope.clone(),
                ParameterDefinition::Expression(Expression::Neutral(Neutral(
                    parse("false", &[], &[]).unwrap(),
                ))),
            )
        });
        ir.design.parameters.push(DesignParameter {
            kind: Some(ValueKind::Boolean),
            ..DesignParameter::new(unset.clone(), scope.clone(), ParameterDefinition::Unset)
        });
        let mut overrides = Overrides::default();
        overrides.parameters.insert(
            flag,
            ParameterOverride {
                expression: Some(Expression::Neutral(Neutral(
                    parse("$0", &[ParameterRef::new(RefTarget::Parameter(unset))], &[]).unwrap(),
                ))),
                ..ParameterOverride::new()
            },
        );
        ir.design.configurations.push(DesignConfiguration::new(
            cfg.clone(),
            scope.clone(),
            overrides,
        ));
        ir.design.scopes.push(DesignScope {
            definition: scope.clone(),
            roots: vec![container],
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        });
        ir.finalize();

        let switched = SwitchedConfiguration {
            scope: &scope,
            old: None,
            new: &cfg,
        };
        let affected = switched_features(&ir, &ir, &switched).unwrap();
        assert!(
            affected.contains(&feature),
            "switching from Some(false) to None suppression must report feature as affected: {affected:?}"
        );
    }

    #[test]
    fn switched_features_from_unstated_old_config_marks_stated_base_feature_affected() {
        use cadmpeg_ir::design::configuration::FeatureStateOverride;
        use cadmpeg_ir::topology::Unstated;

        let mut ir = CadIr::empty();
        let scope: ProductDefinitionId = id("product-definition", "part");
        let container: ContainerId = id("container", "timeline");
        let feature: FeatureId = id("feature", "f1");
        let old_cfg: ConfigurationId = id("configuration", "old_unstated");
        let new_cfg: ConfigurationId = id("configuration", "new_stated");
        ir.model
            .product_definitions
            .push(ProductDefinition::new(scope.clone(), Storage::Embedded));
        ir.design.containers.push(Container::Ordered {
            id: container.clone(),
            name: None,
            kind: OrderedKind::Timeline,
            members: vec![Member::Feature(feature.clone())],
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
        });
        let mut f = Feature::new(
            feature.clone(),
            FeatureDefinition::new(FeatureOperation::Native {
                kind: cadmpeg_ir::codec_name!("test:op"),
                marker: None,
                geometry: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }),
        );
        f.suppressed = Some(Dimension::Literal(false));
        ir.design.features.push(f);
        ir.design.configurations.push(DesignConfiguration {
            unstated: Some(Unstated::Members),
            ..DesignConfiguration::new(old_cfg.clone(), scope.clone(), Overrides::default())
        });
        let mut new_overrides = Overrides::default();
        new_overrides.features.insert(
            feature.clone(),
            FeatureStateOverride {
                suppressed: Some(false),
                ..FeatureStateOverride::new()
            },
        );
        ir.design.configurations.push(DesignConfiguration::new(
            new_cfg.clone(),
            scope.clone(),
            new_overrides,
        ));
        ir.design.scopes.push(DesignScope {
            definition: scope.clone(),
            roots: vec![container],
            active_configuration: Some(old_cfg.clone()),
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: Vec::new(),
            unproduced: BTreeSet::new(),
            unstated: None,
        });
        ir.finalize();

        let switched = SwitchedConfiguration {
            scope: &scope,
            old: Some(&old_cfg),
            new: &new_cfg,
        };
        let affected = switched_features(&ir, &ir, &switched).unwrap();
        assert!(
            affected.contains(&feature),
            "switching from an unstated old configuration must mark overridden features affected even when base matches new: {affected:?}"
        );
    }
}

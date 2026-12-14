// SPDX-License-Identifier: Apache-2.0
//! The edit of the `edit` command: one transactional parameter or
//! configuration edit of a loaded document, and the report of its impact.
//! `commands::convert` loads, checks, and writes the edited document.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroI8;

use anyhow::anyhow;
use cadmpeg_ir::design::configuration::ParameterOverride;
use cadmpeg_ir::design::dimension::{Dimension, RefTarget};
use cadmpeg_ir::design::edit::{DependencyNode, EditError, Literal, ParameterDrivers};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{ConfigurationId, EvaluationId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::refs::Position;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;
use serde::Serialize;

use crate::application::document::{DocumentEdit, LoadedDocument};
use crate::application::refusal::{ApplicationError, ConversionRefusal};

/// The power of the unit that `--set` states.
const UNIT_POWER: NonZeroI8 = match NonZeroI8::new(1) {
    Some(power) => power,
    None => panic!("1 is not zero"),
};

/// A `--set` or `--config` request of one `edit` invocation.
pub(crate) enum EditRequest<'a> {
    /// `--set PARAM=VALUE`, in order.
    Parameters(&'a [String]),
    /// `--config CONFIG`, with `--scope SCOPE`.
    Configuration {
        config: &'a str,
        scope: Option<&'a str>,
    },
}

impl EditRequest<'_> {
    /// The edit as the write admission names it, before the document is read.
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

/// What an applied edit changed.
pub(crate) struct EditOutcome {
    /// The `edit` object of the command report.
    pub(crate) report: serde_json::Value,
    /// One line per fact, for standard error.
    pub(crate) summary: Vec<String>,
    /// The features whose states the edit invalidated, by name.
    pub(crate) affected: Vec<String>,
}

struct ParameterEdit {
    id: ParameterId,
    name: String,
    value: String,
    literal: Literal,
}

enum Hit<T> {
    One(T),
    None,
    Many {
        kind: &'static str,
        ids: Vec<String>,
    },
}

enum TokenMatch<'a, T> {
    Empty,
    One(&'a T),
    None,
    AmbiguousName(Vec<String>),
    AmbiguousSuffix(Vec<String>),
}

struct ScopeRow {
    id: ProductDefinitionId,
    source_name: Option<String>,
    label: Option<String>,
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
            serde_json::Value::Number(number) => number.as_f64().map_or_else(
                || number.to_string(),
                |value| ((value * 1e9).round() / 1e9).to_string(),
            ),
            value => value.to_string(),
        };
        match &self.unit {
            Some(unit) => format!("{value} {unit}"),
            None => value,
        }
    }
}

/// Applies `request` to the loaded document and reports its impact. An edit
/// that changes no value leaves the document as it was.
pub(crate) fn apply(
    loaded: &mut LoadedDocument,
    request: &EditRequest<'_>,
) -> Result<EditOutcome, ApplicationError> {
    let original = &loaded.ir;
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
    let before = parameter_caches(original, false, true).map_err(|error| rejected(&error))?;
    let mut document = set_parameters(original, edits.iter())?;
    let trial = parameter_caches(&document, false, false).map_err(|error| rejected(&error))?;
    let changed: BTreeSet<&ParameterId> = edits
        .iter()
        .filter(|edit| !same_value(before.get(&edit.id), trial.get(&edit.id)))
        .map(|edit| &edit.id)
        .collect();
    if changed.is_empty() {
        let applied = edits
            .iter()
            .map(|edit| applied_parameter(original, edit, &before, &before, false))
            .collect::<Vec<_>>();
        let summary = edits
            .iter()
            .map(|edit| {
                let value = report_value(original, &edit.id, before.get(&edit.id))
                    .map_or_else(|| "unset".to_owned(), |value| value.text());
                format!("edit: {} is already {value}; nothing changed", edit.name)
            })
            .collect();
        return Ok((None, outcome(empty_report(applied), summary, Vec::new())?));
    }
    if changed.len() < edits.len() {
        document = set_parameters(
            original,
            edits.iter().filter(|edit| changed.contains(&edit.id)),
        )?;
    }
    let after = parameter_caches(&document, false, false).map_err(|error| rejected(&error))?;
    let applied = edits
        .iter()
        .map(|edit| applied_parameter(original, edit, &before, &after, changed.contains(&edit.id)))
        .collect::<Vec<_>>();
    let mut summary = Vec::new();
    for edit in edits {
        let old = report_value(original, &edit.id, before.get(&edit.id));
        let new = report_value(&document, &edit.id, after.get(&edit.id));
        let text = |value: Option<ReportValue>| {
            value.map_or_else(|| "unset".to_owned(), |value| value.text())
        };
        if changed.contains(&edit.id) {
            summary.push(format!(
                "edit: {} {} -> {}",
                edit.name,
                text(old),
                text(new)
            ));
        } else {
            summary.push(format!(
                "edit: {} is already {}; nothing changed",
                edit.name,
                text(old)
            ));
        }
    }
    let seeds = changed
        .iter()
        .map(|id| DependencyNode::Parameter((*id).clone()))
        .collect::<Vec<_>>();
    let edited_ids: BTreeSet<&ParameterId> = edits.iter().map(|edit| &edit.id).collect();
    let impact = Impact::of(
        original,
        &document,
        &before,
        &after,
        &edited_ids,
        seeds,
        None,
    )?;
    let (report, summary, affected) = impact.report(applied, summary);
    Ok((Some(document), outcome(report, summary, affected)?))
}

fn set_parameters<'a>(
    original: &CadIr,
    edits: impl Iterator<Item = &'a ParameterEdit>,
) -> Result<CadIr, ApplicationError> {
    let mut document = original.clone();
    let edits = edits.collect::<Vec<_>>();
    let mut editor = document
        .edit(&Strictness::default())
        .map_err(|error| rejected(&error))?;
    for edit in &edits {
        editor
            .set_dimension(&edit.id, edit.literal.clone())
            .map_err(|error| parameter_refusal(original, edit, &error))?;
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
        scope_name: scope_name(original, scope),
        old_configuration: old.as_ref().map(|id| id.as_str().to_owned()),
        old_configuration_name: old.as_ref().and_then(|id| configuration_name(original, id)),
        new_configuration: configuration.as_str().to_owned(),
        new_configuration_name: configuration_name(original, configuration),
        changed,
    }];
    let scope_text = scope_name(original, scope).unwrap_or_else(|| scope.as_str().to_owned());
    let name = |id: &ConfigurationId| {
        configuration_name(original, id).unwrap_or_else(|| id.as_str().to_owned())
    };
    if !changed {
        return Ok((
            None,
            outcome(
                empty_report(applied),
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
    document
        .edit(&Strictness::default())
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
        original,
        &document,
        &before,
        &after,
        &BTreeSet::new(),
        seeds,
        Some(&switched),
    )?;
    let (report, summary, affected) = impact.report(applied, summary);
    Ok((Some(document), outcome(report, summary, affected)?))
}

fn outcome(
    report: EditReport,
    summary: Vec<String>,
    affected: Vec<String>,
) -> Result<EditOutcome, ApplicationError> {
    Ok(EditOutcome {
        report: cadmpeg_core::serde_erase::json::to_value(&report)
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
    document: &CadIr,
    edit: &ParameterEdit,
    before: &Caches,
    after: &Caches,
    changed: bool,
) -> AppliedEdit {
    AppliedEdit::Parameter {
        parameter: edit.id.as_str().to_owned(),
        name: edit.name.clone(),
        requested: edit.value.clone(),
        old_value: report_value(document, &edit.id, before.get(&edit.id)),
        new_value: report_value(document, &edit.id, after.get(&edit.id)),
        changed,
    }
}

struct SwitchedConfiguration<'a> {
    scope: &'a ProductDefinitionId,
    old: Option<&'a ConfigurationId>,
    new: &'a ConfigurationId,
}

/// What an applied edit changed beyond the edited values.
struct Impact {
    recomputed: Vec<ParameterChange>,
    cleared: Vec<ParameterChange>,
    removed: Vec<RemovedOverride>,
    features: Vec<NamedRecord>,
    states: Vec<serde_json::Value>,
}

impl Impact {
    fn of(
        before: &CadIr,
        after: &CadIr,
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
            .design_dependencies()
            .map_err(|error| rejected(&error))?
            .dependents(seeds)
            .features
            .into_iter()
            .collect();
        if let Some(switched) = switched {
            feature_ids.extend(switched_features(before, after, switched)?);
        }
        let features = feature_ids
            .iter()
            .map(|id| NamedRecord {
                id: id.as_str().to_owned(),
                name: feature_name(after, id),
            })
            .collect();
        Ok(Self {
            recomputed,
            cleared,
            removed: removed_overrides(before, after),
            features,
            states: invalidated_states(before, after)?,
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
    let before_states = match switched.old {
        Some(old) => match before.configured_feature_states(switched.scope, old) {
            Ok(states) => Some(states),
            Err(EditError::Unstated { .. }) => None,
            Err(error) => return Err(rejected(&error)),
        },
        None => None,
    };
    let mut features = BTreeSet::new();
    if let Some(before_states) = before_states {
        for id in before_states.keys().chain(after_states.keys()) {
            if before_states.get(id) != after_states.get(id) {
                features.insert(id.clone());
            }
        }
    } else {
        let base_features: BTreeMap<&FeatureId, &Feature> = before
            .design
            .features
            .iter()
            .map(|feature| (&feature.id, feature))
            .collect();
        for (id, after_state) in &after_states {
            let before_suppressed = match base_features.get(id) {
                Some(feature) => {
                    base_feature_suppressed(before, feature).map_err(|error| rejected(&error))?
                }
                None => false,
            };
            if before_suppressed != after_state.suppressed || after_state.definition.is_some() {
                features.insert(id.clone());
            }
        }
    }
    Ok(features)
}

/// The parameter overrides of configurations and arrangements that the edit
/// removed: an override that states no expression holds a cache only, and an
/// edit of the value it depends on clears and removes it.
fn removed_overrides(before: &CadIr, after: &CadIr) -> Vec<RemovedOverride> {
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
    for configuration in &before.design.configurations {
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
    for arrangement in &before.design.arrangements {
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

fn base_feature_suppressed(document: &CadIr, feature: &Feature) -> Result<bool, EditError> {
    match &feature.suppressed {
        None => Ok(false),
        Some(Dimension::Literal(value)) => Ok(*value),
        Some(Dimension::Parameter(parameter) | Dimension::Negated(parameter)) => {
            let negated = matches!(feature.suppressed, Some(Dimension::Negated(_)));
            let cache = document.parameter_cache(parameter, None)?;
            Ok(matches!(
                cache,
                Some(ParameterValue::Boolean(value)) if *value != negated
            ))
        }
    }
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

/// Two caches hold one value. Numbers compare to a relative 1e-12, the
/// rounding of one unit conversion.
fn same_value(
    before: Option<&Option<ParameterValue>>,
    after: Option<&Option<ParameterValue>>,
) -> bool {
    match (before.cloned().flatten(), after.cloned().flatten()) {
        (Some(ParameterValue::Number(before)), Some(ParameterValue::Number(after))) => {
            let (before, after) = (before.get(), after.get());
            (before - after).abs() <= 1e-12 * before.abs().max(after.abs()).max(1.0)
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

fn parameter_kind<'a>(document: &'a CadIr, id: &ParameterId) -> Option<&'a ValueKind> {
    document
        .design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == id)
        .and_then(|parameter| parameter.kind.as_ref())
}

fn parameter_name(document: &CadIr, id: &ParameterId) -> String {
    document
        .design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == id)
        .and_then(|parameter| parameter.name.as_ref())
        .map_or_else(|| id.as_str().to_owned(), |name| name.as_str().to_owned())
}

fn feature_name(document: &CadIr, id: &FeatureId) -> Option<String> {
    document
        .design
        .features
        .iter()
        .find(|feature| &feature.id == id)
        .and_then(|feature| feature.name.clone())
}

fn configuration_name(document: &CadIr, id: &ConfigurationId) -> Option<String> {
    document
        .design
        .configurations
        .iter()
        .find(|configuration| &configuration.id == id)
        .and_then(|configuration| configuration.name.as_ref())
        .map(|name| name.as_str().to_owned())
}

fn scope_name(document: &CadIr, id: &ProductDefinitionId) -> Option<String> {
    document
        .model
        .product_definitions
        .iter()
        .find(|definition| &definition.id == id)
        .and_then(|definition| {
            definition
                .label
                .clone()
                .or_else(|| definition.source_name.clone())
        })
}

fn report_value(
    document: &CadIr,
    id: &ParameterId,
    value: Option<&Option<ParameterValue>>,
) -> Option<ReportValue> {
    let value = value?.as_ref()?;
    Some(match value {
        ParameterValue::Number(number) => ReportValue {
            value: cadmpeg_core::json!(number.get()),
            unit: match parameter_kind(document, id) {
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

/// The canonical unit of a quantity: millimetre, kilogram, radian, and
/// second to its exponents. `None` for a dimensionless quantity.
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

/// The name of a quantity, and a unit `--set` reads for it.
fn quantity_terms(quantity: Quantity) -> (&'static str, Option<&'static str>) {
    match (
        quantity.length,
        quantity.mass,
        quantity.angle,
        quantity.time,
    ) {
        (1, 0, 0, 0) => ("a length", Some("mm")),
        (0, 0, 1, 0) => ("an angle", Some("deg")),
        (0, 1, 0, 0) => ("a mass", Some("kg")),
        (0, 0, 0, 1) => ("a time", Some("s")),
        (0, 0, 0, 0) => ("a number with no unit", None),
        (2, 0, 0, 0) => ("an area", None),
        (3, 0, 0, 0) => ("a volume", None),
        _ => ("a quantity", None),
    }
}

fn parameter_refusal(
    document: &CadIr,
    edit: &ParameterEdit,
    error: &EditError,
) -> ApplicationError {
    let set = format!("--set {}={}", edit.name, edit.value);
    let message = match error {
        EditError::KindMismatch { .. } => format!(
            "{set}: {} {}",
            edit.name,
            kind_advice(parameter_kind(document, &edit.id), &edit.literal)
        ),
        EditError::DrivenParameter { drivers, .. } => {
            format!("{set}: {} {}", edit.name, driver_advice(document, drivers))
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
    match kind {
        Some(ValueKind::Quantity(quantity)) => {
            match quantity_terms(*quantity) {
                (name, Some(unit)) => {
                    format!("is {name}; pass a number with a unit of that quantity, such as {number}{unit}")
                }
                (name, None) if canonical_unit(*quantity).is_none() => {
                    format!("is {name}; pass a number with no unit, such as {number}")
                }
                (name, None) => format!(
                    "is {name} in {}; --set reads no unit of that quantity",
                    canonical_unit(*quantity).unwrap_or_default()
                ),
            }
        }
        Some(ValueKind::Integer) => {
            "is an integer; pass a whole number with no unit, such as 3".to_owned()
        }
        Some(ValueKind::Boolean) => "is a Boolean; pass true or false".to_owned(),
        Some(ValueKind::Text) => {
            "is a text; pass a JSON string, such as \"\\\"text\\\"\"".to_owned()
        }
        Some(ValueKind::Native(kind)) => {
            format!("has the native kind {kind}, which --set cannot write")
        }
        None => "states no kind, so --set cannot type a value for it".to_owned(),
    }
}

fn driver_advice(document: &CadIr, drivers: &ParameterDrivers) -> String {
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
                    RefTarget::Parameter(id) => parameter_name(document, id),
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
    let rows = scope_rows(document);
    if rows.is_empty() {
        return Err(operational("the document has no design scope for --config"));
    }
    if let Some(token) = requested {
        return resolve_scope_token(token, &rows);
    }
    if let [row] = rows.as_slice() {
        return Ok(row.id.clone());
    }
    match configuration_hit(document, None, config)? {
        Hit::One(id) => document
            .design
            .configurations
            .iter()
            .find(|configuration| configuration.id == id)
            .map(|configuration| configuration.scope.clone())
            .ok_or_else(|| operational("the matched configuration is not in the document")),
        Hit::None => Err(operational(format!(
            "--config {config:?} matches no configuration id, name, or id suffix and the \
             document has more than one design scope; pass --scope; configurations: {}",
            configuration_list(document, None)
        ))),
        Hit::Many { kind, ids } => Err(operational(format!(
            "--config {config:?} matches more than one configuration {kind}; pass --scope: {}",
            ids.join(", ")
        ))),
    }
}

fn resolve_scope_token(
    token: &str,
    rows: &[ScopeRow],
) -> Result<ProductDefinitionId, ApplicationError> {
    match token_match(
        token,
        rows,
        |row| row.id.as_str(),
        |row| row.source_name.as_deref() == Some(token) || row.label.as_deref() == Some(token),
    ) {
        TokenMatch::Empty => Err(operational(format!("--scope {token:?} is empty"))),
        TokenMatch::One(row) => Ok(row.id.clone()),
        TokenMatch::None => Err(operational(format!(
            "--scope {token:?} matches no product definition id, source name, label, or id \
             suffix; scopes: {}",
            scope_list(rows)
        ))),
        TokenMatch::AmbiguousName(ids) => Err(operational(format!(
            "--scope {token:?} matches more than one product definition source name or label: {}",
            ids.join(", ")
        ))),
        TokenMatch::AmbiguousSuffix(ids) => Err(operational(format!(
            "--scope {token:?} matches more than one product definition id suffix: {}",
            ids.join(", ")
        ))),
    }
}

fn select_configuration(
    document: &CadIr,
    scope: &ProductDefinitionId,
    token: &str,
) -> Result<ConfigurationId, ApplicationError> {
    match configuration_hit(document, Some(scope), token)? {
        Hit::One(id) => Ok(id),
        Hit::None => Err(operational(format!(
            "--config {token:?} matches no configuration id, name, or id suffix; \
             configurations: {}",
            configuration_list(document, Some(scope))
        ))),
        Hit::Many { kind, ids } => Err(operational(format!(
            "--config {token:?} matches more than one configuration {kind}: {}",
            ids.join(", ")
        ))),
    }
}

fn configuration_hit(
    document: &CadIr,
    scope: Option<&ProductDefinitionId>,
    token: &str,
) -> Result<Hit<ConfigurationId>, ApplicationError> {
    let rows: Vec<_> = document
        .design
        .configurations
        .iter()
        .filter(|configuration| scope.is_none_or(|scope| &configuration.scope == scope))
        .collect();
    Ok(
        match token_match(
            token,
            &rows,
            |configuration| configuration.id.as_str(),
            |configuration| {
                configuration
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == token)
            },
        ) {
            TokenMatch::Empty => {
                return Err(operational(format!("--config {token:?} is empty")));
            }
            TokenMatch::One(configuration) => Hit::One(configuration.id.clone()),
            TokenMatch::None => Hit::None,
            TokenMatch::AmbiguousName(ids) => Hit::Many { kind: "name", ids },
            TokenMatch::AmbiguousSuffix(ids) => Hit::Many {
                kind: "id suffix",
                ids,
            },
        },
    )
}

fn resolve_parameters(
    document: &CadIr,
    sets: &[String],
) -> Result<Vec<ParameterEdit>, ApplicationError> {
    let mut edits = Vec::with_capacity(sets.len());
    let mut seen = BTreeSet::new();
    for token in sets {
        let (parameter, value) = split_set(token)?;
        let id = resolve_parameter(document, parameter)?;
        let name = parameter_name(document, &id);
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
    match token_match(
        token,
        &document.design.parameters,
        |parameter| parameter.id.as_str(),
        |parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == token)
        },
    ) {
        TokenMatch::Empty => Err(operational(format!("--set parameter {token:?} is empty"))),
        TokenMatch::One(parameter) => Ok(parameter.id.clone()),
        TokenMatch::None => Err(operational(format!(
            "--set parameter {token:?} matches no parameter id, name, or id suffix; \
             parameters: {}",
            parameter_list(document)
        ))),
        TokenMatch::AmbiguousName(ids) => Err(operational(format!(
            "--set parameter {token:?} matches more than one parameter name: {}",
            ids.join(", ")
        ))),
        TokenMatch::AmbiguousSuffix(ids) => Err(operational(format!(
            "--set parameter {token:?} matches more than one parameter id suffix: {}; pass a \
             longer suffix or the full id",
            ids.join(", ")
        ))),
    }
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
    let mut index = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        index = 1;
    }
    let mut digits = false;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        digits = true;
        index += 1;
    }
    if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            digits = true;
            index += 1;
        }
    }
    if !digits {
        return Err(syntax());
    }
    if index < bytes.len() && matches!(bytes[index], b'e' | b'E') {
        index += 1;
        if index < bytes.len() && matches!(bytes[index], b'+' | b'-') {
            index += 1;
        }
        let exponent = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == exponent {
            return Err(syntax());
        }
    }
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
        Unit(vec![UnitFactor {
            symbol,
            power: UNIT_POWER,
        }])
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

fn scope_rows(document: &CadIr) -> Vec<ScopeRow> {
    document
        .design
        .scopes
        .iter()
        .map(|scope| {
            let definition = document
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.id == scope.definition);
            ScopeRow {
                id: scope.definition.clone(),
                source_name: definition.and_then(|definition| definition.source_name.clone()),
                label: definition.and_then(|definition| definition.label.clone()),
            }
        })
        .collect()
}

fn parameter_list(document: &CadIr) -> String {
    if document.design.parameters.is_empty() {
        return "the document has no parameters".to_owned();
    }
    document
        .design
        .parameters
        .iter()
        .map(|parameter| match &parameter.name {
            Some(name) => format!("{} ({})", parameter.id.as_str(), name.as_str()),
            None => parameter.id.as_str().to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn configuration_list(document: &CadIr, scope: Option<&ProductDefinitionId>) -> String {
    let rows = document
        .design
        .configurations
        .iter()
        .filter(|configuration| scope.is_none_or(|scope| &configuration.scope == scope))
        .map(|configuration| match &configuration.name {
            Some(name) => format!("{} ({})", configuration.id.as_str(), name.as_str()),
            None => configuration.id.as_str().to_owned(),
        })
        .collect::<Vec<_>>();
    if rows.is_empty() {
        "the document has no configurations".to_owned()
    } else {
        rows.join(", ")
    }
}

fn scope_list(rows: &[ScopeRow]) -> String {
    rows.iter()
        .map(
            |row| match (row.source_name.as_deref(), row.label.as_deref()) {
                (Some(source), Some(label)) if source != label => {
                    format!("{} ({source}, {label})", row.id.as_str())
                }
                (Some(name), _) | (_, Some(name)) => format!("{} ({name})", row.id.as_str()),
                (None, None) => row.id.as_str().to_owned(),
            },
        )
        .collect::<Vec<_>>()
        .join(", ")
}

fn sorted_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut ids = ids.map(ToOwned::to_owned).collect::<Vec<_>>();
    ids.sort();
    ids
}

fn token_match<'a, T>(
    token: &str,
    rows: &'a [T],
    id_of: impl Fn(&T) -> &str,
    name_matches: impl Fn(&T) -> bool,
) -> TokenMatch<'a, T> {
    if token.is_empty() {
        return TokenMatch::Empty;
    }
    if let Some(row) = rows.iter().find(|row| id_of(row) == token) {
        return TokenMatch::One(row);
    }
    let named: Vec<&T> = rows.iter().filter(|row| name_matches(row)).collect();
    match named.as_slice() {
        [row] => return TokenMatch::One(row),
        [] => {}
        many => {
            return TokenMatch::AmbiguousName(sorted_ids(many.iter().map(|row| id_of(row))));
        }
    }
    let suffix: Vec<&T> = rows
        .iter()
        .filter(|row| id_of(row).ends_with(token))
        .collect();
    match suffix.as_slice() {
        [row] => TokenMatch::One(row),
        [] => TokenMatch::None,
        many => TokenMatch::AmbiguousSuffix(sorted_ids(many.iter().map(|row| id_of(row)))),
    }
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

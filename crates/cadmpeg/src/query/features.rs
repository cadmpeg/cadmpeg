// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query features`: timeline features and their configuration state.
//!
//! Only features [`DesignDependencies::timeline`] places are rows. A feature
//! that no container places is omitted.

use std::path::PathBuf;

use anyhow::Result;
use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::ConfiguredFeature;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::CadIr;
use cadmpeg_registry::InputCatalog;
use clap::Args;

use super::semantic::{
    self, cells, count_json, count_text, edit, json_text, object, scope_choices, yes_no,
    ScopeChoice, Table,
};
use crate::application::refusal::ApplicationError;

const HEADER: &[&str] = &[
    "scope",
    "container",
    "ordinal",
    "id",
    "name",
    "operation",
    "suppressed",
    "rolled_back",
    "state_status",
];

/// Arguments for `query features`.
#[derive(Debug, Args)]
pub(crate) struct FeaturesArgs {
    /// CADIR document, native CAD file, or `-` for CADIR JSON on standard input.
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// Print the query envelope instead of the table.
    #[arg(long)]
    json: bool,
    /// Product definition: exact id, unique definition name, or unique id suffix.
    #[arg(long, value_name = "ID")]
    scope: Option<String>,
    /// Configuration of the scope: exact id, unique name, or unique id suffix.
    #[arg(long, value_name = "ID")]
    config: Option<String>,
    /// Native decode selection.
    #[command(flatten)]
    decode: super::load::QueryDecodeArgs,
}

/// Runs `query features`.
pub(super) fn run(inputs: &InputCatalog, args: &FeaturesArgs) -> Result<(), ApplicationError> {
    let ir = semantic::load_design(inputs, &args.file, &args.decode, "features")?;
    render(&ir, args).map_err(ApplicationError::from)
}

fn render(ir: &CadIr, args: &FeaturesArgs) -> Result<()> {
    let choices = scope_choices(ir, args.scope.as_deref(), args.config.as_deref())?;
    semantic::emit(args.json, &table(ir, &choices)?)
}

fn table(ir: &CadIr, choices: &[ScopeChoice]) -> Result<Table> {
    let dependencies = ir.design_dependencies().map_err(edit)?;
    let mut rows = Vec::new();
    let mut json_rows = Vec::new();
    for choice in choices {
        let states = match &choice.configuration {
            Some(configuration) => Some(
                ir.configured_feature_states(&choice.definition, configuration)
                    .map_err(edit)?,
            ),
            None => None,
        };
        let arrangements = if choice.configuration.is_none() {
            semantic::arrangements_in_force(ir, &choice.definition, &[])
        } else {
            Vec::new()
        };
        for entry in dependencies.scope_timeline(&choice.definition) {
            let feature = feature(ir, &entry.feature)?;
            let state = states
                .as_ref()
                .and_then(|states| states.get(&entry.feature));
            let arrangement = arrangements
                .iter()
                .find_map(|arrangement| arrangement.overrides.features.get(&entry.feature));
            let (row, json) = feature_row(ir, choice, &entry, feature, state, arrangement)?;
            rows.push(row);
            json_rows.push(json);
        }
    }
    Ok(Table {
        view: "features",
        header: HEADER,
        rows,
        json_rows,
        empty_note: if ir.design.features.is_empty() {
            "(no features)"
        } else {
            "(no timeline features)"
        },
    })
}

fn feature_row(
    ir: &CadIr,
    choice: &ScopeChoice,
    entry: &cadmpeg_ir::design::edit::HistoryEntry,
    feature: &Feature,
    state: Option<&ConfiguredFeature>,
    arrangement: Option<&FeatureStateOverride>,
) -> Result<(Vec<String>, serde_json::Value)> {
    let operation = effective_operation(feature, state, arrangement);
    let suppressed = suppressed_flag(
        ir,
        feature,
        state,
        arrangement,
        choice.configuration.as_ref(),
    )?;
    let status = state_status(
        ir,
        &feature.id,
        suppressed == Some(true),
        operation,
        choice.configuration.as_ref(),
    );
    let suppressed = suppressed.map_or("unknown", yes_no);
    let ordinal = count_text(entry.ordinal)?;
    let rolled = yes_no(entry.rolled_back);
    let name = feature.name.as_deref().unwrap_or("");
    let operation = operation_text(operation);
    let row = cells(&[
        choice.definition.as_str(),
        entry.container.as_str(),
        &ordinal,
        feature.id.as_str(),
        name,
        &operation,
        suppressed,
        rolled,
        &status,
    ]);
    let json = object(vec![
        ("scope", json_text(choice.definition.as_str())),
        ("container", json_text(entry.container.as_str())),
        ("ordinal", count_json(entry.ordinal)?),
        ("id", json_text(feature.id.as_str())),
        ("name", json_text(name)),
        ("operation", json_text(operation)),
        ("suppressed", json_text(suppressed)),
        ("rolled_back", json_text(rolled)),
        ("state_status", json_text(status)),
    ]);
    Ok((row, json))
}

fn feature<'a>(ir: &'a CadIr, id: &FeatureId) -> Result<&'a Feature> {
    ir.design
        .features
        .iter()
        .find(|feature| &feature.id == id)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "feature {} is in the timeline and not in the document",
                id.as_str()
            )
        })
}

fn effective_operation<'a>(
    feature: &'a Feature,
    state: Option<&'a ConfiguredFeature>,
    arrangement: Option<&'a FeatureStateOverride>,
) -> &'a FeatureOperation {
    arrangement
        .and_then(|entry| entry.definition.as_ref())
        .or_else(|| state.and_then(|state| state.definition.as_ref()))
        .map_or(&feature.definition.operation, |definition| {
            &definition.operation
        })
}

fn suppressed_flag(
    ir: &CadIr,
    feature: &Feature,
    state: Option<&ConfiguredFeature>,
    arrangement: Option<&FeatureStateOverride>,
    configuration: Option<&ConfigurationId>,
) -> Result<Option<bool>> {
    if configuration.is_some() {
        return Ok(state.map(|state| state.suppressed));
    }
    if let Some(value) = arrangement.and_then(|entry| entry.suppressed) {
        return Ok(Some(value));
    }
    let Some(dimension) = &feature.suppressed else {
        return Ok(None);
    };
    match dimension {
        Dimension::Literal(value) => Ok(Some(*value)),
        Dimension::Parameter(id) => boolean_flag(ir, id, false),
        Dimension::Negated(id) => boolean_flag(ir, id, true),
    }
}

fn boolean_flag(
    ir: &CadIr,
    id: &cadmpeg_ir::design::ids::ParameterId,
    negated: bool,
) -> Result<Option<bool>> {
    Ok(match ir.parameter_cache(id, None).map_err(edit)? {
        Some(ParameterValue::Boolean(value)) => Some(*value != negated),
        _ => None,
    })
}

fn state_status(
    ir: &CadIr,
    feature: &FeatureId,
    suppressed: bool,
    operation: &FeatureOperation,
    configuration: Option<&ConfigurationId>,
) -> String {
    if suppressed || operation.cannot_change_state() {
        return "stateless".to_owned();
    }
    let mut state = None;
    let mut tool = None;
    for evaluation in ir
        .design
        .evaluations
        .iter()
        .filter(|evaluation| evaluation.configuration.as_ref() == configuration)
    {
        match &evaluation.of {
            Evaluated::State(Position::After(Member::Feature(id))) if id == feature => {
                state = Some(worse(state, evaluation.status));
            }
            Evaluated::Tool(id) if id == feature => {
                tool = Some(worse(tool, evaluation.status));
            }
            Evaluated::State(_) | Evaluated::Tool(_) => {}
        }
    }
    state.or(tool).map_or("none", status_text).to_owned()
}

fn worse(held: Option<EvaluationStatus>, next: EvaluationStatus) -> EvaluationStatus {
    match (held, next) {
        (Some(EvaluationStatus::Failed), _) | (_, EvaluationStatus::Failed) => {
            EvaluationStatus::Failed
        }
        (Some(EvaluationStatus::Stale), _) | (_, EvaluationStatus::Stale) => {
            EvaluationStatus::Stale
        }
        (Some(EvaluationStatus::Current) | None, _) => EvaluationStatus::Current,
    }
}

fn status_text(status: EvaluationStatus) -> &'static str {
    match status {
        EvaluationStatus::Current => "current",
        EvaluationStatus::Stale => "stale",
        EvaluationStatus::Failed => "failed",
    }
}

fn operation_text(operation: &FeatureOperation) -> String {
    let Ok(value) = cadmpeg_core::serde_erase::json::to_value(operation) else {
        return String::new();
    };
    let kind = value
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    match kind {
        "unresolved" => family_text(&value, "unresolved"),
        "native" => native_text(&value),
        "spreadsheet" => "spreadsheet".to_owned(),
        other => other.to_owned(),
    }
}

fn family_text(value: &serde_json::Value, prefix: &str) -> String {
    value
        .get("value")
        .and_then(|body| body.get("family"))
        .and_then(serde_json::Value::as_str)
        .map_or_else(|| prefix.to_owned(), |family| format!("{prefix}:{family}"))
}

fn native_text(value: &serde_json::Value) -> String {
    value
        .get("value")
        .and_then(|body| body.get("kind"))
        .and_then(serde_json::Value::as_str)
        .map_or_else(|| "native".to_owned(), |kind| format!("native:{kind}"))
}

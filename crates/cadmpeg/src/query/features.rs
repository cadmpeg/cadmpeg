// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query features`: timeline features and their configuration state.
//!
//! Only features a scope's timeline places are rows. A feature that no
//! container places is omitted.
//!
//! `status` is the status of the state after the feature: of the stored
//! evaluations of the resolved configuration, and of the scope's current
//! states where the resolved configuration is the active one. The worst
//! status holds: `failed`, then `stale`, then `current`. A suppressed
//! feature and an operation that cannot change the state are `stateless`.
//! A feature with no stored state has none.

use std::path::PathBuf;

use anyhow::Result;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::CadIr;
use cadmpeg_registry::InputCatalog;
use clap::Args;

use super::semantic::{self, scope_choices, Cell, ScopeChoice, Table};
use crate::application::refusal::ApplicationError;
use crate::design_projection::{operation_text, project, ProjectedFeature};

const HEADER: &[&str] = &[
    "scope",
    "container",
    "ordinal",
    "id",
    "name",
    "operation",
    "suppressed",
    "rolled_back",
    "status",
];

/// Arguments for `query features`.
#[derive(Debug, Args)]
pub(crate) struct FeaturesArgs {
    /// CADIR document, native CAD file, or `-` for CADIR JSON on standard input.
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// Write the JSON command report to standard output.
    #[arg(long)]
    json: bool,
    /// Product definition: exact id, label, source name, or unique id suffix.
    #[arg(long, value_name = "ID")]
    scope: Option<String>,
    /// Configuration of the scope: exact id, name, or unique id suffix.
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
    let dependencies = ir.design_dependencies()?;
    let mut rows = Vec::new();
    for choice in choices {
        let projection = project(
            ir,
            &dependencies,
            &choice.definition,
            choice.configuration.as_ref(),
        )?;
        for feature in &projection.features {
            rows.push(row(ir, choice, feature));
        }
    }
    Ok(Table {
        view: "features",
        header: HEADER,
        json_only: &[],
        rows,
        empty_note: if ir.design.features.is_empty() {
            "(no features)"
        } else {
            "(no timeline features)"
        },
    })
}

fn row(ir: &CadIr, choice: &ScopeChoice, feature: &ProjectedFeature<'_>) -> Vec<Cell> {
    let operation = feature.operation();
    let status = if feature.suppressed == Some(true) || operation.cannot_change_state() {
        Some("stateless")
    } else {
        state_status(ir, choice, &feature.feature.id).map(status_text)
    };
    vec![
        Cell::text(choice.definition.as_str()),
        Cell::text(feature.entry.container.as_str()),
        Cell::count(feature.entry.ordinal),
        Cell::text(feature.feature.id.as_str()),
        Cell::optional(feature.name()),
        Cell::text(operation_text(operation)),
        Cell::tristate(feature.suppressed),
        Cell::flag(feature.entry.rolled_back),
        status.map_or_else(|| Cell::shown("none", serde_json::Value::Null), Cell::text),
    ]
}

fn state_status(ir: &CadIr, choice: &ScopeChoice, feature: &FeatureId) -> Option<EvaluationStatus> {
    let after = Position::After(Member::Feature(feature.clone()));
    let mut state = None;
    let mut tool = None;
    for evaluation in ir.design.evaluations.iter().filter(|evaluation| {
        evaluation.scope == choice.definition && evaluation.configuration == choice.configuration
    }) {
        match &evaluation.of {
            Evaluated::State(position) if position == &after => {
                state = Some(worse(state, evaluation.status));
            }
            Evaluated::Tool(id) if id == feature => {
                tool = Some(worse(tool, evaluation.status));
            }
            Evaluated::State(_) | Evaluated::Tool(_) => {}
        }
    }
    if choice.configuration == choice.active {
        let current = ir
            .design
            .scopes
            .iter()
            .filter(|scope| scope.definition == choice.definition)
            .flat_map(|scope| &scope.current)
            .filter(|current| current.at == after);
        for current in current {
            state = Some(worse(state, current.status));
        }
    }
    state.or(tool)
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

/// The status name `features` and `history` print.
pub(super) const fn status_text(status: EvaluationStatus) -> &'static str {
    match status {
        EvaluationStatus::Current => "current",
        EvaluationStatus::Stale => "stale",
        EvaluationStatus::Failed => "failed",
    }
}

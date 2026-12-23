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

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::CadIr;
use cadmpeg_registry::InputCatalog;
use clap::Args;

use super::semantic::{self, scope_choices, Cell, ScopeChoice, Table};
use crate::application::refusal::ApplicationError;
use crate::design_projection::{operation_text, project, DesignIndex, ProjectedFeature};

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
    let index = DesignIndex::new(ir);
    let mut statuses = BTreeMap::<_, FeatureStatus>::new();
    let selected: BTreeMap<_, _> = choices.iter().map(|c| (&c.definition, c)).collect();
    for evaluation in &ir.design.evaluations {
        let Some(choice) = selected.get(&evaluation.scope) else {
            continue;
        };
        if evaluation.configuration != choice.configuration {
            continue;
        }
        let slot = match &evaluation.of {
            Evaluated::State(Position::After(Member::Feature(id))) => {
                &mut statuses.entry((&evaluation.scope, id)).or_default().state
            }
            Evaluated::Tool(id) => &mut statuses.entry((&evaluation.scope, id)).or_default().tool,
            Evaluated::State(_) => continue,
        };
        *slot = Some(worse(*slot, evaluation.status));
    }
    for scope in &ir.design.scopes {
        if selected
            .get(&scope.definition)
            .is_none_or(|c| c.configuration != c.active)
        {
            continue;
        }
        for current in &scope.current {
            if let Position::After(Member::Feature(id)) = &current.at {
                let slot = &mut statuses.entry((&scope.definition, id)).or_default().state;
                *slot = Some(worse(*slot, current.status));
            }
        }
    }
    let mut rows = Vec::new();
    for choice in choices {
        let projection = project(
            &index,
            &dependencies,
            &choice.definition,
            choice.configuration.as_ref(),
        )?;
        for feature in &projection.features {
            let status = statuses
                .get(&(&choice.definition, &feature.feature.id))
                .and_then(|s| s.state.or(s.tool));
            rows.push(row(status, choice, feature));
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

fn row(
    evaluation: Option<EvaluationStatus>,
    choice: &ScopeChoice,
    feature: &ProjectedFeature<'_>,
) -> Vec<Cell> {
    let operation = feature.operation();
    let status = if feature.suppressed == Some(true) || operation.cannot_change_state() {
        Some("stateless")
    } else {
        evaluation.map(status_text)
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

#[derive(Default)]
struct FeatureStatus {
    state: Option<EvaluationStatus>,
    tool: Option<EvaluationStatus>,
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

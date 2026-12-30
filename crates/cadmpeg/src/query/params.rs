// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query params`: one row per design parameter.

use std::path::PathBuf;

use anyhow::Result;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::expr::format_unit;
use cadmpeg_ir::CadIr;
use cadmpeg_registry::InputCatalog;
use clap::Args;
use serde::Serialize;

use super::semantic::{self, scope_choices, Cell, ScopeChoice, Table};
use crate::application::refusal::ApplicationError;
use crate::design_projection::{
    driver_text, expression_text, kind_text, project, value_json, value_text, DesignIndex,
    ProjectedParameter,
};

const HEADER: &[&str] = &[
    "scope",
    "id",
    "name",
    "owner",
    "value_kind",
    "unit",
    "driver",
    "expression",
    "value",
    "overridden",
];

const JSON_ONLY: &[&str] = &["expression_form", "value_form"];

/// Arguments for `query params`.
#[derive(Debug, Args)]
pub(crate) struct ParamsArgs {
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

pub(super) fn run(inputs: &InputCatalog, args: &ParamsArgs) -> Result<(), ApplicationError> {
    let ir = semantic::load_design(inputs, &args.file, &args.decode, "params")?;
    render(&ir, args).map_err(ApplicationError::from)
}

fn render(ir: &CadIr, args: &ParamsArgs) -> Result<()> {
    let choices = scope_choices(ir, args.scope.as_deref(), args.config.as_deref())?;
    semantic::emit(args.json, &table(ir, &choices)?)
}

fn table(ir: &CadIr, choices: &[ScopeChoice]) -> Result<Table> {
    let dependencies = ir.design_dependencies()?;
    let index = DesignIndex::new(ir);
    let mut rows = Vec::new();
    for choice in choices {
        let projection = project(
            &index,
            &dependencies,
            &choice.definition,
            choice.configuration.as_ref(),
        )?;
        for parameter in &projection.parameters {
            rows.push(row(&index, choice, parameter));
        }
    }
    Ok(Table {
        view: "params",
        header: HEADER,
        json_only: JSON_ONLY,
        rows,
        empty_note: "(no parameters)",
    })
}

fn row(
    index: &DesignIndex<'_>,
    choice: &ScopeChoice,
    parameter: &ProjectedParameter<'_>,
) -> Vec<Cell> {
    let record = parameter.record;
    let unit = record.unit.as_ref();
    vec![
        Cell::text(choice.definition.as_str()),
        Cell::text(record.id.as_str()),
        Cell::optional(record.name.as_ref().map(NonBlankString::as_str)),
        Cell::optional(parameter.owner.clone()),
        Cell::optional(record.kind.as_ref().map(kind_text)),
        Cell::optional(unit.map(format_unit)),
        Cell::text(driver_text(
            &record.definition,
            parameter.expression.as_ref(),
        )),
        Cell::optional(parameter.expression.as_ref().map(|expression| {
            expression_text(index, expression)
                .unwrap_or_else(|error| format!("<unprintable expression: {error}>"))
        })),
        parameter.value.as_ref().map_or_else(Cell::null, |value| {
            Cell::shown(value_text(value, unit), value_json(value, unit))
        }),
        Cell::flag(parameter.overridden),
        Cell::json(json_form(parameter.expression.as_ref())),
        Cell::json(json_form(parameter.value.as_ref())),
    ]
}

fn json_form<T: Serialize>(value: Option<&T>) -> serde_json::Value {
    value
        .and_then(|value| cadmpeg_core::serde_erase::json::to_value(value).ok())
        .unwrap_or(serde_json::Value::Null)
}

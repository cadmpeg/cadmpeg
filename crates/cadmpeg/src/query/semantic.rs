// SPDX-License-Identifier: Apache-2.0
//! Shared loading, scope selection, and table output for the semantic query views.
//!
//! A native file keeps the decoded [`CadIr`](cadmpeg_ir::CadIr). CADIR JSON,
//! including `-`, is read with [`CadIr::read`](cadmpeg_ir::CadIr::read).
//!
//! TSV and JSON rows carry the same columns. In JSON a flag is a Boolean, a
//! count or a measured value is a number, and an absent or unknown value is
//! `null`. In TSV a flag is `yes` or `no`, an unknown flag is `unknown`, and
//! an absent value is an empty cell.

use std::path::Path;

use anyhow::{Context, Result};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::{CadIr, ReadOptions};
use cadmpeg_registry::InputCatalog;
use serde_json::Value;

use super::document::reject_non_cadir;
use super::load::{load_query_input, QueryDecodeArgs, QueryInput};
use super::print_json;
use crate::application::refusal::ApplicationError;
use crate::design_projection::{select_configuration, select_scope};

pub(super) struct ScopeChoice {
    pub(super) definition: ProductDefinitionId,
    pub(super) configuration: Option<ConfigurationId>,
    pub(super) active: Option<ConfigurationId>,
    pub(super) requested: bool,
}

pub(super) struct Cell {
    text: String,
    json: Value,
}

impl Cell {
    pub(super) fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            json: Value::String(text.clone()),
            text,
        }
    }

    pub(super) fn optional(text: Option<impl Into<String>>) -> Self {
        text.map_or(Self::null(), Self::text)
    }

    pub(super) fn null() -> Self {
        Self {
            text: String::new(),
            json: Value::Null,
        }
    }

    pub(super) fn flag(value: bool) -> Self {
        Self {
            text: if value { "yes" } else { "no" }.to_owned(),
            json: Value::Bool(value),
        }
    }

    pub(super) fn tristate(value: Option<bool>) -> Self {
        value.map_or_else(
            || Self {
                text: "unknown".to_owned(),
                json: Value::Null,
            },
            Self::flag,
        )
    }

    pub(super) fn count(value: usize) -> Self {
        Self {
            text: value.to_string(),
            json: Value::from(value),
        }
    }

    pub(super) fn shown(text: impl Into<String>, json: Value) -> Self {
        Self {
            text: text.into(),
            json,
        }
    }

    pub(super) fn json(json: Value) -> Self {
        Self {
            text: String::new(),
            json,
        }
    }
}

pub(super) struct Table {
    pub(super) view: &'static str,
    pub(super) header: &'static [&'static str],
    pub(super) json_only: &'static [&'static str],
    pub(super) rows: Vec<Vec<Cell>>,
    pub(super) empty_note: &'static str,
}

pub(super) fn load_design(
    inputs: &InputCatalog,
    path: &Path,
    decode: &QueryDecodeArgs,
    view: &str,
) -> Result<CadIr, ApplicationError> {
    match load_query_input(inputs, path, decode)? {
        QueryInput::Native(document) => Ok(document.into_ir()),
        QueryInput::Json(bytes) => read_cadir(&bytes, path, view, decode.options().policy.limits),
    }
}

fn read_cadir(
    bytes: &[u8],
    path: &Path,
    view: &str,
    limits: cadmpeg_core::decode::ResourceLimits,
) -> Result<CadIr, ApplicationError> {
    reject_non_cadir(bytes, path, view).map_err(ApplicationError::from)?;
    let options = ReadOptions {
        limits,
        ..ReadOptions::default()
    };
    let read = CadIr::read(bytes, &options)
        .with_context(|| format!("reading {}", path.display()))
        .map_err(ApplicationError::from)?;
    Ok(read.without_sidecar().0)
}

pub(super) fn emit(json_output: bool, table: &Table) -> Result<()> {
    if json_output {
        let names = table.header.iter().chain(table.json_only);
        let rows: Vec<Value> = table
            .rows
            .iter()
            .map(|row| {
                Value::Object(
                    names
                        .clone()
                        .zip(row)
                        .map(|(name, cell)| ((*name).to_owned(), cell.json.clone()))
                        .collect(),
                )
            })
            .collect();
        print_json(table.view, &rows)?;
    } else {
        let mut out = std::io::BufWriter::new(std::io::stdout().lock());
        super::write_tsv_row(&mut out, table.header)?;
        for row in &table.rows {
            super::write_tsv_row(
                &mut out,
                row.iter()
                    .take(table.header.len())
                    .map(|cell| cell.text.as_str()),
            )?;
        }
        std::io::Write::flush(&mut out)?;
    }
    if table.rows.is_empty() {
        eprintln!("{}", table.empty_note);
    }
    Ok(())
}

pub(super) fn scope_choices(
    ir: &CadIr,
    scope: Option<&str>,
    config: Option<&str>,
) -> Result<Vec<ScopeChoice>> {
    let selected = scope
        .map(|request| select_scope(ir, "--scope", request))
        .transpose()
        .map_err(anyhow::Error::msg)?;
    let requested = config
        .map(|request| select_configuration(ir, "--config", request, selected.as_ref()))
        .transpose()
        .map_err(anyhow::Error::msg)?;
    let requested_scope = requested.map(|record| &record.scope);
    let mut choices = Vec::new();
    for record in &ir.design.scopes {
        if selected.as_ref().is_some_and(|id| id != &record.definition) {
            continue;
        }
        let requested_here = requested_scope == Some(&record.definition);
        let configuration = if requested_here {
            requested.map(|record| record.id.clone())
        } else {
            record.active_configuration.clone()
        };
        choices.push(ScopeChoice {
            definition: record.definition.clone(),
            configuration,
            active: record.active_configuration.clone(),
            requested: requested_here,
        });
    }
    Ok(choices)
}

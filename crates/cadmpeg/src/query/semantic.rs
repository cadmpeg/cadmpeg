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

/// One scope the view resolves, in document order.
pub(super) struct ScopeChoice {
    /// The product definition that owns the scope.
    pub(super) definition: ProductDefinitionId,
    /// The configuration the view resolves.
    ///
    /// This is the requested configuration on the scope that holds it, and
    /// the scope's active configuration on every other scope.
    pub(super) configuration: Option<ConfigurationId>,
    /// The scope's active configuration.
    pub(super) active: Option<ConfigurationId>,
    /// `--config` named a configuration of this scope.
    pub(super) requested: bool,
}

/// One table cell: its TSV text and its JSON value.
pub(super) struct Cell {
    text: String,
    json: Value,
}

impl Cell {
    /// A text cell.
    pub(super) fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            json: Value::String(text.clone()),
            text,
        }
    }

    /// A text cell that is empty in TSV and `null` in JSON where absent.
    pub(super) fn optional(text: Option<impl Into<String>>) -> Self {
        text.map_or(Self::null(), Self::text)
    }

    /// An absent value.
    pub(super) fn null() -> Self {
        Self {
            text: String::new(),
            json: Value::Null,
        }
    }

    /// A flag.
    pub(super) fn flag(value: bool) -> Self {
        Self {
            text: if value { "yes" } else { "no" }.to_owned(),
            json: Value::Bool(value),
        }
    }

    /// A flag that may be unknown.
    pub(super) fn tristate(value: Option<bool>) -> Self {
        value.map_or_else(
            || Self {
                text: "unknown".to_owned(),
                json: Value::Null,
            },
            Self::flag,
        )
    }

    /// A count.
    pub(super) fn count(value: usize) -> Self {
        let value = u64::try_from(value).unwrap_or(u64::MAX);
        Self {
            text: value.to_string(),
            json: Value::from(value),
        }
    }

    /// A value whose TSV text and JSON form differ.
    pub(super) fn shown(text: impl Into<String>, json: Value) -> Self {
        Self {
            text: text.into(),
            json,
        }
    }

    /// A JSON-only value.
    pub(super) fn json(json: Value) -> Self {
        Self {
            text: String::new(),
            json,
        }
    }
}

/// One TSV table and the JSON array of the same rows.
pub(super) struct Table {
    /// The `view` field of the query envelope.
    pub(super) view: &'static str,
    /// Column names, in TSV and JSON.
    pub(super) header: &'static [&'static str],
    /// Columns only the JSON rows carry, after `header`.
    pub(super) json_only: &'static [&'static str],
    /// One cell per column of `header`, then of `json_only`.
    pub(super) rows: Vec<Vec<Cell>>,
    /// Standard-error note printed when `rows` is empty. Printed for `--json` too.
    pub(super) empty_note: &'static str,
}

/// Loads a typed document for one semantic view.
pub(super) fn load_design(
    inputs: &InputCatalog,
    path: &Path,
    decode: &QueryDecodeArgs,
    view: &str,
) -> Result<CadIr, ApplicationError> {
    match load_query_input(inputs, path, decode)? {
        QueryInput::Native(document) => Ok(document.ir),
        QueryInput::Json(bytes) => read_cadir(&bytes, path, view),
    }
}

fn read_cadir(bytes: &[u8], path: &Path, view: &str) -> Result<CadIr, ApplicationError> {
    reject_non_cadir(bytes, path, view).map_err(ApplicationError::from)?;
    let read = CadIr::read(bytes, &ReadOptions::default())
        .with_context(|| format!("reading {}", path.display()))
        .map_err(ApplicationError::from)?;
    Ok(read.without_sidecar().0)
}

/// Prints `table` as TSV, or as the query envelope when `json_output` is set.
///
/// An empty table still prints its header. The empty note goes to standard error.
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
        println!("{}", table.header.join("\t"));
        for row in &table.rows {
            let cells: Vec<String> = row
                .iter()
                .take(table.header.len())
                .map(|cell| super::cell(&cell.text))
                .collect();
            println!("{}", cells.join("\t"));
        }
    }
    if table.rows.is_empty() {
        eprintln!("{}", table.empty_note);
    }
    Ok(())
}

/// The scopes a view walks.
///
/// `--scope` and `--config` resolve by [`crate::selection`]. `--config`
/// searches the configurations of the selected scope, or of the whole
/// document when `--scope` is absent.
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

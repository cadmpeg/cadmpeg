// SPDX-License-Identifier: Apache-2.0
//! Shared loading, scope selection, and table output for the semantic query views.
//!
//! A native file keeps the decoded [`CadIr`](cadmpeg_ir::CadIr). CADIR JSON,
//! including `-`, is read with [`CadIr::read`](cadmpeg_ir::CadIr::read).

use std::path::Path;

use anyhow::{bail, Context, Result};
use cadmpeg_ir::design::configuration::{Arrangement, DesignConfiguration};
use cadmpeg_ir::design::edit::EditError;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::{CadIr, ReadOptions};
use cadmpeg_registry::InputCatalog;

use super::document::reject_non_cadir;
use super::load::{load_query_input, QueryDecodeArgs, QueryInput};
use super::print_json;
use crate::application::refusal::ApplicationError;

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

/// One TSV table and the JSON array of the same rows.
pub(super) struct Table {
    /// The `view` field of the query envelope.
    pub(super) view: &'static str,
    /// TSV header cells.
    pub(super) header: &'static [&'static str],
    /// Sanitized TSV rows.
    pub(super) rows: Vec<Vec<String>>,
    /// JSON objects for `--json`. Counts are numbers. Other cells match the TSV text.
    pub(super) json_rows: Vec<serde_json::Value>,
    /// Standard-error note printed when `rows` is empty. Printed for `--json` too.
    pub(super) empty_note: &'static str,
}

/// A record id and the name `--scope`, `--config`, and seed flags match.
pub(super) struct Labeled {
    /// The record id.
    pub(super) id: String,
    /// The record name, absent when the record states none.
    pub(super) name: Option<String>,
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
        print_json(table.view, &table.json_rows)?;
    } else {
        println!("{}", table.header.join("\t"));
        for row in &table.rows {
            println!("{}", row.join("\t"));
        }
    }
    if table.rows.is_empty() {
        eprintln!("{}", table.empty_note);
    }
    Ok(())
}

/// The scopes a view walks.
///
/// `--scope` matches an exact id, then a unique definition name, then a unique
/// id suffix. `--config` matches the same way among configurations of the
/// selected scope, or of the whole document when `--scope` is absent.
/// A miss or an ambiguous token lists the candidates and fails.
pub(super) fn scope_choices(
    ir: &CadIr,
    scope: Option<&str>,
    config: Option<&str>,
) -> Result<Vec<ScopeChoice>> {
    let selected = match scope {
        Some(request) => Some(resolve_scope(ir, request)?),
        None => None,
    };
    let requested = match config {
        Some(request) => Some(resolve_configuration(ir, request, selected.as_ref())?),
        None => None,
    };
    let requested_scope = requested
        .as_ref()
        .and_then(|id| configuration(ir, id))
        .map(|record| record.scope.clone());
    let mut choices = Vec::new();
    for record in &ir.design.scopes {
        if selected.as_ref().is_some_and(|id| id != &record.definition) {
            continue;
        }
        let requested_here = requested_scope.as_ref() == Some(&record.definition);
        let configuration = if requested_here {
            requested.clone()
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

/// Resolves one configuration id.
pub(super) fn resolve_configuration(
    ir: &CadIr,
    request: &str,
    scope: Option<&ProductDefinitionId>,
) -> Result<ConfigurationId> {
    let records: Vec<&DesignConfiguration> = ir
        .design
        .configurations
        .iter()
        .filter(|record| scope.is_none_or(|scope| &record.scope == scope))
        .collect();
    let items: Vec<Labeled> = records
        .iter()
        .map(|record| Labeled {
            id: record.id.as_str().to_owned(),
            name: record.name.as_ref().map(|name| name.as_str().to_owned()),
        })
        .collect();
    let index = resolve_index("configuration", request, &items)?;
    Ok(records[index].id.clone())
}

/// Resolves one product-definition id.
pub(super) fn resolve_scope(ir: &CadIr, request: &str) -> Result<ProductDefinitionId> {
    let items: Vec<Labeled> = ir
        .design
        .scopes
        .iter()
        .map(|scope| Labeled {
            id: scope.definition.as_str().to_owned(),
            name: definition_label(ir, &scope.definition),
        })
        .collect();
    let index = resolve_index("scope", request, &items)?;
    Ok(ir.design.scopes[index].definition.clone())
}

fn configuration<'a>(ir: &'a CadIr, id: &ConfigurationId) -> Option<&'a DesignConfiguration> {
    ir.design
        .configurations
        .iter()
        .find(|record| &record.id == id)
}

/// Resolves `request` against `items`.
///
/// Exact id wins. A unique name wins next, and an ambiguous name does not fall
/// through to id suffixes. A unique id suffix is last. An empty request matches
/// nothing.
pub(super) fn resolve_index(kind: &str, request: &str, items: &[Labeled]) -> Result<usize> {
    if request.is_empty() {
        bail!(
            "no {kind} matches \"{request}\"; candidates: {}",
            describe(items, None)
        );
    }
    if let Some(index) = items.iter().position(|item| item.id == request) {
        return Ok(index);
    }
    let names = indexes(items, |item| item.name.as_deref() == Some(request));
    if names.len() == 1 {
        return Ok(names[0]);
    }
    if names.len() > 1 {
        bail!(ambiguous_message(kind, request, items, &names));
    }
    let suffixes = indexes(items, |item| item.id.ends_with(request));
    if suffixes.len() == 1 {
        return Ok(suffixes[0]);
    }
    if suffixes.len() > 1 {
        bail!(ambiguous_message(kind, request, items, &suffixes));
    }
    bail!(
        "no {kind} matches \"{request}\"; candidates: {}",
        describe(items, None)
    )
}

fn indexes(items: &[Labeled], keep: impl Fn(&Labeled) -> bool) -> Vec<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| keep(item))
        .map(|(index, _)| index)
        .collect()
}

fn ambiguous_message(kind: &str, request: &str, items: &[Labeled], indexes: &[usize]) -> String {
    format!(
        "ambiguous {kind} \"{request}\"; candidates: {}",
        describe(items, Some(indexes))
    )
}

fn describe(items: &[Labeled], indexes: Option<&[usize]>) -> String {
    let text = |item: &Labeled| match &item.name {
        Some(name) if !name.is_empty() => format!("{} ({name})", item.id),
        _ => item.id.clone(),
    };
    let parts: Vec<String> = match indexes {
        Some(indexes) => indexes
            .iter()
            .filter_map(|index| items.get(*index))
            .map(text)
            .collect(),
        None => items.iter().map(text).collect(),
    };
    if parts.is_empty() {
        "(none)".to_owned()
    } else {
        parts.join(", ")
    }
}

/// The definition's label, or its source name when it has no label.
pub(super) fn definition_label(ir: &CadIr, id: &ProductDefinitionId) -> Option<String> {
    let definition = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| &definition.id == id)?;
    definition
        .label
        .clone()
        .or_else(|| definition.source_name.clone())
        .filter(|name| !name.is_empty())
}

/// `yes` or `no`.
pub(super) fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

/// TSV cells with tabs and newlines replaced.
pub(super) fn cells(values: &[&str]) -> Vec<String> {
    values.iter().copied().map(super::cell).collect()
}

/// A JSON object. Keys stay in the order given; the envelope writer sorts them.
pub(super) fn object(pairs: Vec<(&str, serde_json::Value)>) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (key, value) in pairs {
        map.insert(key.to_owned(), value);
    }
    serde_json::Value::Object(map)
}

/// A JSON string.
pub(super) fn json_text(text: impl Into<String>) -> serde_json::Value {
    serde_json::Value::String(text.into())
}

/// A JSON number from a `u64`.
pub(super) fn json_u64(value: u64) -> serde_json::Value {
    serde_json::Value::Number(serde_json::Number::from(value))
}

/// The decimal text of `value`.
pub(super) fn count_text(value: usize) -> Result<String> {
    u64::try_from(value)
        .map(|count| count.to_string())
        .context("a count does not fit in u64")
}

/// `value` as a JSON number.
pub(super) fn count_json(value: usize) -> Result<serde_json::Value> {
    u64::try_from(value)
        .map(json_u64)
        .context("a count does not fit in u64")
}

/// An [`EditError`] as a query failure.
pub(super) fn edit(error: EditError) -> anyhow::Error {
    anyhow::Error::from(error)
}

/// Arrangements in force for `scope`, nearest configuration first, then the
/// scope's active arrangements. At most one arrangement of each kind is kept.
pub(super) fn arrangements_in_force<'a>(
    ir: &'a CadIr,
    scope: &ProductDefinitionId,
    chain: &[&'a DesignConfiguration],
) -> Vec<&'a Arrangement> {
    let base = ir
        .design
        .scopes
        .iter()
        .find(|record| &record.definition == scope)
        .map(|record| &record.active_arrangements);
    let mut in_force = Vec::new();
    for named in chain
        .iter()
        .map(|level| &level.active_arrangements)
        .chain(base)
    {
        for id in named {
            let Some(arrangement) = ir
                .design
                .arrangements
                .iter()
                .find(|candidate| &candidate.id == id)
            else {
                continue;
            };
            if !in_force
                .iter()
                .any(|held: &&Arrangement| replaces(held, arrangement))
            {
                in_force.push(arrangement);
            }
        }
    }
    in_force
}

fn replaces(held: &Arrangement, other: &Arrangement) -> bool {
    held.kind.is_some() && held.kind == other.kind
}

#[cfg(test)]
mod tests {
    use super::{resolve_index, Labeled};

    fn labeled(id: &str, name: Option<&str>) -> Labeled {
        Labeled {
            id: id.to_owned(),
            name: name.map(str::to_owned),
        }
    }

    #[test]
    fn an_empty_selector_matches_nothing() {
        let items = [labeled("test:query:parameter#w", Some("w"))];
        let error = resolve_index("parameter", "", &items).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("no parameter matches"));
        assert!(message.contains("test:query:parameter#w"));
    }

    #[test]
    fn an_exact_name_beats_an_id_suffix() {
        let items = [
            labeled("test:query:parameter#raw", Some("raw")),
            labeled("test:query:parameter#length", Some("w")),
        ];
        let index = resolve_index("parameter", "w", &items).unwrap();
        assert_eq!(items[index].id, "test:query:parameter#length");
    }
}

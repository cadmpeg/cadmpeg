// SPDX-License-Identifier: Apache-2.0
//! Captured variable tables (`variables.json`) and `variableStudioReference`
//! feature projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::reader::MM_PER_METRE;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::ids::ProductDefinitionId;
use serde_json::Value;

use super::design::{external_definition_id, Sources};
use super::expression::{self, Definition, Dimension, Evaluated};
use super::external::Reference;
use super::history::History;
use super::parameter::{self, Kind, Parameter, ReferenceProvenance, Row, VariableReferenceScope};
use super::parameter_usage::ParameterUsage;
use super::{features, Report};
use crate::archive::Bundle;
use crate::loss::OnshapeLossCode;

#[derive(Debug, Clone)]
pub(super) struct ExternalVariableStudio {
    pub(super) definition: ProductDefinitionId,
    pub(super) document_id: String,
    pub(super) version_id: String,
    pub(super) element_id: String,
}

pub(super) struct ReferenceError {
    pub(super) code: OnshapeLossCode,
    pub(super) reason: String,
}

struct TableEntry {
    row: usize,
    name: String,
    dimension: Dimension,
    value: f64,
    definition: Definition,
    display_unit: Option<String>,
    description: Option<String>,
    raw_row: Value,
}

struct ParsedTable {
    entries: Vec<TableEntry>,
    ambiguous: BTreeSet<String>,
    unread: Vec<UnreadRow>,
}

struct UnreadRow {
    row: usize,
    name: Option<String>,
    reason: String,
}

pub(super) fn is_reference(feature: &Value) -> bool {
    feature.get("featureType").and_then(Value::as_str) == Some("variableStudioReference")
        || feature
            .get("btType")
            .and_then(Value::as_str)
            .is_some_and(|bt| bt.starts_with("BTMVariableStudioReference"))
}

pub(super) fn timeline_defined_names(
    bundle: &Bundle<'_>,
    manifest: &Value,
    folder: &str,
    prefix: &str,
    features: &[Value],
) -> BTreeMap<String, usize> {
    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    for feature in features {
        let kind = feature.get("featureType").and_then(Value::as_str);
        let active = usize::from(super::suppression(feature) == Ok(false));
        if kind == Some("assignVariable") {
            if let Some(name) = features::value(feature, "name").filter(|n| !n.trim().is_empty()) {
                let entry = names.entry(name.to_owned()).or_default();
                if let Some(next) = entry.checked_add(active) {
                    *entry = next;
                }
            }
        } else if is_reference(feature) {
            let spec = reference_spec(feature);
            if let Some(vars) = &spec.variable_names {
                for name in vars {
                    let entry = names.entry(spec.bound(name)).or_default();
                    if let Some(next) = entry.checked_add(active) {
                        *entry = next;
                    }
                }
            } else if let Ok(resolved) = find_table(bundle, manifest, folder, prefix, &spec) {
                if let Ok(table) = parse_table(resolved.table) {
                    let read = table.entries.into_iter().map(|entry| entry.name);
                    let unread = table.unread.into_iter().filter_map(|row| row.name);
                    for name in read.chain(unread) {
                        let entry = names.entry(spec.bound(&name)).or_default();
                        if let Some(next) = entry.checked_add(active) {
                            *entry = next;
                        }
                    }
                }
            }
        }
    }
    names
}

pub(super) fn load_local_table(
    bundle: &Bundle<'_>,
    prefix: &str,
    eid: &str,
    timeline_names: &BTreeMap<String, usize>,
    history: &mut History,
    sources: &mut Sources<'_>,
    report: &mut Report,
) {
    let path = format!("{prefix}/variables.json");
    let Ok(response) = bundle.json(&path) else {
        return;
    };
    let Ok(parsed) = parse_table(response) else {
        report.push_coded(
            &path,
            OnshapeLossCode::RecordMalformed,
            "the captured local variable table is unreadable",
        );
        return;
    };
    for dup in &parsed.ambiguous {
        if !timeline_names.contains_key(dup) {
            history.unresolved.insert(dup.clone());
            sources
                .unbound_variables
                .entry(dup.clone())
                .or_default()
                .push(None);
            report.push_coded(
                dup,
                OnshapeLossCode::VariableAmbiguous,
                format!("local variable {dup:?} repeats in {path}; left unresolved"),
            );
        }
    }
    for UnreadRow { row, name, reason } in parsed.unread {
        report.push_coded(
            name.as_deref().unwrap_or(&path),
            OnshapeLossCode::RecordMalformed,
            format!("{path}: {reason}; omitted the row"),
        );
        let Some(name) = name else {
            continue;
        };
        if !parsed.ambiguous.contains(&name) {
            sources.variable_rows.insert(name.clone(), row);
        }
        if !timeline_names.contains_key(&name) {
            history.unresolved.insert(name.clone());
            sources
                .unbound_variables
                .entry(name)
                .or_default()
                .push(None);
        }
    }
    for entry in parsed.entries {
        let index = entry.row;
        if parsed.ambiguous.contains(&entry.name) {
            continue;
        }
        sources.variable_rows.insert(entry.name.clone(), index);
        if let Some(assignments) = timeline_names.get(&entry.name) {
            if *assignments == 1 {
                history
                    .tabled
                    .insert(entry.name, (entry.dimension, entry.value));
            }
            continue;
        }
        let Ok(id) = parameter::mint(&format!("local-table:{}:{index}:{}", eid, entry.name)) else {
            continue;
        };
        let row = Row::new(&entry.raw_row, entry.dimension, 0, index)
            .with_value(Some(entry.value))
            .with_pre_timeline();
        let parameter = Parameter {
            id,
            owner: None,
            name: entry.name.clone(),
            dimension: entry.dimension,
            value: Some(entry.value),
            definition: entry.definition,
            kind: Kind::Variable {
                display_unit: entry.display_unit,
                description: entry.description,
                active: true,
                reference: Some(ReferenceProvenance {
                    scope: VariableReferenceScope::LocalTable,
                    document_id: None,
                    version_id: None,
                    element_id: Some(eid.to_owned()),
                    definition: None,
                    source_name: entry.name,
                }),
            },
            row,
        };
        history.parameters.push(parameter);
    }
}

#[derive(Clone, Copy)]
pub(super) struct ReferenceContext<'a> {
    pub(super) bundle: &'a Bundle<'a>,
    pub(super) manifest: &'a Value,
    pub(super) folder: &'a str,
    pub(super) prefix: &'a str,
    pub(super) feature: &'a Value,
    pub(super) feature_native: &'a str,
    pub(super) ordinal: usize,
    pub(super) suppressed: bool,
    pub(super) usage: &'a ParameterUsage<'a>,
}

pub(super) struct ReferenceState<'a> {
    pub(super) history: &'a mut History,
    pub(super) staged: &'a mut super::history::Staged,
    pub(super) unbound: &'a mut BTreeMap<String, Vec<Option<usize>>>,
    pub(super) report: &'a mut Report,
}

pub(super) fn map_reference(
    ctx: ReferenceContext<'_>,
    state: &mut ReferenceState<'_>,
) -> Result<Option<ExternalVariableStudio>, ReferenceError> {
    let ReferenceContext {
        bundle,
        manifest,
        folder,
        prefix,
        feature,
        feature_native,
        ordinal,
        suppressed,
        usage,
    } = ctx;
    let history = &mut *state.history;
    let staged = &mut *state.staged;
    let unbound = &mut *state.unbound;
    let report = &mut *state.report;
    let spec = reference_spec(feature);
    for reason in &spec.unread_names {
        report.push_coded(
            feature_native,
            OnshapeLossCode::RecordMalformed,
            reason.as_str(),
        );
    }
    account_reference_usage(feature, usage);
    let resolved = find_table(bundle, manifest, folder, prefix, &spec)?;
    let parsed = parse_table(resolved.table).map_err(|reason| ReferenceError {
        code: OnshapeLossCode::RecordMalformed,
        reason,
    })?;
    let owner = parameter::owner(feature_native).map_err(|reason| ReferenceError {
        code: OnshapeLossCode::RecordMalformed,
        reason,
    })?;
    for row in &parsed.unread {
        if row.name.is_none() && spec.variable_names.is_none() {
            report.push_coded(
                feature_native,
                OnshapeLossCode::RecordMalformed,
                format!("{}; omitted from the variable studio reference", row.reason),
            );
        }
    }
    let mut batch_seen = BTreeSet::new();
    let mut refused = Vec::new();
    let mut refuse = |history: &mut History, bound_name: String, code, reason: String| {
        report.push_coded(&bound_name, code, reason);
        if !suppressed {
            history.unresolved.insert(bound_name.clone());
            unbound
                .entry(bound_name.clone())
                .or_default()
                .push(Some(ordinal));
            refused.push((code, bound_name));
        }
    };
    let listed: BTreeSet<&str> = parsed
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .chain(parsed.unread.iter().filter_map(|row| row.name.as_deref()))
        .collect();
    let named: BTreeSet<&str> = spec
        .variable_names
        .iter()
        .flatten()
        .map(String::as_str)
        .collect();
    for name in named.difference(&listed) {
        refuse(
            history,
            spec.bound(name),
            OnshapeLossCode::VariableTableMissing,
            format!("variable studio reference {feature_native} names variable {name:?}, which the captured table does not list"),
        );
    }
    for UnreadRow { name, reason, .. } in &parsed.unread {
        let Some(name) = name.as_deref().filter(|name| spec.selects(name)) else {
            continue;
        };
        refuse(
            history,
            spec.bound(name),
            OnshapeLossCode::RecordMalformed,
            format!("{reason}; omitted from variable studio reference {feature_native}"),
        );
    }
    for entry in parsed.entries {
        if !spec.selects(&entry.name) {
            continue;
        }
        let bound_name = spec.bound(&entry.name);
        if parsed.ambiguous.contains(&entry.name)
            || !batch_seen.insert(bound_name.clone())
            || (!suppressed && history.variables().any(|p| p.name == bound_name))
        {
            if !suppressed {
                let reason = format!(
                    "variable {bound_name:?} is ambiguous in variable studio reference {feature_native}; left unresolved"
                );
                refuse(
                    history,
                    bound_name,
                    OnshapeLossCode::VariableAmbiguous,
                    reason,
                );
            }
            continue;
        }
        let Ok(param_id) = parameter::mint(&format!("{feature_native}:{bound_name}")) else {
            continue;
        };
        if !suppressed {
            history.unresolved.remove(&bound_name);
        }
        let parameter = Parameter {
            id: param_id,
            owner: Some(owner.clone()),
            name: bound_name,
            dimension: entry.dimension,
            value: Some(entry.value),
            definition: entry.definition,
            kind: Kind::Variable {
                display_unit: entry.display_unit,
                description: entry.description,
                active: !suppressed,
                reference: Some(ReferenceProvenance {
                    scope: resolved.scope,
                    document_id: resolved.document_id.clone(),
                    version_id: resolved.version_id.clone(),
                    element_id: resolved.element_id.clone(),
                    definition: resolved.external.as_ref().map(|e| e.definition.clone()),
                    source_name: entry.name,
                }),
            },
            row: Row::new(&entry.raw_row, entry.dimension, ordinal, entry.row)
                .with_value(Some(entry.value)),
        };
        staged.parameters.push(parameter);
    }
    if let Some(&(code, _)) = refused.first().filter(|_| staged.parameters.is_empty()) {
        let names = NamedCount::of(refused.into_iter().map(|(_, name)| name));
        return Err(ReferenceError {
            code,
            reason: format!(
                "variable studio reference {feature_native} binds none of its variables: {names}"
            ),
        });
    }
    Ok(resolved.external)
}

fn account_reference_usage(feature: &Value, usage: &ParameterUsage<'_>) {
    let mut keys = Vec::new();
    if let Some(params) = feature.get("parameters").and_then(Value::as_array) {
        for p in params {
            if let Some(id) = p.get("parameterId").and_then(Value::as_str) {
                keys.push(id);
            }
        }
    }
    for key in keys {
        usage.account(&[key]);
    }
}

struct ReferenceSpec {
    document_id: Option<String>,
    version_id: Option<String>,
    element_id: Option<String>,
    namespace: Option<String>,
    variable_names: Option<Vec<String>>,
    unread_names: Vec<String>,
}

impl ReferenceSpec {
    fn selects(&self, name: &str) -> bool {
        self.variable_names
            .as_ref()
            .is_none_or(|names| names.iter().any(|selected| selected == name))
    }

    fn bound(&self, name: &str) -> String {
        match &self.namespace {
            Some(namespace) => format!("{namespace}.{name}"),
            None => name.to_owned(),
        }
    }
}

struct ResolvedTable<'a> {
    scope: VariableReferenceScope,
    document_id: Option<String>,
    version_id: Option<String>,
    element_id: Option<String>,
    external: Option<ExternalVariableStudio>,
    table: &'a Value,
}

fn nonempty_str(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn reference_spec(feature: &Value) -> ReferenceSpec {
    let param_holder = feature
        .get("parameters")
        .and_then(Value::as_array)
        .and_then(|params| {
            params.iter().find(|p| {
                matches!(
                    p.get("parameterId").and_then(Value::as_str),
                    Some("variableStudioReference" | "reference" | "variableStudio")
                )
            })
        });
    let nested_holder = feature
        .get("variableStudioReference")
        .or_else(|| feature.get("reference"));
    let pick = |key: &str| {
        param_holder
            .and_then(|h| nonempty_str(h.get(key)))
            .or_else(|| nested_holder.and_then(|h| nonempty_str(h.get(key))))
            .or_else(|| nonempty_str(feature.get(key)))
    };
    let document_id = pick("documentId");
    let version_id = pick("versionId")
        .or_else(|| pick("documentVersion"))
        .or_else(|| pick("referenceId"));
    let element_id = pick("elementId");
    let namespace = features::value(feature, "namespace")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| pick("namespace"));
    let entire = feature
        .get("parameters")
        .and_then(Value::as_array)
        .and_then(|params| {
            params
                .iter()
                .find(|p| {
                    p.get("parameterId").and_then(Value::as_str) == Some("entireVariableStudio")
                })
                .and_then(|p| p.get("value"))
                .and_then(Value::as_bool)
        })
        .or_else(|| feature.get("entireVariableStudio").and_then(Value::as_bool));
    let mut unread_names = Vec::new();
    let variable_names = (entire == Some(false)).then(|| {
        let holders = [Some(feature), param_holder];
        let rows = holders
            .into_iter()
            .flatten()
            .find_map(|h| h.get("variableNames").or_else(|| h.get("variables")))
            .and_then(Value::as_array);
        if rows.is_none() {
            unread_names.push("variableNames is no list; the reference selects no variable".into());
        }
        let mut names = Vec::new();
        for (index, row) in rows.into_iter().flatten().enumerate() {
            match nonempty_str(Some(row)) {
                Some(name) => names.push(name),
                None => {
                    unread_names.push(format!("variableNames entry {index} is no name; omitted"));
                }
            }
        }
        names
    });
    ReferenceSpec {
        document_id,
        version_id,
        element_id,
        namespace,
        variable_names,
        unread_names,
    }
}

fn find_table<'a>(
    bundle: &'a Bundle<'_>,
    manifest: &Value,
    folder: &str,
    prefix: &str,
    spec: &ReferenceSpec,
) -> Result<ResolvedTable<'a>, ReferenceError> {
    let root_doc = manifest.pointer("/document/id").and_then(Value::as_str);
    let is_external_doc = spec
        .document_id
        .as_deref()
        .is_some_and(|doc| root_doc != Some(doc));
    if is_external_doc {
        let Some(doc) = spec.document_id.as_deref() else {
            return Err(ReferenceError {
                code: OnshapeLossCode::VariableTableMismatch,
                reason: "external variable studio reference has no documentId".into(),
            });
        };
        let Some(ver) = spec.version_id.as_deref() else {
            return Err(ReferenceError {
                code: OnshapeLossCode::VariableTableMismatch,
                reason: format!(
                    "external variable studio reference for document {doc} has no pinned versionId"
                ),
            });
        };
        let Some(elem) = spec.element_id.as_deref() else {
            return Err(ReferenceError {
                code: OnshapeLossCode::VariableTableMissing,
                reason: format!(
                    "external variable studio reference for document {doc} version {ver} has no elementId"
                ),
            });
        };
        let ref_folder = format!("references/{doc}/{ver}/{elem}");
        let ref_manifest_path = format!("{ref_folder}/manifest.json");
        if let Ok(ref_manifest) = bundle.json(&ref_manifest_path) {
            let ref_doc = ref_manifest.pointer("/document/id").and_then(Value::as_str);
            let ref_ver = ref_manifest
                .pointer("/document/version")
                .and_then(Value::as_str);
            if ref_doc.is_some_and(|actual| actual != doc)
                || ref_ver.is_some_and(|actual| actual != ver)
            {
                return Err(ReferenceError {
                    code: OnshapeLossCode::VariableTableMismatch,
                    reason: format!(
                        "captured variable studio manifest {ref_manifest_path} does not match pinned {doc}/{ver}"
                    ),
                });
            }
        }
        let mut candidates = vec![
            format!("{ref_folder}/variablestudios/{elem}/variables.json"),
            format!("{ref_folder}/variables.json"),
        ];
        let wanted = Reference {
            document: Some(doc),
            element: Some(elem),
            version: Some(ver),
            microversion: None,
        };
        for (entry, ext_prefix) in crate::archive::external_entries(manifest) {
            let entry = Reference::of(entry);
            if wanted.same_element(&entry) && wanted.version == entry.version {
                candidates.push(format!(
                    "{ext_prefix}/variablestudios/{elem}/variables.json"
                ));
                candidates.push(format!("{ext_prefix}/variables.json"));
            }
        }
        let table = candidates
            .iter()
            .find_map(|path| bundle.json(path).ok())
            .ok_or_else(|| ReferenceError {
                code: OnshapeLossCode::VariableTableMissing,
                reason: format!(
                    "external variable studio snapshot for document {doc} version {ver} element {elem} is missing"
                ),
            })?;
        let def_id = external_definition_id(doc, ver, elem).map_err(|reason| ReferenceError {
            code: OnshapeLossCode::RecordMalformed,
            reason,
        })?;
        return Ok(ResolvedTable {
            scope: VariableReferenceScope::External,
            document_id: Some(doc.to_owned()),
            version_id: Some(ver.to_owned()),
            element_id: Some(elem.to_owned()),
            external: Some(ExternalVariableStudio {
                definition: def_id,
                document_id: doc.to_owned(),
                version_id: ver.to_owned(),
                element_id: elem.to_owned(),
            }),
            table,
        });
    }
    let Some(elem) = spec.element_id.as_deref() else {
        let local_path = format!("{prefix}/variables.json");
        let table = bundle.json(&local_path).map_err(|_| ReferenceError {
            code: OnshapeLossCode::VariableTableMissing,
            reason: format!("local variable table {local_path} is missing"),
        })?;
        return Ok(ResolvedTable {
            scope: VariableReferenceScope::LocalTable,
            document_id: spec.document_id.clone(),
            version_id: spec.version_id.clone(),
            element_id: None,
            external: None,
            table,
        });
    };
    let mut candidates = Vec::new();
    if let (Some(doc), Some(ver)) = (
        spec.document_id.as_deref().or(root_doc),
        spec.version_id.as_deref(),
    ) {
        candidates.push(format!(
            "references/{doc}/{ver}/{elem}/variablestudios/{elem}/variables.json"
        ));
        candidates.push(format!("references/{doc}/{ver}/{elem}/variables.json"));
    }
    let allow_unpinned_local = spec.version_id.as_deref().is_none_or(|ver| {
        manifest
            .pointer("/document/version")
            .and_then(Value::as_str)
            == Some(ver)
    });
    if allow_unpinned_local {
        candidates.push(format!("{folder}variablestudios/{elem}/variables.json"));
        candidates.push(format!("variablestudios/{elem}/variables.json"));
        candidates.push(format!("{folder}partstudios/{elem}/variables.json"));
        candidates.push(format!("partstudios/{elem}/variables.json"));
    }
    let table = candidates
        .iter()
        .find_map(|path| bundle.json(path).ok())
        .ok_or_else(|| ReferenceError {
            code: OnshapeLossCode::VariableTableMissing,
            reason: if spec.version_id.is_some() {
                format!("captured variable studio snapshot for element {elem} is missing")
            } else {
                format!("same-document variable studio {elem} is missing from the bundle")
            },
        })?;
    Ok(ResolvedTable {
        scope: VariableReferenceScope::SameDocument,
        document_id: spec.document_id.clone(),
        version_id: spec.version_id.clone(),
        element_id: Some(elem.to_owned()),
        external: None,
        table,
    })
}

fn parse_table(response: &Value) -> Result<ParsedTable, String> {
    let rows_list: Vec<&Value> = if let Some(items) = response.as_array() {
        let mut out = Vec::new();
        for item in items {
            if let Some(vars) = item.get("variables").and_then(Value::as_array) {
                out.extend(vars);
            } else {
                out.push(item);
            }
        }
        out
    } else if let Some(vars) = response.get("variables").and_then(Value::as_array) {
        vars.iter().collect()
    } else {
        return Err("the variable table response has no variables array".into());
    };
    let mut names = BTreeMap::new();
    let mut entries = Vec::new();
    let mut unread = Vec::new();
    for (index, row) in rows_list.into_iter().enumerate() {
        let name = row
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(name) = name else {
            unread.push(UnreadRow {
                row: index,
                name: None,
                reason: format!("variable table row {index} has no name"),
            });
            continue;
        };
        cadmpeg_core::decode::insert_unique(&mut names, name, ());
        if names[name].is_none() {
            continue;
        }
        match parse_entry(name.to_owned(), index, row) {
            Ok(entry) => entries.push(entry),
            Err(reason) => unread.push(UnreadRow {
                row: index,
                name: Some(name.to_owned()),
                reason,
            }),
        }
    }
    Ok(ParsedTable {
        entries,
        ambiguous: names
            .into_iter()
            .filter(|(_, once)| once.is_none())
            .map(|(name, _)| name.to_owned())
            .collect(),
        unread,
    })
}

fn parse_entry(name: String, index: usize, row: &Value) -> Result<TableEntry, String> {
    let kind_str = row
        .get("type")
        .or_else(|| row.get("variableType"))
        .and_then(Value::as_str);
    let expr_str = row
        .get("expression")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let empty_history = History::default();
    let parse_qty_str =
        |text: &str, expected: Option<Dimension>| -> Option<(Evaluated, Dimension, String)> {
            let cleaned = text.replace(" * ", " ");
            let dims = match expected {
                Some(d) => vec![d],
                None => vec![Dimension::Scalar, Dimension::Length, Dimension::Angle],
            };
            for dim in dims {
                if let Ok(evaluated) = expression::evaluate(&cleaned, dim, &empty_history) {
                    return Some((evaluated, dim, cleaned));
                }
            }
            None
        };
    let expected_dim = match kind_str {
        Some("LENGTH") => Some(Dimension::Length),
        Some("ANGLE") => Some(Dimension::Angle),
        Some("NUMBER") => Some(Dimension::Scalar),
        Some("ANY") | None => None,
        Some(_) => return Err(format!("variable {name:?} has unsupported variable type")),
    };
    let mut resolved = None;
    if let Some(val) = row.get("value") {
        if let Some(num) = val.as_f64().filter(|n| n.is_finite()) {
            let dim = expected_dim.unwrap_or(Dimension::Scalar);
            let factor = if dim == Dimension::Length {
                MM_PER_METRE
            } else {
                1.0
            };
            let canonical = num * factor;
            let unit_suffix = match dim {
                Dimension::Length => " mm",
                Dimension::Angle => " rad",
                Dimension::Scalar | Dimension::Count => "",
            };
            resolved = Some((
                canonical,
                dim,
                format!("{canonical}{unit_suffix}"),
                match dim {
                    Dimension::Length => Some("mm".to_owned()),
                    Dimension::Angle => Some("rad".to_owned()),
                    _ => None,
                },
            ));
        } else if let Some(s) = val.as_str() {
            resolved = parse_qty_str(s, expected_dim)
                .map(|(found, dim, text)| (found.value, dim, text, found.display_unit));
        } else if let Some(obj) = val.as_object() {
            let num = obj
                .get("value")
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite());
            let unit_name = obj
                .get("unit")
                .or_else(|| obj.get("units"))
                .and_then(Value::as_str);
            if let Some(num) = num {
                if let Some((factor, dim, symbol)) = unit_name.and_then(expression::unit) {
                    if expected_dim.is_none_or(|d| d == dim) {
                        resolved = Some((
                            num * factor,
                            dim,
                            format!("{num} {}", symbol.name()),
                            Some(symbol.name().to_owned()),
                        ));
                    }
                } else if expected_dim != Some(Dimension::Length)
                    && expected_dim != Some(Dimension::Angle)
                {
                    resolved = Some((num, Dimension::Scalar, num.to_string(), None));
                }
            }
        }
    }
    let mut computed = false;
    let (value, dimension, fallback_expr, display_unit) = resolved
        .or_else(|| {
            let (found, dim, text) = parse_qty_str(expr_str?, expected_dim)?;
            computed = found.computed;
            Some((found.value, dim, text, found.display_unit))
        })
        .ok_or_else(|| format!("variable {name:?} has no evaluated value in supported units"))?;
    let expression = expr_str.map_or(fallback_expr, str::to_owned);
    let description = row
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut raw_row = serde_json::Map::new();
    raw_row.insert("expression".into(), Value::String(expression.clone()));
    if let Some(unit) = &display_unit {
        raw_row.insert("units".into(), Value::String(unit.clone()));
    }
    let stored_scalar = if let Some(factor) = display_unit
        .as_deref()
        .and_then(expression::unit)
        .map(|(f, _, _)| f)
    {
        value / factor
    } else if dimension == Dimension::Length {
        value / MM_PER_METRE
    } else {
        value
    };
    raw_row.insert(
        "value".into(),
        serde_json::Number::from_f64(stored_scalar).map_or(Value::Null, Value::Number),
    );
    Ok(TableEntry {
        row: index,
        name,
        dimension,
        value,
        definition: Definition {
            expression,
            dependencies: Vec::new(),
            computed,
        },
        display_unit,
        description,
        raw_row: Value::Object(raw_row),
    })
}

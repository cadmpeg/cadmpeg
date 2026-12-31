// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 reader for manufacturing operation histories, work-instruction
//! document links, inspection evidence, and AP242 Edition 4 task-method graphs
//! (`#5802`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::StepLossCode;
use crate::manufacturing::{
    history_identity, observation_identity, operation_identity, task_element_identity,
    task_graph_identity, ActionRelationshipRole, MethodGraphRepresentation, StepActionKind,
    StepActionMethod, StepActionRelationship, StepInspectionObservation,
    StepManufacturingOperation, StepManufacturingOperationHistory, StepOperationResponsibility,
    StepTaskElement, StepTaskElementRelationship, StepTaskMethod, StepTaskMethodGraph,
    StepTaskMethodVersion, StepWorkInstructionDoc, TaskElementKind, TaskRelationRole,
};
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::{RecordExt, ValueExt};

const ACTION_TYPES: &[&str] = &[
    "ACTION",
    "EXECUTED_ACTION",
    "DIRECTED_ACTION",
    "ACTION_ACTUAL",
    "ACTION_HAPPENING",
];

const ACTION_METHOD_TYPES: &[&str] = &[
    "ACTION_METHOD",
    "ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS",
    "ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS_CONSTRAINED",
];

const TASK_METHOD_TYPES: &[&str] = &["TASK_METHOD"];
const TASK_METHOD_VERSION_TYPES: &[&str] = &["TASK_METHOD_VERSION"];
const TASK_ELEMENT_TYPES: &[&str] = &[
    "TASK_ELEMENT",
    "TASK_ELEMENT_SEQUENCE",
    "DECISION_POINT",
    "LOOPING_ELEMENT",
    "EXIT_LOOP",
    "CONCURRENT_TASK_ELEMENT",
    "SIMULTANEOUS_TASK_ELEMENT",
    "TASK_INVOCATION",
];

const TASK_REL_TYPES: &[&str] = &[
    "ACTION_METHOD_RELATIONSHIP",
    "TASK_ELEMENT_RELATIONSHIP",
    "TASK_METHOD_RELATIONSHIP",
    "TASK_METHOD_VERSION_RELATIONSHIP",
    "CONTEXT_DEPENDENT_ACTION_METHOD_RELATIONSHIP",
];

pub(super) struct ManufacturingDecodeOutput {
    pub(super) histories: Vec<StepManufacturingOperationHistory>,
    pub(super) task_graphs: Vec<StepTaskMethodGraph>,
    pub(super) claims: Claims,
    pub(super) losses: Vec<LossNote>,
}

fn decode_str(exchange: &Exchange, value: &Value) -> Option<String> {
    match value {
        Value::String(bytes) => exchange.decode_string(bytes).ok(),
        _ => None,
    }
}

fn non_empty_str(exchange: &Exchange, value: Option<&Value>) -> Option<String> {
    let text = decode_str(exchange, value?)?;
    (!text.trim().is_empty()).then_some(text)
}

fn chain_attrs<'a>(record: &'a RawRecord, chain: &[&str]) -> Vec<&'a Value> {
    if record.simple_name().is_some() {
        return record.parameters().iter().collect();
    }
    chain
        .iter()
        .filter_map(|name| record.partial(name))
        .flat_map(|partial| &partial.parameters)
        .collect()
}

fn refs_in(value: Option<&Value>) -> Vec<u64> {
    value
        .and_then(ValueExt::list)
        .map(|items| items.iter().filter_map(ValueExt::reference).collect())
        .unwrap_or_default()
}

fn declared_is_ap242_e4(exchange: &Exchange) -> bool {
    exchange.primary_schema_object_identifier().as_deref() == Some(&[1, 0, 10303, 442, 7, 1, 4])
}

fn declared_schema_label(exchange: &Exchange) -> Option<String> {
    exchange.schema_identifiers().next().map(str::to_owned)
}

fn action_kind(record: &RawRecord) -> StepActionKind {
    if record.partial("DIRECTED_ACTION").is_some() {
        StepActionKind::DirectedAction
    } else if record.partial("EXECUTED_ACTION").is_some() {
        StepActionKind::ExecutedAction
    } else if record.partial("ACTION_ACTUAL").is_some() {
        StepActionKind::ActionActual
    } else if record.partial("ACTION_HAPPENING").is_some() {
        StepActionKind::ActionHappening
    } else {
        StepActionKind::Action
    }
}

fn task_element_kind(record: &RawRecord) -> Option<TaskElementKind> {
    if record.partial("LOOPING_ELEMENT").is_some() {
        Some(TaskElementKind::LoopingElement)
    } else if record.partial("EXIT_LOOP").is_some() {
        Some(TaskElementKind::ExitLoop)
    } else if record.partial("DECISION_POINT").is_some() {
        Some(TaskElementKind::DecisionPoint)
    } else if record.partial("CONCURRENT_TASK_ELEMENT").is_some() {
        Some(TaskElementKind::ConcurrentTaskElement)
    } else if record.partial("SIMULTANEOUS_TASK_ELEMENT").is_some() {
        Some(TaskElementKind::SimultaneousTaskElement)
    } else if record.partial("TASK_INVOCATION").is_some() {
        Some(TaskElementKind::TaskInvocation)
    } else if record.partial("TASK_ELEMENT_SEQUENCE").is_some() {
        Some(TaskElementKind::TaskElementSequence)
    } else if record.partial("TASK_ELEMENT").is_some() {
        Some(TaskElementKind::TaskElement)
    } else {
        None
    }
}

/// Decodes manufacturing operation histories and AP242 Edition 4 task-method
/// graphs from `exchange`.
///
/// When Part 21 reference recovery omits an `ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS`,
/// `APPLIED_DOCUMENT_REFERENCE`, or `ACTION` because a referenced `DOCUMENT` is
/// missing, `input` lets us recover the affected step identity and preserve the
/// unresolved document diagnostic explicitly rather than silently dropping it.
pub(super) fn decode(
    input: &[u8],
    exchange: &Exchange,
    length_factor_to_mm: f64,
) -> ManufacturingDecodeOutput {
    let mut claims = Claims::default();
    let mut losses = Vec::new();

    // Collect `ID_ATTRIBUTE` values keyed by identified entity id.
    let mut id_attrs: BTreeMap<u64, String> = BTreeMap::new();
    for (attr_id, record) in exchange.entities("ID_ATTRIBUTE") {
        let params = record.parameters();
        if let (Some(text), Some(target)) = (
            non_empty_str(exchange, params.first()),
            params.get(1).and_then(ValueExt::reference),
        ) {
            id_attrs.entry(target).or_insert(text);
            claims.insert(attr_id);
        }
    }

    let omitted_mfg = recover_omitted_manufacturing(input, exchange, &mut id_attrs);

    // Collect `ROLE_ASSOCIATION` names keyed by item_with_role entity id.
    let mut role_assocs: BTreeMap<u64, (String, Vec<u64>)> = BTreeMap::new();
    for (assoc_id, record) in exchange.entities("ROLE_ASSOCIATION") {
        let params = record.parameters();
        let (Some(role_ref), Some(item_ref)) = (
            params.first().and_then(ValueExt::reference),
            params.get(1).and_then(ValueExt::reference),
        ) else {
            continue;
        };
        if let Some(role_rec) = exchange.records().get(role_ref) {
            if let Some(role_name) = non_empty_str(exchange, role_rec.parameters().first()) {
                role_assocs
                    .entry(item_ref)
                    .or_insert_with(|| (role_name, vec![assoc_id, role_ref]));
            }
        }
    }

    // Collect `APPLIED_IDENTIFICATION_ASSIGNMENT` version strings per item.
    let mut doc_versions: BTreeMap<u64, (String, Vec<u64>)> = BTreeMap::new();
    for (assign_id, record) in exchange.entities("APPLIED_IDENTIFICATION_ASSIGNMENT") {
        let attrs = chain_attrs(
            record,
            &[
                "IDENTIFICATION_ASSIGNMENT",
                "APPLIED_IDENTIFICATION_ASSIGNMENT",
            ],
        );
        let Some(ver) = non_empty_str(exchange, attrs.first().copied()) else {
            continue;
        };
        let role_ref = attrs.get(1).and_then(|v| v.reference());
        let role_is_version = role_ref
            .and_then(|id| exchange.records().get(id))
            .and_then(|r| non_empty_str(exchange, r.parameters().first()))
            .is_some_and(|r| r.eq_ignore_ascii_case("version"));
        if !role_is_version {
            continue;
        }
        let mut support = vec![assign_id];
        if let Some(rr) = role_ref {
            support.push(rr);
        }
        for item in refs_in(attrs.get(2).copied()) {
            doc_versions
                .entry(item)
                .or_insert_with(|| (ver.clone(), support.clone()));
        }
    }

    // Check if there are any action entities or task-method entities at all.
    let mut action_records: Vec<(u64, &RawRecord)> = exchange.entities_any(ACTION_TYPES).collect();
    action_records.sort_by_key(|(id, _)| *id);

    let mut task_method_records: Vec<(u64, &RawRecord)> =
        exchange.entities_any(TASK_METHOD_TYPES).collect();
    task_method_records.sort_by_key(|(id, _)| *id);
    let mut task_version_records: Vec<(u64, &RawRecord)> =
        exchange.entities_any(TASK_METHOD_VERSION_TYPES).collect();
    task_version_records.sort_by_key(|(id, _)| *id);
    let mut task_element_records: Vec<(u64, &RawRecord)> =
        exchange.entities_any(TASK_ELEMENT_TYPES).collect();
    task_element_records.sort_by_key(|(id, _)| *id);

    let mut histories = Vec::new();
    if !action_records.is_empty() || !omitted_mfg.unresolved_methods.is_empty() {
        let context = HistoryDecodeContext {
            exchange,
            length_factor_to_mm,
            id_attrs: &id_attrs,
            role_assocs: &role_assocs,
            doc_versions: &doc_versions,
            omitted: &omitted_mfg,
        };
        let history = decode_operation_history(&context, &action_records, &mut claims, &mut losses);
        histories.push(history);
    }

    let mut task_graphs = Vec::new();
    if !task_method_records.is_empty()
        || !task_version_records.is_empty()
        || !task_element_records.is_empty()
    {
        let graph = decode_task_method_graph(
            exchange,
            &task_method_records,
            &task_version_records,
            &task_element_records,
            &id_attrs,
            &mut claims,
            &mut losses,
        );
        task_graphs.push(graph);
    }

    ManufacturingDecodeOutput {
        histories,
        task_graphs,
        claims,
        losses,
    }
}

fn resolve_target_label(
    exchange: &Exchange,
    target_id: u64,
    id_attrs: &BTreeMap<u64, String>,
) -> (Option<String>, Option<String>) {
    let Some(record) = exchange.records().get(target_id) else {
        return (None, None);
    };
    if record.partial("SHAPE_ASPECT").is_some() {
        let attrs = chain_attrs(record, &["SHAPE_ASPECT"]);
        let name = non_empty_str(exchange, attrs.first().copied())
            .or_else(|| id_attrs.get(&target_id).cloned());
        let parent_part = attrs
            .get(2)
            .and_then(|v| v.reference())
            .and_then(|pds_id| exchange.records().get(pds_id))
            .and_then(|pds| {
                let pds_attrs =
                    chain_attrs(pds, &["PROPERTY_DEFINITION", "PRODUCT_DEFINITION_SHAPE"]);
                pds_attrs.get(2).and_then(|v| v.reference())
            })
            .and_then(|pd_id| resolve_part_label(exchange, pd_id, id_attrs));
        return (parent_part, name);
    }
    (resolve_part_label(exchange, target_id, id_attrs), None)
}

fn resolve_part_label(
    exchange: &Exchange,
    entity_id: u64,
    id_attrs: &BTreeMap<u64, String>,
) -> Option<String> {
    let record = exchange.records().get(entity_id)?;
    if record.partial("PRODUCT").is_some() {
        let attrs = chain_attrs(record, &["PRODUCT"]);
        return non_empty_str(exchange, attrs.first().copied())
            .or_else(|| non_empty_str(exchange, attrs.get(1).copied()))
            .or_else(|| id_attrs.get(&entity_id).cloned());
    }
    if record.partial("PRODUCT_DEFINITION_FORMATION").is_some() {
        let attrs = chain_attrs(record, &["PRODUCT_DEFINITION_FORMATION"]);
        let ver = non_empty_str(exchange, attrs.first().copied());
        let prod = attrs
            .get(2)
            .and_then(|v| v.reference())
            .and_then(|pid| resolve_part_label(exchange, pid, id_attrs));
        return match (prod, ver) {
            (Some(p), Some(v)) => Some(format!("{p}@{v}")),
            (Some(p), None) => Some(p),
            (None, Some(v)) => Some(v),
            (None, None) => None,
        };
    }
    if record.partial("PRODUCT_DEFINITION").is_some() {
        let attrs = chain_attrs(record, &["PRODUCT_DEFINITION"]);
        let def_id = non_empty_str(exchange, attrs.first().copied());
        let form = attrs
            .get(2)
            .and_then(|v| v.reference())
            .and_then(|fid| resolve_part_label(exchange, fid, id_attrs));
        return form.or(def_id);
    }
    id_attrs
        .get(&entity_id)
        .cloned()
        .or_else(|| non_empty_str(exchange, record.parameters().first()))
}

fn build_doc_entry(
    exchange: &Exchange,
    doc_step_id: u64,
    doc_versions: &BTreeMap<u64, (String, Vec<u64>)>,
    claims: &mut Claims,
) -> StepWorkInstructionDoc {
    let Some(record) = exchange.records().get(doc_step_id) else {
        return StepWorkInstructionDoc {
            key: format!("unresolved-{doc_step_id}"),
            doc_id: None,
            name: None,
            description: None,
            kind: None,
            revision: None,
            location: None,
            source_entity: Some(format!("#{doc_step_id}")),
            resolved: false,
        };
    };
    if record.partial("DOCUMENT").is_none() && record.partial("DOCUMENT_FILE").is_none() {
        return StepWorkInstructionDoc {
            key: format!("unresolved-{doc_step_id}"),
            doc_id: None,
            name: None,
            description: None,
            kind: None,
            revision: None,
            location: None,
            source_entity: Some(format!("#{doc_step_id}")),
            resolved: false,
        };
    }
    claims.insert(doc_step_id);
    let attrs = chain_attrs(record, &["DOCUMENT", "DOCUMENT_FILE"]);
    let doc_id = non_empty_str(exchange, attrs.first().copied());
    let name = non_empty_str(exchange, attrs.get(1).copied());
    let description = non_empty_str(exchange, attrs.get(2).copied());
    let kind_ref = attrs.get(3).and_then(|v| v.reference());
    let kind = kind_ref.and_then(|kid| {
        let krec = exchange.records().get(kid)?;
        let val = non_empty_str(exchange, krec.parameters().first());
        if val.is_some() {
            claims.insert(kid);
        }
        val
    });
    let revision = doc_versions.get(&doc_step_id).map(|(ver, support)| {
        for &sid in support {
            claims.insert(sid);
        }
        ver.clone()
    });
    let base_key = doc_id.as_deref().or(name.as_deref()).unwrap_or("doc");
    let key = match revision.as_deref() {
        Some(rev) => format!("{base_key}@{rev}"),
        None => base_key.to_owned(),
    };
    StepWorkInstructionDoc {
        key,
        doc_id,
        name,
        description,
        kind,
        revision,
        location: None,
        source_entity: Some(format!("#{doc_step_id}")),
        resolved: true,
    }
}

fn determine_part_scope(
    exchange: &Exchange,
    id_attrs: &BTreeMap<u64, String>,
    action_ids: &BTreeSet<u64>,
) -> (String, Option<String>) {
    // Prefer an explicit part target assigned to one of the actions.
    let mut assigned_parts = BTreeSet::new();
    for entity in [
        "APPLIED_ACTION_ASSIGNMENT",
        "ACTION_ASSIGNMENT",
        "APPLIED_DIRECTED_ACTION_ASSIGNMENT",
        "DIRECTED_ACTION_ASSIGNMENT",
    ] {
        for (_, record) in exchange.entities(entity) {
            let attrs = chain_attrs(record, &[entity]);
            let action_ref = attrs.first().and_then(|v| v.reference());
            if !action_ref.is_some_and(|aid| action_ids.contains(&aid)) {
                continue;
            }
            for item in refs_in(attrs.get(1).copied()) {
                let (part, _) = resolve_target_label(exchange, item, id_attrs);
                if let Some(p) = part {
                    assigned_parts.insert(p);
                }
            }
        }
    }
    if let Some(part) = assigned_parts.into_iter().next() {
        return (part.clone(), Some(part));
    }
    // Otherwise fall back to the first PRODUCT in deterministic id order.
    let mut product_ids: Vec<u64> = exchange.entities("PRODUCT").map(|(id, _)| id).collect();
    product_ids.sort_unstable();
    for pid in product_ids {
        if let Some(label) = resolve_part_label(exchange, pid, id_attrs) {
            return (label.clone(), Some(label));
        }
    }
    ("part".to_owned(), None)
}

#[derive(Default)]
struct OmittedManufacturing {
    /// Omitted `ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS` keyed by entity id:
    /// `(method_name, referenced_doc_ids)`.
    unresolved_methods: BTreeMap<u64, (String, Vec<u64>)>,
    /// Omitted action entities referencing an unresolved method:
    /// `(action_id, kind, label, method_id)`.
    omitted_actions: Vec<(u64, StepActionKind, String, u64)>,
    /// Omitted `APPLIED_DOCUMENT_REFERENCE` / `DOCUMENT_REFERENCE`:
    /// `(doc_id, target_action_ids)`.
    omitted_doc_refs: Vec<(u64, Vec<u64>)>,
}

fn parse_step_hash_id(s: &str) -> Option<u64> {
    let trimmed = s.trim();
    let digits = trimmed.strip_prefix('#')?;
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse::<u64>().ok()
}

fn parse_step_quoted(s: &str) -> Option<String> {
    let rest = s.trim_start().strip_prefix('\'')?;
    let mut out = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' {
            if chars.peek() == Some(&'\'') {
                chars.next();
                out.push('\'');
            } else {
                return Some(out);
            }
        } else {
            out.push(ch);
        }
    }
    None
}

fn split_top_level_params(args: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut start = 0usize;
    let bytes = args.as_bytes();
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if in_str {
            if b == b'\'' {
                if let Some((&b'\'', next_i)) = i
                    .checked_add(1)
                    .and_then(|idx| bytes.get(idx).map(|byte| (byte, idx)))
                {
                    i = next_i;
                } else {
                    in_str = false;
                }
            }
        } else {
            match b {
                b'\'' => in_str = true,
                b'(' => {
                    let Some(next) = depth.checked_add(1) else {
                        return parts;
                    };
                    depth = next;
                }
                b')' => {
                    let Some(next) = depth.checked_sub(1) else {
                        return parts;
                    };
                    depth = next;
                }
                b',' if depth == 0 => {
                    if let Some(part) = args.get(start..i) {
                        parts.push(part.trim());
                    }
                    let Some(next_start) = i.checked_add(1) else {
                        return parts;
                    };
                    start = next_start;
                }
                _ => {}
            }
        }
        let Some(next_i) = i.checked_add(1) else {
            return parts;
        };
        i = next_i;
    }
    if start <= args.len() {
        parts.push(args[start..].trim());
    }
    parts
}

fn parse_ref_list(s: &str) -> Vec<u64> {
    let inner = s
        .trim()
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(s);
    inner.split(',').filter_map(parse_step_hash_id).collect()
}

fn recover_omitted_manufacturing(
    input: &[u8],
    exchange: &Exchange,
    id_attrs: &mut BTreeMap<u64, String>,
) -> OmittedManufacturing {
    let mut out = OmittedManufacturing::default();
    let mut raw_actions = Vec::new();
    for span in exchange.retained_statement_spans() {
        let Some(slice) = input.get(span.clone()) else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(slice) else {
            continue;
        };
        let trimmed = text.trim().trim_end_matches(';').trim();
        let Some((lhs, rhs)) = trimmed.split_once('=') else {
            continue;
        };
        let Some(id) = parse_step_hash_id(lhs) else {
            continue;
        };
        let rhs = rhs.trim();
        let Some(open) = rhs.find('(') else {
            continue;
        };
        let Some(close) = rhs.rfind(')') else {
            continue;
        };
        if close <= open {
            continue;
        }
        let entity = rhs[..open].trim().to_ascii_uppercase();
        let Some(param_start) = open.checked_add(1) else {
            continue;
        };
        let Some(param_slice) = rhs.get(param_start..close) else {
            continue;
        };
        let params = split_top_level_params(param_slice);
        match entity.as_str() {
            "ID_ATTRIBUTE" => {
                if let (Some(text), Some(target)) = (
                    params.first().and_then(|p| parse_step_quoted(p)),
                    params.get(1).and_then(|p| parse_step_hash_id(p)),
                ) {
                    if !text.trim().is_empty() {
                        id_attrs.entry(target).or_insert(text);
                    }
                }
            }
            "ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS"
            | "ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS_CONSTRAINED" => {
                let name = params
                    .first()
                    .and_then(|p| parse_step_quoted(p))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("method-{id}"));
                let doc_ids = params
                    .get(4)
                    .copied()
                    .map(parse_ref_list)
                    .unwrap_or_default();
                let missing: Vec<u64> = doc_ids
                    .into_iter()
                    .filter(|&doc_id| !exchange.records().contains_key(doc_id))
                    .collect();
                if !missing.is_empty() {
                    out.unresolved_methods.insert(id, (name, missing));
                }
            }
            "ACTION" | "EXECUTED_ACTION" | "DIRECTED_ACTION" | "ACTION_ACTUAL"
            | "ACTION_HAPPENING" => {
                let kind = match entity.as_str() {
                    "EXECUTED_ACTION" => StepActionKind::ExecutedAction,
                    "DIRECTED_ACTION" => StepActionKind::DirectedAction,
                    "ACTION_ACTUAL" => StepActionKind::ActionActual,
                    "ACTION_HAPPENING" => StepActionKind::ActionHappening,
                    _ => StepActionKind::Action,
                };
                let label = params
                    .first()
                    .and_then(|p| parse_step_quoted(p))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("op-{id}"));
                if let Some(method_id) = params.get(2).and_then(|p| parse_step_hash_id(p)) {
                    raw_actions.push((id, kind, label, method_id));
                }
            }
            "APPLIED_DOCUMENT_REFERENCE" | "DOCUMENT_REFERENCE" => {
                if let Some(doc_id) = params.first().and_then(|p| parse_step_hash_id(p)) {
                    if !exchange.records().contains_key(doc_id) {
                        let targets = params
                            .get(2)
                            .copied()
                            .map(parse_ref_list)
                            .unwrap_or_default();
                        out.omitted_doc_refs.push((doc_id, targets));
                    }
                }
            }
            _ => {}
        }
    }
    for (action_id, kind, label, method_id) in raw_actions {
        if out.unresolved_methods.contains_key(&method_id) {
            out.omitted_actions
                .push((action_id, kind, label, method_id));
        }
    }
    out
}

struct HistoryDecodeContext<'a> {
    exchange: &'a Exchange,
    length_factor_to_mm: f64,
    id_attrs: &'a BTreeMap<u64, String>,
    role_assocs: &'a BTreeMap<u64, (String, Vec<u64>)>,
    doc_versions: &'a BTreeMap<u64, (String, Vec<u64>)>,
    omitted: &'a OmittedManufacturing,
}

fn decode_operation_history(
    hctx: &HistoryDecodeContext<'_>,
    action_records: &[(u64, &RawRecord)],
    claims: &mut Claims,
    losses: &mut Vec<LossNote>,
) -> StepManufacturingOperationHistory {
    let exchange = hctx.exchange;
    let length_factor_to_mm = hctx.length_factor_to_mm;
    let id_attrs = hctx.id_attrs;
    let role_assocs = hctx.role_assocs;
    let doc_versions = hctx.doc_versions;
    let omitted = hctx.omitted;
    let action_ids: BTreeSet<u64> = action_records.iter().map(|(id, _)| *id).collect();
    let (part_scope, part_entity) = determine_part_scope(exchange, id_attrs, &action_ids);

    // Map each action_id -> deterministic logical operation key (from ID_ATTRIBUTE or name).
    let mut op_key_by_step: BTreeMap<u64, String> = BTreeMap::new();
    let mut used_keys: BTreeSet<String> = BTreeSet::new();
    // Sort by (local_id, label, step_id) only to break genuine duplicate-label ties deterministically.
    let mut preliminary: Vec<(u64, String, String)> = action_records
        .iter()
        .map(|&(id, record)| {
            let attrs = chain_attrs(record, &["ACTION", "EXECUTED_ACTION", "DIRECTED_ACTION"]);
            let label = non_empty_str(exchange, attrs.first().copied())
                .unwrap_or_else(|| format!("op-{id}"));
            let local_id = id_attrs.get(&id).cloned().unwrap_or_else(|| label.clone());
            (id, local_id, label)
        })
        .collect();
    preliminary
        .sort_by(|a, b| (a.1.as_str(), a.2.as_str(), a.0).cmp(&(b.1.as_str(), b.2.as_str(), b.0)));
    for (id, local_id, _label) in &preliminary {
        let mut key = local_id.clone();
        if !used_keys.insert(key.clone()) {
            key = format!("{local_id}-{id}");
            used_keys.insert(key.clone());
        }
        op_key_by_step.insert(*id, key);
    }

    // Collect documents referenced by action methods or directly by actions.
    let mut docs_by_step: BTreeMap<u64, StepWorkInstructionDoc> = BTreeMap::new();
    let mut doc_key_by_step: BTreeMap<u64, String> = BTreeMap::new();

    // Decode `ACTION_METHOD` records referenced by the actions.
    let mut methods_by_step: BTreeMap<u64, StepActionMethod> = BTreeMap::new();
    let mut method_key_by_step: BTreeMap<u64, String> = BTreeMap::new();
    let mut method_roles: BTreeMap<u64, String> = BTreeMap::new();
    for (assign_id, record) in exchange.entities_any(&[
        "ACTION_METHOD_ASSIGNMENT",
        "APPLIED_ACTION_METHOD_ASSIGNMENT",
    ]) {
        let attrs = chain_attrs(
            record,
            &[
                "ACTION_METHOD_ASSIGNMENT",
                "APPLIED_ACTION_METHOD_ASSIGNMENT",
            ],
        );
        if let (Some(method_id), Some(role_id)) = (
            attrs.first().and_then(|v| v.reference()),
            attrs.get(1).and_then(|v| v.reference()),
        ) {
            if let Some(role_rec) = exchange.records().get(role_id) {
                if let Some(role_name) = non_empty_str(exchange, role_rec.parameters().first()) {
                    method_roles.entry(method_id).or_insert(role_name);
                    claims.insert(assign_id);
                    claims.insert(role_id);
                }
            }
        }
    }

    let mut needed_methods = BTreeSet::new();
    for &(_, record) in action_records {
        let attrs = chain_attrs(record, &["ACTION", "EXECUTED_ACTION", "DIRECTED_ACTION"]);
        if let Some(method_id) = attrs.get(2).and_then(|v| v.reference()) {
            needed_methods.insert(method_id);
        }
    }
    for method_id in needed_methods {
        let Some(record) = exchange.records().get(method_id) else {
            continue;
        };
        if !record
            .partials
            .iter()
            .any(|p| ACTION_METHOD_TYPES.contains(&p.name.as_str()))
        {
            continue;
        }
        claims.insert(method_id);
        let attrs = chain_attrs(record, ACTION_METHOD_TYPES);
        let name = non_empty_str(exchange, attrs.first().copied())
            .unwrap_or_else(|| format!("method-{method_id}"));
        let description = non_empty_str(exchange, attrs.get(1).copied());
        let consequence = non_empty_str(exchange, attrs.get(2).copied()).unwrap_or_default();
        let purpose = non_empty_str(exchange, attrs.get(3).copied()).unwrap_or_default();
        let constrained = record
            .partial("ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS_CONSTRAINED")
            .is_some();
        let mut document_keys = Vec::new();
        for doc_id in refs_in(attrs.get(4).copied()) {
            let doc = docs_by_step
                .entry(doc_id)
                .or_insert_with(|| build_doc_entry(exchange, doc_id, doc_versions, claims));
            doc_key_by_step
                .entry(doc_id)
                .or_insert_with(|| doc.key.clone());
            document_keys.push(doc.key.clone());
        }
        let method_key = id_attrs
            .get(&method_id)
            .cloned()
            .unwrap_or_else(|| name.clone());
        let unique_key = if methods_by_step.values().any(|m| m.key == method_key) {
            format!("{method_key}-{method_id}")
        } else {
            method_key
        };
        method_key_by_step.insert(method_id, unique_key.clone());
        methods_by_step.insert(
            method_id,
            StepActionMethod {
                key: unique_key,
                name,
                description,
                consequence,
                purpose,
                document_keys,
                constrained,
                role: method_roles.get(&method_id).cloned(),
                source_entity: Some(format!("#{method_id}")),
            },
        );
    }

    // Collect `APPLIED_DOCUMENT_REFERENCE` / `DOCUMENT_REFERENCE` targeting actions or action methods.
    let mut direct_docs_by_action: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for (ref_id, record) in
        exchange.entities_any(&["DOCUMENT_REFERENCE", "APPLIED_DOCUMENT_REFERENCE"])
    {
        let attrs = chain_attrs(
            record,
            &["DOCUMENT_REFERENCE", "APPLIED_DOCUMENT_REFERENCE"],
        );
        let Some(doc_id) = attrs.first().and_then(|v| v.reference()) else {
            continue;
        };
        let items = refs_in(attrs.get(2).copied());
        let hits_action = items.iter().any(|item| action_ids.contains(item));
        let hits_method = items.iter().any(|item| methods_by_step.contains_key(item));
        if !hits_action && !hits_method {
            continue;
        }
        claims.insert(ref_id);
        let doc = docs_by_step
            .entry(doc_id)
            .or_insert_with(|| build_doc_entry(exchange, doc_id, doc_versions, claims));
        let doc_key = doc.key.clone();
        doc_key_by_step
            .entry(doc_id)
            .or_insert_with(|| doc_key.clone());
        for item in items {
            if action_ids.contains(&item) {
                direct_docs_by_action
                    .entry(item)
                    .or_default()
                    .push(doc_key.clone());
            } else if let Some(method) = methods_by_step.get_mut(&item) {
                method.document_keys.push(doc_key.clone());
            }
        }
    }

    // Collect part and feature targets from `APPLIED_ACTION_ASSIGNMENT` / `ACTION_ASSIGNMENT`.
    let mut targets_by_action: BTreeMap<u64, (Option<String>, Option<String>)> = BTreeMap::new();
    let mut target_features: Vec<String> = Vec::new();
    for entity in [
        "APPLIED_ACTION_ASSIGNMENT",
        "ACTION_ASSIGNMENT",
        "APPLIED_DIRECTED_ACTION_ASSIGNMENT",
        "DIRECTED_ACTION_ASSIGNMENT",
    ] {
        for (assign_id, record) in exchange.entities(entity) {
            let attrs = chain_attrs(record, &[entity]);
            let Some(action_id) = attrs.first().and_then(|v| v.reference()) else {
                continue;
            };
            if !action_ids.contains(&action_id) {
                continue;
            }
            claims.insert(assign_id);
            let entry = targets_by_action.entry(action_id).or_insert((None, None));
            for item in refs_in(attrs.get(1).copied()) {
                let (part, feature) = resolve_target_label(exchange, item, id_attrs);
                if entry.0.is_none() {
                    entry.0 = part;
                }
                if let Some(feat) = feature {
                    target_features.push(feat.clone());
                    if entry.1.is_none() {
                        entry.1 = Some(feat);
                    }
                }
            }
        }
    }

    // Collect organization and person-and-organization assignments on actions.
    let mut responsibilities_by_action: BTreeMap<u64, Vec<StepOperationResponsibility>> =
        BTreeMap::new();
    for (assign_id, record) in
        exchange.entities_any(&["ORGANIZATION_ASSIGNMENT", "APPLIED_ORGANIZATION_ASSIGNMENT"])
    {
        let attrs = chain_attrs(
            record,
            &["ORGANIZATION_ASSIGNMENT", "APPLIED_ORGANIZATION_ASSIGNMENT"],
        );
        let (Some(org_id), Some(role_id)) = (
            attrs.first().and_then(|v| v.reference()),
            attrs.get(1).and_then(|v| v.reference()),
        ) else {
            continue;
        };
        let items: Vec<u64> = refs_in(attrs.get(2).copied())
            .into_iter()
            .filter(|id| action_ids.contains(id))
            .collect();
        if items.is_empty() {
            continue;
        }
        let Some(org_rec) = exchange.records().get(org_id) else {
            continue;
        };
        let org_params = org_rec.parameters();
        let role = exchange
            .records()
            .get(role_id)
            .and_then(|r| non_empty_str(exchange, r.parameters().first()))
            .unwrap_or_else(|| "unspecified".to_owned());
        let resp = StepOperationResponsibility {
            role,
            organization_id: non_empty_str(exchange, org_params.first()),
            organization_name: non_empty_str(exchange, org_params.get(1)),
            person_id: None,
            person_last_name: None,
            person_first_name: None,
            is_person_and_organization: false,
        };
        claims.insert(assign_id);
        claims.insert(org_id);
        claims.insert(role_id);
        for action_id in items {
            responsibilities_by_action
                .entry(action_id)
                .or_default()
                .push(resp.clone());
        }
    }
    for (assign_id, record) in exchange.entities_any(&[
        "PERSON_AND_ORGANIZATION_ASSIGNMENT",
        "APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT",
    ]) {
        let attrs = chain_attrs(
            record,
            &[
                "PERSON_AND_ORGANIZATION_ASSIGNMENT",
                "APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT",
            ],
        );
        let (Some(po_id), Some(role_id)) = (
            attrs.first().and_then(|v| v.reference()),
            attrs.get(1).and_then(|v| v.reference()),
        ) else {
            continue;
        };
        let items: Vec<u64> = refs_in(attrs.get(2).copied())
            .into_iter()
            .filter(|id| action_ids.contains(id))
            .collect();
        if items.is_empty() {
            continue;
        }
        let Some(po_rec) = exchange.records().get(po_id) else {
            continue;
        };
        let (Some(person_id), Some(org_id)) = (
            po_rec.parameters().first().and_then(ValueExt::reference),
            po_rec.parameters().get(1).and_then(ValueExt::reference),
        ) else {
            continue;
        };
        let person_rec = exchange.records().get(person_id);
        let org_rec = exchange.records().get(org_id);
        let role = exchange
            .records()
            .get(role_id)
            .and_then(|r| non_empty_str(exchange, r.parameters().first()))
            .unwrap_or_else(|| "unspecified".to_owned());
        let resp = StepOperationResponsibility {
            role,
            organization_id: org_rec.and_then(|r| non_empty_str(exchange, r.parameters().first())),
            organization_name: org_rec.and_then(|r| non_empty_str(exchange, r.parameters().get(1))),
            person_id: person_rec.and_then(|r| non_empty_str(exchange, r.parameters().first())),
            person_last_name: person_rec
                .and_then(|r| non_empty_str(exchange, r.parameters().get(1))),
            person_first_name: person_rec
                .and_then(|r| non_empty_str(exchange, r.parameters().get(2))),
            is_person_and_organization: true,
        };
        claims.insert(assign_id);
        claims.insert(po_id);
        claims.insert(person_id);
        claims.insert(org_id);
        claims.insert(role_id);
        for action_id in items {
            responsibilities_by_action
                .entry(action_id)
                .or_default()
                .push(resp.clone());
        }
    }

    // Collect inspection observations from `ACTION_PROPERTY` + `ACTION_PROPERTY_REPRESENTATION`.
    let mut prop_to_action: BTreeMap<u64, (u64, String, Option<String>)> = BTreeMap::new();
    for (prop_id, record) in exchange.entities("ACTION_PROPERTY") {
        let params = record.parameters();
        let Some(action_id) = params.get(2).and_then(ValueExt::reference) else {
            continue;
        };
        if !action_ids.contains(&action_id) {
            continue;
        }
        let char_name = non_empty_str(exchange, params.first())
            .unwrap_or_else(|| format!("characteristic-{prop_id}"));
        let desc = non_empty_str(exchange, params.get(1));
        prop_to_action.insert(prop_id, (action_id, char_name, desc));
        claims.insert(prop_id);
    }

    let mut observations_by_action: BTreeMap<u64, Vec<StepInspectionObservation>> = BTreeMap::new();
    for (apr_id, record) in exchange.entities("ACTION_PROPERTY_REPRESENTATION") {
        let params = record.parameters();
        let (Some(prop_id), Some(rep_id)) = (
            params.get(2).and_then(ValueExt::reference),
            params.get(3).and_then(ValueExt::reference),
        ) else {
            continue;
        };
        let Some((action_id, char_name, prop_desc)) = prop_to_action.get(&prop_id) else {
            continue;
        };
        let Some(rep_rec) = exchange.records().get(rep_id) else {
            continue;
        };
        claims.insert(apr_id);
        claims.insert(rep_id);
        let rep_attrs = chain_attrs(rep_rec, &["REPRESENTATION"]);
        let items = refs_in(rep_attrs.get(1).copied());
        let op_key = op_key_by_step[action_id].clone();
        for (idx, item_id) in items.into_iter().enumerate() {
            let Some(item_rec) = exchange.records().get(item_id) else {
                continue;
            };
            claims.insert(item_id);
            let (value_mm, raw_value, unit) =
                extract_observation_value(exchange, item_rec, length_factor_to_mm);
            let obs_local = id_attrs.get(&item_id).cloned().unwrap_or_else(|| {
                if idx == 0 {
                    format!("{char_name}-obs")
                } else {
                    format!("{char_name}-obs-{idx}")
                }
            });
            let id = observation_identity(&part_scope, &op_key, &obs_local);
            observations_by_action
                .entry(*action_id)
                .or_default()
                .push(StepInspectionObservation {
                    id,
                    observation_key: obs_local,
                    characteristic: char_name.clone(),
                    value_mm,
                    raw_value,
                    unit,
                    description: prop_desc.clone(),
                    source_entity: Some(format!("#{item_id}")),
                });
        }
    }

    // Build operations.
    let mut operations = Vec::new();
    for &(action_id, record) in action_records {
        claims.insert(action_id);
        let kind = action_kind(record);
        let attrs = chain_attrs(record, &["ACTION", "EXECUTED_ACTION", "DIRECTED_ACTION"]);
        let label = non_empty_str(exchange, attrs.first().copied())
            .unwrap_or_else(|| format!("op-{action_id}"));
        let description = non_empty_str(exchange, attrs.get(1).copied());
        let method_key = attrs
            .get(2)
            .and_then(|v| v.reference())
            .and_then(|mid| method_key_by_step.get(&mid).cloned());
        let directive = if kind == StepActionKind::DirectedAction {
            attrs.get(3).and_then(|v| v.reference()).and_then(|did| {
                let drec = exchange.records().get(did)?;
                non_empty_str(exchange, drec.parameters().first())
            })
        } else {
            None
        };
        let local_id = id_attrs
            .get(&action_id)
            .cloned()
            .unwrap_or_else(|| label.clone());
        let op_key = op_key_by_step[&action_id].clone();
        let (target_part, target_feature) = targets_by_action
            .get(&action_id)
            .cloned()
            .unwrap_or((None, None));
        let op = StepManufacturingOperation {
            id: operation_identity(&part_scope, &op_key),
            key: op_key,
            local_id,
            label,
            action_kind: kind,
            directive,
            description,
            method_key,
            document_overrides: None,
            direct_document_keys: direct_docs_by_action.remove(&action_id).unwrap_or_default(),
            target_part,
            target_feature,
            responsibilities: responsibilities_by_action
                .remove(&action_id)
                .unwrap_or_default(),
            observations: observations_by_action
                .remove(&action_id)
                .unwrap_or_default(),
            task_invocation_key: None,
            source_entity: Some(format!("#{action_id}")),
        };
        operations.push(op);
    }

    // Reconstruct omitted methods/actions whose referenced document was missing
    // so affected steps stay visible with unresolved-document diagnostics.
    for (&method_id, (m_name, missing_docs)) in &omitted.unresolved_methods {
        if methods_by_step.contains_key(&method_id) {
            continue;
        }
        let mut document_keys = Vec::new();
        for &doc_id in missing_docs {
            let doc = docs_by_step
                .entry(doc_id)
                .or_insert_with(|| build_doc_entry(exchange, doc_id, doc_versions, claims));
            doc_key_by_step
                .entry(doc_id)
                .or_insert_with(|| doc.key.clone());
            document_keys.push(doc.key.clone());
        }
        let unique_key = if methods_by_step.values().any(|m| m.key == *m_name) {
            format!("{m_name}-{method_id}")
        } else {
            m_name.clone()
        };
        method_key_by_step.insert(method_id, unique_key.clone());
        methods_by_step.insert(
            method_id,
            StepActionMethod {
                key: unique_key,
                name: m_name.clone(),
                description: None,
                consequence: String::new(),
                purpose: String::new(),
                document_keys,
                constrained: false,
                role: None,
                source_entity: Some(format!("#{method_id}")),
            },
        );
    }
    for &(action_id, kind, ref label, method_id) in &omitted.omitted_actions {
        if op_key_by_step.contains_key(&action_id) {
            continue;
        }
        let local_id = id_attrs
            .get(&action_id)
            .cloned()
            .unwrap_or_else(|| label.clone());
        let mut op_key = local_id.clone();
        if !used_keys.insert(op_key.clone()) {
            op_key = format!("{local_id}-{action_id}");
            used_keys.insert(op_key.clone());
        }
        let method_key = method_key_by_step.get(&method_id).cloned();
        op_key_by_step.insert(action_id, op_key.clone());
        operations.push(StepManufacturingOperation {
            id: operation_identity(&part_scope, &op_key),
            key: op_key,
            local_id,
            label: label.clone(),
            action_kind: kind,
            directive: None,
            description: Some(
                "recovered from omitted Part 21 record with unresolved document reference"
                    .to_owned(),
            ),
            method_key,
            document_overrides: None,
            direct_document_keys: Vec::new(),
            target_part: None,
            target_feature: None,
            responsibilities: Vec::new(),
            observations: Vec::new(),
            task_invocation_key: None,
            source_entity: Some(format!("#{action_id}")),
        });
    }
    for (doc_id, targets) in &omitted.omitted_doc_refs {
        let doc = docs_by_step
            .entry(*doc_id)
            .or_insert_with(|| build_doc_entry(exchange, *doc_id, doc_versions, claims));
        let doc_key = doc.key.clone();
        for target_id in targets {
            if let Some(op_key) = op_key_by_step.get(target_id) {
                if let Some(op) = operations.iter_mut().find(|o| o.key == *op_key) {
                    op.direct_document_keys.push(doc_key.clone());
                }
            }
        }
    }

    // Build `ACTION_RELATIONSHIP` edges.
    let mut relationships = Vec::new();
    for (rel_id, record) in exchange.entities("ACTION_RELATIONSHIP") {
        let attrs = chain_attrs(record, &["ACTION_RELATIONSHIP"]);
        let (Some(from_step), Some(to_step)) = (
            attrs.get(2).and_then(|v| v.reference()),
            attrs.get(3).and_then(|v| v.reference()),
        ) else {
            continue;
        };
        let (Some(from_key), Some(to_key)) = (
            op_key_by_step.get(&from_step).cloned(),
            op_key_by_step.get(&to_step).cloned(),
        ) else {
            continue;
        };
        claims.insert(rel_id);
        let name = non_empty_str(exchange, attrs.first().copied()).unwrap_or_default();
        let description = non_empty_str(exchange, attrs.get(1).copied());
        let assoc_role = role_assocs.get(&rel_id).map(|(r, support)| {
            for &sid in support {
                claims.insert(sid);
            }
            r.clone()
        });
        let role =
            ActionRelationshipRole::classify(&name, description.as_deref(), assoc_role.as_deref());
        let role_label = assoc_role
            .clone()
            .unwrap_or_else(|| role.label().to_owned());
        let is_precedence = role.is_precedence();
        let key = format!("{from_key}->{to_key}:{role_label}");
        relationships.push(StepActionRelationship {
            key,
            name,
            description,
            role,
            role_label,
            from_key,
            to_key,
            is_precedence,
            source_entity: Some(format!("#{rel_id}")),
        });
    }

    let mut history = StepManufacturingOperationHistory {
        id: history_identity(&part_scope),
        part_scope,
        part_entity,
        target_features,
        documents: docs_by_step.into_values().collect(),
        methods: methods_by_step.into_values().collect(),
        operations,
        relationships,
        diagnostics: Vec::new(),
    };
    history.canonicalize();

    for diag in &history.diagnostics {
        match diag.code.as_str() {
            "operation.document_unresolved" => {
                losses.push(StepLossCode::OperationDocumentUnresolved.note(diag.message.clone()));
            }
            "precedence.cycle" => {
                losses.push(StepLossCode::OperationPrecedenceCycle.note(diag.message.clone()));
            }
            _ => {}
        }
    }

    history
}

fn extract_observation_value(
    exchange: &Exchange,
    record: &RawRecord,
    default_length_factor_to_mm: f64,
) -> (Option<f64>, Option<String>, Option<String>) {
    if let Some(mwu) = record.partial("MEASURE_WITH_UNIT") {
        let num = mwu.parameters.first().and_then(|v| match v {
            Value::Typed(_, inner) => inner.number(),
            other => other.number(),
        });
        let unit = mwu
            .parameters
            .get(1)
            .and_then(ValueExt::reference)
            .and_then(|uid| exchange.records().get(uid))
            .map(unit_label_and_factor);
        if let Some(val) = num {
            let (label, factor) = unit.unwrap_or(("mm".to_owned(), default_length_factor_to_mm));
            return (Some(val * factor), None, Some(label));
        }
    }
    if let Some(mri) = record.partial("MEASURE_REPRESENTATION_ITEM") {
        if mri.parameters.len() >= 3 {
            let num = mri.parameters.get(1).and_then(|v| match v {
                Value::Typed(_, inner) => inner.number(),
                other => other.number(),
            });
            let unit = mri
                .parameters
                .get(2)
                .and_then(ValueExt::reference)
                .and_then(|uid| exchange.records().get(uid))
                .map(unit_label_and_factor);
            if let Some(val) = num {
                let (label, factor) =
                    unit.unwrap_or(("mm".to_owned(), default_length_factor_to_mm));
                return (Some(val * factor), None, Some(label));
            }
        }
    }
    if let Some(vri) = record.partial("VALUE_REPRESENTATION_ITEM") {
        if let Some(v) = vri.parameters.get(1) {
            if let Some(num) = match v {
                Value::Typed(_, inner) => inner.number(),
                other => other.number(),
            } {
                return (
                    Some(num * default_length_factor_to_mm),
                    None,
                    Some("mm".to_owned()),
                );
            }
            if let Some(text) = decode_str(exchange, v) {
                return (None, Some(text), None);
            }
        }
    }
    let raw = record
        .parameters()
        .get(1)
        .and_then(|v| decode_str(exchange, v));
    (None, raw, None)
}

fn unit_label_and_factor(record: &RawRecord) -> (String, f64) {
    if let Some(si) = record.partial("SI_UNIT") {
        let prefix = si.parameters.first().and_then(ValueExt::enumeration);
        let unit = si.parameters.get(1).and_then(ValueExt::enumeration);
        if unit == Some("METRE") {
            use cadmpeg_ir::design::units::UnitSymbol::{Cm, Mm, Um, M};
            return match prefix {
                Some("MILLI") => ("mm".to_owned(), Mm.canonical().0),
                Some("MICRO") => ("um".to_owned(), Um.canonical().0),
                Some("CENTI") => ("cm".to_owned(), Cm.canonical().0),
                None => ("m".to_owned(), M.canonical().0),
                Some(other) => (format!("{other}_{}", "METRE"), 1.0),
            };
        }
    }
    ("mm".to_owned(), 1.0)
}

fn decode_task_method_graph(
    exchange: &Exchange,
    task_method_records: &[(u64, &RawRecord)],
    task_version_records: &[(u64, &RawRecord)],
    task_element_records: &[(u64, &RawRecord)],
    id_attrs: &BTreeMap<u64, String>,
    claims: &mut Claims,
    losses: &mut Vec<LossNote>,
) -> StepTaskMethodGraph {
    let is_e4 = declared_is_ap242_e4(exchange);
    let source_edition = declared_schema_label(exchange);
    let representation = if is_e4 {
        MethodGraphRepresentation::UsableGraph
    } else {
        losses.push(StepLossCode::TaskMethodSchemaMismatch.note(format!(
            "task-method graph entities appear in a file declaring '{}', which lacks AP242 Edition 4 task-method graph definitions; retained as opaque method graph",
            source_edition.as_deref().unwrap_or("unspecified")
        )));
        MethodGraphRepresentation::RetainedOpaque
    };

    let mut method_key_by_step: BTreeMap<u64, String> = BTreeMap::new();
    let mut task_methods = Vec::new();
    for &(id, record) in task_method_records {
        claims.insert(id);
        let attrs = chain_attrs(record, &["ACTION_METHOD", "TASK_METHOD"]);
        let name = non_empty_str(exchange, attrs.first().copied())
            .unwrap_or_else(|| format!("task-method-{id}"));
        let key = id_attrs.get(&id).cloned().unwrap_or_else(|| name.clone());
        method_key_by_step.insert(id, key.clone());
        task_methods.push(StepTaskMethod {
            key,
            name,
            description: non_empty_str(exchange, attrs.get(1).copied()),
            consequence: non_empty_str(exchange, attrs.get(2).copied()).unwrap_or_default(),
            purpose: non_empty_str(exchange, attrs.get(3).copied()).unwrap_or_default(),
            source_entity: Some(format!("#{id}")),
        });
    }

    let graph_key = task_methods
        .first()
        .map_or_else(|| "task-graph".to_owned(), |m| m.key.clone());

    let mut version_key_by_step: BTreeMap<u64, String> = BTreeMap::new();
    let mut task_method_versions = Vec::new();
    for &(id, record) in task_version_records {
        claims.insert(id);
        let attrs = chain_attrs(record, &["ACTION_METHOD", "TASK_METHOD_VERSION"]);
        let name = non_empty_str(exchange, attrs.first().copied())
            .unwrap_or_else(|| format!("task-method-version-{id}"));
        let version_id = id_attrs.get(&id).cloned().unwrap_or_else(|| name.clone());
        let key = version_id.clone();
        version_key_by_step.insert(id, key.clone());
        task_method_versions.push(StepTaskMethodVersion {
            key,
            method_key: None,
            version_id,
            name,
            description: non_empty_str(exchange, attrs.get(1).copied()),
            consequence: non_empty_str(exchange, attrs.get(2).copied()).unwrap_or_default(),
            purpose: non_empty_str(exchange, attrs.get(3).copied()).unwrap_or_default(),
            source_entity: Some(format!("#{id}")),
        });
    }

    let mut element_key_by_step: BTreeMap<u64, String> = BTreeMap::new();
    let mut elements = Vec::new();
    for &(id, record) in task_element_records {
        let Some(kind) = task_element_kind(record) else {
            continue;
        };
        claims.insert(id);
        let attrs = chain_attrs(
            record,
            &[
                "ACTION_METHOD",
                "ACTION_METHOD_TO_SELECT_FROM",
                kind.entity_name(),
            ],
        );
        let name = non_empty_str(exchange, attrs.first().copied())
            .unwrap_or_else(|| format!("task-element-{id}"));
        let description = non_empty_str(exchange, attrs.get(1).copied());
        let consequence = non_empty_str(exchange, attrs.get(2).copied()).unwrap_or_default();
        let purpose = non_empty_str(exchange, attrs.get(3).copied()).unwrap_or_default();
        let key = id_attrs.get(&id).cloned().unwrap_or_else(|| name.clone());
        let condition =
            if kind == TaskElementKind::DecisionPoint || kind == TaskElementKind::LoopingElement {
                description.clone().filter(|s| !s.is_empty())
            } else {
                None
            };
        element_key_by_step.insert(id, key.clone());
        elements.push(StepTaskElement {
            id: task_element_identity(&graph_key, &key),
            key,
            name,
            description,
            consequence,
            purpose,
            kind,
            invoked_version_key: None,
            condition,
            source_entity: Some(format!("#{id}")),
        });
    }

    let all_key_of = |step: u64| -> Option<String> {
        element_key_by_step
            .get(&step)
            .or_else(|| version_key_by_step.get(&step))
            .or_else(|| method_key_by_step.get(&step))
            .cloned()
    };

    let mut relationships = Vec::new();
    let mut version_owner: BTreeMap<String, String> = BTreeMap::new();
    let mut invoked_version_by_el: BTreeMap<String, String> = BTreeMap::new();

    for (rel_id, record) in exchange.entities_any(TASK_REL_TYPES) {
        let attrs = chain_attrs(record, TASK_REL_TYPES);
        let (Some(from_step), Some(to_step)) = (
            attrs.get(2).and_then(|v| v.reference()),
            attrs.get(3).and_then(|v| v.reference()),
        ) else {
            continue;
        };
        let (Some(from_key), Some(to_key)) = (all_key_of(from_step), all_key_of(to_step)) else {
            continue;
        };
        claims.insert(rel_id);
        let name = non_empty_str(exchange, attrs.first().copied()).unwrap_or_default();
        let description = non_empty_str(exchange, attrs.get(1).copied());
        let role = TaskRelationRole::classify(&name, description.as_deref());
        let order_index = description
            .as_deref()
            .and_then(|d| {
                d.split(|c: char| !c.is_ascii_digit() && c != '-')
                    .find(|tok| !tok.is_empty())
                    .and_then(|tok| tok.parse::<i64>().ok())
            })
            .filter(|_| role == TaskRelationRole::Sequence);
        let condition = if role == TaskRelationRole::DecisionAlternative {
            description.clone()
        } else {
            None
        };

        if method_key_by_step.contains_key(&from_step) && version_key_by_step.contains_key(&to_step)
        {
            version_owner
                .entry(to_key.clone())
                .or_insert_with(|| from_key.clone());
        }
        if element_key_by_step.contains_key(&from_step)
            && version_key_by_step.contains_key(&to_step)
            && role == TaskRelationRole::Invocation
        {
            invoked_version_by_el
                .entry(from_key.clone())
                .or_insert_with(|| to_key.clone());
        }

        let role_label = role.label().to_owned();
        relationships.push(StepTaskElementRelationship {
            key: format!("{from_key}->{role_label}->{to_key}"),
            name,
            description,
            role,
            role_label,
            from_key,
            to_key,
            condition,
            order_index,
            source_entity: Some(format!("#{rel_id}")),
        });
    }

    for ver in &mut task_method_versions {
        if let Some(owner) = version_owner.get(&ver.key) {
            ver.method_key = Some(owner.clone());
        }
    }
    for el in &mut elements {
        if el.kind == TaskElementKind::TaskInvocation {
            if let Some(ver_key) = invoked_version_by_el.get(&el.key) {
                el.invoked_version_key = Some(ver_key.clone());
            }
        }
    }

    let mut graph = StepTaskMethodGraph {
        id: task_graph_identity(&graph_key),
        representation,
        source_edition,
        task_methods,
        task_method_versions,
        elements,
        relationships,
        diagnostics: Vec::new(),
    };
    graph.canonicalize();

    for diag in &graph.diagnostics {
        losses.push(StepLossCode::TaskMethodLinkIncomplete.note(diag.message.clone()));
    }

    graph
}

/// Stores decoded manufacturing operation histories and task-method graphs in
/// their separate `step` native arenas.
pub(super) fn store_native(
    ir: &mut CadIr,
    token: NativeToken,
    histories: &[StepManufacturingOperationHistory],
    task_graphs: &[StepTaskMethodGraph],
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if !ctx.wants_native(crate::dialect::registry_ids::FORMAT) {
        return Ok(());
    }
    if !histories.is_empty() {
        ir.native.own_mut(token).set_arena(
            ctx,
            crate::native::MANUFACTURING_OPERATIONS_ARENA,
            histories,
        )?;
    }
    if !task_graphs.is_empty() {
        ir.native.own_mut(token).set_arena(
            ctx,
            crate::native::TASK_METHOD_GRAPHS_ARENA,
            task_graphs,
        )?;
    }
    Ok(())
}

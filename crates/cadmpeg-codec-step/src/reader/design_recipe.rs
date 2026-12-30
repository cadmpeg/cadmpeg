// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 reader for authored AP242 design recipes, explicit
//! constraints, ordered procedural sequences, evaluated-shape pairings, and
//! PMI target attachments (`#5801`).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::design_recipe::{
    parse_safe_expression, recipe_identity, StepDesignRecipeRecord, StepEvaluatedShapeBinding,
    StepEvaluatedShapeRole, StepEvaluatedShapeStatus, StepExplicitConstraint, StepExpressionKind,
    StepOpaqueRecipeRecord, StepOperationParamRef, StepOperationStatus, StepParameterRole,
    StepPmiAttachmentStatus, StepProceduralOperation, StepProceduralSequence, StepRecipeExpression,
    StepRecipeOrigin, StepRecipeParameter, StepRecipePmiAttachment,
};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::{RecordExt, ValueExt};

const PROCEDURAL_REP_TYPES: &[&str] = &[
    "PROCEDURAL_SHAPE_REPRESENTATION",
    "PROCEDURAL_REPRESENTATION",
    "VARIATIONAL_REPRESENTATION",
];

const SEQUENCE_TYPES: &[&str] = &[
    "PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE",
    "PROCEDURAL_REPRESENTATION_SEQUENCE",
];

const CONSTRAINT_TYPES: &[&str] = &[
    "EXPLICIT_CONSTRAINT",
    "EXPLICIT_GEOMETRIC_CONSTRAINT",
    "FIXED_ELEMENT_CONSTRAINT",
    "PARALLEL_ELEMENT_CONSTRAINT",
    "PERPENDICULAR_ELEMENT_CONSTRAINT",
    "RIGHT_ANGLE_CONSTRAINT",
];

const PAIRING_TYPES: &[&str] = &[
    "VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP",
    "EXPLICIT_PROCEDURAL_SHAPE_REPRESENTATION_RELATIONSHIP",
    "PROCEDURAL_REPRESENTATION_RELATIONSHIP",
];

const EXPR_TYPES: &[&str] = &[
    "BINARY_GENERIC_EXPRESSION",
    "SQL_EXPRESSION",
    "NUMERIC_EXPRESSION",
    "MATHS_FUNCTION",
];

const TOLERANCE_TYPES: &[&str] = &[
    "GEOMETRIC_TOLERANCE",
    "FLATNESS_TOLERANCE",
    "CYLINDRICITY_TOLERANCE",
    "POSITION_TOLERANCE",
    "CONCENTRICITY_TOLERANCE",
    "COAXIALITY_TOLERANCE",
    "ROUNDNESS_TOLERANCE",
    "STRAIGHTNESS_TOLERANCE",
    "PARALLELISM_TOLERANCE",
    "PERPENDICULARITY_TOLERANCE",
    "DIMENSIONAL_SIZE",
];

const EVALUATED_REP_TYPES: &[&str] = &[
    "ADVANCED_BREP_SHAPE_REPRESENTATION",
    "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
    "FACETED_BREP_SHAPE_REPRESENTATION",
    "TESSELLATED_SHAPE_REPRESENTATION",
    "SHAPE_REPRESENTATION",
];

pub(super) struct DesignRecipeDecodeOutput {
    pub(super) recipes: Vec<StepDesignRecipeRecord>,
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

fn refs_in(value: Option<&Value>) -> Vec<u64> {
    value
        .and_then(ValueExt::list)
        .map(|items| items.iter().filter_map(ValueExt::reference).collect())
        .unwrap_or_default()
}

fn declared_supports_design_recipes(exchange: &Exchange) -> bool {
    let Some(first) = exchange.schema_identifiers().next() else {
        return false;
    };
    first
        .to_ascii_uppercase()
        .contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF")
}

pub(crate) fn escape_field(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\|"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

fn unescape_field(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('|') => out.push('|'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Splits `key=val|key2=val2|last=<raw>` where `last_key` (if given) captures
/// the entire remainder verbatim so expressions and raw text may contain `|`.
fn parse_kv_fields(desc: &str, last_key: Option<&str>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut rest = desc;
    while !rest.is_empty() {
        if let Some(last) = last_key {
            let prefix = format!("{last}=");
            if let Some(tail) = rest.strip_prefix(&prefix) {
                map.insert(last.to_owned(), unescape_field(tail));
                break;
            }
        }
        // Find next unescaped '|'.
        let bytes = rest.as_bytes();
        let mut split_at = None;
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'|' {
                split_at = Some(i);
                break;
            }
            i += 1;
        }
        let (segment, next_rest) = match split_at {
            Some(pos) => (&rest[..pos], &rest[pos + 1..]),
            None => (rest, ""),
        };
        if let Some((k, v)) = segment.split_once('=') {
            map.insert(k.to_owned(), unescape_field(v));
        }
        rest = next_rest;
    }
    map
}

fn split_non_empty(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

fn entity_label_or_name(exchange: &Exchange, id: u64) -> String {
    let Some(record) = exchange.records().get(id) else {
        return format!("missing#{id}");
    };
    if let Some(partial) = record.partial("REPRESENTATION_ITEM") {
        if let Some(name) = non_empty_str(exchange, partial.parameters.first()) {
            return name;
        }
    }
    if let Some(name) = non_empty_str(exchange, record.parameters().first()) {
        return name;
    }
    let kind = record.simple_name().unwrap_or("COMPLEX_ENTITY");
    format!("{kind}#{id}")
}

fn resolve_rep_part_scope(exchange: &Exchange, rep_id: u64) -> Option<String> {
    for (_sdr_id, sdr) in exchange.entities("SHAPE_DEFINITION_REPRESENTATION") {
        let params = sdr.parameters();
        let Some(used_rep) = params.get(1).and_then(ValueExt::reference) else {
            continue;
        };
        if used_rep != rep_id {
            continue;
        }
        let Some(pds_id) = params.first().and_then(ValueExt::reference) else {
            continue;
        };
        let Some(pds) = exchange.records().get(pds_id) else {
            continue;
        };
        let pd_id = pds
            .partial("PROPERTY_DEFINITION")
            .and_then(|p| p.parameters.get(2))
            .or_else(|| pds.parameters().get(2))
            .and_then(ValueExt::reference)?;
        let pd = exchange.records().get(pd_id)?;
        let pd_name = non_empty_str(exchange, pd.parameters().first());
        let pdf_id = pd
            .partial("PRODUCT_DEFINITION")
            .and_then(|p| p.parameters.get(2))
            .or_else(|| pd.parameters().get(2))
            .and_then(ValueExt::reference);
        if let Some(pdf_id) = pdf_id {
            if let Some(pdf) = exchange.records().get(pdf_id) {
                if let Some(prod_id) = pdf
                    .partial("PRODUCT_DEFINITION_FORMATION")
                    .and_then(|p| p.parameters.get(2))
                    .or_else(|| pdf.parameters().get(2))
                    .and_then(ValueExt::reference)
                {
                    if let Some(prod) = exchange.records().get(prod_id) {
                        if let Some(prod_name) = non_empty_str(exchange, prod.parameters().first())
                            .or_else(|| non_empty_str(exchange, prod.parameters().get(1)))
                        {
                            return Some(prod_name);
                        }
                    }
                }
            }
        }
        if let Some(name) = pd_name {
            return Some(name);
        }
    }
    None
}

fn extract_unit_label(exchange: &Exchange, unit_id: u64) -> String {
    let Some(record) = exchange.records().get(unit_id) else {
        return "unitless".to_owned();
    };
    if let Some(cb) = record.partial("CONVERSION_BASED_UNIT") {
        if let Some(name) = non_empty_str(exchange, cb.parameters.first()) {
            let lower = name.to_ascii_lowercase();
            if lower.contains("inch") || lower == "in" {
                return "in".to_owned();
            }
            if lower.contains("foot") || lower.contains("feet") || lower == "ft" {
                return "ft".to_owned();
            }
            if lower.contains("degree") || lower == "deg" {
                return "deg".to_owned();
            }
            return lower;
        }
    }
    if let Some(si) = record.partial("SI_UNIT") {
        let prefix = si.parameters.first().and_then(ValueExt::enumeration);
        let unit = si.parameters.get(1).and_then(ValueExt::enumeration);
        if let Some(u) = unit {
            if u.eq_ignore_ascii_case("METRE") {
                return match prefix.map(str::to_ascii_uppercase).as_deref() {
                    Some("MILLI") => "mm".to_owned(),
                    Some("CENTI") => "cm".to_owned(),
                    _ => "m".to_owned(),
                };
            }
            if u.eq_ignore_ascii_case("RADIAN") {
                return "rad".to_owned();
            }
        }
    }
    "mm".to_owned()
}

fn extract_measure_item(
    exchange: &Exchange,
    record: &RawRecord,
    default_length_unit: &str,
) -> Option<(String, f64, String)> {
    let has_measure = record.partial("MEASURE_REPRESENTATION_ITEM").is_some()
        || record.partial("LENGTH_MEASURE_WITH_UNIT").is_some()
        || record.partial("PLANE_ANGLE_MEASURE_WITH_UNIT").is_some()
        || record.partial("MEASURE_WITH_UNIT").is_some();
    if !has_measure {
        return None;
    }
    let name = record
        .partial("REPRESENTATION_ITEM")
        .and_then(|p| non_empty_str(exchange, p.parameters.first()))
        .or_else(|| non_empty_str(exchange, record.parameters().first()))
        .unwrap_or_default();
    let mwu = record
        .partial("MEASURE_WITH_UNIT")
        .or_else(|| record.partial("LENGTH_MEASURE_WITH_UNIT"))
        .or_else(|| record.partial("PLANE_ANGLE_MEASURE_WITH_UNIT"));
    let (value_param, unit_param) = if let Some(p) = mwu {
        (p.parameters.first(), p.parameters.get(1))
    } else {
        (record.parameters().get(1), record.parameters().get(2))
    };
    let val = value_param.and_then(extract_numeric_value)?;
    let unit = unit_param.and_then(ValueExt::reference).map_or_else(
        || default_length_unit.to_owned(),
        |uid| extract_unit_label(exchange, uid),
    );
    Some((name, val, unit))
}

fn extract_numeric_value(val: &Value) -> Option<f64> {
    val.typed_number().filter(|v| v.is_finite())
}

fn extract_sequence_attrs(
    exchange: &Exchange,
    record: &RawRecord,
) -> (String, Vec<u64>, Vec<u64>, Option<String>) {
    if record.simple_name().is_some() {
        let params = record.parameters();
        let name = non_empty_str(exchange, params.first()).unwrap_or_default();
        let elements = refs_in(params.get(1));
        let suppressed = refs_in(params.get(2));
        let rationale = non_empty_str(exchange, params.get(3));
        return (name, elements, suppressed, rationale);
    }
    let name = record
        .partial("REPRESENTATION_ITEM")
        .and_then(|p| non_empty_str(exchange, p.parameters.first()))
        .unwrap_or_default();
    let proc_seq = record
        .partial("PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE")
        .or_else(|| record.partial("PROCEDURAL_REPRESENTATION_SEQUENCE"));
    let (elements, suppressed, rationale) = match proc_seq {
        Some(p) => (
            refs_in(p.parameters.first()),
            refs_in(p.parameters.get(1)),
            non_empty_str(exchange, p.parameters.get(2)),
        ),
        None => (Vec::new(), Vec::new(), None),
    };
    (name, elements, suppressed, rationale)
}

fn extract_constraint_attrs(
    exchange: &Exchange,
    record: &RawRecord,
) -> (String, Option<String>, Vec<u64>, Vec<u64>, String) {
    let ctype = if record.partial("RIGHT_ANGLE_CONSTRAINT").is_some() {
        "RIGHT_ANGLE_CONSTRAINT"
    } else if record.partial("PERPENDICULAR_ELEMENT_CONSTRAINT").is_some() {
        "PERPENDICULAR_ELEMENT_CONSTRAINT"
    } else if record.partial("PARALLEL_ELEMENT_CONSTRAINT").is_some() {
        "PARALLEL_ELEMENT_CONSTRAINT"
    } else if record.partial("FIXED_ELEMENT_CONSTRAINT").is_some() {
        "FIXED_ELEMENT_CONSTRAINT"
    } else {
        "EXPLICIT_CONSTRAINT"
    };
    if record.simple_name().is_some() {
        let params = record.parameters();
        let name = non_empty_str(exchange, params.first()).unwrap_or_default();
        let desc = non_empty_str(exchange, params.get(1));
        let constrained = refs_in(params.get(2));
        let reference = refs_in(params.get(3));
        return (name, desc, constrained, reference, ctype.to_owned());
    }
    let name = record
        .partial("REPRESENTATION_ITEM")
        .and_then(|p| non_empty_str(exchange, p.parameters.first()))
        .unwrap_or_default();
    let (desc, constrained, reference) = match record.partial("EXPLICIT_CONSTRAINT") {
        Some(p) => (
            non_empty_str(exchange, p.parameters.first()),
            refs_in(p.parameters.get(1)),
            refs_in(p.parameters.get(2)),
        ),
        None => (None, Vec::new(), Vec::new()),
    };
    (name, desc, constrained, reference, ctype.to_owned())
}

fn extract_pairing_attrs(
    exchange: &Exchange,
    record: &RawRecord,
) -> (
    String,
    Option<String>,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    String,
) {
    let entity = record
        .simple_name()
        .unwrap_or("VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP")
        .to_owned();
    if record.simple_name().is_some() {
        let params = record.parameters();
        let name = non_empty_str(exchange, params.first()).unwrap_or_default();
        let desc = non_empty_str(exchange, params.get(1));
        let rep_1 = params.get(2).and_then(ValueExt::reference);
        let rep_2 = params.get(3).and_then(ValueExt::reference);
        let current = params.get(4).and_then(ValueExt::reference);
        return (name, desc, rep_1, rep_2, current, entity);
    }
    let rr = record.partial("REPRESENTATION_RELATIONSHIP");
    let name = rr
        .and_then(|p| non_empty_str(exchange, p.parameters.first()))
        .unwrap_or_default();
    let desc = rr.and_then(|p| non_empty_str(exchange, p.parameters.get(1)));
    let rep_1 = rr
        .and_then(|p| p.parameters.get(2))
        .and_then(ValueExt::reference);
    let rep_2 = rr
        .and_then(|p| p.parameters.get(3))
        .and_then(ValueExt::reference);
    let current = record
        .partial("VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP")
        .and_then(|p| p.parameters.first())
        .and_then(ValueExt::reference);
    (name, desc, rep_1, rep_2, current, entity)
}

fn is_evaluated_shape_rep(exchange: &Exchange, rep_id: u64) -> Option<(String, String)> {
    let record = exchange.records().get(rep_id)?;
    let has_eval_type = EVALUATED_REP_TYPES
        .iter()
        .any(|ty| record.partial(ty).is_some());
    let is_proc = PROCEDURAL_REP_TYPES
        .iter()
        .any(|ty| record.partial(ty).is_some());
    if !has_eval_type || is_proc {
        return None;
    }
    let entity = EVALUATED_REP_TYPES
        .iter()
        .find(|ty| record.partial(ty).is_some())
        .copied()
        .unwrap_or("SHAPE_REPRESENTATION")
        .to_owned();
    let name = non_empty_str(exchange, record.parameters().first())
        .unwrap_or_else(|| format!("shape#{rep_id}"));
    Some((name, entity))
}

fn parse_step_hash_id(s: &str) -> Option<u64> {
    s.trim().strip_prefix('#')?.trim().parse::<u64>().ok()
}

fn parse_step_quoted(s: &str) -> Option<String> {
    let trimmed = s.trim();
    let inner = trimmed.strip_prefix('\'')?.strip_suffix('\'')?;
    Some(inner.replace("''", "'"))
}

fn split_top_level_params(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_quote = false;
    let mut start = 0usize;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_quote {
            if b == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                in_quote = false;
            }
        } else {
            match b {
                b'\'' => in_quote = true,
                b'(' => depth += 1,
                b')' => {
                    if let Some(next) = depth.checked_sub(1) {
                        depth = next;
                    }
                }
                b',' if depth == 0 => {
                    parts.push(s[start..i].trim());
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn parse_raw_ref_list(s: &str) -> Vec<u64> {
    let inner = s
        .trim()
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(s);
    inner.split(',').filter_map(parse_step_hash_id).collect()
}

struct RecoveredSequenceSpan {
    id: u64,
    name: String,
    element_ids: Vec<u64>,
    suppressed_ids: Vec<u64>,
    rationale: Option<String>,
}

fn recover_omitted_sequences(input: &[u8], exchange: &Exchange) -> Vec<RecoveredSequenceSpan> {
    let mut out = Vec::new();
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
        if !SEQUENCE_TYPES.contains(&entity.as_str()) {
            continue;
        }
        let params = split_top_level_params(&rhs[open + 1..close]);
        let name = params
            .first()
            .and_then(|p| parse_step_quoted(p))
            .unwrap_or_else(|| format!("seq-{id}"));
        let element_ids = params
            .get(1)
            .map(|p| parse_raw_ref_list(p))
            .unwrap_or_default();
        let suppressed_ids = params
            .get(2)
            .map(|p| parse_raw_ref_list(p))
            .unwrap_or_default();
        let rationale = params.get(3).and_then(|p| parse_step_quoted(p));
        out.push(RecoveredSequenceSpan {
            id,
            name,
            element_ids,
            suppressed_ids,
            rationale,
        });
    }
    out
}

const UNIT_FACTOR_TOL: f64 = 1.0e-6;

/// Decodes AP242 design recipes directly from a parsed Part 21 exchange
/// without requiring any source sidecar.
pub(super) fn decode(
    input: &[u8],
    exchange: &Exchange,
    length_factor_to_mm: f64,
) -> DesignRecipeDecodeOutput {
    let mut claims = Claims::default();
    let mut losses = Vec::new();
    let default_length_unit = if (length_factor_to_mm - 1000.0).abs() < UNIT_FACTOR_TOL {
        "m"
    } else if (length_factor_to_mm - 25.4).abs() < UNIT_FACTOR_TOL {
        "in"
    } else {
        "mm"
    };

    let mut proc_reps: Vec<(u64, &RawRecord)> =
        exchange.entities_any(PROCEDURAL_REP_TYPES).collect();
    proc_reps.sort_by_key(|(id, _)| *id);

    let recovered_seqs = recover_omitted_sequences(input, exchange);
    let has_seqs =
        exchange.entities_any(SEQUENCE_TYPES).next().is_some() || !recovered_seqs.is_empty();
    let has_constraints = exchange.entities_any(CONSTRAINT_TYPES).next().is_some();
    let has_pairings = exchange.entities_any(PAIRING_TYPES).next().is_some();

    if proc_reps.is_empty() && !has_seqs && !has_constraints && !has_pairings {
        return DesignRecipeDecodeOutput {
            recipes: Vec::new(),
            claims,
            losses,
        };
    }

    // Index pairings referencing each representation id.
    let mut pairings_by_rep: BTreeMap<u64, Vec<(u64, &RawRecord)>> = BTreeMap::new();
    for (rel_id, rel) in exchange.entities_any(PAIRING_TYPES) {
        let (_, _, rep_1, rep_2, _, _) = extract_pairing_attrs(exchange, rel);
        if let Some(r1) = rep_1 {
            pairings_by_rep.entry(r1).or_default().push((rel_id, rel));
        }
        if let Some(r2) = rep_2 {
            pairings_by_rep.entry(r2).or_default().push((rel_id, rel));
        }
    }
    // Also index plain REPRESENTATION_RELATIONSHIP linking a procedural rep to an evaluated rep.
    for (rel_id, rel) in exchange.entities("REPRESENTATION_RELATIONSHIP") {
        let (_, _, rep_1, rep_2, _, _) = extract_pairing_attrs(exchange, rel);
        if let (Some(r1), Some(r2)) = (rep_1, rep_2) {
            let r1_proc = proc_reps.iter().any(|(id, _)| *id == r1);
            let r2_proc = proc_reps.iter().any(|(id, _)| *id == r2);
            if r1_proc && is_evaluated_shape_rep(exchange, r2).is_some() {
                pairings_by_rep.entry(r1).or_default().push((rel_id, rel));
            } else if r2_proc && is_evaluated_shape_rep(exchange, r1).is_some() {
                pairings_by_rep.entry(r2).or_default().push((rel_id, rel));
            }
        }
    }

    let schema_supports = declared_supports_design_recipes(exchange);
    let mut recipes = Vec::new();
    let mut used_seqs: BTreeSet<u64> = BTreeSet::new();
    let mut used_constraints: BTreeSet<u64> = BTreeSet::new();

    let mut rctx = RecipeDecodeContext {
        exchange,
        default_length_unit,
        pairings_by_rep: &pairings_by_rep,
        recovered_seqs: &recovered_seqs,
        used_seqs: &mut used_seqs,
        used_constraints: &mut used_constraints,
        claims: &mut claims,
    };
    if proc_reps.is_empty() {
        // Standalone sequences/constraints/pairings without an explicit wrapper representation.
        let recipe = decode_one_recipe(&mut rctx, None, None);
        recipes.push(recipe);
    } else {
        for (rep_id, rep_rec) in &proc_reps {
            rctx.claims.insert(*rep_id);
            let recipe = decode_one_recipe(&mut rctx, Some(*rep_id), Some(*rep_rec));
            recipes.push(recipe);
        }
    }

    // Sort canonically by logical identity rather than Part 21 record order.
    recipes.sort_by(|a, b| {
        (
            a.part_scope.as_str(),
            a.occurrence_scope.as_deref().unwrap_or(""),
            a.recipe_key.as_str(),
        )
            .cmp(&(
                b.part_scope.as_str(),
                b.occurrence_scope.as_deref().unwrap_or(""),
                b.recipe_key.as_str(),
            ))
    });

    for recipe in &recipes {
        if !schema_supports {
            losses.push(StepLossCode::DesignRecipeSchemaMismatch.note(format!(
                "design recipe '{}' uses AP242 procedural/variational entities in a schema that does not define them",
                recipe.recipe_key
            )));
        }
        for diag in &recipe.diagnostics {
            let note = match diag.code.as_str() {
                "recipe.expression-cycle" => {
                    StepLossCode::DesignRecipeExpressionCycle.note(diag.message.clone())
                }
                "recipe.missing-parameter-dependency" | "recipe.missing-element-dependency" => {
                    StepLossCode::DesignRecipeMissingDependency.note(diag.message.clone())
                }
                "recipe.unsupported-expression-inert" => {
                    StepLossCode::DesignRecipeUnsupportedExpressionInert.note(diag.message.clone())
                }
                "recipe.stale-evaluated-shape" => {
                    StepLossCode::DesignRecipeStaleEvaluatedShape.note(diag.message.clone())
                }
                "recipe.missing-operation-reference" => {
                    StepLossCode::DesignRecipeMissingOperationRef.note(diag.message.clone())
                }
                "recipe.broken-pmi-attachment" => {
                    StepLossCode::DesignRecipeBrokenPmiAttachment.note(diag.message.clone())
                }
                "recipe.opaque-recovery" => {
                    StepLossCode::DesignRecipeOpaqueRecovery.note(diag.message.clone())
                }
                _ => continue,
            };
            losses.push(note);
        }
    }

    DesignRecipeDecodeOutput {
        recipes,
        claims,
        losses,
    }
}

struct RecipeDecodeContext<'a> {
    exchange: &'a Exchange,
    default_length_unit: &'a str,
    pairings_by_rep: &'a BTreeMap<u64, Vec<(u64, &'a RawRecord)>>,
    recovered_seqs: &'a [RecoveredSequenceSpan],
    used_seqs: &'a mut BTreeSet<u64>,
    used_constraints: &'a mut BTreeSet<u64>,
    claims: &'a mut Claims,
}

fn decode_one_recipe(
    rctx: &mut RecipeDecodeContext<'_>,
    rep_id: Option<u64>,
    rep_rec: Option<&RawRecord>,
) -> StepDesignRecipeRecord {
    let exchange = rctx.exchange;
    let default_length_unit = rctx.default_length_unit;
    let pairings_by_rep = rctx.pairings_by_rep;
    let recovered_seqs = rctx.recovered_seqs;
    let used_seqs = &mut *rctx.used_seqs;
    let used_constraints = &mut *rctx.used_constraints;
    let claims = &mut *rctx.claims;
    let item_ids: Vec<u64> = match rep_rec {
        Some(r) => {
            let items = r
                .partial("REPRESENTATION")
                .and_then(|p| p.parameters.get(1))
                .or_else(|| r.parameters().get(1));
            refs_in(items)
        }
        None => exchange.records().iter().map(|(&id, _)| id).collect(),
    };
    let item_set: BTreeSet<u64> = item_ids.iter().copied().collect();

    let mut part_scope = rep_id
        .and_then(|id| resolve_rep_part_scope(exchange, id))
        .unwrap_or_else(|| "default_part".to_owned());
    let mut occurrence_scope: Option<String> = None;
    let mut recipe_key = rep_rec
        .and_then(|r| non_empty_str(exchange, r.parameters().first()))
        .unwrap_or_else(|| match rep_id {
            Some(id) => format!("recipe-{id}"),
            None => "recipe-default".to_owned(),
        });
    let mut recipe_name = recipe_key.clone();
    let mut revision = "r1".to_owned();
    let mut origin = StepRecipeOrigin::Authored;
    let mut length_unit = default_length_unit.to_owned();
    let mut angle_unit: Option<String> = None;

    let mut parameters: Vec<StepRecipeParameter> = Vec::new();
    let mut param_meta: BTreeMap<String, (String, StepParameterRole, String)> = BTreeMap::new();
    let mut expressions: Vec<StepRecipeExpression> = Vec::new();
    let mut constraints: Vec<StepExplicitConstraint> = Vec::new();
    let mut constraint_meta: BTreeMap<String, (String, String, Option<String>)> = BTreeMap::new();
    let mut operations_by_key: BTreeMap<String, StepProceduralOperation> = BTreeMap::new();
    let mut sequences: Vec<StepProceduralSequence> = Vec::new();
    let mut seq_meta: BTreeMap<String, (String, Option<String>, Vec<String>)> = BTreeMap::new();
    let mut evaluated_shapes: Vec<StepEvaluatedShapeBinding> = Vec::new();
    let mut shape_meta: BTreeMap<String, StepEvaluatedShapeBinding> = BTreeMap::new();
    let mut pmi_attachments: Vec<StepRecipePmiAttachment> = Vec::new();
    let mut opaque_records: Vec<StepOpaqueRecipeRecord> = Vec::new();

    // Pass 1: collect descriptive metadata items inside this representation.
    for &item_id in &item_ids {
        let Some(rec) = exchange.records().get(item_id) else {
            continue;
        };
        if rec.partial("DESCRIPTIVE_REPRESENTATION_ITEM").is_none() {
            continue;
        }
        let params = rec
            .partial("DESCRIPTIVE_REPRESENTATION_ITEM")
            .map_or_else(|| rec.parameters(), |p| p.parameters.as_slice());
        let name = if rec.simple_name().is_some() {
            non_empty_str(exchange, params.first())
        } else {
            rec.partial("REPRESENTATION_ITEM")
                .and_then(|p| non_empty_str(exchange, p.parameters.first()))
        };
        let desc = if rec.simple_name().is_some() {
            non_empty_str(exchange, params.get(1))
        } else {
            non_empty_str(exchange, params.first())
        };
        let (Some(tag), Some(payload)) = (name, desc) else {
            continue;
        };
        match tag.as_str() {
            "cadmpeg.recipe.meta" => {
                claims.insert(item_id);
                let kv = parse_kv_fields(&payload, None);
                if let Some(v) = kv.get("part").filter(|s| !s.is_empty()) {
                    part_scope.clone_from(v);
                }
                if let Some(v) = kv.get("occ").filter(|s| !s.is_empty()) {
                    occurrence_scope = Some(v.clone());
                }
                if let Some(v) = kv.get("key").filter(|s| !s.is_empty()) {
                    recipe_key.clone_from(v);
                }
                if let Some(v) = kv.get("name").filter(|s| !s.is_empty()) {
                    recipe_name.clone_from(v);
                }
                if let Some(v) = kv.get("rev").filter(|s| !s.is_empty()) {
                    revision.clone_from(v);
                }
                if kv.get("origin").map(String::as_str) == Some("opaque") {
                    origin = StepRecipeOrigin::RetainedOpaque;
                }
                if let Some(v) = kv.get("lu").filter(|s| !s.is_empty()) {
                    length_unit.clone_from(v);
                }
                if let Some(v) = kv.get("au").filter(|s| !s.is_empty()) {
                    angle_unit = Some(v.clone());
                }
            }
            "cadmpeg.recipe.param" => {
                claims.insert(item_id);
                let kv = parse_kv_fields(&payload, None);
                let key = kv.get("key").cloned().unwrap_or_default();
                if key.is_empty() {
                    continue;
                }
                let pname = kv.get("name").cloned().unwrap_or_else(|| key.clone());
                let role = if kv.get("role").map(String::as_str) == Some("driven") {
                    StepParameterRole::Driven
                } else {
                    StepParameterRole::Driving
                };
                let unit = kv
                    .get("unit")
                    .cloned()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| length_unit.clone());
                param_meta.insert(key.clone(), (pname.clone(), role, unit.clone()));
                if let Some(val) = kv.get("val").and_then(|s| s.parse::<f64>().ok()) {
                    if val.is_finite() {
                        parameters.push(StepRecipeParameter {
                            key,
                            name: pname,
                            value: val,
                            unit,
                            source_entity: format!("#{item_id}"),
                            role,
                        });
                    }
                }
            }
            "cadmpeg.recipe.expr" => {
                claims.insert(item_id);
                let kv = parse_kv_fields(&payload, Some("src"));
                let key = kv
                    .get("key")
                    .cloned()
                    .unwrap_or_else(|| format!("expr-{item_id}"));
                let target = kv.get("target").cloned().unwrap_or_default();
                let source_text = kv.get("src").cloned().unwrap_or_default();
                let (kind, mut refs) = parse_safe_expression(&source_text);
                if let Some(extra) = kv.get("refs") {
                    refs.extend(split_non_empty(extra));
                    refs.sort();
                    refs.dedup();
                }
                let referenced_elements = kv
                    .get("elems")
                    .map(|s| split_non_empty(s))
                    .unwrap_or_default();
                let unit = kv.get("unit").cloned().filter(|s| !s.is_empty());
                expressions.push(StepRecipeExpression {
                    key,
                    target_parameter: target,
                    source_text,
                    kind,
                    referenced_parameters: refs,
                    referenced_elements,
                    source_entity: format!("#{item_id}"),
                    unit,
                });
            }
            "cadmpeg.recipe.constraint" => {
                claims.insert(item_id);
                let kv = parse_kv_fields(&payload, None);
                if let Some(key) = kv.get("key").filter(|s| !s.is_empty()) {
                    let ctype = kv
                        .get("type")
                        .cloned()
                        .unwrap_or_else(|| "EXPLICIT_CONSTRAINT".to_owned());
                    let cname = kv.get("name").cloned().unwrap_or_else(|| key.clone());
                    let desc = kv.get("desc").cloned().filter(|s| !s.is_empty());
                    constraint_meta.insert(key.clone(), (ctype, cname, desc));
                }
            }
            "cadmpeg.recipe.op" => {
                claims.insert(item_id);
                let kv = parse_kv_fields(&payload, None);
                let Some(key) = kv.get("key").filter(|s| !s.is_empty()).cloned() else {
                    continue;
                };
                let sequence_index = kv
                    .get("idx")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                let operation_kind = kv
                    .get("kind")
                    .cloned()
                    .unwrap_or_else(|| "OPERATION".to_owned());
                let name = kv.get("name").cloned().unwrap_or_else(|| key.clone());
                let linked_feature_definition = kv.get("feat").cloned().filter(|s| !s.is_empty());
                let suppressed = match kv.get("supp").map(String::as_str) {
                    Some("true") => Some(true),
                    Some("false") => Some(false),
                    _ => None,
                };
                let status = match kv.get("status").map(String::as_str) {
                    Some(s) => {
                        if let Some(missing_target) = s.strip_prefix("missing:") {
                            StepOperationStatus::MissingReference {
                                missing_target: missing_target.to_owned(),
                            }
                        } else {
                            StepOperationStatus::Present
                        }
                    }
                    _ => StepOperationStatus::Present,
                };
                let op_params = kv
                    .get("params")
                    .map(|s| {
                        split_non_empty(s)
                            .into_iter()
                            .map(|entry| {
                                let (pk, role) =
                                    entry.split_once(':').unwrap_or((entry.as_str(), "value"));
                                StepOperationParamRef {
                                    parameter_key: pk.to_owned(),
                                    role: role.to_owned(),
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let target_elements = kv
                    .get("targets")
                    .map(|s| split_non_empty(s))
                    .unwrap_or_default();
                operations_by_key.insert(
                    key.clone(),
                    StepProceduralOperation {
                        key,
                        sequence_index,
                        name,
                        operation_kind,
                        linked_feature_definition,
                        parameters: op_params,
                        suppressed,
                        status,
                        source_entity: format!("#{item_id}"),
                        target_elements,
                        representation_item_ref: None,
                    },
                );
            }
            "cadmpeg.recipe.seq" => {
                claims.insert(item_id);
                let kv = parse_kv_fields(&payload, None);
                if let Some(key) = kv.get("key").filter(|s| !s.is_empty()) {
                    let sname = kv.get("name").cloned().unwrap_or_else(|| key.clone());
                    let rationale = kv.get("rationale").cloned().filter(|s| !s.is_empty());
                    let ops = kv
                        .get("ops")
                        .map(|s| split_non_empty(s))
                        .unwrap_or_default();
                    seq_meta.insert(key.clone(), (sname, rationale, ops));
                }
            }
            "cadmpeg.recipe.shape" => {
                claims.insert(item_id);
                let kv = parse_kv_fields(&payload, None);
                let Some(shape_key) = kv.get("key").filter(|s| !s.is_empty()).cloned() else {
                    continue;
                };
                let role = if kv.get("role").map(String::as_str) == Some("alternate") {
                    StepEvaluatedShapeRole::Alternate
                } else {
                    StepEvaluatedShapeRole::Current
                };
                let status = match kv.get("status").map(String::as_str) {
                    Some(s) => {
                        if let Some(rest) = s.strip_prefix("stale:") {
                            let mut parts = rest.splitn(3, ':');
                            let r_rev = parts.next().unwrap_or("").to_owned();
                            let s_rev = parts.next().unwrap_or("").to_owned();
                            let reason = parts.next().unwrap_or("stale evaluated shape").to_owned();
                            StepEvaluatedShapeStatus::Stale {
                                recipe_revision: r_rev,
                                shape_revision: s_rev,
                                reason,
                            }
                        } else if s == "unlinked" {
                            StepEvaluatedShapeStatus::Unlinked
                        } else {
                            StepEvaluatedShapeStatus::Current
                        }
                    }
                    _ => StepEvaluatedShapeStatus::Current,
                };
                let binding = StepEvaluatedShapeBinding {
                    shape_key: shape_key.clone(),
                    representation_name: kv
                        .get("rep")
                        .cloned()
                        .unwrap_or_else(|| shape_key.clone()),
                    representation_entity: kv
                        .get("entity")
                        .cloned()
                        .unwrap_or_else(|| "ADVANCED_BREP_SHAPE_REPRESENTATION".to_owned()),
                    paired_recipe_revision: kv
                        .get("rev")
                        .cloned()
                        .unwrap_or_else(|| "r1".to_owned()),
                    pairing_entity: kv.get("pairing").cloned().unwrap_or_else(|| {
                        "VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP".to_owned()
                    }),
                    role,
                    status,
                    source_entity: format!("#{item_id}"),
                    is_baked_geometry: kv.get("baked").map(String::as_str) != Some("false"),
                };
                shape_meta.insert(shape_key, binding);
            }
            "cadmpeg.recipe.pmi" => {
                claims.insert(item_id);
                let kv = parse_kv_fields(&payload, None);
                let key = kv
                    .get("key")
                    .cloned()
                    .unwrap_or_else(|| format!("pmi-{item_id}"));
                let status = match kv.get("status").map(String::as_str) {
                    Some(s) => {
                        if let Some(reason) = s.strip_prefix("broken:") {
                            StepPmiAttachmentStatus::BrokenTarget {
                                reason: reason.to_owned(),
                            }
                        } else {
                            StepPmiAttachmentStatus::Attached
                        }
                    }
                    _ => StepPmiAttachmentStatus::Attached,
                };
                pmi_attachments.push(StepRecipePmiAttachment {
                    key,
                    tolerance_name: kv.get("name").cloned().unwrap_or_default(),
                    tolerance_kind: kv
                        .get("kind")
                        .cloned()
                        .unwrap_or_else(|| "GEOMETRIC_TOLERANCE".to_owned()),
                    value: kv.get("val").and_then(|s| s.parse::<f64>().ok()),
                    unit: kv.get("unit").cloned().filter(|s| !s.is_empty()),
                    target_operation_key: kv.get("op").cloned().filter(|s| !s.is_empty()),
                    target_element: kv.get("target").cloned().unwrap_or_default(),
                    attachment_status: status,
                    source_entity: format!("#{item_id}"),
                });
            }
            "cadmpeg.recipe.opaque" => {
                claims.insert(item_id);
                let kv = parse_kv_fields(&payload, Some("raw"));
                opaque_records.push(StepOpaqueRecipeRecord {
                    entity_name: kv
                        .get("entity")
                        .cloned()
                        .unwrap_or_else(|| "OPAQUE_ENTITY".to_owned()),
                    source_entity: kv
                        .get("src_id")
                        .cloned()
                        .unwrap_or_else(|| format!("#{item_id}")),
                    raw_text: kv.get("raw").cloned().unwrap_or_default(),
                });
            }
            _ => {}
        }
    }

    // Pass 2: decode measure items as typed parameters with units (if not already populated by metadata).
    let existing_param_keys: BTreeSet<String> = parameters.iter().map(|p| p.key.clone()).collect();
    for &item_id in &item_ids {
        let Some(rec) = exchange.records().get(item_id) else {
            continue;
        };
        if let Some((mname, val, unit)) = extract_measure_item(exchange, rec, &length_unit) {
            claims.insert(item_id);
            let key = if mname.is_empty() {
                format!("param-{item_id}")
            } else {
                mname.clone()
            };
            if !existing_param_keys.contains(&key) {
                let (pname, role, meta_unit) = param_meta
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| (key.clone(), StepParameterRole::Driving, unit.clone()));
                parameters.push(StepRecipeParameter {
                    key,
                    name: pname,
                    value: val,
                    unit: if meta_unit.is_empty() {
                        unit
                    } else {
                        meta_unit
                    },
                    source_entity: format!("#{item_id}"),
                    role,
                });
            }
        }
    }

    // Pass 3: decode standard expression entities (kept inert unless pure safe arithmetic).
    for &item_id in &item_ids {
        let Some(rec) = exchange.records().get(item_id) else {
            continue;
        };
        if EXPR_TYPES.iter().any(|ty| rec.partial(ty).is_some()) {
            claims.insert(item_id);
            let raw_text = non_empty_str(exchange, rec.parameters().first())
                .unwrap_or_else(|| rec.simple_name().unwrap_or("EXPRESSION").to_owned());
            let (kind, refs) = parse_safe_expression(&raw_text);
            let key = format!("expr-{item_id}");
            if !expressions.iter().any(|e| e.key == key) {
                expressions.push(StepRecipeExpression {
                    key,
                    target_parameter: format!("target-{item_id}"),
                    source_text: raw_text,
                    kind: match kind {
                        StepExpressionKind::Structured { ast } => {
                            StepExpressionKind::Structured { ast }
                        }
                        StepExpressionKind::InertUnsupported { reason } => {
                            StepExpressionKind::InertUnsupported { reason }
                        }
                    },
                    referenced_parameters: refs,
                    referenced_elements: Vec::new(),
                    source_entity: format!("#{item_id}"),
                    unit: Some(length_unit.clone()),
                });
            }
        }
    }

    // Pass 4: decode EXPLICIT_CONSTRAINT entities keeping controlled vs reference elements distinct.
    for &item_id in &item_ids {
        let Some(rec) = exchange.records().get(item_id) else {
            continue;
        };
        if !CONSTRAINT_TYPES.iter().any(|ty| rec.partial(ty).is_some()) {
            continue;
        }
        if !used_constraints.insert(item_id) {
            continue;
        }
        claims.insert(item_id);
        let (name, desc, constrained_ids, reference_ids, ctype) =
            extract_constraint_attrs(exchange, rec);
        let key = if name.is_empty() {
            format!("constraint-{item_id}")
        } else {
            name.clone()
        };
        let (eff_type, eff_name, eff_desc) =
            constraint_meta
                .get(&key)
                .cloned()
                .unwrap_or((ctype, key.clone(), desc));
        let constrained_elements: Vec<String> = constrained_ids
            .into_iter()
            .map(|cid| entity_label_or_name(exchange, cid))
            .collect();
        let reference_elements: Vec<String> = reference_ids
            .into_iter()
            .map(|rid| entity_label_or_name(exchange, rid))
            .collect();
        constraints.push(StepExplicitConstraint {
            key,
            name: eff_name,
            constraint_type: eff_type,
            constrained_elements,
            reference_elements,
            description: eff_desc,
            source_entity: format!("#{item_id}"),
        });
    }

    // Pass 5: decode ordered PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE entities.
    // Logical order ALWAYS comes from the sequence `elements` list, NEVER from Part 21 #id order!
    for &item_id in &item_ids {
        let Some(rec) = exchange.records().get(item_id) else {
            continue;
        };
        if !SEQUENCE_TYPES.iter().any(|ty| rec.partial(ty).is_some()) {
            continue;
        }
        if !used_seqs.insert(item_id) {
            continue;
        }
        claims.insert(item_id);
        let (seq_name_raw, element_ids, suppressed_ids, rationale_raw) =
            extract_sequence_attrs(exchange, rec);
        let seq_key = if seq_name_raw.is_empty() {
            format!("seq-{item_id}")
        } else {
            seq_name_raw.clone()
        };
        let suppressed_set: BTreeSet<u64> = suppressed_ids.into_iter().collect();
        let mut ordered_operation_keys = Vec::with_capacity(element_ids.len());
        for (idx, el_id) in element_ids.into_iter().enumerate() {
            let Some(el_rec) = exchange.records().get(el_id) else {
                let missing_key = format!("missing#{el_id}");
                ordered_operation_keys.push(missing_key.clone());
                operations_by_key
                    .entry(missing_key.clone())
                    .or_insert_with(|| StepProceduralOperation {
                        key: missing_key.clone(),
                        sequence_index: idx,
                        name: missing_key.clone(),
                        operation_kind: "MISSING".to_owned(),
                        linked_feature_definition: None,
                        parameters: Vec::new(),
                        suppressed: None,
                        status: StepOperationStatus::MissingReference {
                            missing_target: missing_key,
                        },
                        source_entity: format!("#{el_id}"),
                        target_elements: Vec::new(),
                        representation_item_ref: None,
                    });
                continue;
            };
            claims.insert(el_id);
            let op_key = el_rec
                .partial("REPRESENTATION_ITEM")
                .and_then(|p| non_empty_str(exchange, p.parameters.first()))
                .or_else(|| non_empty_str(exchange, el_rec.parameters().first()))
                .unwrap_or_else(|| format!("op-{el_id}"));
            ordered_operation_keys.push(op_key.clone());
            let is_supp = suppressed_set.contains(&el_id);
            if let Some(op) = operations_by_key.get_mut(&op_key) {
                op.sequence_index = idx;
                op.representation_item_ref = Some(format!("#{el_id}"));
                if is_supp {
                    op.suppressed = Some(true);
                }
            } else {
                let op_kind = el_rec.simple_name().unwrap_or("OPERATION").to_owned();
                operations_by_key.insert(
                    op_key.clone(),
                    StepProceduralOperation {
                        key: op_key.clone(),
                        sequence_index: idx,
                        name: op_key,
                        operation_kind: op_kind,
                        linked_feature_definition: None,
                        parameters: Vec::new(),
                        suppressed: is_supp.then_some(true),
                        status: StepOperationStatus::Present,
                        source_entity: format!("#{el_id}"),
                        target_elements: Vec::new(),
                        representation_item_ref: Some(format!("#{el_id}")),
                    },
                );
            }
        }
        let (eff_name, eff_rationale, meta_ops) =
            seq_meta
                .get(&seq_key)
                .cloned()
                .unwrap_or((seq_key.clone(), rationale_raw, Vec::new()));
        // If metadata recorded additional missing operation slots (e.g. removed cut ref), keep them in logical order.
        if !meta_ops.is_empty() && meta_ops.len() >= ordered_operation_keys.len() {
            ordered_operation_keys = meta_ops;
            for (idx, key) in ordered_operation_keys.iter().enumerate() {
                if let Some(op) = operations_by_key.get_mut(key) {
                    op.sequence_index = idx;
                }
            }
        }
        sequences.push(StepProceduralSequence {
            key: seq_key,
            name: eff_name,
            ordered_operation_keys,
            rationale: eff_rationale,
            source_entity: format!("#{item_id}"),
        });
    }

    // Recover any omitted sequences from retained_statement_spans() (e.g. dangling op refs).
    for rseq in recovered_seqs {
        if rep_id.is_some() && !item_set.contains(&rseq.id) && !seq_meta.contains_key(&rseq.name) {
            continue;
        }
        if !used_seqs.insert(rseq.id) {
            continue;
        }
        let mut ordered_operation_keys = Vec::with_capacity(rseq.element_ids.len());
        let supp_set: BTreeSet<u64> = rseq.suppressed_ids.iter().copied().collect();
        for (idx, &el_id) in rseq.element_ids.iter().enumerate() {
            if let Some(el_rec) = exchange.records().get(el_id) {
                let op_key = non_empty_str(exchange, el_rec.parameters().first())
                    .unwrap_or_else(|| format!("op-{el_id}"));
                ordered_operation_keys.push(op_key.clone());
                let is_supp = supp_set.contains(&el_id);
                if let Some(op) = operations_by_key.get_mut(&op_key) {
                    op.sequence_index = idx;
                    if is_supp {
                        op.suppressed = Some(true);
                    }
                } else {
                    operations_by_key.insert(
                        op_key.clone(),
                        StepProceduralOperation {
                            key: op_key.clone(),
                            sequence_index: idx,
                            name: op_key,
                            operation_kind: el_rec.simple_name().unwrap_or("OPERATION").to_owned(),
                            linked_feature_definition: None,
                            parameters: Vec::new(),
                            suppressed: is_supp.then_some(true),
                            status: StepOperationStatus::Present,
                            source_entity: format!("#{el_id}"),
                            target_elements: Vec::new(),
                            representation_item_ref: Some(format!("#{el_id}")),
                        },
                    );
                }
            } else {
                let missing_key = format!("missing#{el_id}");
                ordered_operation_keys.push(missing_key.clone());
                operations_by_key
                    .entry(missing_key.clone())
                    .or_insert_with(|| StepProceduralOperation {
                        key: missing_key.clone(),
                        sequence_index: idx,
                        name: missing_key.clone(),
                        operation_kind: "MISSING".to_owned(),
                        linked_feature_definition: None,
                        parameters: Vec::new(),
                        suppressed: None,
                        status: StepOperationStatus::MissingReference {
                            missing_target: missing_key,
                        },
                        source_entity: format!("#{el_id}"),
                        target_elements: Vec::new(),
                        representation_item_ref: None,
                    });
            }
        }
        sequences.push(StepProceduralSequence {
            key: rseq.name.clone(),
            name: rseq.name.clone(),
            ordered_operation_keys,
            rationale: rseq.rationale.clone(),
            source_entity: format!("#{}", rseq.id),
        });
    }

    // Also include any sequence recorded solely in metadata (for example when all ops were removed).
    for (seq_key, (sname, rationale, ops)) in seq_meta {
        if !sequences.iter().any(|s| s.key == seq_key) {
            for (idx, op_key) in ops.iter().enumerate() {
                if let Some(op) = operations_by_key.get_mut(op_key) {
                    op.sequence_index = idx;
                }
            }
            sequences.push(StepProceduralSequence {
                key: seq_key,
                name: sname,
                ordered_operation_keys: ops,
                rationale,
                source_entity: "metadata".to_owned(),
            });
        }
    }

    // Pass 6: decode evaluated shape pairings (VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP, etc.).
    let mut seen_shapes: BTreeSet<String> = BTreeSet::new();
    let rel_iter: Vec<(u64, &RawRecord)> = match rep_id {
        Some(id) => pairings_by_rep.get(&id).cloned().unwrap_or_default(),
        None => exchange.entities_any(PAIRING_TYPES).collect(),
    };
    for (rel_id, rel) in rel_iter {
        claims.insert(rel_id);
        let (rname, _rdesc, rep_1, rep_2, current, pairing_entity) =
            extract_pairing_attrs(exchange, rel);
        let eval_rep_id = [rep_2, rep_1, current]
            .into_iter()
            .flatten()
            .find(|cid| Some(*cid) != rep_id && is_evaluated_shape_rep(exchange, *cid).is_some());
        let Some(eval_id) = eval_rep_id else {
            continue;
        };
        let Some((eval_name, eval_entity)) = is_evaluated_shape_rep(exchange, eval_id) else {
            continue;
        };
        let shape_key = if rname.is_empty() {
            eval_name.clone()
        } else {
            rname.clone()
        };
        let is_current = current.is_some()
            || pairing_entity == "VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP";
        let binding = if let Some(meta) = shape_meta.remove(&shape_key) {
            meta
        } else {
            StepEvaluatedShapeBinding {
                shape_key: shape_key.clone(),
                representation_name: eval_name,
                representation_entity: eval_entity,
                paired_recipe_revision: revision.clone(),
                pairing_entity,
                role: if is_current {
                    StepEvaluatedShapeRole::Current
                } else {
                    StepEvaluatedShapeRole::Alternate
                },
                status: StepEvaluatedShapeStatus::Current,
                source_entity: format!("#{rel_id}"),
                is_baked_geometry: true,
            }
        };
        if seen_shapes.insert(binding.shape_key.clone()) {
            evaluated_shapes.push(binding);
        }
    }
    // Retain any shape metadata bindings whose pairing record was absent or unlinked.
    for (shape_key, binding) in shape_meta {
        if seen_shapes.insert(shape_key) {
            evaluated_shapes.push(binding);
        }
    }

    // Pass 7: decode standalone geometric tolerance PMI attachments when not already carried via metadata.
    if pmi_attachments.is_empty() {
        for (tol_id, tol) in exchange.entities_any(TOLERANCE_TYPES) {
            let tol_name = non_empty_str(exchange, tol.parameters().first())
                .unwrap_or_else(|| format!("tol-{tol_id}"));
            let tol_kind = tol
                .simple_name()
                .unwrap_or("GEOMETRIC_TOLERANCE")
                .to_owned();
            let target_id = tol.parameters().get(3).and_then(ValueExt::reference);
            let target_elem = target_id
                .map(|tid| entity_label_or_name(exchange, tid))
                .unwrap_or_default();
            let op_key = operations_by_key
                .keys()
                .find(|k| !target_elem.is_empty() && target_elem.contains(k.as_str()))
                .cloned();
            let is_broken = target_id.is_some_and(|tid| !exchange.records().contains_key(tid));
            pmi_attachments.push(StepRecipePmiAttachment {
                key: tol_name.clone(),
                tolerance_name: tol_name,
                tolerance_kind: tol_kind,
                value: tol.parameters().get(2).and_then(extract_numeric_value),
                unit: Some(length_unit.clone()),
                target_operation_key: op_key,
                target_element: target_elem,
                attachment_status: if is_broken {
                    StepPmiAttachmentStatus::BrokenTarget {
                        reason: "PMI target entity reference does not exist".to_owned(),
                    }
                } else {
                    StepPmiAttachmentStatus::Attached
                },
                source_entity: format!("#{tol_id}"),
            });
        }
    }

    let operations: Vec<StepProceduralOperation> = operations_by_key.into_values().collect();
    let mut recipe = StepDesignRecipeRecord {
        id: recipe_identity(&part_scope, occurrence_scope.as_deref(), &recipe_key),
        part_scope,
        occurrence_scope,
        recipe_key,
        name: recipe_name,
        revision,
        origin,
        length_unit,
        angle_unit,
        parameters,
        expressions,
        constraints,
        operations,
        sequences,
        evaluated_shapes,
        pmi_attachments,
        opaque_records,
        diagnostics: Vec::new(),
    };
    recipe.canonicalize();
    recipe
}

/// Stores decoded design recipes in the `step` native `design_recipes` arena.
pub(super) fn store_native(
    ir: &mut CadIr,
    token: NativeToken,
    recipes: &[StepDesignRecipeRecord],
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if !ctx.wants_native(crate::dialect::registry_ids::FORMAT) || recipes.is_empty() {
        return Ok(());
    }
    ir.native
        .own_mut(token)
        .set_arena(ctx, crate::native::DESIGN_RECIPES_ARENA, recipes)?;
    Ok(())
}

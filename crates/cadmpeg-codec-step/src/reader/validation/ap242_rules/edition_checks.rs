// SPDX-License-Identifier: Apache-2.0
//! Edition-scoped checks for `#5800`:
//! - `consistent_uncertainty` (first condition per representation context)
//! - `unique_gdt_element_id_constraint` (all-present, all-absent, mixed)
//! - `tessellated_geometric_link_select` (`edge_or_curve` / `face_or_surface`
//!   matrix across AP242 E1..E4)
//! - `datum_reference_modifier_positive_length_wr1` (shared measure recheck)
//! - `e4_non_uniform_zone_definition_form` (E4-only MIM check)

use std::collections::{BTreeMap, BTreeSet};

use crate::parse::{Exchange, RawRecord, Value};

use super::super::RecordExt;
use super::{
    collect_refs_bounded, decode_str, param, path_of, record_has_any_entity, ref_list_param,
    ref_param, sorted_entity_ids, str_param, typed_number_param, Ap242Edition, FindingEmitter,
    RuleOutcome,
};

/// Classification of one local `geometric_link` target across AP242 editions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeometricLinkClassification {
    Absent,
    Fits,
    NarrowerRequiresSubtype,
    BrokenDanglingReference,
    InvalidTargetType,
}

/// Result of classifying a single `geometric_link` cell `(source_edition, target_edition)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GeometricLinkCell {
    pub(crate) source_edition: Ap242Edition,
    pub(crate) target_edition: Ap242Edition,
    pub(crate) classification: GeometricLinkClassification,
    pub(crate) detail: &'static str,
}

impl GeometricLinkCell {
    pub(crate) fn classify_topology_link(
        source_edition: Ap242Edition,
        target_edition: Ap242Edition,
        target_record: Option<&RawRecord>,
        is_edge: bool,
    ) -> Self {
        let Some(record) = target_record else {
            return Self {
                source_edition,
                target_edition,
                classification: GeometricLinkClassification::BrokenDanglingReference,
                detail: "supplied geometric_link reference does not resolve to a record",
            };
        };
        let is_plain_edge = record.simple_name() == Some("EDGE");
        let is_plain_face = record.simple_name() == Some("FACE");
        let has_edge_curve = record.partial("EDGE_CURVE").is_some();
        let has_face_surface = record.partial("FACE_SURFACE").is_some();
        let has_curve = record_has_any_entity(
            record,
            &[
                "CURVE",
                "BOUNDED_CURVE",
                "LINE",
                "CIRCLE",
                "ELLIPSE",
                "PARABOLA",
                "HYPERBOLA",
                "B_SPLINE_CURVE",
                "B_SPLINE_CURVE_WITH_KNOTS",
                "RATIONAL_B_SPLINE_CURVE",
                "POLYLINE",
                "TRIMMED_CURVE",
                "COMPOSITE_CURVE",
                "SURFACE_CURVE",
                "PCURVE",
            ],
        );
        let has_surface = record_has_any_entity(
            record,
            &[
                "SURFACE",
                "ELEMENTARY_SURFACE",
                "PLANE",
                "CYLINDRICAL_SURFACE",
                "CONICAL_SURFACE",
                "SPHERICAL_SURFACE",
                "TOROIDAL_SURFACE",
                "B_SPLINE_SURFACE",
                "B_SPLINE_SURFACE_WITH_KNOTS",
                "RATIONAL_B_SPLINE_SURFACE",
                "SWEPT_SURFACE",
                "SURFACE_OF_LINEAR_EXTRUSION",
                "SURFACE_OF_REVOLUTION",
                "OFFSET_SURFACE",
                "BOUNDED_SURFACE",
                "RECTANGULAR_TRIMMED_SURFACE",
                "CURVE_BOUNDED_SURFACE",
            ],
        );

        let (classification, detail) = if is_edge {
            if has_edge_curve || has_curve {
                (
                    GeometricLinkClassification::Fits,
                    "EDGE_CURVE or CURVE satisfies edge_or_curve in all AP242 editions",
                )
            } else if is_plain_edge {
                if source_edition.narrower_geometric_link_selects() {
                    (
                        GeometricLinkClassification::InvalidTargetType,
                        "plain EDGE is invalid input under E3/E4 source schema; older target cannot repair it",
                    )
                } else if target_edition.narrower_geometric_link_selects() {
                    (
                        GeometricLinkClassification::NarrowerRequiresSubtype,
                        "E3/E4 edge_or_curve requires EDGE_CURVE instead of plain EDGE",
                    )
                } else {
                    (
                        GeometricLinkClassification::Fits,
                        "plain EDGE fits edge_or_curve in E1/E2",
                    )
                }
            } else {
                (
                    GeometricLinkClassification::InvalidTargetType,
                    "target entity is not compatible with edge_or_curve",
                )
            }
        } else if has_face_surface || has_surface {
            (
                GeometricLinkClassification::Fits,
                "FACE_SURFACE or SURFACE satisfies face_or_surface in all AP242 editions",
            )
        } else if is_plain_face {
            if source_edition.narrower_geometric_link_selects() {
                (
                    GeometricLinkClassification::InvalidTargetType,
                    "plain FACE is invalid input under E3/E4 source schema; older target cannot repair it",
                )
            } else if target_edition.narrower_geometric_link_selects() {
                (
                    GeometricLinkClassification::NarrowerRequiresSubtype,
                    "E3/E4 face_or_surface requires FACE_SURFACE instead of plain FACE",
                )
            } else {
                (
                    GeometricLinkClassification::Fits,
                    "plain FACE fits face_or_surface in E1/E2",
                )
            }
        } else {
            (
                GeometricLinkClassification::InvalidTargetType,
                "target entity is not compatible with face_or_surface",
            )
        };

        Self {
            source_edition,
            target_edition,
            classification,
            detail,
        }
    }
}

/// First condition of `consistent_uncertainty`: within each
/// `GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT`, all assigned
/// `UNCERTAINTY_MEASURE_WITH_UNIT` entries must have distinct names.
/// Identical names in a *different* context must not trigger a finding.
pub(super) fn check_consistent_uncertainty(exchange: &Exchange, out: &mut FindingEmitter<'_>) {
    let context_ids = sorted_entity_ids(exchange, "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT");
    if context_ids.is_empty() {
        out.emit(
            "consistent_uncertainty",
            "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT",
            RuleOutcome::EmptyPopulation,
            "no GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT instances in exchange",
        );
        return;
    }

    for context_id in context_ids {
        let Some(record) = exchange.records().get(context_id) else {
            continue;
        };
        let entry_ids = ref_list_param(record, "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT", 0);
        let mut by_name: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        for entry_id in entry_ids {
            let Some(entry) = exchange.records().get(entry_id) else {
                continue;
            };
            let name = str_param(exchange, entry, "UNCERTAINTY_MEASURE_WITH_UNIT", 2)
                .or_else(|| str_param(exchange, entry, "MEASURE_WITH_UNIT", 2))
                .unwrap_or_default();
            by_name.entry(name).or_default().push(entry_id);
        }
        let mut duplicates = Vec::new();
        for (name, ids) in &by_name {
            if ids.len() > 1 {
                duplicates.push((name.clone(), ids.clone()));
            }
        }
        if duplicates.is_empty() {
            out.emit(
                "consistent_uncertainty",
                path_of("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT", context_id),
                RuleOutcome::Pass,
                format!(
                    "all {} distinct uncertainty name(s) unique within context",
                    by_name.len()
                ),
            );
        } else {
            for (name, ids) in duplicates {
                let id_list = ids
                    .iter()
                    .map(|id| format!("#{id}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.emit(
                    "consistent_uncertainty",
                    path_of("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT", context_id),
                    RuleOutcome::Fail,
                    format!(
                        "duplicate uncertainty name '{name}' within context across entries [{id_list}]"
                    ),
                );
            }
        }
    }
}

/// Checks the mixed-assignment condition of `unique_gdt_element_id_constraint`
/// on identified shape aspects belonging to a single `PRODUCT_DEFINITION_SHAPE`.
/// All-present (unique) -> Pass; all-absent -> Pass (explicit control note);
/// mixed (some have ID assignment, some lack ID assignment) -> Fail.
pub(super) fn check_unique_gdt_element_id_constraint(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
) {
    let pds_ids = sorted_entity_ids(exchange, "PRODUCT_DEFINITION_SHAPE");
    if pds_ids.is_empty() {
        out.emit(
            "unique_gdt_element_id_constraint",
            "PRODUCT_DEFINITION_SHAPE",
            RuleOutcome::EmptyPopulation,
            "no PRODUCT_DEFINITION_SHAPE instances in exchange",
        );
        return;
    }

    // Map each shape aspect id -> owning product_definition_shape id.
    let mut aspects_by_pds: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (aspect_id, record) in exchange.entities("SHAPE_ASPECT") {
        if let Some(pds_id) = ref_param(record, "SHAPE_ASPECT", 2) {
            aspects_by_pds.entry(pds_id).or_default().push(aspect_id);
        }
    }
    for ids in aspects_by_pds.values_mut() {
        ids.sort_unstable();
        ids.dedup();
    }

    // Map each shape aspect id -> assigned ID strings.
    let mut ids_by_aspect: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for entity in [
        "APPLIED_IDENTIFICATION_ASSIGNMENT",
        "IDENTIFICATION_ASSIGNMENT",
    ] {
        for (_assign_id, record) in exchange.entities(entity) {
            let Some(assigned_id) = str_param(exchange, record, entity, 0) else {
                continue;
            };
            let item_refs = ref_list_param(record, entity, 2);
            for item_id in item_refs {
                ids_by_aspect
                    .entry(item_id)
                    .or_default()
                    .push(assigned_id.clone());
            }
        }
    }

    let mut evaluated_any = false;
    for pds_id in pds_ids {
        let Some(aspects) = aspects_by_pds.get(&pds_id) else {
            continue;
        };
        if aspects.len() < 2 {
            continue;
        }
        evaluated_any = true;
        let with_id: Vec<u64> = aspects
            .iter()
            .copied()
            .filter(|id| ids_by_aspect.contains_key(id))
            .collect();
        let without_id: Vec<u64> = aspects
            .iter()
            .copied()
            .filter(|id| !ids_by_aspect.contains_key(id))
            .collect();

        if with_id.is_empty() {
            out.emit(
                "unique_gdt_element_id_constraint",
                path_of("PRODUCT_DEFINITION_SHAPE", pds_id),
                RuleOutcome::Pass,
                format!(
                    "all-absent control: none of {} shape aspects carries an ID assignment",
                    aspects.len()
                ),
            );
        } else if !without_id.is_empty() {
            out.emit(
                "unique_gdt_element_id_constraint",
                path_of("PRODUCT_DEFINITION_SHAPE", pds_id),
                RuleOutcome::Fail,
                format!(
                    "mixed ID assignment: {} shape aspect(s) carry IDs while {} lack IDs",
                    with_id.len(),
                    without_id.len()
                ),
            );
        } else {
            let mut seen: BTreeMap<String, Vec<u64>> = BTreeMap::new();
            for aspect_id in &with_id {
                if let Some(assigned) = ids_by_aspect.get(aspect_id) {
                    for value in assigned {
                        seen.entry(value.clone()).or_default().push(*aspect_id);
                    }
                }
            }
            let dup: Vec<(&String, &Vec<u64>)> =
                seen.iter().filter(|(_, list)| list.len() > 1).collect();
            if dup.is_empty() {
                out.emit(
                    "unique_gdt_element_id_constraint",
                    path_of("PRODUCT_DEFINITION_SHAPE", pds_id),
                    RuleOutcome::Pass,
                    format!(
                        "all {} shape aspects carry unique ID assignments",
                        with_id.len()
                    ),
                );
            } else {
                for (value, list) in dup {
                    out.emit(
                        "unique_gdt_element_id_constraint",
                        path_of("PRODUCT_DEFINITION_SHAPE", pds_id),
                        RuleOutcome::Fail,
                        format!(
                            "duplicate GDT element ID '{value}' shared across {} shape aspects",
                            list.len()
                        ),
                    );
                }
            }
        }
    }

    if !evaluated_any {
        out.emit(
            "unique_gdt_element_id_constraint",
            "SHAPE_ASPECT",
            RuleOutcome::EmptyPopulation,
            "no PRODUCT_DEFINITION_SHAPE carries two or more SHAPE_ASPECT instances",
        );
    }
}

/// Checks optional `geometric_link` on `TESSELLATED_EDGE` and concrete
/// subtypes of `TESSELLATED_FACE` against the emitted edition SELECTs
/// (`edge_or_curve` / `face_or_surface`), distinguishing absent links from
/// broken dangling references.
pub(super) fn check_geometric_links(
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    let mut found_any = false;

    for edge_id in sorted_entity_ids(exchange, "TESSELLATED_EDGE") {
        let Some(record) = exchange.records().get(edge_id) else {
            continue;
        };
        found_any = true;
        let link_value = tessellated_edge_geometric_link(record);
        emit_link_finding(
            exchange,
            edition,
            out,
            "TESSELLATED_EDGE",
            edge_id,
            link_value,
            true,
        );
    }

    let face_entities = [
        "TESSELLATED_FACE",
        "TRIANGULATED_FACE",
        "COMPLEX_TRIANGULATED_FACE",
        "CUBIC_BEZIER_TRIANGULATED_FACE",
    ];
    let mut seen_faces = BTreeSet::new();
    for entity in face_entities {
        for face_id in sorted_entity_ids(exchange, entity) {
            if !seen_faces.insert(face_id) {
                continue;
            }
            let Some(record) = exchange.records().get(face_id) else {
                continue;
            };
            found_any = true;
            let link_value = tessellated_face_geometric_link(record, entity);
            emit_link_finding(exchange, edition, out, entity, face_id, link_value, false);
        }
    }

    if !found_any {
        out.emit(
            "tessellated_geometric_link_select",
            "TESSELLATED_EDGE|TESSELLATED_FACE",
            RuleOutcome::EmptyPopulation,
            "no TESSELLATED_EDGE or TESSELLATED_FACE instances in exchange",
        );
    }
}

fn tessellated_edge_geometric_link(record: &RawRecord) -> Option<&Value> {
    let partial = record.partial("TESSELLATED_EDGE")?;
    if record.simple_name() == Some("TESSELLATED_EDGE") {
        partial.parameters.get(2)
    } else {
        partial.parameters.get(1)
    }
}

fn tessellated_face_geometric_link<'a>(record: &'a RawRecord, entity: &str) -> Option<&'a Value> {
    if let Some(partial) = record.partial("TESSELLATED_FACE") {
        if record.simple_name() == Some("TESSELLATED_FACE") {
            return partial.parameters.get(4);
        }
        return partial.parameters.get(3);
    }
    param(record, entity, 4)
}

fn emit_link_finding(
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
    entity: &str,
    id: u64,
    link_value: Option<&Value>,
    is_edge: bool,
) {
    let path = path_of(entity, id);
    let Some(value) = link_value else {
        out.emit(
            "tessellated_geometric_link_select",
            path,
            RuleOutcome::Unevaluated,
            "geometric_link attribute slot missing",
        );
        return;
    };
    match value {
        Value::Omitted | Value::Derived => {
            let class = GeometricLinkClassification::Absent;
            out.emit(
                "tessellated_geometric_link_select",
                path,
                RuleOutcome::Pass,
                format!("{class:?}: optional geometric_link is genuinely absent"),
            );
        }
        Value::Reference(target_id) => {
            let target = exchange.records().get(*target_id);
            let cell = GeometricLinkCell::classify_topology_link(edition, edition, target, is_edge);
            let outcome = match cell.classification {
                GeometricLinkClassification::Fits | GeometricLinkClassification::Absent => {
                    RuleOutcome::Pass
                }
                GeometricLinkClassification::NarrowerRequiresSubtype
                | GeometricLinkClassification::BrokenDanglingReference
                | GeometricLinkClassification::InvalidTargetType => RuleOutcome::Fail,
            };
            out.emit(
                "tessellated_geometric_link_select",
                path,
                outcome,
                format!("{:?} -> #{target_id}: {}", cell.classification, cell.detail),
            );
        }
        _ => {
            out.emit(
                "tessellated_geometric_link_select",
                path,
                RuleOutcome::Fail,
                "geometric_link is neither omitted nor an entity reference",
            );
        }
    }
}

/// Checks WR1 on `DATUM_REFERENCE_MODIFIER_WITH_VALUE` (length measure > 0)
/// and resolves dependent tolerance requirements referencing the modifier or
/// shared measure even when annotation records were untouched.
pub(super) fn check_datum_modifier_shared_measures(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
) {
    let modifier_ids = sorted_entity_ids(exchange, "DATUM_REFERENCE_MODIFIER_WITH_VALUE");
    if modifier_ids.is_empty() {
        out.emit(
            "datum_reference_modifier_positive_length_wr1",
            "DATUM_REFERENCE_MODIFIER_WITH_VALUE",
            RuleOutcome::EmptyPopulation,
            "no DATUM_REFERENCE_MODIFIER_WITH_VALUE instances in exchange",
        );
        return;
    }

    // Build reverse index: target_id -> referencing record IDs (bounded).
    let mut reverse_refs: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (&rec_id, record) in exchange.records() {
        for partial in &record.partials {
            for value in &partial.parameters {
                for target in collect_refs_bounded(value, out.budget()) {
                    reverse_refs.entry(target).or_default().push(rec_id);
                }
            }
        }
    }
    for list in reverse_refs.values_mut() {
        list.sort_unstable();
        list.dedup();
    }

    for mod_id in modifier_ids {
        let Some(record) = exchange.records().get(mod_id) else {
            continue;
        };
        let value_param = param(record, "DATUM_REFERENCE_MODIFIER_WITH_VALUE", 1);
        let (measure_id, numeric_value) = match value_param {
            Some(Value::Reference(id)) => {
                let num = exchange.records().get(*id).and_then(extract_measure_value);
                (Some(*id), num)
            }
            Some(value) => (None, typed_number_param(value)),
            None => (None, None),
        };
        let dependents = resolve_dependent_requirements(mod_id, &reverse_refs, out.budget());
        let dep_note = if dependents.is_empty() {
            "no dependent tolerance requirement resolved".to_owned()
        } else {
            let joined = dependents
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("dependent requirement(s): [{joined}]")
        };
        let path = match measure_id {
            Some(mid) => format!(
                "{}->measure#{mid}",
                path_of("DATUM_REFERENCE_MODIFIER_WITH_VALUE", mod_id)
            ),
            None => path_of("DATUM_REFERENCE_MODIFIER_WITH_VALUE", mod_id),
        };
        match numeric_value {
            Some(val) if val > 0.0 => {
                out.emit(
                    "datum_reference_modifier_positive_length_wr1",
                    path,
                    RuleOutcome::Pass,
                    format!("modifier length {val} > 0; {dep_note}"),
                );
            }
            Some(val) => {
                out.emit(
                    "datum_reference_modifier_positive_length_wr1",
                    path,
                    RuleOutcome::Fail,
                    format!("WR1 violation: modifier length {val} must be strictly positive; {dep_note}"),
                );
            }
            None => {
                out.emit(
                    "datum_reference_modifier_positive_length_wr1",
                    path,
                    RuleOutcome::Unevaluated,
                    format!(
                        "modifier value does not resolve to a numeric length measure; {dep_note}"
                    ),
                );
            }
        }
    }
}

fn extract_measure_value(record: &RawRecord) -> Option<f64> {
    for entity in ["LENGTH_MEASURE_WITH_UNIT", "MEASURE_WITH_UNIT"] {
        if let Some(val) = param(record, entity, 0).and_then(typed_number_param) {
            return Some(val);
        }
    }
    for partial in &record.partials {
        if let Some(val) = partial.parameters.first().and_then(typed_number_param) {
            return Some(val);
        }
    }
    None
}

fn resolve_dependent_requirements(
    start_id: u64,
    reverse_refs: &BTreeMap<u64, Vec<u64>>,
    budget: super::TraversalBudget,
) -> Vec<u64> {
    let mut visited = BTreeSet::new();
    let mut stack = vec![(start_id, 0usize)];
    let mut found = Vec::new();
    let mut visits = 0usize;
    while let Some((current, depth)) = stack.pop() {
        if visits >= budget.max_visits || depth > budget.max_depth || !visited.insert(current) {
            continue;
        }
        visits += 1;
        if let Some(parents) = reverse_refs.get(&current) {
            for &parent in parents {
                found.push(parent);
                stack.push((parent, depth + 1));
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    found.retain(|&id| id != start_id);
    found
}

/// E4-specific check on the form linked by `NON_UNIFORM_ZONE_DEFINITION`.
/// E4 writer support remains pending under `#4954`.
pub(super) fn check_e4_non_uniform_zone_definition(
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    if edition != Ap242Edition::E4 {
        out.emit(
            "e4_non_uniform_zone_definition_form",
            "NON_UNIFORM_ZONE_DEFINITION",
            RuleOutcome::Unsupported,
            format!(
                "rule applies only to AP242-E4 (declared edition is {})",
                edition.label()
            ),
        );
        return;
    }

    let zone_def_ids = sorted_entity_ids(exchange, "NON_UNIFORM_ZONE_DEFINITION");
    if zone_def_ids.is_empty() {
        out.emit(
            "e4_non_uniform_zone_definition_form",
            "NON_UNIFORM_ZONE_DEFINITION",
            RuleOutcome::EmptyPopulation,
            "no NON_UNIFORM_ZONE_DEFINITION instances in exchange (E4 writer pending under #4954)",
        );
        return;
    }

    for zd_id in zone_def_ids {
        let Some(record) = exchange.records().get(zd_id) else {
            continue;
        };
        let Some(zone_id) = ref_param(record, "NON_UNIFORM_ZONE_DEFINITION", 0)
            .or_else(|| ref_param(record, "TOLERANCE_ZONE_DEFINITION", 0))
        else {
            out.emit(
                "e4_non_uniform_zone_definition_form",
                path_of("NON_UNIFORM_ZONE_DEFINITION", zd_id),
                RuleOutcome::Fail,
                "NON_UNIFORM_ZONE_DEFINITION missing linked TOLERANCE_ZONE reference",
            );
            continue;
        };
        let Some(zone_record) = exchange.records().get(zone_id) else {
            out.emit(
                "e4_non_uniform_zone_definition_form",
                path_of("NON_UNIFORM_ZONE_DEFINITION", zd_id),
                RuleOutcome::Fail,
                format!("linked TOLERANCE_ZONE #{zone_id} does not exist"),
            );
            continue;
        };
        let form_id = ref_param(zone_record, "TOLERANCE_ZONE", 4)
            .or_else(|| ref_param(zone_record, "TOLERANCE_ZONE", 0));
        let Some(form_id) = form_id else {
            out.emit(
                "e4_non_uniform_zone_definition_form",
                path_of("NON_UNIFORM_ZONE_DEFINITION", zd_id),
                RuleOutcome::Fail,
                format!("linked TOLERANCE_ZONE #{zone_id} has no TOLERANCE_ZONE_FORM reference"),
            );
            continue;
        };
        let Some(form_record) = exchange.records().get(form_id) else {
            out.emit(
                "e4_non_uniform_zone_definition_form",
                path_of("NON_UNIFORM_ZONE_DEFINITION", zd_id),
                RuleOutcome::Fail,
                format!("linked TOLERANCE_ZONE_FORM #{form_id} does not exist"),
            );
            continue;
        };
        if form_record.partial("TOLERANCE_ZONE_FORM").is_none() {
            out.emit(
                "e4_non_uniform_zone_definition_form",
                path_of("NON_UNIFORM_ZONE_DEFINITION", zd_id),
                RuleOutcome::Fail,
                format!("linked form #{form_id} is not a TOLERANCE_ZONE_FORM"),
            );
            continue;
        }
        let form_name = str_param(exchange, form_record, "TOLERANCE_ZONE_FORM", 0)
            .or_else(|| {
                param(form_record, "TOLERANCE_ZONE_FORM", 0).and_then(|v| decode_str(exchange, v))
            })
            .unwrap_or_default();
        if form_name.eq_ignore_ascii_case("non_uniform")
            || form_name.to_ascii_lowercase().contains("non-uniform")
            || form_name.to_ascii_lowercase().contains("non_uniform")
        {
            out.emit(
                "e4_non_uniform_zone_definition_form",
                path_of("NON_UNIFORM_ZONE_DEFINITION", zd_id),
                RuleOutcome::Pass,
                format!("linked TOLERANCE_ZONE_FORM #{form_id} ('{form_name}') matches non-uniform zone definition"),
            );
        } else {
            out.emit(
                "e4_non_uniform_zone_definition_form",
                path_of("NON_UNIFORM_ZONE_DEFINITION", zd_id),
                RuleOutcome::Fail,
                format!("linked TOLERANCE_ZONE_FORM #{form_id} ('{form_name}') is incompatible with NON_UNIFORM_ZONE_DEFINITION"),
            );
        }
    }
}

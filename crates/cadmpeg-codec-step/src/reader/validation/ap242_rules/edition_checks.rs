// SPDX-License-Identifier: Apache-2.0
//! Edition-scoped checks for `#5800`:
//! - `consistent_uncertainty` (first condition per representation context)
//! - `unique_gdt_element_id_constraint` (all-present, all-absent, mixed)
//! - `tessellated_geometric_link_select` (`edge_or_curve` / `face_or_surface`
//!   matrix across AP242 E1..E4)
//! - `datum_reference_modifier_positive_length_wr1` (shared measure recheck)
//! - `e4_non_uniform_zone_definition_form` (E4-only MIM check)
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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
        visits = match visits.checked_add(1) {
            Some(next) => next,
            None => break,
        };
        if let Some(parents) = reverse_refs.get(&current) {
            if let Some(next_depth) = depth.checked_add(1) {
                for &parent in parents {
                    found.push(parent);
                    stack.push((parent, next_depth));
                }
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

/// Edition-scoped standalone validation for AP242 locally refined spline
/// entities (`LOCAL_B_SPLINE`, `LOCALLY_REFINED_SPLINE_{CURVE,SURFACE,VOLUME}`,
/// and `RATIONAL_LOCALLY_REFINED_SPLINE_*`).
///
/// Validates received Part 21 bytes directly against the declared edition
/// without access to any source sidecar.
pub(super) fn check_locally_refined_splines(
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    use crate::locally_refined::{
        validate_domain, validate_knot_values, validate_local_basis, validate_scaling_factors,
        validate_weights, LocalBSplineBasis, LocallyRefinedIssue, LocallyRefinedKind,
    };
    use crate::reader::ValueExt;

    let rule = "locally_refined_spline_constraints";
    let local_basis_ids = sorted_entity_ids(exchange, "LOCAL_B_SPLINE");
    let families = [
        (LocallyRefinedKind::Curve, "LOCALLY_REFINED_SPLINE_CURVE"),
        (
            LocallyRefinedKind::Surface,
            "LOCALLY_REFINED_SPLINE_SURFACE",
        ),
        (LocallyRefinedKind::Volume, "LOCALLY_REFINED_SPLINE_VOLUME"),
    ];
    let mut spline_ids: Vec<(LocallyRefinedKind, &'static str, u64)> = Vec::new();
    for (kind, entity_name) in families {
        for id in sorted_entity_ids(exchange, entity_name) {
            spline_ids.push((kind, entity_name, id));
        }
    }

    if !edition.supports_locally_refined_splines() {
        if local_basis_ids.is_empty() && spline_ids.is_empty() {
            out.emit(
                rule,
                "LOCALLY_REFINED_SPLINE",
                RuleOutcome::Unsupported,
                format!(
                    "locally refined spline entities are not defined in {}",
                    edition.label()
                ),
            );
            return;
        }
        for id in local_basis_ids {
            out.emit(
                rule,
                path_of("LOCAL_B_SPLINE", id),
                RuleOutcome::Fail,
                format!(
                    "LOCAL_B_SPLINE #{id} is not defined in declared schema {}",
                    edition.label()
                ),
            );
        }
        for (_, entity_name, id) in spline_ids {
            out.emit(
                rule,
                path_of(entity_name, id),
                RuleOutcome::Fail,
                format!(
                    "{entity_name} #{id} is not defined in declared schema {}",
                    edition.label()
                ),
            );
        }
        return;
    }

    if local_basis_ids.is_empty() && spline_ids.is_empty() {
        out.emit(
            rule,
            "LOCALLY_REFINED_SPLINE",
            RuleOutcome::EmptyPopulation,
            format!(
                "no locally refined spline instances in exchange ({})",
                edition.label()
            ),
        );
        return;
    }

    let parse_ints = |value: Option<&Value>| -> Option<Vec<i64>> {
        value?
            .list()?
            .iter()
            .map(Value::integer)
            .collect::<Option<Vec<_>>>()
    };
    let parse_reals = |value: Option<&Value>| -> Option<Vec<f64>> {
        value?
            .list()?
            .iter()
            .map(Value::number)
            .collect::<Option<Vec<_>>>()
    };
    let parse_refs = |value: Option<&Value>| -> Option<Vec<u64>> {
        value?
            .list()?
            .iter()
            .map(Value::reference)
            .collect::<Option<Vec<_>>>()
    };
    let parse_domain = |value: Option<&Value>| -> Option<[f64; 2]> {
        let list = value?.list()?;
        if list.len() != 2 {
            return None;
        }
        Some([list[0].number()?, list[1].number()?])
    };

    let mut bases = std::collections::BTreeMap::<u64, LocalBSplineBasis>::new();
    for id in local_basis_ids {
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        let Some(partial) = record.partial("LOCAL_B_SPLINE") else {
            continue;
        };
        let offset = usize::from(record.partials.len() == 1);
        let (Some(degree), Some(knots), Some(multiplicities)) = (
            partial.parameters.get(offset).and_then(Value::integer),
            offset
                .checked_add(1)
                .and_then(|idx| parse_ints(partial.parameters.get(idx))),
            offset
                .checked_add(2)
                .and_then(|idx| parse_ints(partial.parameters.get(idx))),
        ) else {
            out.emit(
                rule,
                path_of("LOCAL_B_SPLINE", id),
                RuleOutcome::Fail,
                format!("LOCAL_B_SPLINE #{id} is missing degree, knots, or multiplicities"),
            );
            continue;
        };
        bases.insert(
            id,
            LocalBSplineBasis {
                name: String::new(),
                degree,
                knots,
                multiplicities,
            },
        );
    }

    for (kind, entity_name, id) in spline_ids {
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        let Some(partial) = record.partial(entity_name) else {
            continue;
        };
        let offset = usize::from(record.partials.len() == 1);
        let path = path_of(entity_name, id);
        let mut issues: Vec<LocallyRefinedIssue> = Vec::new();
        let axis_count = kind.axis_count();

        let (cp_delta, scale_delta, domain_delta, knot_start_delta): (usize, usize, usize, usize) =
            match kind {
                LocallyRefinedKind::Curve => (2, 3, 7, 1),
                LocallyRefinedKind::Surface => (4, 5, 11, 2),
                LocallyRefinedKind::Volume => (6, 7, 10, 3),
            };
        let (Some(cp_idx), Some(scale_idx), Some(domain_idx), Some(knot_start_idx)) = (
            offset.checked_add(cp_delta),
            offset.checked_add(scale_delta),
            offset.checked_add(domain_delta),
            offset.checked_add(knot_start_delta),
        ) else {
            continue;
        };
        let cp_count = parse_refs(partial.parameters.get(cp_idx)).map_or(0, |r| r.len());
        if cp_count < kind.min_control_points() {
            issues.push(LocallyRefinedIssue {
                rule: "control_points_list.min_size",
                position: "control_points_list".to_owned(),
                message: format!(
                    "{entity_name} requires at least {} control points, got {cp_count}",
                    kind.min_control_points()
                ),
            });
        }

        for axis_idx in 0..axis_count {
            let label = LocallyRefinedKind::axis_label(axis_idx);
            let knot_field = if kind == LocallyRefinedKind::Curve {
                "knot_values".to_owned()
            } else {
                format!("{label}_knots")
            };
            let knot_values = knot_start_idx
                .checked_add(axis_idx)
                .and_then(|idx| parse_reals(partial.parameters.get(idx)));
            let knot_count = match knot_values.as_deref() {
                Some(knots) => {
                    validate_knot_values(knots, &knot_field, &mut issues);
                    knots.len()
                }
                None => {
                    issues.push(LocallyRefinedIssue {
                        rule: "spline_knot_values.WR1",
                        position: knot_field,
                        message: "missing real knot list".to_owned(),
                    });
                    0
                }
            };
            let domain_val = if kind == LocallyRefinedKind::Curve {
                parse_domain(partial.parameters.get(domain_idx))
            } else {
                partial
                    .parameters
                    .get(domain_idx)
                    .and_then(Value::list)
                    .and_then(|list| list.get(axis_idx))
                    .and_then(|v| parse_domain(Some(v)))
            };
            let domain_field = if kind == LocallyRefinedKind::Curve {
                "domain".to_owned()
            } else {
                format!("domain[{axis_idx}]")
            };
            match domain_val {
                Some(domain) => validate_domain(domain, &domain_field, &mut issues),
                None => issues.push(LocallyRefinedIssue {
                    rule: "domain.increasing",
                    position: domain_field,
                    message: "missing [min, max] domain interval".to_owned(),
                }),
            }
            match offset
                .checked_add(axis_idx)
                .and_then(|idx| parse_refs(partial.parameters.get(idx)))
            {
                Some(b_refs) => {
                    if b_refs.len() != cp_count {
                        issues.push(LocallyRefinedIssue {
                            rule: "b_splines.size",
                            position: format!("{label}_b_splines"),
                            message: format!(
                                "{label}_b_splines length ({}) must equal control_points_list length ({cp_count})",
                                b_refs.len()
                            ),
                        });
                    }
                    for (b_idx, b_id) in b_refs.into_iter().enumerate() {
                        if let Some(basis) = bases.get(&b_id) {
                            validate_local_basis(basis, label, b_idx, knot_count, &mut issues);
                        } else {
                            issues.push(LocallyRefinedIssue {
                                rule: "b_splines.ref",
                                position: format!("{label}_b_splines[{b_idx}]"),
                                message: format!(
                                    "references missing or invalid LOCAL_B_SPLINE #{b_id}"
                                ),
                            });
                        }
                    }
                }
                None => issues.push(LocallyRefinedIssue {
                    rule: "b_splines.size",
                    position: format!("{label}_b_splines"),
                    message: "missing list of LOCAL_B_SPLINE references".to_owned(),
                }),
            }
        }

        match parse_reals(partial.parameters.get(scale_idx)) {
            Some(scales) => validate_scaling_factors(&scales, cp_count, &mut issues),
            None => issues.push(LocallyRefinedIssue {
                rule: "scaling_factors.size",
                position: "scaling_factors".to_owned(),
                message: "missing scaling_factors list".to_owned(),
            }),
        }

        if let Some(rat) = record.partial(kind.rational_entity_name()) {
            match parse_reals(rat.parameters.first()) {
                Some(weights) => validate_weights(&weights, cp_count, &mut issues),
                None => issues.push(LocallyRefinedIssue {
                    rule: "weights_data.size",
                    position: "weights_data".to_owned(),
                    message: "missing weights_data list".to_owned(),
                }),
            }
        }

        if issues.is_empty() {
            out.emit(
                rule,
                path,
                RuleOutcome::Pass,
                format!(
                    "{entity_name} #{id} satisfies {} local spline constraints",
                    edition.label()
                ),
            );
        } else {
            for issue in issues {
                out.emit(
                    rule,
                    format!("{path}.{}", issue.position),
                    RuleOutcome::Fail,
                    format!("[{}] {}", issue.rule, issue.message),
                );
            }
        }
    }
}

/// Edition-scoped standalone validation for manufacturing operation histories,
/// work-instruction links, and declared precedence graphs (`#5802`).
pub(super) fn check_manufacturing_operation_links(
    input: &[u8],
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    let rule = "manufacturing_operation_links";
    let decoded = crate::reader::manufacturing::decode(input, exchange, 1.0);
    if decoded.histories.is_empty() {
        out.emit(
            rule,
            "ACTION",
            RuleOutcome::EmptyPopulation,
            format!(
                "no manufacturing operation instances in exchange ({})",
                edition.label()
            ),
        );
        return;
    }
    for history in &decoded.histories {
        if history.diagnostics.is_empty() {
            out.emit(
                rule,
                format!("MANUFACTURING_HISTORY({})", history.part_scope),
                RuleOutcome::Pass,
                format!(
                    "{} operation(s), {} relationship(s), {} document(s) pass {}",
                    history.operations.len(),
                    history.relationships.len(),
                    history.documents.len(),
                    edition.label()
                ),
            );
        } else {
            for diag in &history.diagnostics {
                let target = if diag.affected.is_empty() {
                    history.part_scope.clone()
                } else {
                    diag.affected.join(",")
                };
                out.emit(
                    rule,
                    format!("{}[{}]", diag.code, target),
                    RuleOutcome::Fail,
                    diag.message.clone(),
                );
            }
        }
    }
}

/// Edition-scoped standalone validation for AP242 Edition 4 task-method control
/// graphs (`#5802`). Keeps legal `LOOPING_ELEMENT` constructs strictly distinct
/// from illegal cycles in action precedence graphs.
pub(super) fn check_task_method_graph_constraints(
    input: &[u8],
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    let rule = "task_method_graph_constraints";
    let decoded = crate::reader::manufacturing::decode(input, exchange, 1.0);
    if !edition.supports_task_method_graph() {
        if decoded.task_graphs.is_empty() {
            out.emit(
                rule,
                "TASK_METHOD",
                RuleOutcome::Unsupported,
                format!(
                    "AP242-E4 task-method graph entities are not defined in {}",
                    edition.label()
                ),
            );
            return;
        }
        for graph in &decoded.task_graphs {
            out.emit(
                rule,
                format!("TASK_METHOD_GRAPH({})", graph.id),
                RuleOutcome::Fail,
                format!(
                    "task-method graph entities are not defined in declared schema {} (retained opaque)",
                    edition.label()
                ),
            );
        }
        return;
    }
    if decoded.task_graphs.is_empty() {
        out.emit(
            rule,
            "TASK_METHOD",
            RuleOutcome::EmptyPopulation,
            format!(
                "no task-method graph instances in exchange ({})",
                edition.label()
            ),
        );
        return;
    }
    for graph in &decoded.task_graphs {
        if graph.diagnostics.is_empty() {
            out.emit(
                rule,
                format!("TASK_METHOD_GRAPH({})", graph.id),
                RuleOutcome::Pass,
                format!(
                    "{} task method(s), {} version(s), {} element(s), {} relationship(s) pass {}",
                    graph.task_methods.len(),
                    graph.task_method_versions.len(),
                    graph.elements.len(),
                    graph.relationships.len(),
                    edition.label()
                ),
            );
        } else {
            for diag in &graph.diagnostics {
                let target = if diag.affected.is_empty() {
                    graph.id.as_str().to_owned()
                } else {
                    diag.affected.join(",")
                };
                out.emit(
                    rule,
                    format!("{}[{}]", diag.code, target),
                    RuleOutcome::Fail,
                    diag.message.clone(),
                );
            }
        }
    }
}

/// Edition-scoped standalone validation for authored design recipes kept
/// separate from evaluated/baked shapes (`#5801`).
pub(super) fn check_design_recipe_separation(
    input: &[u8],
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    let rule = "design_recipe_separation";
    if !edition.supports_design_recipes() {
        out.emit(
            rule,
            "PROCEDURAL_SHAPE_REPRESENTATION",
            RuleOutcome::Unsupported,
            format!("design recipes are not defined in {}", edition.label()),
        );
        return;
    }
    let decoded = crate::reader::design_recipe::decode(input, exchange, 1.0);
    if decoded.recipes.is_empty() {
        out.emit(
            rule,
            "PROCEDURAL_SHAPE_REPRESENTATION",
            RuleOutcome::EmptyPopulation,
            format!(
                "no design-recipe instances in exchange ({})",
                edition.label()
            ),
        );
        return;
    }
    for recipe in &decoded.recipes {
        if recipe.diagnostics.is_empty() {
            out.emit(
                rule,
                format!("DESIGN_RECIPE({}:{})", recipe.part_scope, recipe.recipe_key),
                RuleOutcome::Pass,
                format!(
                    "rev={}, {} param(s), {} expr(s), {} constraint(s), {} op(s), {} evaluated shape(s), {} PMI link(s) pass {}",
                    recipe.revision,
                    recipe.parameters.len(),
                    recipe.expressions.len(),
                    recipe.constraints.len(),
                    recipe.operations.len(),
                    recipe.evaluated_shapes.len(),
                    recipe.pmi_attachments.len(),
                    edition.label()
                ),
            );
        } else {
            for diag in &recipe.diagnostics {
                let target = if diag.affected.is_empty() {
                    recipe.recipe_key.clone()
                } else {
                    diag.affected.join(",")
                };
                out.emit(
                    rule,
                    format!("{}[{}]", diag.code, target),
                    RuleOutcome::Fail,
                    diag.message.clone(),
                );
            }
        }
    }
}

/// Edition-scoped standalone validation for configuration control,
/// serial-number effectivity, scoped access classifications, delivery
/// integrity, interface connector version links, person qualifications,
/// approval target scopes, and risk consequences (`#5567`).
pub(super) fn check_configuration_control_and_effectivity(
    input: &[u8],
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    let rule = "configuration_control_and_effectivity";
    let decoded = crate::reader::configuration_control::decode(
        input,
        exchange,
        1.0,
        &crate::reader::product::placement::UsagePlacements::default(),
    );
    if decoded.records.is_empty() {
        out.emit(
            rule,
            "CONFIGURATION_CONTROL",
            RuleOutcome::EmptyPopulation,
            format!(
                "no configuration-control instances in exchange ({})",
                edition.label()
            ),
        );
        return;
    }
    for record in &decoded.records {
        if record.has_e4_governance_links() && edition != Ap242Edition::E4 {
            out.emit(
                rule,
                format!("CONFIGURATION_CONTROL({})", record.scope),
                RuleOutcome::Fail,
                format!(
                    "E4 governance links are not defined in declared schema {}",
                    edition.label()
                ),
            );
        }
        if record.diagnostics.is_empty() {
            out.emit(
                rule,
                format!("CONFIGURATION_CONTROL({})", record.scope),
                RuleOutcome::Pass,
                format!(
                    "{} version(s), {} effectivity(ies), {} occurrence(s), {} classification(s), {} interface link(s), {} qualification(s), {} approval(s), {} risk(s) pass {}",
                    record.versions.len(),
                    record.effectivities.len(),
                    record.occurrences.len(),
                    record.security_classifications.len(),
                    record.interface_links.len(),
                    record.qualification_assignments.len(),
                    record.approvals.len(),
                    record.risk_assessments.len(),
                    edition.label()
                ),
            );
        } else {
            for diag in &record.diagnostics {
                let target = if diag.affected.is_empty() {
                    record.scope.clone()
                } else {
                    diag.affected.join(",")
                };
                out.emit(
                    rule,
                    format!("{}[{}]", diag.code, target),
                    RuleOutcome::Fail,
                    diag.message.clone(),
                );
            }
        }
    }
}

/// Edition-scoped standalone validation for AP242 assembly constraints,
/// kinematic links, joint frames, units, couplings, loops, poses, and motion (`#5568`).
pub(super) fn check_kinematic_and_assembly_constraints(
    input: &[u8],
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    let rule = "kinematic_and_assembly_constraints";
    let decoded = crate::reader::kinematics::decode(input, exchange, 1.0);
    if decoded.records.is_empty() {
        out.emit(
            rule,
            "KINEMATICS",
            RuleOutcome::EmptyPopulation,
            format!(
                "no kinematic or assembly constraint instances in exchange ({})",
                edition.label()
            ),
        );
        return;
    }
    for record in &decoded.records {
        if record.diagnostics.is_empty() {
            out.emit(
                rule,
                format!("KINEMATICS({})", record.scope),
                RuleOutcome::Pass,
                format!(
                    "{} link(s), {} joint(s), {} loop(s), {} constraint(s), {} pose(s), {} motion(s), {} actuation(s) pass {}",
                    record.links.len(),
                    record.joints.len(),
                    record.loops.len(),
                    record.constraints.len(),
                    record.poses.len(),
                    record.motions.len(),
                    record.xml_actuations.len(),
                    edition.label()
                ),
            );
        } else {
            for diag in &record.diagnostics {
                out.emit(
                    rule,
                    format!("{}[{}]", diag.code, diag.affected_path),
                    RuleOutcome::Fail,
                    diag.message.clone(),
                );
            }
        }
    }
}

/// Edition-scoped standalone validation for AP242 electrical wire harness
/// definitions, connector occurrences, contact/pin resolution, route segments,
/// supplied cut lengths, and groupings (`#5573`).
pub(super) fn check_electrical_wire_harness(
    input: &[u8],
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    let rule = "electrical_wire_harness";
    let decoded = crate::reader::harness::decode(input, exchange, 1.0);
    if decoded.records.is_empty() {
        out.emit(
            rule,
            "ELECTRICAL_WIRE_HARNESS",
            RuleOutcome::EmptyPopulation,
            format!(
                "no electrical wire harness instances in exchange ({})",
                edition.label()
            ),
        );
        return;
    }
    for record in &decoded.records {
        if record.diagnostics.is_empty() {
            out.emit(
                rule,
                format!("HARNESS({})", record.scope),
                RuleOutcome::Pass,
                format!(
                    "{} connector def(s), {} occurrence(s), {} node(s), {} segment(s), {} wire(s), {} grouping(s) pass {}",
                    record.connector_definitions.len(),
                    record.connector_occurrences.len(),
                    record.route_nodes.len(),
                    record.route_segments.len(),
                    record.wires.len(),
                    record.groupings.len(),
                    edition.label()
                ),
            );
        } else {
            for diag in &record.diagnostics {
                out.emit(
                    rule,
                    format!("{}[{}]", diag.code, diag.affected_path),
                    RuleOutcome::Fail,
                    diag.message.clone(),
                );
            }
        }
    }
}

/// Edition-scoped standalone validation for AP242 additive manufacturing build
/// setups (`#5574`). Flags AP242-E3/E4 additive build entities when declared
/// under `AP242-E1` or `AP242-E2` and validates placement targets, ambiguous or
/// duplicate support references, and distinct exact vs tessellated shape roles.
pub(super) fn check_additive_manufacturing_build_setup(
    input: &[u8],
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    let rule = "additive_manufacturing_build_setup";
    let decoded = crate::reader::additive_manufacturing::decode(input, exchange, 1.0);
    if decoded.records.is_empty() {
        out.emit(
            rule,
            "ADDITIVE_MANUFACTURING_SETUP",
            RuleOutcome::EmptyPopulation,
            format!(
                "no additive manufacturing build setup instances in exchange ({})",
                edition.label()
            ),
        );
        return;
    }
    for record in &decoded.records {
        let mut failed = false;
        if !edition.supports_additive_manufacturing() {
            failed = true;
            out.emit(
                rule,
                format!("additive.schema-mismatch[setup:{}]", record.setup_id),
                RuleOutcome::Fail,
                format!(
                    "additive manufacturing setup '{}' requires AP242-E3 or AP242-E4 but exchange declares {}",
                    record.setup_id,
                    edition.label()
                ),
            );
        }
        for diag in &record.diagnostics {
            // Avoid double-reporting schema mismatch already emitted above.
            if diag.code == "additive.schema-mismatch" && !edition.supports_additive_manufacturing()
            {
                continue;
            }
            failed = true;
            out.emit(
                rule,
                format!("{}[{}]", diag.code, diag.affected_object),
                RuleOutcome::Fail,
                diag.message.clone(),
            );
        }
        if !failed {
            out.emit(
                rule,
                format!("ADDITIVE_MANUFACTURING_SETUP({})", record.setup_id),
                RuleOutcome::Pass,
                format!(
                    "{} product(s), {} placement(s), {} platform(s), {} support(s) pass {}",
                    record.product_definitions.len(),
                    record.build_placements.len(),
                    record.build_platforms.len(),
                    record.support_relationships.len(),
                    edition.label()
                ),
            );
        }
    }
}

/// Edition-scoped standalone validation for AP242 composite laminate stacks
/// and Edition 4 point/line/area composite instructions (`#5564`).
/// Flags native E4 instruction entities (`POINT_ZONE_GIVEN_BY_POINT`,
/// `GUIDE_CURVE`, `FIBRE_ORIENTATION_TOLERANCE_REGION`) when declared under
/// `AP242-E1`, `AP242-E2`, or `AP242-E3`, and validates per-layer material and
/// orientation frame presence, validation properties, and unresolved or
/// unsupported-placement instructions without a source sidecar.
pub(super) fn check_laminate_stack_and_instructions(
    input: &[u8],
    exchange: &Exchange,
    edition: Ap242Edition,
    out: &mut FindingEmitter<'_>,
) {
    let rule = "laminate_stack_and_instructions";
    let decoded = crate::reader::laminate::decode(input, exchange, 1.0);
    if decoded.records.is_empty() {
        out.emit(
            rule,
            "LAMINATE_TABLE",
            RuleOutcome::EmptyPopulation,
            format!(
                "no composite laminate stack instances in exchange ({})",
                edition.label()
            ),
        );
        return;
    }
    for record in &decoded.records {
        let mut failed = false;
        let has_native_e4 = record
            .instructions
            .iter()
            .any(|inst| inst.from_native_e4_entity);
        if has_native_e4 && !edition.supports_e4_composite_instructions() {
            failed = true;
            out.emit(
                rule,
                format!("laminate.schema-mismatch[panel:{}]", record.panel_id),
                RuleOutcome::Fail,
                format!(
                    "composite panel '{}' carries AP242 E4 instruction entities that require AP242-E4, but exchange declares {}",
                    record.panel_id,
                    edition.label()
                ),
            );
        }
        for diag in &record.diagnostics {
            if diag.code == "laminate.schema-mismatch"
                && !edition.supports_e4_composite_instructions()
            {
                continue;
            }
            failed = true;
            out.emit(
                rule,
                format!("{}[{}]", diag.code, diag.affected_object),
                RuleOutcome::Fail,
                diag.message.clone(),
            );
        }
        if !failed {
            out.emit(
                rule,
                format!("LAMINATE_TABLE({})", record.panel_id),
                RuleOutcome::Pass,
                format!(
                    "{} ply(ies), {} sequence(s), {} zone(s), {} instruction(s) pass {}",
                    record.plies.len(),
                    record.sequences.len(),
                    record.zones.len(),
                    record.instructions.len(),
                    edition.label()
                ),
            );
        }
    }
}

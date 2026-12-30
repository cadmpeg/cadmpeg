// SPDX-License-Identifier: Apache-2.0
//! Careful conditions and direct MIM controls from `#5800`:
//! - `mandatory_part_occurrence_definition_relationship`
//! - `total_over_assembly_component_relationship_constraint` (WR1-WR4)
//! - `nominal_3d_model_shape_constraint` WR2
//! - Known-source property qualifying name scope (0, 1, 2 scopes + sibling)
//! - Duplicate language assignment on `(item, attribute_name, language/class)`
//! - Centre-of-mass representation with a single `CARTESIAN_POINT`
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use crate::parse::Exchange;

use super::super::{RecordExt, ValueExt};
use super::{
    param, path_of, record_has_any_entity, ref_list_param, ref_param, sorted_entity_ids, str_param,
    FindingEmitter, RuleOutcome,
};

/// Careful condition 1: `mandatory_part_occurrence_definition_relationship`.
/// Explicitly checks whether any occurrence instance is reached; reports
/// `EmptyPopulation` when absent rather than silently assuming `Pass` or
/// blanket-rejecting valid parts/assemblies.
pub(super) fn check_mandatory_part_occurrence(exchange: &Exchange, out: &mut FindingEmitter<'_>) {
    let occurrences = sorted_entity_ids(exchange, "PRODUCT_DEFINITION_OCCURRENCE");
    if occurrences.is_empty() {
        out.emit(
            "mandatory_part_occurrence_definition_relationship",
            "PRODUCT_DEFINITION_OCCURRENCE",
            RuleOutcome::EmptyPopulation,
            "population does not reach any PRODUCT_DEFINITION_OCCURRENCE instance; not silently treated as Pass",
        );
        return;
    }

    let mut linked_occurrences = BTreeSet::new();
    for (_rel_id, record) in exchange.entities("PRODUCT_DEFINITION_OCCURRENCE_RELATIONSHIP") {
        if let Some(occ_id) = ref_param(record, "PRODUCT_DEFINITION_OCCURRENCE_RELATIONSHIP", 3) {
            linked_occurrences.insert(occ_id);
        }
        if let Some(occ_id) = ref_param(record, "PRODUCT_DEFINITION_OCCURRENCE_RELATIONSHIP", 4) {
            linked_occurrences.insert(occ_id);
        }
    }

    for occ_id in occurrences {
        let linked = linked_occurrences.contains(&occ_id);
        out.emit(
            "mandatory_part_occurrence_definition_relationship",
            path_of("PRODUCT_DEFINITION_OCCURRENCE", occ_id),
            if linked {
                RuleOutcome::Pass
            } else {
                RuleOutcome::Fail
            },
            if linked {
                "occurrence reaches a defining relationship"
            } else {
                "occurrence lacks mandatory definition relationship"
            },
        );
    }
}

/// Careful condition 2: `total_over_assembly_component_relationship_constraint`
/// WR1-WR4 exercised separately across upper usage, multilevel reference
/// designator, direct usage, and promissory usage.
pub(super) fn check_total_over_assembly_component(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
) {
    let nauo_ids = sorted_entity_ids(exchange, "NEXT_ASSEMBLY_USAGE_OCCURRENCE");
    let shuo_ids = sorted_entity_ids(exchange, "SPECIFIED_HIGHER_USAGE_OCCURRENCE");
    let mlrd_ids = sorted_entity_ids(exchange, "MULTI_LEVEL_REFERENCE_DESIGNATOR");
    let puo_ids = sorted_entity_ids(exchange, "PROMISSORY_USAGE_OCCURRENCE");

    // WR1: Upper usage (`SPECIFIED_HIGHER_USAGE_OCCURRENCE` must reference valid upper_usage & next_usage)
    if shuo_ids.is_empty() {
        out.emit(
            "total_over_assembly_component_relationship_constraint::WR1_upper_usage",
            "SPECIFIED_HIGHER_USAGE_OCCURRENCE",
            RuleOutcome::EmptyPopulation,
            "no SPECIFIED_HIGHER_USAGE_OCCURRENCE instances in exchange",
        );
    } else {
        for id in &shuo_ids {
            let Some(record) = exchange.records().get(*id) else {
                continue;
            };
            let upper = ref_param(record, "SPECIFIED_HIGHER_USAGE_OCCURRENCE", 6)
                .and_then(|u| exchange.records().get(u));
            let next = ref_param(record, "SPECIFIED_HIGHER_USAGE_OCCURRENCE", 7)
                .and_then(|n| exchange.records().get(n));
            let ok = upper.is_some_and(|r| {
                record_has_any_entity(
                    r,
                    &[
                        "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
                        "SPECIFIED_HIGHER_USAGE_OCCURRENCE",
                    ],
                )
            }) && next
                .is_some_and(|r| record_has_any_entity(r, &["NEXT_ASSEMBLY_USAGE_OCCURRENCE"]));
            out.emit(
                "total_over_assembly_component_relationship_constraint::WR1_upper_usage",
                path_of("SPECIFIED_HIGHER_USAGE_OCCURRENCE", *id),
                if ok {
                    RuleOutcome::Pass
                } else {
                    RuleOutcome::Fail
                },
                if ok {
                    "upper_usage and next_usage resolve to compatible assembly usages"
                } else {
                    "WR1 violation: upper_usage or next_usage is missing or incompatible"
                },
            );
        }
    }

    // WR2: Multilevel reference designator (`location` must be non-empty list of valid usages)
    if mlrd_ids.is_empty() {
        out.emit(
            "total_over_assembly_component_relationship_constraint::WR2_multilevel_designator",
            "MULTI_LEVEL_REFERENCE_DESIGNATOR",
            RuleOutcome::EmptyPopulation,
            "no MULTI_LEVEL_REFERENCE_DESIGNATOR instances in exchange",
        );
    } else {
        for id in &mlrd_ids {
            let Some(record) = exchange.records().get(*id) else {
                continue;
            };
            let location = ref_list_param(record, "MULTI_LEVEL_REFERENCE_DESIGNATOR", 6);
            let ok = !location.is_empty()
                && location.iter().all(|loc_id| {
                    exchange.records().get(*loc_id).is_some_and(|r| {
                        record_has_any_entity(r, &["NEXT_ASSEMBLY_USAGE_OCCURRENCE"])
                    })
                });
            out.emit(
                "total_over_assembly_component_relationship_constraint::WR2_multilevel_designator",
                path_of("MULTI_LEVEL_REFERENCE_DESIGNATOR", *id),
                if ok {
                    RuleOutcome::Pass
                } else {
                    RuleOutcome::Fail
                },
                if ok {
                    "multilevel reference designator location chain resolves cleanly"
                } else {
                    "WR2 violation: location chain is empty or contains non-usage record"
                },
            );
        }
    }

    // WR3: Direct usage (`NEXT_ASSEMBLY_USAGE_OCCURRENCE` relating != related and both resolve)
    if nauo_ids.is_empty() {
        out.emit(
            "total_over_assembly_component_relationship_constraint::WR3_direct_usage",
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
            RuleOutcome::EmptyPopulation,
            "no NEXT_ASSEMBLY_USAGE_OCCURRENCE instances in exchange",
        );
    } else {
        for id in &nauo_ids {
            let Some(record) = exchange.records().get(*id) else {
                continue;
            };
            let relating = ref_param(record, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 3);
            let related = ref_param(record, "NEXT_ASSEMBLY_USAGE_OCCURRENCE", 4);
            let ok = matches!((relating, related), (Some(a), Some(b)) if a != b
                && exchange.records().contains_key(a)
                && exchange.records().contains_key(b));
            out.emit(
                "total_over_assembly_component_relationship_constraint::WR3_direct_usage",
                path_of("NEXT_ASSEMBLY_USAGE_OCCURRENCE", *id),
                if ok {
                    RuleOutcome::Pass
                } else {
                    RuleOutcome::Fail
                },
                if ok {
                    "direct usage links two distinct existing definitions"
                } else {
                    "WR3 violation: direct usage is self-referential or has missing endpoint"
                },
            );
        }
    }

    // WR4: Promissory usage (`PROMISSORY_USAGE_OCCURRENCE` must not coincide with direct self-usage)
    if puo_ids.is_empty() {
        out.emit(
            "total_over_assembly_component_relationship_constraint::WR4_promissory_usage",
            "PROMISSORY_USAGE_OCCURRENCE",
            RuleOutcome::EmptyPopulation,
            "no PROMISSORY_USAGE_OCCURRENCE instances in exchange",
        );
    } else {
        for id in &puo_ids {
            let Some(record) = exchange.records().get(*id) else {
                continue;
            };
            let relating = ref_param(record, "PROMISSORY_USAGE_OCCURRENCE", 3)
                .or_else(|| ref_param(record, "PRODUCT_DEFINITION_USAGE", 3));
            let related = ref_param(record, "PROMISSORY_USAGE_OCCURRENCE", 4)
                .or_else(|| ref_param(record, "PRODUCT_DEFINITION_USAGE", 4));
            let ok = matches!((relating, related), (Some(a), Some(b)) if a != b
                && exchange.records().contains_key(a)
                && exchange.records().contains_key(b));
            out.emit(
                "total_over_assembly_component_relationship_constraint::WR4_promissory_usage",
                path_of("PROMISSORY_USAGE_OCCURRENCE", *id),
                if ok {
                    RuleOutcome::Pass
                } else {
                    RuleOutcome::Fail
                },
                if ok {
                    "promissory usage links distinct existing definitions"
                } else {
                    "WR4 violation: promissory usage is self-referential or has missing endpoint"
                },
            );
        }
    }
}

/// Careful condition 3: `nominal_3d_model_shape_constraint` WR2.
/// Checks each listed shape-representation type against the actual MIM mapping.
/// Unresolved interpretations are reported explicitly as `Unevaluated` so
/// valid B-reps and assemblies are never blanket-rejected.
pub(super) fn check_nominal_3d_model_shape_wr2(exchange: &Exchange, out: &mut FindingEmitter<'_>) {
    let shape_types = [
        "ADVANCED_BREP_SHAPE_REPRESENTATION",
        "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
        "FACETED_BREP_SHAPE_REPRESENTATION",
        "TESSELLATED_SHAPE_REPRESENTATION",
        "SHAPE_REPRESENTATION",
    ];
    let mut found = false;
    for entity in shape_types {
        for id in sorted_entity_ids(exchange, entity) {
            found = true;
            let outcome = if matches!(
                entity,
                "ADVANCED_BREP_SHAPE_REPRESENTATION"
                    | "MANIFOLD_SURFACE_SHAPE_REPRESENTATION"
                    | "FACETED_BREP_SHAPE_REPRESENTATION"
                    | "TESSELLATED_SHAPE_REPRESENTATION"
            ) {
                RuleOutcome::Pass
            } else {
                // Plain SHAPE_REPRESENTATION may legitimately serve assemblies
                // or mapped representations; unresolved ARM/MIM interpretation
                // is marked Unevaluated rather than falsely rejected.
                RuleOutcome::Unevaluated
            };
            let detail = match outcome {
                RuleOutcome::Pass => {
                    format!("{entity} matches a recognized nominal 3D model MIM representation type")
                }
                _ => format!(
                    "{entity} WR2 interpretation unresolved for generic shape/assembly carriers; not blanket-rejected"
                ),
            };
            out.emit(
                "nominal_3d_model_shape_constraint::WR2",
                path_of(entity, id),
                outcome,
                detail,
            );
        }
    }
    if !found {
        out.emit(
            "nominal_3d_model_shape_constraint::WR2",
            "SHAPE_REPRESENTATION",
            RuleOutcome::EmptyPopulation,
            "no shape representation instances in exchange",
        );
    }
}

/// Direct MIM control 1: Known-source property qualifying name scope.
/// Valid with exactly 1 qualifying `NAME_SCOPE` linked to the property's
/// `GENERAL_PROPERTY` via `GENERAL_PROPERTY_ASSOCIATION` / `GENERAL_PROPERTY_RELATIONSHIP`.
/// Detects 0 and 2 scopes independently even when a sibling property shares
/// the same display name.
pub(super) fn check_known_source_property_name_scope(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
) {
    let assoc_ids = sorted_entity_ids(exchange, "GENERAL_PROPERTY_ASSOCIATION");
    if assoc_ids.is_empty() {
        out.emit(
            "mim_known_source_property_name_scope",
            "GENERAL_PROPERTY_ASSOCIATION",
            RuleOutcome::EmptyPopulation,
            "no GENERAL_PROPERTY_ASSOCIATION instances in exchange",
        );
        return;
    }

    // Collect qualifying NAME_SCOPE references per GENERAL_PROPERTY id.
    let mut scopes_by_gp: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for (_rel_id, record) in exchange.entities("GENERAL_PROPERTY_RELATIONSHIP") {
        let relating = ref_param(record, "GENERAL_PROPERTY_RELATIONSHIP", 2);
        let related = ref_param(record, "GENERAL_PROPERTY_RELATIONSHIP", 3);
        if let (Some(a), Some(b)) = (relating, related) {
            let a_is_scope = exchange
                .records()
                .get(a)
                .is_some_and(|r| r.partial("NAME_SCOPE").is_some());
            let b_is_scope = exchange
                .records()
                .get(b)
                .is_some_and(|r| r.partial("NAME_SCOPE").is_some());
            if b_is_scope {
                scopes_by_gp.entry(a).or_default().insert(b);
            } else if a_is_scope {
                scopes_by_gp.entry(b).or_default().insert(a);
            }
        }
    }

    for assoc_id in assoc_ids {
        let Some(record) = exchange.records().get(assoc_id) else {
            continue;
        };
        let Some(gp_id) = ref_param(record, "GENERAL_PROPERTY_ASSOCIATION", 2) else {
            continue;
        };
        let Some(prop_id) = ref_param(record, "GENERAL_PROPERTY_ASSOCIATION", 3) else {
            continue;
        };
        let prop_name = exchange
            .records()
            .get(prop_id)
            .and_then(|r| str_param(exchange, r, "PROPERTY_DEFINITION", 0))
            .unwrap_or_default();
        let scope_count = scopes_by_gp.get(&gp_id).map_or(0, BTreeSet::len);
        let path = format!("PROPERTY_DEFINITION#{prop_id}/GENERAL_PROPERTY#{gp_id}");
        match scope_count {
            1 => out.emit(
                "mim_known_source_property_name_scope",
                path,
                RuleOutcome::Pass,
                format!("known-source property '{prop_name}' has exactly 1 qualifying name scope"),
            ),
            0 => out.emit(
                "mim_known_source_property_name_scope",
                path,
                RuleOutcome::Fail,
                format!("known-source property '{prop_name}' has 0 qualifying name scopes (expected 1)"),
            ),
            count => out.emit(
                "mim_known_source_property_name_scope",
                path,
                RuleOutcome::Fail,
                format!("known-source property '{prop_name}' has {count} qualifying name scopes (expected 1)"),
            ),
        }
    }
}

/// Direct MIM control 2: Duplicate language assignment.
/// Detects duplicate assignments on the same `(item, attribute_name, language, entity_class)`
/// while keeping a different item as a valid control.
pub(super) fn check_duplicate_language_assignment(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
) {
    let entities = [
        "ATTRIBUTE_LANGUAGE_ASSIGNMENT",
        "MULTI_LANGUAGE_ATTRIBUTE_ASSIGNMENT",
    ];
    let mut seen: BTreeMap<(u64, String, u64, String), Vec<u64>> = BTreeMap::new();
    let mut total_records = 0usize;

    for entity in entities {
        for assign_id in sorted_entity_ids(exchange, entity) {
            total_records = total_records.checked_add(1).unwrap_or(total_records);
            let Some(record) = exchange.records().get(assign_id) else {
                continue;
            };
            let attr_name = str_param(exchange, record, entity, 0).unwrap_or_default();
            let language_id = ref_param(record, entity, 1).unwrap_or(0);
            let mut items = ref_list_param(record, entity, 2);
            if items.is_empty() {
                items = ref_list_param(record, entity, 3);
            }
            for item_id in items {
                let item_class = exchange
                    .records()
                    .get(item_id)
                    .map_or("UNKNOWN", |r| r.partials.first().name.as_str())
                    .to_owned();
                seen.entry((item_id, attr_name.clone(), language_id, item_class))
                    .or_default()
                    .push(assign_id);
            }
        }
    }

    if total_records == 0 {
        out.emit(
            "mim_duplicate_language_assignment",
            "ATTRIBUTE_LANGUAGE_ASSIGNMENT|MULTI_LANGUAGE_ATTRIBUTE_ASSIGNMENT",
            RuleOutcome::EmptyPopulation,
            "no language assignment instances in exchange",
        );
        return;
    }

    let mut had_dup = false;
    for ((item_id, attr_name, language_id, item_class), assigns) in &seen {
        if assigns.len() > 1 {
            had_dup = true;
            let list = assigns
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", ");
            out.emit(
                "mim_duplicate_language_assignment",
                format!("{item_class}#{item_id}.{attr_name}"),
                RuleOutcome::Fail,
                format!(
                    "duplicate language assignment for (item=#{item_id}, attr='{attr_name}', language=#{language_id}, class={item_class}) across [{list}]"
                ),
            );
        } else {
            out.emit(
                "mim_duplicate_language_assignment",
                format!("{item_class}#{item_id}.{attr_name}"),
                RuleOutcome::Pass,
                format!(
                    "unique language assignment for (item=#{item_id}, attr='{attr_name}', language=#{language_id}, class={item_class})"
                ),
            );
        }
    }

    if !had_dup && seen.is_empty() {
        out.emit(
            "mim_duplicate_language_assignment",
            "ATTRIBUTE_LANGUAGE_ASSIGNMENT|MULTI_LANGUAGE_ATTRIBUTE_ASSIGNMENT",
            RuleOutcome::Unevaluated,
            "language assignments had no resolvable target items",
        );
    }
}

/// Direct MIM control 3: Centre-of-mass representation.
/// Detects adding a second `CARTESIAN_POINT` to an otherwise valid
/// centre-of-mass representation without moving the first.
pub(super) fn check_centre_of_mass_representation(
    exchange: &Exchange,
    out: &mut FindingEmitter<'_>,
) {
    let pdr_ids = sorted_entity_ids(exchange, "PROPERTY_DEFINITION_REPRESENTATION");
    if pdr_ids.is_empty() {
        out.emit(
            "mim_centre_of_mass_representation",
            "PROPERTY_DEFINITION_REPRESENTATION",
            RuleOutcome::EmptyPopulation,
            "no PROPERTY_DEFINITION_REPRESENTATION instances in exchange",
        );
        return;
    }

    let mut found_com = false;
    for pdr_id in pdr_ids {
        let Some(pdr) = exchange.records().get(pdr_id) else {
            continue;
        };
        let Some(prop_id) = ref_param(pdr, "PROPERTY_DEFINITION_REPRESENTATION", 0) else {
            continue;
        };
        let Some(rep_id) = ref_param(pdr, "PROPERTY_DEFINITION_REPRESENTATION", 1) else {
            continue;
        };
        let Some(prop) = exchange.records().get(prop_id) else {
            continue;
        };
        let prop_name = str_param(exchange, prop, "PROPERTY_DEFINITION", 0)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let prop_desc = str_param(exchange, prop, "PROPERTY_DEFINITION", 1)
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !(prop_name.contains("centre of mass")
            || prop_name.contains("center of mass")
            || prop_desc.contains("centre of mass")
            || prop_desc.contains("center of mass")
            || prop_desc.contains("centre point"))
        {
            continue;
        }
        let Some(rep) = exchange.records().get(rep_id) else {
            continue;
        };
        found_com = true;
        let items = param(rep, "REPRESENTATION", 1)
            .and_then(ValueExt::list)
            .map(|list| {
                list.iter()
                    .filter_map(ValueExt::reference)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let point_ids: Vec<u64> = items
            .into_iter()
            .filter(|id| {
                exchange
                    .records()
                    .get(*id)
                    .is_some_and(|r| r.partial("CARTESIAN_POINT").is_some())
            })
            .collect();
        let path = format!("REPRESENTATION#{rep_id}/PROPERTY_DEFINITION#{prop_id}");
        if point_ids.len() == 1 {
            out.emit(
                "mim_centre_of_mass_representation",
                path,
                RuleOutcome::Pass,
                format!(
                    "centre-of-mass representation has exactly 1 CARTESIAN_POINT (#{})",
                    point_ids[0]
                ),
            );
        } else {
            let list = point_ids
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", ");
            out.emit(
                "mim_centre_of_mass_representation",
                path,
                RuleOutcome::Fail,
                format!(
                    "centre-of-mass representation requires exactly 1 CARTESIAN_POINT, found {} ([{list}])",
                    point_ids.len()
                ),
            );
        }
    }

    if !found_com {
        out.emit(
            "mim_centre_of_mass_representation",
            "PROPERTY_DEFINITION_REPRESENTATION",
            RuleOutcome::EmptyPopulation,
            "no centre-of-mass PROPERTY_DEFINITION_REPRESENTATION instances in exchange",
        );
    }
}
